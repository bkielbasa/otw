//! The host files behind file handles: opening, reading, writing, seeking, closing, and the NUL device.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// What `file_paths` holds for a handle to the NUL device.
const NUL_DEVICE: &[u8] = b"\\\\.\\NUL";

/// Whether a path names the NUL device: `NUL` in any folder (Windows
/// keeps the device names everywhere), `NUL.txt`, `\\.\NUL`.
pub fn is_null_device(path: &[u8]) -> bool {
    let path = path.strip_suffix(b":").unwrap_or(path);
    let name = path.rsplit(|&b| b == b'\\' || b == b'/' || b == b':').next().unwrap_or(path);
    let stem = name.split(|&b| b == b'.').next().unwrap_or(name);
    let stem = stem.strip_suffix(b" ").unwrap_or(stem);
    stem.eq_ignore_ascii_case(b"nul")
}

pub fn is_null_handle(ctx: &ApiContext, handle: u32) -> bool {
    let shared = ctx.shared.borrow();
    !shared.files.contains_key(&handle) && shared.file_paths.get(&handle).is_some_and(|path| path == NUL_DEVICE)
}

/// Open a host file and register it under a new guest handle. `NUL` is
/// the device that reads as empty and takes any writes.
pub fn open_file(
    ctx: &ApiContext,
    path: &[u8],
    read: bool,
    write: bool,
    create: bool,
    truncate: bool,
    must_not_exist: bool,
) -> Result<u32, u32> {
    open_file_with(ctx, path, read, write, create, truncate, must_not_exist, false)
}

/// `open_file`, for a handle that appends if `append`: every write at the
/// end of the file, wherever its position is (FILE_APPEND_DATA without
/// FILE_WRITE_DATA, the C library's `_O_APPEND`, #580).
#[allow(clippy::too_many_arguments)]
pub fn open_file_with(
    ctx: &ApiContext,
    path: &[u8],
    read: bool,
    write: bool,
    create: bool,
    truncate: bool,
    must_not_exist: bool,
    append: bool,
) -> Result<u32, u32> {
    if is_null_device(path) {
        return register_null_device(ctx);
    }
    let op = if write || create || truncate { FileOp::Write } else { FileOp::Read };
    let paths = Paths::of(ctx);
    // The file is read (whole, on the bare-metal kernel) without the
    // process's lock; the handle is made with it.
    let (file, folder) = crate::win32::slow::io(ctx, || {
        // Opening one that is there: not there is "not found" first (#162).
        let resolve = || if create { paths.resolve(path, op) } else { paths.resolve_existing(path, op) };
        // (Emptied as it is opened: no copy of what a drive shows, #933.)
        let host = if truncate { replacing_whole(resolve)? } else { resolve()? };
        // Not a running program's file, nor a loaded DLL's (#2451). (The C
        // library appends with the right to write.)
        if !must_not_exist {
            crate::win32::shares::with(|s| s.may_write(&host.to_string_lossy(), write || append, truncate))?;
        }
        if truncate && !(must_not_exist && host.exists()) {
            replace_shown(&host);
        }
        let folder = !must_not_exist && host.is_dir();
        open_host_with(&host, read, write, create, truncate, must_not_exist, append).map(|file| (file, folder))
    })?;
    let handle = register_file(ctx, file)?;
    keep_folder_access(ctx, handle, folder, write || append);
    Ok(handle)
}

/// Open a host file (no process state: what `open_file` does without the
/// process's lock).
pub fn open_host(
    host: &std::path::Path,
    read: bool,
    write: bool,
    create: bool,
    truncate: bool,
    must_not_exist: bool,
) -> Result<std::fs::File, u32> {
    open_host_with(host, read, write, create, truncate, must_not_exist, false)
}

/// `open_host`, appending if `append` (see `open_file_with`): the host's
/// own append mode (O_APPEND), which every copy of the handle
/// (`try_clone`, DuplicateHandle) shares, and which no seek changes.
pub fn open_host_with(
    host: &std::path::Path,
    read: bool,
    write: bool,
    create: bool,
    truncate: bool,
    must_not_exist: bool,
    append: bool,
) -> Result<std::fs::File, u32> {
    if must_not_exist && host.exists() {
        return Err(80); // ERROR_FILE_EXISTS
    }
    // A file OTW only shows on the drive (a font of its own set) is never
    // opened to write, whatever path led here (#892): `resolve` gives a
    // write the drive's own copy.
    if (write || create || truncate || append) && shown_only(host) {
        return Err(5); // ERROR_ACCESS_DENIED
    }
    // A read-only file is not written (#773): not on a host that would
    // let OTW (as root, or a drive without permissions), not on FAT.
    if (write || truncate || append) && crate::win32::fileattr::read_only(host) {
        return Err(5); // ERROR_ACCESS_DENIED
    }
    // A folder opened for writing (CreateFile with
    // FILE_FLAG_BACKUP_SEMANTICS and GENERIC_WRITE, to set its times or
    // attributes) is opened for reading on the host, which opens no
    // directory to write: a handle to it writes no data anyway.
    let folder = !must_not_exist && host.is_dir();
    let write = write && !folder;
    let append = append && write;
    let host_error = |error: std::io::Error| -> u32 {
        match error.kind() {
            std::io::ErrorKind::NotFound => 2,
            std::io::ErrorKind::PermissionDenied => 5,
            _ => 31,
        }
    };
    // Appending and truncating at once is refused by the host's
    // OpenOptions, and a handle that only appends cannot set the file's
    // length on a Windows host (SetEndOfFile needs FILE_WRITE_DATA): the
    // file is emptied through a handle of its own first.
    if append && truncate {
        std::fs::OpenOptions::new().write(true).create(create).truncate(true).open(host).map_err(host_error)?;
    }
    let mut options = std::fs::OpenOptions::new();
    options
        .read(read || !write)
        .write(write)
        .append(append)
        .create(create && write)
        .truncate(truncate && write && !append);
    // A folder (CreateFile with FILE_FLAG_BACKUP_SEMANTICS, NtOpenFile
    // with FILE_DIRECTORY_FILE: what FindFirstFile's NtOpenFile through a
    // sandbox's broker opens, #398): a Windows host opens a directory only
    // with FILE_FLAG_BACKUP_SEMANTICS, and is "access denied" without it.
    #[cfg(all(feature = "std", windows))]
    if host.is_dir() {
        use ::std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0200_0000);
    }
    options.open(host).map_err(host_error)
}

/// A new guest handle for an open file; Err(ERROR_NO_SYSTEM_RESOURCES)
/// when every handle value is in use (#1466).
pub fn register_file(ctx: &ApiContext, file: std::fs::File) -> Result<u32, u32> {
    let mut shared = ctx.shared.borrow_mut();
    let handle = shared.alloc_kernel_handle().ok_or(crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES)?;
    shared.files.insert(handle, file.into());
    Ok(handle)
}

/// Copies (DuplicateHandle) of a standard value that stands for OTW's
/// own output (no console, nothing redirected: the headless runner), by
/// handle: which standard handle (1 output, 2 error) each is a copy of.
#[derive(Default)]
struct OwnOutput(std::collections::BTreeMap<u32, usize>);

/// Which standard handle `handle` is a copy of OTW's own output of.
pub(crate) fn own_output_of(ctx: &ApiContext, handle: u32) -> Option<usize> {
    ctx.shared.borrow().ext.get::<OwnOutput>().0.get(&handle).copied()
}

/// A copy of the standard handle `index` (1 output, 2 error) where it is
/// OTW's own output: a handle of its own that writes there, a character
/// device as NUL is (its other calls NUL's), which outlives CloseHandle
/// and SetStdHandle of the value, as a copy does on Windows. The MSYS2
/// runtime's bash keeps its output so while a redirection holds
/// (`echo >/dev/null`: the output copied to descriptor 10, CloseHandle
/// of the value, /dev/null in its place, then the copy back); the value
/// itself handed back was closed with the first CloseHandle (#1894).
pub fn own_output_copy(ctx: &ApiContext, index: usize) -> Result<u32, u32> {
    let handle = register_null_device(ctx)?;
    ctx.shared.borrow_mut().ext.get_mut::<OwnOutput>().0.insert(handle, index);
    Ok(handle)
}

/// DuplicateHandle of a NUL device handle (or of an own-output copy): a
/// handle of its own to the same, which closing one leaves the other.
/// None when `handle` is none of these.
pub fn duplicate_null(ctx: &ApiContext, handle: u32) -> Option<Result<u32, u32>> {
    if !is_null_handle(ctx, handle) {
        return None;
    }
    Some(match own_output_of(ctx, handle) {
        Some(index) => own_output_copy(ctx, index),
        None => register_null_device(ctx),
    })
}

/// What a child that gets the NUL device `handle` of its parent's by
/// number (inherited, or a standard handle duplicated for it) is to
/// make of it: its path, marked when it is a copy of OTW's own output,
/// which the child's writes go to as well (the MSYS2 runtime's children
/// inherit their parent's descriptors so, #1894).
pub fn null_device_record(ctx: &ApiContext, handle: u32) -> Option<Vec<u8>> {
    let mut record = ctx.shared.borrow().file_paths.get(&handle)?.clone();
    if let Some(index) = own_output_of(ctx, handle) {
        record.extend_from_slice(&[0, b'0' + index as u8]);
    }
    Some(record)
}

/// The child's side of [`null_device_record`]: NUL device `handle`.
pub fn inherit_null_device(state: &mut crate::win32::SharedState, handle: u32, mut record: Vec<u8>) {
    if let [.., 0, digit] = record[..] {
        record.truncate(record.len() - 2);
        state.ext.get_mut::<OwnOutput>().0.insert(handle, usize::from(digit - b'0'));
    }
    state.file_paths.insert(handle, record);
}

/// What a write to OTW's own output (a standard handle with no console
/// and nothing redirected) does: it goes to OTW's output, as WriteFile
/// of the standard value's does.
fn write_own_output(_index: usize, bytes: &[u8]) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(bytes);
    let _ = out.flush();
}

/// A new guest handle for the NUL device (Err as [`register_file`]'s).
pub fn register_null_device(ctx: &ApiContext) -> Result<u32, u32> {
    let mut shared = ctx.shared.borrow_mut();
    let handle = shared.alloc_kernel_handle().ok_or(crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES)?;
    shared.file_paths.insert(handle, NUL_DEVICE.to_vec());
    Ok(handle)
}

/// Let go of a file a handle had: what its handles changed is written
/// back (the whole file, on the bare-metal kernel) without the process's
/// lock, once the handle is out of the process's tables (a table's file:
/// once the last holder of its host file let go, #1500).
pub fn drop_file(ctx: &ApiContext, file: impl Send) {
    crate::win32::slow::io(ctx, move || drop(file));
}

/// Read up to `length` bytes of `handle` (`memory`: the process's own,
/// for what other processes ask of it while a pipe read waits, #1533).
pub fn read_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, length: usize) -> Option<Vec<u8>> {
    read_file_at(ctx, memory, handle, length, None)
}

/// [`read_file`] from `at` if given (an OVERLAPPED's offset), else from
/// the handle's position, which moves past what was read.
///
/// The disk part runs without the process's lock in ReadFile and the
/// calls like it (`slow::io`, #1825): a read the partition's cache does
/// not have waits for the disk (milliseconds on a USB stick), and every
/// other thread of the process waited with it. The read is the open
/// file's own step meanwhile (its position taken, the bytes read and the
/// position moved under the handle's lock, `read_from`), as Windows'
/// file object lock serialises a synchronous handle's reads and writes:
/// two threads reading one handle get one part each, in either order,
/// never the same part twice. A file a view of which is kept is read
/// with the lock (the views meet the read, #1401).
pub fn read_file_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, length: usize, at: Option<u64>) -> Option<Vec<u8>> {
    if is_null_handle(ctx, handle) {
        return Some(Vec::new());
    }
    if !ctx.shared.borrow().files.contains_key(&handle) {
        // A pipe (a standard handle its parent gave it): what there is,
        // nothing at its end.
        if let Some(read) = crate::win32::ipc::pipe_read(ctx, memory, handle, length.min(u32::MAX as usize) as u32) {
            return Some(read.unwrap_or_default());
        }
        crate::win32::ipc::adopt_files(ctx, &[handle as u64]);
        // A socket (a standard handle an inetd-style parent gave, #1551).
        if let Some(read) = crate::win32::dlls::registry::stream_read(ctx, memory, handle, length) {
            return read;
        }
    }
    // What views of the file wrote there, in any process, is read (#1401).
    let views = crate::win32::mapped_file::has_writable_cache(ctx, handle);
    if views {
        if let Some(from) = at.or_else(|| seek_file(ctx, handle, 0, 1)) {
            crate::win32::mapped_file::before_file_io(ctx, handle, from, length as u64);
        }
    }
    let file = ctx.shared.borrow().files.get(&handle)?.shared();
    if views {
        return read_from(&file, at, length);
    }
    crate::win32::slow::io(ctx, move || read_from(&file, at, length))
}

/// Up to `length` bytes of `file` from `at` (or its position), the
/// position moved past them: in one step under the open file's lock
/// (`File::read_from`, bare metal).
#[cfg(not(feature = "std"))]
fn read_from(file: &std::fs::File, at: Option<u64>, length: usize) -> Option<Vec<u8>> {
    file.read_from(at, length.min(64 << 20)).ok()
}

/// (Hosted: a read at `at` is one step of the host's, whatever another
/// thread does to the position meanwhile, #2968: `positioned`.)
#[cfg(feature = "std")]
fn read_from(file: &std::fs::File, at: Option<u64>, length: usize) -> Option<Vec<u8>> {
    let mut file = file;
    crate::win32::interleave::point("read: placed");
    if let Some(at) = at {
        let left = match file.metadata() {
            Ok(metadata) if metadata.is_file() => metadata.len().saturating_sub(at) as usize,
            _ => length,
        };
        let mut buffer = vec![0u8; length.min(left).min(64 << 20)];
        let filled = positioned::read_at(file, &mut buffer, at).ok()?;
        buffer.truncate(filled);
        crate::win32::interleave::point("read: moved");
        file.seek(SeekFrom::Start(at + filled as u64)).ok()?;
        return Some(buffer);
    }
    // No more than the file has left: a program reading a small file with
    // a big buffer does not have that much memory cleared for nothing.
    let left = match (file.stream_position(), file.metadata()) {
        (Ok(at), Ok(metadata)) if metadata.is_file() => metadata.len().saturating_sub(at) as usize,
        _ => length,
    };
    let mut buffer = vec![0u8; length.min(left).min(64 << 20)];
    let mut filled = 0;
    while filled < buffer.len() {
        match file.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(_) => return None,
        }
    }
    buffer.truncate(filled);
    Some(buffer)
}

/// `bytes` written to `file` at `at` (or its position, or its end for a
/// handle that appends), the position moved past them: in one step under
/// the open file's lock (`File::write_from`, bare metal).
/// Err the Win32 error: ERROR_DISK_FULL when the drive has no room for
/// what the write adds (nothing written, #1834), else 0.
#[cfg(not(feature = "std"))]
fn write_to(file: &std::fs::File, at: Option<u64>, bytes: &[u8]) -> Result<(), u32> {
    file.write_from(at, bytes).map(|_| ()).map_err(|error| write_error(&error))
}

#[cfg(feature = "std")]
fn write_to(file: &std::fs::File, at: Option<u64>, bytes: &[u8]) -> Result<(), u32> {
    let mut file = file;
    crate::win32::interleave::point("write: placed");
    // At `at` in one step of the host's, whatever another thread does to
    // the position meanwhile (#2968: `positioned`). (A handle that
    // appends writes at the end wherever it is told to.)
    if let Some(at) = at.filter(|_| !host_appends(file)) {
        positioned::write_at(file, bytes, at).map_err(|error| write_error(&error))?;
        crate::win32::interleave::point("write: moved");
        file.seek(SeekFrom::Start(at + bytes.len() as u64)).map_err(|_| 0u32)?;
        return Ok(());
    }
    if let Some(at) = at {
        file.seek(SeekFrom::Start(at)).map_err(|_| 0u32)?;
    }
    file.write_all(bytes).map_err(|error| write_error(&error))
}

/// The Win32 error a write's failure is (ERROR_DISK_FULL), or 0.
fn write_error(error: &std::io::Error) -> u32 {
    if error.kind() == std::io::ErrorKind::StorageFull {
        112
    } else {
        0
    }
}

pub fn write_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, bytes: &[u8]) -> Option<usize> {
    write_handle(ctx, memory, handle, bytes).ok()
}

/// [`write_file`] at `at` if given (an OVERLAPPED's offset), else at the
/// handle's position: its disk part (a page read to change part of it,
/// changes held past `file_pages::HELD` written back) without the
/// process's lock in WriteFile, in one step with the position, as
/// [`read_file_at`] (#1825). Err the Win32 error of a write that failed
/// with one (ERROR_DISK_FULL, a pipe's), else 0.
pub fn write_file_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, bytes: &[u8], at: Option<u64>) -> Result<usize, u32> {
    write_any(ctx, memory, handle, bytes, at).unwrap_or(Err(0))
}

/// [`write_file`], with the Win32 error of a pipe's write that failed
/// (also the thread's last error, as WriteFile leaves it); 0 for any
/// other failure.
pub fn write_handle(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, bytes: &[u8]) -> Result<usize, u32> {
    write_any(ctx, memory, handle, bytes, None).ok_or(0u32)?
}

fn write_any(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, bytes: &[u8], at: Option<u64>) -> Option<Result<usize, u32>> {
    if is_null_handle(ctx, handle) {
        if let Some(index) = own_output_of(ctx, handle) {
            write_own_output(index, bytes);
        }
        return Some(Ok(bytes.len()));
    }
    if !ctx.shared.borrow().files.contains_key(&handle) {
        // A pipe (a standard handle its parent gave it): written as
        // WriteFile writes, waiting for room in its reader's buffer
        // (#1581).
        if let Some(written) = crate::win32::ipc::runtime_write::write_waiting(ctx, memory, handle, bytes) {
            if let Err(code) = written {
                ctx.shared.borrow_mut().last_error = code;
            }
            return Some(written);
        }
        crate::win32::ipc::adopt_files(ctx, &[handle as u64]);
        // A socket (#1551).
        if let Some(written) = crate::win32::dlls::registry::stream_write(ctx, handle, bytes) {
            return written.map(Ok);
        }
    }
    // The file's views, in any process, meet the write (#1401, #2991):
    // what they wrote there goes first, what it wrote is in them after.
    let views = crate::win32::mapped_file::has_cache(ctx, handle);
    let mapped = views.then(|| if appends(ctx, handle) { file_size(ctx, handle) } else { at.or_else(|| seek_file(ctx, handle, 0, 1)) }).flatten();
    if let Some(at) = mapped {
        crate::win32::mapped_file::before_file_io(ctx, handle, at, bytes.len() as u64);
    }
    let file = ctx.shared.borrow().files.get(&handle)?.shared();
    let written = if views { write_to(&file, at, bytes) } else { crate::win32::slow::io(ctx, move || write_to(&file, at, bytes)) };
    match written {
        Ok(()) => {}
        Err(0) => return None,
        // No room on the drive (#1834): the thread's last error too.
        Err(code) => {
            ctx.shared.borrow_mut().last_error = code;
            return Some(Err(code));
        }
    }
    if let Some(at) = mapped {
        crate::win32::mapped_file::after_file_write(ctx, handle, at, bytes);
    }
    // (A handle given a time of -1 keeps it, #752.)
    crate::win32::kernel32::after_handle_write(ctx, handle);
    Some(Ok(bytes.len()))
}

pub fn seek_file(ctx: &ApiContext, handle: u32, offset: i64, whence: u32) -> Option<u64> {
    if is_null_handle(ctx, handle) {
        return Some(0);
    }
    let mut shared = ctx.shared.borrow_mut();
    let file = shared.files.get_mut(&handle)?;
    let from = match whence {
        // Before the start: refused (ERROR_NEGATIVE_SEEK, see
        // SetFilePointer).
        0 if offset < 0 => return None,
        0 => SeekFrom::Start(offset as u64),
        1 => SeekFrom::Current(offset),
        _ => SeekFrom::End(offset),
    };
    file.seek(from).ok()
}

pub fn file_size(ctx: &ApiContext, handle: u32) -> Option<u64> {
    if is_null_handle(ctx, handle) {
        return Some(0);
    }
    let shared = ctx.shared.borrow();
    // (A handle on a link itself: 0 bytes, #1680.)
    shared.files.get(&handle)?.metadata().ok().map(|m| if m.file_type().is_symlink() { 0 } else { m.len() })
}

/// Whether the open file could be `size` bytes long, its drive having
/// room (#1828: an allocation asked for; a host's drive is asked when
/// written).
#[cfg(not(feature = "std"))]
pub fn can_hold(file: &std::fs::File, size: u64) -> bool {
    file.can_hold(size)
}

#[cfg(feature = "std")]
pub fn can_hold(_: &std::fs::File, _: u64) -> bool {
    true
}

/// SetFileInformationByHandle's FileEndOfFileInfo (the size of the open
/// file `handle` set) and FileAllocationInfo (`allocation`: whether its
/// drive has room for that size asked, the size left): ERROR_DISK_FULL
/// when it has none, at the call (#1828), ERROR_ACCESS_DENIED when the
/// handle cannot write, ERROR_INVALID_HANDLE when it is no open file.
pub fn set_size(ctx: &ApiContext, handle: u32, size: u64, allocation: bool) -> Result<(), u32> {
    let set = {
        let shared = ctx.shared.borrow();
        let file = shared.files.get(&handle).ok_or(6u32)?;
        if !host_writable(file) {
            return Err(5);
        }
        if allocation {
            return if can_hold(file, size) { Ok(()) } else { Err(112) };
        }
        file.set_len(size)
    };
    crate::win32::kernel32::after_handle_write(ctx, handle);
    match set {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::StorageFull => Err(112),
        Err(_) => Err(5),
    }
}

/// FlushFileBuffers of `handle` (#1833): when the open file `handle` is,
/// what its handles changed written back and its drive's cache flushed
/// before this returns (`File::sync_all`), the disk part without the
/// process's lock in FlushFileBuffers and the calls like it (`slow::io`),
/// as ReadFile's and WriteFile's: Err(ERROR_IO_DEVICE) if that failed.
/// No handle at all, or an event's, a process's: Err(ERROR_INVALID_HANDLE)
/// (`no_handle`, #1223). Another that is no open file (a console, a pipe,
/// NUL): nothing to do. The refusals are here, not only in
/// `no_handle::refused`, as a 32-bit program's call does not go by it.
pub fn flush_file(ctx: &ApiContext, handle: u32) -> Result<(), u32> {
    let Some(file) = ctx.shared.borrow().files.get(&handle).map(|file| file.shared()) else {
        use crate::win32::no_handle;
        return if no_handle::is_no_handle(ctx, handle) || no_handle::is_no_file(ctx, handle) { Err(6) } else { Ok(()) };
    };
    // Without the right to write: ERROR_ACCESS_DENIED, nothing done (its
    // NtFlushBuffersFile's STATUS_ACCESS_DENIED, `ntfile1599.c`).
    use crate::win32::sync::access;
    if access::file_denies(ctx, handle, access::FILE_WRITE_DATA | access::FILE_APPEND_DATA) {
        return Err(5);
    }
    // (Hosted: the host file's data on its disk, `fdatasync`.)
    // (And the access lists' changes still waiting for their journal,
    // #3047.)
    crate::win32::slow::io(ctx, move || {
        crate::win32::security::kept_writer::flush();
        file.sync_data()
    })
    .map_err(|_| 1117)
}

/// Whether every write of `handle` goes to the end of the file, wherever
/// its position is: a handle opened with FILE_APPEND_DATA alone, by
/// `_O_APPEND` or by fopen's "a" (the host's own append mode, #580,
/// which its copies share).
pub fn appends(ctx: &ApiContext, handle: u32) -> bool {
    ctx.shared.borrow().files.get(&handle).is_some_and(|f| host_appends(f))
}

/// Whether the open file `handle` was opened to write: a writable mapping
/// of it needs that (CreateFileMapping's ERROR_ACCESS_DENIED, #1369). A
/// folder opened to write was (#1854), though the host holds it to read.
pub fn opened_to_write(ctx: &ApiContext, handle: u32) -> bool {
    ctx.shared.borrow().files.get(&handle).is_some_and(|f| f.is_folder_to_write() || host_writable(f))
}

/// Keep the open file `handle` as a folder opened to write when it is a
/// folder (`folder`) and the guest asked to write it (`write`): the host
/// opened it to read (`open_host_with`), its handle has write access (#1854).
pub fn keep_folder_access(ctx: &ApiContext, handle: u32, folder: bool, write: bool) {
    if !(folder && write) {
        return;
    }
    let mut shared = ctx.shared.borrow_mut();
    if let Some(file) = shared.files.remove(&handle) {
        shared.files.insert(handle, file.folder_to_write());
    }
}

/// Whether the open file `handle` was opened to read: any mapping of it
/// needs that (CreateFileMapping's ERROR_ACCESS_DENIED, #1402). A handle
/// with no record of its access counts as readable.
pub fn opened_to_read(ctx: &ApiContext, handle: u32) -> bool {
    ctx.shared.borrow().files.get(&handle).is_none_or(|f| host_readable(f))
}

#[cfg(all(feature = "std", unix))]
fn host_readable(file: &std::fs::File) -> bool {
    use ::std::os::unix::io::AsRawFd;
    // SAFETY: F_GETFL only reads the open descriptor's flags.
    let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
    flags < 0 || flags & libc::O_ACCMODE != libc::O_WRONLY
}

#[cfg(not(feature = "std"))]
fn host_readable(file: &std::fs::File) -> bool {
    file.readable()
}

#[cfg(all(feature = "std", not(unix)))]
fn host_readable(_: &std::fs::File) -> bool {
    true
}

#[cfg(all(feature = "std", unix))]
fn host_writable(file: &std::fs::File) -> bool {
    use ::std::os::unix::io::AsRawFd;
    // SAFETY: F_GETFL only reads the open descriptor's flags.
    let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
    flags >= 0 && flags & libc::O_ACCMODE != libc::O_RDONLY
}

#[cfg(not(feature = "std"))]
fn host_writable(file: &std::fs::File) -> bool {
    file.writable()
}

#[cfg(all(feature = "std", not(unix)))]
fn host_writable(_: &std::fs::File) -> bool {
    true
}

#[cfg(all(feature = "std", unix))]
fn host_appends(file: &std::fs::File) -> bool {
    use ::std::os::unix::io::AsRawFd;
    // SAFETY: F_GETFL only reads the open descriptor's flags.
    let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
    flags >= 0 && flags & libc::O_APPEND != 0
}

#[cfg(not(feature = "std"))]
fn host_appends(file: &std::fs::File) -> bool {
    file.appends()
}

#[cfg(all(feature = "std", not(unix)))]
fn host_appends(_: &std::fs::File) -> bool {
    false
}

pub fn close_file(ctx: &ApiContext, handle: u32) -> bool {
    let closed = close_file_object(ctx, handle);
    // What any file handle has (NUL's too, closed through CloseHandle,
    // which takes its path first): left, it went with the value to the
    // next handle given it (#1466).
    crate::win32::kernel32::set_synchronous_nul(ctx, handle, false);
    crate::win32::kernel32::set_bound_nul(ctx, handle, false);
    crate::win32::kernel32::forget_moved_bytes(ctx, handle);
    crate::win32::kernel32::set_overlapped_file(ctx, handle, false);
    crate::win32::ntfile::query::note_mode(ctx, handle, None);
    crate::win32::kernel32::forget_file_port(ctx, handle);
    ctx.shared.borrow_mut().file_paths.remove(&handle);
    crate::win32::handle_values::closed(ctx, handle);
    closed
}

fn close_file_object(ctx: &ApiContext, handle: u32) -> bool {
    if is_null_handle(ctx, handle) {
        let mut shared = ctx.shared.borrow_mut();
        shared.ext.get_mut::<OwnOutput>().0.remove(&handle);
        return shared.file_paths.remove(&handle).is_some();
    }
    // (A file or a file's mapping closed: no longer another process's to
    // duplicate out of this one, #1429.)
    let pid = ctx.shared.borrow().pid;
    crate::win32::kobj::exported::withdraw(pid, handle);
    let file = ctx.shared.borrow_mut().files.remove(&handle);
    match file {
        Some(file) => {
            crate::win32::kernel32::release_kept_times(ctx, handle, &file);
            crate::win32::kernel32::forget_moved_bytes(ctx, handle);
            crate::win32::kernel32::set_overlapped_file(ctx, handle, false);
            crate::win32::ntfile::query::note_mode(ctx, handle, None);
            crate::win32::kernel32::forget_file_port(ctx, handle);
            drop_file(ctx, file);
            // A file on a share: what the handle wrote goes back (#479).
            crate::win32::netfs::close(ctx, handle);
            true
        }
        None => false,
    }
}
