//! File helpers: wildcard matching and find data, overlapped offsets, access rights, I/O traces and the brokered calls of a sandboxed process.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(crate) fn wildcard_match(pattern: &[u8], name: &[u8]) -> bool {
    // "*.*" matches names without a dot too, as on FAT.
    if pattern == b"*.*" || pattern == b"*" {
        return true;
    }
    // A character at a time (a UTF-8 path's are several bytes: '?' is one
    // of them), in any case, of any letter (#706).
    fn folded(text: &[u8]) -> Vec<char> {
        String::from_utf8_lossy(text)
            .chars()
            .map(|c| {
                let mut lower = c.to_lowercase();
                match (lower.next(), lower.next()) {
                    (Some(one), None) => one,
                    _ => c,
                }
            })
            .collect()
    }
    let (pattern, name) = (folded(pattern), folded(name));
    fn go(p: &[char], n: &[char]) -> bool {
        match (p.first(), n.first()) {
            (None, None) => true,
            (Some('*'), _) => go(&p[1..], n) || (!n.is_empty() && go(p, &n[1..])),
            (Some('?'), Some(_)) => go(&p[1..], &n[1..]),
            (Some(a), Some(b)) if a == b => go(&p[1..], &n[1..]),
            _ => false,
        }
    }
    go(&pattern, &name)
}

/// The entries Windows lists for "." and ".." in a search of the folder
/// `dir` (a path of drive C:): both, except in a drive's root.
pub(crate) fn dot_entries(dir: &[u8]) -> Vec<&'static [u8]> {
    let trimmed = dir.strip_suffix(b"\\").or_else(|| dir.strip_suffix(b"/")).unwrap_or(dir);
    let root = trimmed.is_empty() || (trimmed.len() == 2 && trimmed[1] == b':');
    if root {
        Vec::new()
    } else {
        vec![b".", b".."]
    }
}

/// Whose metadata a search lists for "..": the folder above's (`above`), as
/// Windows does on NTFS, a drive's root too (#2417, dots2417.c). A folder
/// above with no write time is a FAT drive's root, which has none; Windows
/// on FAT lists ".." with the times its folder was made with, so the
/// folder's own (`own`).
pub(crate) fn dot_dot_of<T: Clone>(above: Option<T>, own: &T, written: impl Fn(&T) -> u64) -> T {
    above.filter(|above| written(above) != 0).unwrap_or_else(|| own.clone())
}

/// `dot_dot_of` for the host folder `host`, whose metadata is `own`.
pub(crate) fn dot_dot_metadata(host: &std::path::Path, own: &std::fs::Metadata) -> std::fs::Metadata {
    let above = host.parent().and_then(|parent| std::fs::metadata(parent).ok());
    dot_dot_of(above, own, |metadata| metadata_times(metadata).2)
}

/// Fill a WIN32_FIND_DATAA for a host directory entry: its attributes,
/// 8.3 name (cAlternateFileName, empty for a name that is one) and
/// reparse tag (dwReserved0; a link is 0 bytes, #1680) as
/// `fileattr::details` found them. At `va` whole: a 64-bit program's may
/// be above 4 GiB (#2028); the structure is the same 320 bytes there.
pub(super) fn write_find_data(
    memory: &mut dyn GuestMemory,
    va: u64,
    name: &[u8],
    metadata: &std::fs::Metadata,
    (attributes, short, tag): (u32, &str, u32),
) {
    let mut bytes = vec![0u8; 320];
    bytes[0..4].copy_from_slice(&attributes.to_le_bytes());
    let (created, accessed, written) = metadata_times(metadata);
    bytes[4..12].copy_from_slice(&created.to_le_bytes());
    bytes[12..20].copy_from_slice(&accessed.to_le_bytes());
    bytes[20..28].copy_from_slice(&written.to_le_bytes());
    let size = if metadata.is_dir() || tag != 0 { 0 } else { metadata.len() };
    bytes[28..32].copy_from_slice(&((size >> 32) as u32).to_le_bytes());
    bytes[32..36].copy_from_slice(&(size as u32).to_le_bytes());
    bytes[36..40].copy_from_slice(&tag.to_le_bytes());
    let n = name.len().min(259);
    bytes[44..44 + n].copy_from_slice(&name[..n]);
    let short = short.as_bytes();
    let n = short.len().min(13);
    bytes[304..304 + n].copy_from_slice(&short[..n]);
    let _ = memory.write_bytes_at(va, &bytes);
}

/// ReadFile and WriteFile with an OVERLAPPED: its offset says where in the
/// file (the operation itself finishes at once).
/// OTW_TRACE_IO=text: reads, writes and size changes of the open files
/// whose path contains `text` (any case), with where and how much.
pub(super) fn trace_io(ctx: &ApiContext, handle: u32, what: core::fmt::Arguments<'_>) {
    if std::env::var_os("OTW_TRACE_IO").is_none() {
        return;
    }
    let path = ctx.shared.borrow().file_paths.get(&handle).cloned().unwrap_or_default();
    trace_io_path(&path, format_args!("{handle:#x} {what}"));
}

pub(super) fn trace_io_path(path: &[u8], what: core::fmt::Arguments<'_>) {
    let Ok(filter) = std::env::var("OTW_TRACE_IO") else { return };
    let path = String::from_utf8_lossy(path);
    if path.to_ascii_lowercase().contains(&filter.to_ascii_lowercase()) {
        eprintln!("[io] {path}: {what}");
    }
}

thread_local! {
    /// The ByteOffset of the NtReadFile or NtWriteFile this thread is in
    /// (`nt_transfer_at`).
    static NT_AT: core::cell::Cell<Option<u64>> = const { core::cell::Cell::new(None) };
}

/// NtReadFile and NtWriteFile with a ByteOffset say so around the
/// ReadFile or WriteFile they are done by (None after it): the transfer is
/// at that offset, wherever another thread has moved the handle's position
/// since (#2968).
pub(crate) fn nt_transfer_at(at: Option<u64>) {
    NT_AT.with(|kept| kept.set(at));
}

/// Where in the file a ReadFile or WriteFile with an OVERLAPPED (or an
/// NtReadFile, NtWriteFile with a ByteOffset) transfers: the offset it was
/// given, the file's end for FILE_WRITE_TO_END_OF_FILE. None without one:
/// at the handle's position.
///
/// Taken from the call's own arguments, never read back from the handle's
/// position after moving it there: a file call does its disk work without
/// the process's lock, so another thread's read or write through the same
/// handle ends, and leaves the position past its own bytes, between any
/// two steps of this call. A write whose place was read back so went where
/// the other thread's had ended (#2968: a piece qBittorrent wrote was not
/// in the file).
pub(super) fn transfer_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u32, overlapped: u64) -> Option<u64> {
    if overlapped == 0 {
        return NT_AT.with(core::cell::Cell::get);
    }
    // (The OVERLAPPED whole: a 64-bit program's may be above 4 GiB, #1961.)
    let offset = memory.read_u64_at(overlapped + 2 * u64::from(memory.ptr_size())).unwrap_or(0);
    if offset == u64::MAX {
        return crate::win32::crt::file_size(ctx, file);
    }
    Some(offset)
}

pub(super) fn seek_to_overlapped(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u32, overlapped: u64) {
    if overlapped == 0 {
        return;
    }
    // (The OVERLAPPED whole: a 64-bit program's may be above 4 GiB, #1961.)
    let at = overlapped + 2 * u64::from(memory.ptr_size());
    let offset = memory.read_u64_at(at).unwrap_or(0);
    use std::io::Seek;
    if let Some(handle) = ctx.shared.borrow_mut().files.get_mut(&file) {
        let _ = handle.seek(overlapped_seek(offset));
    }
}

/// Where an OVERLAPPED's offset puts the file's position:
/// 0xFFFFFFFF:FFFFFFFF (FILE_WRITE_TO_END_OF_FILE) is the end of the file
/// (#580), any other offset is from its start.
pub(crate) fn overlapped_seek(offset: u64) -> std::io::SeekFrom {
    if offset == u64::MAX {
        std::io::SeekFrom::End(0)
    } else {
        std::io::SeekFrom::Start(offset)
    }
}

/// What a CreateFile access mask opens a file for: (read, write, append).
/// Generic rights or the file's own (FILE_GENERIC_WRITE has no
/// GENERIC_WRITE bit); a handle with FILE_APPEND_DATA but neither
/// FILE_WRITE_DATA nor a generic right that has it writes every time at
/// the end of the file, wherever its position is: Rust's
/// `OpenOptions::append` opens so (FILE_GENERIC_WRITE less
/// FILE_WRITE_DATA), and its log lines each overwrote the last (#580).
pub(crate) fn file_access(access: u32) -> (bool, bool, bool) {
    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const GENERIC_ALL: u32 = 0x1000_0000;
    const FILE_READ_DATA: u32 = 1;
    const FILE_WRITE_DATA: u32 = 2;
    const FILE_APPEND_DATA: u32 = 4;
    let overwrites = access & (GENERIC_WRITE | GENERIC_ALL | FILE_WRITE_DATA) != 0;
    let append = access & FILE_APPEND_DATA != 0 && !overwrites;
    let write = overwrites || append;
    let read = access & (GENERIC_READ | GENERIC_ALL | FILE_READ_DATA) != 0 || !write;
    (read, write, append)
}

/// Mark an OVERLAPPED operation finished: its status, byte count and event.
pub(super) fn finish_overlapped(ctx: &ApiContext, memory: &mut dyn GuestMemory, overlapped: u64, bytes: u32) {
    finish_overlapped_as(ctx, memory, overlapped, 0, bytes);
}

/// The file handles of the process that have read or written some bytes.
/// An OVERLAPPED read at or past the end of a file moves a handle's
/// position to the offset only until then; after, it leaves the position
/// where it was (eof1191.c on Windows Server 2025 and 2022, #1191: a read
/// that moved no bytes, or ended at the end, does not count).
#[derive(Default)]
pub struct MovedBytes(std::collections::HashSet<u32>);

/// Whether `handle` has read or written some bytes.
pub(crate) fn moved_bytes(ctx: &ApiContext, handle: u32) -> bool {
    ctx.shared.borrow().ext.get::<MovedBytes>().0.contains(&handle)
}

/// `handle` read or wrote `count` bytes.
pub(crate) fn note_moved_bytes(ctx: &ApiContext, handle: u32, count: usize) {
    if count != 0 {
        ctx.shared.borrow_mut().ext.get_mut::<MovedBytes>().0.insert(handle);
    }
}

/// `handle` is closed.
pub(crate) fn forget_moved_bytes(ctx: &ApiContext, handle: u32) {
    ctx.shared.borrow_mut().ext.get_mut::<MovedBytes>().0.remove(&handle);
}

/// The file handles of the process opened with FILE_FLAG_OVERLAPPED (and
/// their duplicates): their ReadFile and WriteFile with an OVERLAPPED
/// answer ERROR_IO_PENDING (eof1191.c, #1206).
#[derive(Default)]
pub struct OverlappedFiles(std::collections::HashSet<u32>);

/// Whether `handle` is a file opened with FILE_FLAG_OVERLAPPED.
pub fn is_overlapped_file(ctx: &ApiContext, handle: u32) -> bool {
    ctx.shared.borrow().ext.get::<OverlappedFiles>().0.contains(&handle)
}

/// `handle` is a file opened with FILE_FLAG_OVERLAPPED (or not, for its
/// close).
pub(crate) fn set_overlapped_file(ctx: &ApiContext, handle: u32, overlapped: bool) {
    let mut shared = ctx.shared.borrow_mut();
    let files = &mut shared.ext.get_mut::<OverlappedFiles>().0;
    if overlapped {
        files.insert(handle);
    } else {
        files.remove(&handle);
    }
}

/// Whether one of the process's file handle tables here still has the
/// value `handle` (#1466: `handle_values`).
pub(crate) fn names_handle(shared: &crate::win32::SharedState, handle: u32) -> bool {
    shared.ext.find::<MovedBytes>().is_some_and(|s| s.0.contains(&handle))
        || shared.ext.find::<OverlappedFiles>().is_some_and(|s| s.0.contains(&handle))
        || shared.ext.find::<SynchronousNul>().is_some_and(|s| s.0.contains(&handle))
        || shared.ext.find::<BoundNul>().is_some_and(|s| s.0.contains(&handle))
        || super::ports::port_names_handle(shared, handle)
}

/// The process's handles to the NUL device that CreateFile opened without
/// FILE_FLAG_OVERLAPPED: CreateIoCompletionPort refuses them (#1251). A
/// NUL handle not here (opened with the flag, or by the C library's
/// fopen, whose handle no program binds) binds, as before.
#[derive(Default)]
pub struct SynchronousNul(std::collections::HashSet<u32>);

/// Whether `handle` is the NUL device opened without FILE_FLAG_OVERLAPPED.
pub(crate) fn is_synchronous_nul(ctx: &ApiContext, handle: u32) -> bool {
    ctx.shared.borrow().ext.get::<SynchronousNul>().0.contains(&handle)
}

/// `handle` is the NUL device opened without FILE_FLAG_OVERLAPPED (or
/// not, for its close).
pub(crate) fn set_synchronous_nul(ctx: &ApiContext, handle: u32, synchronous: bool) {
    let mut shared = ctx.shared.borrow_mut();
    let handles = &mut shared.ext.get_mut::<SynchronousNul>().0;
    if synchronous {
        handles.insert(handle);
    } else {
        handles.remove(&handle);
    }
}

/// The process's handles to the NUL device bound to a completion port:
/// binding one again is refused (`eof1191.c share1258`, #1258). (A
/// duplicate of a NUL handle is the same handle.)
#[derive(Default)]
pub struct BoundNul(std::collections::HashSet<u32>);

/// Whether NUL's `handle` was bound to a completion port.
pub(crate) fn is_bound_nul(ctx: &ApiContext, handle: u32) -> bool {
    ctx.shared.borrow().ext.get::<BoundNul>().0.contains(&handle)
}

/// NUL's `handle` is bound to a completion port (or closed, not).
pub(crate) fn set_bound_nul(ctx: &ApiContext, handle: u32, bound: bool) {
    let mut shared = ctx.shared.borrow_mut();
    let handles = &mut shared.ext.get_mut::<BoundNul>().0;
    if bound {
        handles.insert(handle);
    } else {
        handles.remove(&handle);
    }
}

/// ERROR_IO_PENDING.
pub(super) const ERROR_IO_PENDING: u32 = 997;
/// What Internal holds from the start of an OVERLAPPED call until its
/// I/O ends (a write a lock refuses at once leaves it so).
pub(super) const STATUS_PENDING: u64 = 0x103;
/// The NTSTATUS of a read a lock refuses (GetOverlappedResult:
/// ERROR_LOCK_VIOLATION).
pub(super) const STATUS_FILE_LOCK_CONFLICT: u64 = 0xC000_0054;

/// How ReadFile on a FILE_FLAG_OVERLAPPED handle ends once its OVERLAPPED
/// says what the read did: every read pends, past the end of the file, of
/// no bytes or refused by a lock too: FALSE with ERROR_IO_PENDING,
/// lpNumberOfBytesRead 0; and no read or write of such a handle moves its
/// position (eof1191.c on Windows Server 2025 and 2022, #1206).
pub(super) fn pend(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, count: u64, position: Option<u64>) -> u32 {
    keep_position(ctx, handle, position);
    if count != 0 {
        let _ = memory.write_u32_at(count, 0);
    }
    set_error(ctx, ERROR_IO_PENDING);
    0
}

/// A FILE_FLAG_OVERLAPPED handle's position back where it was before its
/// read or write (`position`; nothing for another handle).
pub(super) fn keep_position(ctx: &ApiContext, handle: u32, position: Option<u64>) {
    if let Some(position) = position {
        crt::seek_file(ctx, handle, position as i64, 0);
    }
}

/// [`finish_overlapped`] with the NTSTATUS Internal gets (STATUS_END_OF_FILE
/// for a read at or past the end of the file, #1191).
pub(super) fn finish_overlapped_as(ctx: &ApiContext, memory: &mut dyn GuestMemory, overlapped: u64, status: u64, bytes: u32) {
    if overlapped == 0 {
        return;
    }
    let size = u64::from(memory.ptr_size());
    let _ = memory.write_ptr_at(overlapped, status);
    let _ = memory.write_ptr_at(overlapped + size, bytes as u64);
    let event = memory.read_ptr_at(overlapped + 2 * size + 8).unwrap_or(0) as u32;
    if event & !1 != 0 {
        crate::win32::sync::signal(ctx, event & !1);
    }
}

/// DeleteFile of a file a sandboxed process's token may not delete: what
/// Windows' DeleteFile does, open it to delete with NtOpenFile (the
/// broker's interception, which asks the broker) and delete it through
/// that handle. Whether it was deleted.
pub fn brokered_delete(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &[u8]) -> bool {
    use crate::win32::ntfile;
    let text = String::from_utf8_lossy(path).into_owned();
    let Some(handle) = ntfile::brokered_open_existing(ctx, memory, &text, ntfile::OPEN_TO_DELETE, 7, ntfile::FOR_A_FILE | 0x4000) else {
        return false;
    };
    // The handle may delete it: deleted as its disposition would on its
    // close (unless another open handle does not share deleting).
    ntfile::close_handle(ctx, memory, handle);
    let Some(host) = crt::host_path(&crt::absolute(ctx, path)) else {
        return false;
    };
    crate::win32::slow::io(ctx, || {
        let deleted = crate::win32::shares::with(|s| s.may_delete_file(&host.to_string_lossy())).is_ok() && std::fs::remove_file(&host).is_ok();
        if deleted {
            crt::note_deleted(&host);
        }
        deleted
    })
}

/// MoveFile(Ex) of a file a sandboxed process's token may not move: what
/// Windows' MoveFileEx does, open it to delete with NtOpenFile and rename
/// it with NtSetInformationFile(FileRenameInformation), both through the
/// broker's interceptions (which ask the broker). Whether it was moved.
pub fn brokered_move(ctx: &ApiContext, memory: &mut dyn GuestMemory, from: &[u8], to: &[u8], replace: bool) -> bool {
    use crate::win32::ntfile;
    let text = String::from_utf8_lossy(from).into_owned();
    let Some(handle) = ntfile::brokered_open_existing(ctx, memory, &text, ntfile::OPEN_TO_DELETE, 7, ntfile::FOR_A_FILE | 0x4000) else {
        return false;
    };
    // A handle another process (the broker) gave is taken in first.
    crate::win32::ipc::adopt_files(ctx, &[u64::from(handle)]);
    let moved = ntfile::brokered_rename(ctx, memory, handle, &String::from_utf8_lossy(to), replace);
    ntfile::close_handle(ctx, memory, handle);
    moved
}

/// The host folder of `dir` (a guest path) when a sandboxed process's
/// broker opened it for listing for the process (FindFirstFile opens the
/// folder with NtOpenFile, which the broker intercepts).
pub(super) fn brokered_folder(ctx: &ApiContext, memory: &mut dyn GuestMemory, dir: &[u8]) -> Option<std::path::PathBuf> {
    use crate::win32::ntfile;
    let text = String::from_utf8_lossy(dir).into_owned();
    // FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_SHARE_DELETE.
    let handle = ntfile::brokered_open_existing(ctx, memory, &text, ntfile::OPEN_TO_LIST, 7, ntfile::FOR_A_FOLDER)?;
    ntfile::close_handle(ctx, memory, handle);
    crt::host_path(&crt::absolute(ctx, dir)).filter(|host| host.is_dir())
}
