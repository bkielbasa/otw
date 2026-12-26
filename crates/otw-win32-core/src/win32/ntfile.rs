//! NTDLL's file functions (NtCreateFile, NtOpenFile, NtQueryAttributesFile,
//! NtQueryFullAttributesFile), over KERNEL32's, and what a sandbox's
//! target needs of them:
//!
//! A sandbox's broker (Chromium's, in Firefox) intercepts these functions
//! in its target by patching NTDLL's stubs there. Its interception calls
//! the original (which comes back here as a system service): if the
//! target's restricted token may not open the file, the access check here
//! says STATUS_ACCESS_DENIED and the interception asks the broker, which
//! opens the file itself, if its policy allows, and gives the target the
//! handle.
//!
//! OTW's KERNEL32 does not open files through NTDLL as Windows' does, so
//! a file a sandboxed process may not open itself would never reach the
//! broker: [`brokered_open`] is what CreateFile then does, calling the
//! process's (patched) NtCreateFile as Windows' CreateFile would.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

pub mod link;
pub mod query;
pub mod rename;
pub mod reparse;
pub mod symlink;
pub mod set;
pub mod volume;
#[cfg(test)]
mod high_tests;
#[cfg(test)]
mod query_tests;
#[cfg(test)]
mod remove_tree_tests;

pub const STATUS_SUCCESS: u64 = 0;
pub const STATUS_ACCESS_DENIED: u32 = 0xC000_0022;
const STATUS_OBJECT_NAME_INVALID: u32 = 0xC000_0033;
const STATUS_OBJECT_NAME_NOT_FOUND: u32 = 0xC000_0034;
const STATUS_OBJECT_NAME_COLLISION: u32 = 0xC000_0035;
const STATUS_OBJECT_PATH_NOT_FOUND: u32 = 0xC000_003A;
const STATUS_SHARING_VIOLATION: u32 = 0xC000_0043;
const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;

/// FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE.
const FILE_DIRECTORY_FILE: u32 = 0x1;
/// FILE_SYNCHRONOUS_IO_ALERT, FILE_SYNCHRONOUS_IO_NONALERT.
const FILE_SYNCHRONOUS_IO: u32 = 0x10 | 0x20;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "NtCreateFile" => 11,
        "NtOpenFile" => 6,
        "NtQueryAttributesFile" | "NtQueryFullAttributesFile" => 2,
        "NtMapViewOfSection" => 10,
        "NtUnmapViewOfSection" => 2,
        // KERNELBASE's (Windows 10 1703 and later): a view in any process.
        "MapViewOfFileNuma2" => 8,
        "MapViewOfFile2" => 7,
        "MapViewOfFile3" | "MapViewOfFile3FromApp" => 9,
        "UnmapViewOfFile2" => 3,
        "NtDuplicateObject" => 7,
        "NtSignalAndWaitForSingleObject" | "SignalObjectAndWait" => 4,
        "NtQueryDirectoryFile" => 11,
        _ => return query::arg_count(name),
    })
}

/// The NTSTATUS for a Win32 error.
pub fn status_of(error: u32) -> u32 {
    match error {
        0 => 0,
        2 => STATUS_OBJECT_NAME_NOT_FOUND,
        3 => STATUS_OBJECT_PATH_NOT_FOUND,
        5 => STATUS_ACCESS_DENIED,
        32 => STATUS_SHARING_VIOLATION,
        6 => STATUS_INVALID_HANDLE,
        8 => 0xC000_0017, // STATUS_NO_MEMORY
        80 | 183 => STATUS_OBJECT_NAME_COLLISION,
        487 => 0xC000_0018, // STATUS_CONFLICTING_ADDRESSES
        1132 => 0xC000_0220, // STATUS_MAPPED_ALIGNMENT (`xmap2349.c`, #2349)
        123 => STATUS_OBJECT_NAME_INVALID,
        145 => crate::win32::file_errors::STATUS_DIRECTORY_NOT_EMPTY,
        267 => crate::win32::file_errors::STATUS_NOT_A_DIRECTORY,
        // ERROR_PIPE_BUSY: STATUS_PIPE_NOT_AVAILABLE (`fib2152.c ntpipe
        // rust-third-open`, #2152).
        231 => 0xC000_00AC,
        _ => STATUS_INVALID_PARAMETER,
    }
}

/// CreateFile's disposition for NtCreateFile's (FILE_SUPERSEDE … FILE_OVERWRITE_IF).
pub fn win32_disposition(nt: u32) -> Option<u32> {
    Some(match nt {
        0 | 5 => 2, // CREATE_ALWAYS
        1 => 3,     // OPEN_EXISTING
        2 => 1,     // CREATE_NEW
        3 => 4,     // OPEN_ALWAYS
        4 => 5,     // TRUNCATE_EXISTING
        _ => return None,
    })
}

/// NtCreateFile's disposition for CreateFile's.
pub fn nt_disposition(win32: u32) -> u32 {
    match win32 {
        1 => 2, // FILE_CREATE
        2 => 5, // FILE_OVERWRITE_IF
        4 => 3, // FILE_OPEN_IF
        5 => 4, // FILE_OVERWRITE
        _ => 1, // FILE_OPEN
    }
}

/// A native path as a Win32 one: `\??\C:\x` (and `\DosDevices\`,
/// `\GLOBAL??\`) is `C:\x`, `\??\pipe\x` and `\Device\NamedPipe\x` are
/// `\\.\pipe\x`. `None` for what has no Win32 name.
pub fn win32_path(native: &str) -> Option<String> {
    for prefix in ["\\??\\", "\\DosDevices\\", "\\GLOBAL??\\"] {
        if let Some(rest) = native.strip_prefix(prefix) {
            if let Some(unc) = rest.strip_prefix("UNC\\") {
                return Some(format!("\\\\{unc}"));
            }
            if rest.len() >= 5 && rest[..5].eq_ignore_ascii_case("pipe\\") {
                return Some(format!("\\\\.\\pipe\\{}", &rest[5..]));
            }
            // A drive's volume (`\??\C:`, not the drive's current folder)
            // and the disk (#1990).
            let volume = matches!(rest.as_bytes(), [letter, b':'] if letter.is_ascii_alphabetic());
            if volume || rest.get(..13).is_some_and(|head| head.eq_ignore_ascii_case("PhysicalDrive")) {
                return Some(format!("\\\\.\\{rest}"));
            }
            return Some(rest.to_string());
        }
    }
    if native.len() > 18 && native[..18].eq_ignore_ascii_case("\\Device\\NamedPipe\\") {
        return Some(format!("\\\\.\\pipe\\{}", &native[18..]));
    }
    // The null device, which the MSYS2 runtime opens for /dev/null (#1894).
    if native.eq_ignore_ascii_case("\\Device\\Null") {
        return Some("\\\\.\\NUL".to_string());
    }
    if native.starts_with('\\') {
        return None;
    }
    Some(native.to_string())
}

/// OBJECT_ATTRIBUTES' name, as a native path (a relative name with a root
/// directory handle is not supported). The attributes, their name and its
/// buffer are at whole addresses: the 64-bit MSYS2 runtime's are above
/// 4 GiB (#1960).
fn object_name(memory: &mut dyn GuestMemory, attributes: u64) -> Option<String> {
    let ptr = u64::from(memory.ptr_size());
    if attributes == 0 {
        return None;
    }
    let root = memory.read_ptr_at(attributes + ptr).unwrap_or(0);
    if root != 0 {
        return None;
    }
    relative_name(memory, attributes)
}

/// OBJECT_ATTRIBUTES' ObjectName as it is (relative to its RootDirectory,
/// if it has one; empty when it has none).
pub(crate) fn relative_name(memory: &mut dyn GuestMemory, attributes: u64) -> Option<String> {
    let ptr = u64::from(memory.ptr_size());
    let name = memory.read_ptr_at(attributes + 2 * ptr).unwrap_or(0);
    if name == 0 {
        return None;
    }
    let length = memory.read_u16_at(name)?;
    if length == 0 {
        return Some(String::new());
    }
    let buffer = memory.read_ptr_at(name + ptr)?;
    let bytes = memory.read_bytes_at(buffer, length as usize)?;
    let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    Some(String::from_utf16_lossy(&units))
}

/// OBJECT_ATTRIBUTES' name as a path: [`object_name`], or a name relative
/// to its RootDirectory, a folder handle of the process's, joined to that
/// folder's path (an empty name: the folder itself). Rust's
/// std::fs::remove_dir_all opens each entry so, and a folder to delete
/// itself (#1819). None for a root that is no folder of the process's,
/// or a relative name that starts with a backslash.
fn object_path(ctx: &ApiContext, memory: &mut dyn GuestMemory, attributes: u64) -> Option<String> {
    if attributes == 0 {
        return None;
    }
    let ptr = u64::from(memory.ptr_size());
    let root = memory.read_ptr_at(attributes + ptr).unwrap_or(0) as u32;
    if root == 0 {
        return object_name(memory, attributes);
    }
    let name = relative_name(memory, attributes)?;
    // In the named pipe file system, or a pipe's server end (its client
    // opens so, #2152).
    if let Some(native) = crate::win32::ipc::ntpipe::rooted(ctx, root, &name) {
        return Some(native);
    }
    // Under a console's server or a reference to it (#2307).
    if let Some(native) = crate::win32::console::condrv::rooted(ctx, root, &name) {
        return Some(native);
    }
    let folder = ctx.shared.borrow().file_paths.get(&root).cloned()?;
    let folder = String::from_utf8_lossy(&folder).trim_end_matches('\\').to_string();
    if name.starts_with('\\') {
        return None;
    }
    Some(if name.is_empty() { folder } else { format!("{folder}\\{name}") })
}

fn win32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
}

/// A KERNEL32 function that may be one of the objects other processes
/// share (sections, handles, events: `ipc`) or a plain one.
fn kernel(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
    if let Some(outcome) = crate::win32::ipc::call(ctx, memory, name, &wide) {
        return outcome.value;
    }
    win32(ctx, memory, name, args)
}

/// CloseHandle of a handle the process holds (its own, or one another
/// process, its broker, gave it).
pub fn close_handle(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) {
    if crate::win32::ipc::is_shared_object(ctx, handle) {
        crate::win32::ipc::close_object(ctx, handle);
    } else {
        win32(ctx, memory, "CloseHandle", &[handle]);
    }
}

/// A UTF-16 copy of `text` with its terminator in the process's heap.
fn wide_copy(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &str) -> Option<u32> {
    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let at = ctx.shared.borrow_mut().heap.alloc(units.len() as u32 * 2)?;
    let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
    memory.write_bytes(at, &bytes)?;
    Some(at)
}

fn free(ctx: &ApiContext, at: u32) {
    ctx.shared.borrow_mut().heap.free(at);
}

/// The IO_STATUS_BLOCK at a whole address (#1960).
pub(crate) fn write_io_status(memory: &mut dyn GuestMemory, at: u64, status: u32, information: u64) {
    if at != 0 {
        query::write_io_status_at(memory, at, status, information);
    }
}

const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
const STATUS_NOT_MAPPED_VIEW: u32 = 0xC000_0019;

/// The process a view is mapped in or unmapped from: None for the
/// caller's own (the current-process pseudo handle, or a handle to
/// itself), else the other process's id; STATUS_INVALID_HANDLE for a
/// handle that names no process.
fn view_process(ctx: &ApiContext, handle: u32) -> Result<Option<u32>, u32> {
    crate::win32::xview::target(ctx, handle, false)
}

/// MapViewOfFile's access for a view's page protection: writable for the
/// read/write protections (PAGE_READWRITE, PAGE_WRITECOPY and their
/// executable forms), read-only otherwise.
fn view_access(protect: u32) -> u32 {
    let writable = protect & (0x04 | 0x08 | 0x40 | 0x80) != 0;
    if writable { 0x2 | 0x4 } else { 0x4 }
}

/// Map a view of `section` (one of this process's handles) here, at
/// `wanted` if not 0: (its address, its size), or the Win32 error.
pub fn map_here(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    section: u32,
    protect: u32,
    offset: u64,
    size: u64,
    wanted: u64,
) -> Result<(u64, u64), u32> {
    if wanted >> 32 != 0 || size >> 32 != 0 {
        return Err(87); // ERROR_INVALID_PARAMETER
    }
    let args = [section, view_access(protect), (offset >> 32) as u32, offset as u32, size as u32, wanted as u32];
    // The view's protection is NtMapViewOfSection's own, which its
    // desired access cannot always say (#1368).
    crate::win32::sync::access::pass_protect(ctx, Some(protect));
    let view = kernel(ctx, memory, "MapViewOfFileEx", &args);
    crate::win32::sync::access::pass_protect(ctx, None);
    if view == 0 {
        let error = ctx.shared.borrow().last_error;
        return Err(if error == 0 { 87 } else { error });
    }
    if size != 0 {
        return Ok((u64::from(view), (size + 0xFFF) & !0xFFF));
    }
    // The rest of the section, in whole pages: a section processes share
    // knows its size, and so does a file's mapping (an image's: its
    // whole image, #2349).
    let shared = crate::win32::ipc::mapping_of(ctx, section).map(|(total, _)| total).filter(|&total| total != 0);
    if let Some(total) = shared {
        return Ok((u64::from(view), (total.saturating_sub(offset) + 0xFFF) & !0xFFF));
    }
    // Another (a file's): as big as its view is.
    let mut length = 0;
    let info = ctx.shared.borrow_mut().heap.alloc(48).unwrap_or(0);
    let mbi = 6 * memory.ptr_size() + 12;
    if info != 0 && win32(ctx, memory, "VirtualQuery", &[view, info, mbi]) != 0 {
        length = memory.read_ptr(info + 3 * memory.ptr_size()).unwrap_or(0);
    }
    free(ctx, info);
    Ok((u64::from(view), length))
}

/// Unmap the view at `view` here.
pub fn unmap_here(ctx: &ApiContext, memory: &mut dyn GuestMemory, view: u32) -> bool {
    kernel(ctx, memory, "UnmapViewOfFile", &[view]) != 0
}

const STATUS_NO_MORE_FILES: u32 = 0x8000_0006;
const STATUS_BUFFER_OVERFLOW: u32 = 0x8000_0005;
const STATUS_NO_SUCH_FILE: u32 = 0xC000_000F;
const STATUS_INVALID_INFO_CLASS: u32 = 0xC000_0003;

/// Where a FILE_*_DIRECTORY_INFORMATION class has its fields: the
/// FileName's offset, and whether it has the times, sizes and attributes
/// (all but FileNamesInformation), the short name and FileId (EaSize
/// stays 0).
struct DirectoryClass {
    name_at: usize,
    full: bool,
    short: bool,
    id_at: Option<usize>,
}

fn directory_class(class: u32) -> Option<DirectoryClass> {
    let c = |name_at, full, short, id_at| Some(DirectoryClass { name_at, full, short, id_at });
    match class {
        1 => c(64, true, false, None),      // FileDirectoryInformation
        2 => c(68, true, false, None),      // FileFullDirectoryInformation
        3 => c(94, true, true, None),       // FileBothDirectoryInformation
        12 => c(12, false, false, None),    // FileNamesInformation
        37 => c(104, true, true, Some(96)), // FileIdBothDirectoryInformation
        38 => c(80, true, false, Some(72)), // FileIdFullDirectoryInformation
        _ => None,
    }
}

/// One entry of a directory listing in `class`'s layout, NextEntryOffset
/// 0, its length a multiple of 8 when another follows.
fn directory_entry(class: &DirectoryClass, index: u32, name: &[u8], metadata: &std::fs::Metadata, (attributes, short, tag): (u32, String, u32)) -> Vec<u8> {
    let units: Vec<u16> = String::from_utf8_lossy(name).encode_utf16().collect();
    let mut bytes = vec![0u8; class.name_at + units.len() * 2];
    bytes[4..8].copy_from_slice(&index.to_le_bytes());
    let put32 = |bytes: &mut Vec<u8>, at: usize, value: u32| bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    let put64 = |bytes: &mut Vec<u8>, at: usize, value: u64| bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
    if class.full {
        let (created, accessed, written) = crate::win32::kernel32::metadata_times(metadata);
        for (at, time) in [(8, created), (16, accessed), (24, written), (32, written)] {
            put64(&mut bytes, at, time);
        }
        let size = if metadata.is_dir() || tag != 0 { 0 } else { metadata.len() };
        put64(&mut bytes, 40, size);
        put64(&mut bytes, 48, (size + 4095) & !4095);
        put32(&mut bytes, 56, attributes);
        put32(&mut bytes, 60, units.len() as u32 * 2);
        // EaSize, where the class has it: a reparse point's tag
        // ([MS-FSCC] 2.4, #1680).
        if class.name_at > 64 {
            put32(&mut bytes, 64, tag);
        }
    } else {
        put32(&mut bytes, 8, units.len() as u32 * 2);
    }
    if class.short {
        // ShortNameLength (bytes) and ShortName (12 characters): none for
        // a name that is one (#772).
        let units: Vec<u16> = short.encode_utf16().take(12).collect();
        bytes[68] = (units.len() * 2) as u8;
        for (i, unit) in units.iter().enumerate() {
            bytes[70 + 2 * i..72 + 2 * i].copy_from_slice(&unit.to_le_bytes());
        }
    }
    if let Some(at) = class.id_at {
        put64(&mut bytes, at, u64::from(index) + 1);
    }
    for (i, unit) in units.iter().enumerate() {
        bytes[class.name_at + 2 * i..class.name_at + 2 * i + 2].copy_from_slice(&unit.to_le_bytes());
    }
    bytes
}

/// NtQueryDirectoryFile(folder, event, APC, APC context, &IO status,
/// buffer, length, class, single entry, &file name, restart): the folder
/// a handle has open (CreateFile with FILE_FLAG_BACKUP_SEMANTICS), a
/// buffer of entries at a time, "." and ".." first (not in a drive's
/// root), the rest in name order. The file name (wildcards as
/// FindFirstFile's) is taken on the first call and on a restart; each
/// call goes on where the last one stopped. .NET's Directory.GetFiles
/// and EnumerateFiles list folders this way (FileFullDirectoryInformation;
/// ILSpy looks for its plugins with it, #58).
pub(crate) fn query_directory(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    // The status block, the buffer and the name whole (#1960).
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let (handle, status_at, buffer, length, class) = (p(0), arg(4), arg(5), p(6) as usize, p(7));
    let (single, file_name, restart) = (p(8) & 0xFF != 0, arg(9), p(10) & 0xFF != 0);
    let Some(layout) = directory_class(class) else {
        return STATUS_INVALID_INFO_CLASS;
    };
    let Some(path) = ctx.shared.borrow().file_paths.get(&handle).cloned() else {
        return STATUS_INVALID_HANDLE;
    };
    let fresh = restart || !ctx.shared.borrow().finds.contains_key(&handle);
    if fresh {
        let pattern = if file_name == 0 {
            b"*".to_vec()
        } else {
            let ptr = u64::from(memory.ptr_size());
            let count = memory.read_u16_at(file_name).map_or(0, usize::from);
            let at = memory.read_ptr_at(file_name + ptr).unwrap_or(0);
            let bytes = memory.read_bytes_at(at, count).unwrap_or_default();
            let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let text = String::from_utf16_lossy(&units);
            if text.is_empty() { b"*".to_vec() } else { text.into_bytes() }
        };
        let host = match crate::win32::crt::resolve(ctx, &path, crate::win32::security::FileOp::List) {
            Ok(host) if host.is_dir() => host,
            Ok(_) => return STATUS_INVALID_PARAMETER,
            Err(code) => return status_of(code),
        };
        let root = path.len() <= 3;
        let mut entries = crate::win32::slow::io(ctx, || {
            let mut entries: Vec<(Vec<u8>, std::fs::Metadata)> = std::fs::read_dir(&host)
                .map(|it| it.filter_map(Result::ok).filter_map(|e| Some((e.file_name().to_string_lossy().as_bytes().to_vec(), crate::win32::crt::entry_metadata(&e).ok()?))).collect())
                .unwrap_or_default();
            // In NTFS's order, as FindFirstFile lists (#1587).
            crate::win32::crt::in_listing_order(&mut entries);
            if !root {
                let parent = host.parent().and_then(|parent| std::fs::metadata(parent).ok());
                if let Ok(own) = std::fs::metadata(&host) {
                    let mut dots = vec![(b".".to_vec(), own.clone())];
                    dots.push((b"..".to_vec(), parent.unwrap_or(own)));
                    dots.extend(entries);
                    entries = dots;
                }
            }
            entries
        });
        // By name or by 8.3 name (#775).
        crate::win32::slow::io(ctx, || crate::win32::fileattr::retain_found(&host, &pattern, &mut entries));
        if entries.is_empty() {
            write_io_status(memory, status_at, STATUS_NO_SUCH_FILE, 0);
            return STATUS_NO_SUCH_FILE;
        }
        let details = crate::win32::slow::io(ctx, || crate::win32::fileattr::details(&host, &entries));
        ctx.shared.borrow_mut().finds.insert(handle, crate::win32::FindSearch { entries, next: 0, details });
    }
    // As many entries as fit (one with `single`), each 8-aligned, linked
    // by NextEntryOffset.
    let mut out: Vec<u8> = Vec::new();
    let mut last = None;
    let mut shared = ctx.shared.borrow_mut();
    let search = shared.finds.get_mut(&handle).expect("made above");
    while let Some((name, metadata)) = search.entries.get(search.next) {
        let details = search.details.get(search.next).cloned().unwrap_or_default();
        let entry = directory_entry(&layout, search.next as u32, name, metadata, details);
        let start = (out.len() + 7) & !7;
        if start + entry.len() > length {
            break;
        }
        if let Some(previous) = last {
            out.resize(start, 0);
            let offset = (start - previous) as u32;
            out[previous..previous + 4].copy_from_slice(&offset.to_le_bytes());
        }
        last = Some(start);
        out.extend_from_slice(&entry);
        search.next += 1;
        if single {
            break;
        }
    }
    let done = search.next >= search.entries.len();
    drop(shared);
    if out.is_empty() {
        let status = if done { STATUS_NO_MORE_FILES } else { STATUS_BUFFER_OVERFLOW };
        write_io_status(memory, status_at, status, 0);
        return status;
    }
    let _ = memory.write_bytes_at(buffer, &out);
    write_io_status(memory, status_at, 0, out.len() as u64);
    0
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if query::arg_count(name).is_some() {
        return query::call(ctx, memory, name, a);
    }
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let done = |status: u32| Some(ApiOutcome::wide(u64::from(status), count));
    match name {
        "NtQueryDirectoryFile" => done(query_directory(ctx, memory, a)),
        // (&handle, access, attributes, &io status, allocation size, file
        // attributes, share, disposition, options, EA, EA length) and
        // NtOpenFile (&handle, access, attributes, &io status, share,
        // options): CreateFile.
        "NtCreateFile" | "NtOpenFile" => {
            let (file_attributes, share, disposition, options) =
                if name == "NtCreateFile" { (p(5), p(6), p(7), p(8)) } else { (0x80, p(4), 1, p(5)) };
            // The handle out, the attributes and the status block whole
            // (#1960).
            let Some(native) = object_path(ctx, memory, arg(2)) else {
                return done(STATUS_OBJECT_NAME_INVALID);
            };
            if std::env::var_os("OTW_TRACE_FILES").is_some() {
                eprintln!("[file] {name} {native:?} access {:#x} options {options:#x}", p(1));
            }
            // The named pipe file system itself, where Rust's std makes its
            // pipes (`fib2152.c ntpipe open-fs`: FILE_OPENED, #2152).
            if crate::win32::ipc::ntpipe::is_pipe_fs(&native) {
                let Some(handle) = crate::win32::ipc::ntpipe::open_fs(ctx) else {
                    return done(0xC000_009A); // STATUS_INSUFFICIENT_RESOURCES
                };
                let _ = memory.write_ptr_at(arg(0), u64::from(handle));
                write_io_status(memory, arg(3), 0, 1);
                return done(0);
            }
            // A leaf's device (`\Device\Afd`, where mio, wepoll and tokio
            // poll sockets: `afdpoll2289.c` `open-*`, #2289).
            if let Some(opened) = crate::win32::dlls::registry::open_device(ctx, &native, options & FILE_SYNCHRONOUS_IO != 0) {
                return done(match opened {
                    Ok(handle) => {
                        let _ = memory.write_ptr_at(arg(0), u64::from(handle));
                        write_io_status(memory, arg(3), 0, 0);
                        0
                    }
                    Err(status) => status,
                });
            }
            // The console driver's device (`\Device\ConDrv\Server`, #2307).
            if let Some(opened) = crate::win32::console::condrv::open(ctx, memory, &native, arg(2)) {
                return done(match opened {
                    Ok(handle) => {
                        let _ = memory.write_ptr_at(arg(0), u64::from(handle));
                        write_io_status(memory, arg(3), 0, 0);
                        0
                    }
                    Err(status) => status,
                });
            }
            let Some(path) = win32_path(&native) else {
                return done(STATUS_OBJECT_PATH_NOT_FOUND);
            };
            let Some(creation) = win32_disposition(disposition) else {
                return done(STATUS_INVALID_PARAMETER);
            };
            // A directory opens with FILE_FLAG_BACKUP_SEMANTICS: one asked
            // for (FILE_DIRECTORY_FILE), or any not asked to be a file
            // (FILE_NON_DIRECTORY_FILE, 0x40) the native API opens,
            // which CreateFile's rule does not bind (Rust's remove_dir_all
            // opens its folders with neither, #1819).
            let folder = options & FILE_DIRECTORY_FILE != 0 || (options & 0x40 == 0 && crate::win32::crt::resolve(ctx, path.as_bytes(), crate::win32::security::FileOp::Read).is_ok_and(|host| host.is_dir()));
            let mut flags = file_attributes | if folder { 0x0200_0000 } else { 0 };
            // FILE_DELETE_ON_CLOSE: FILE_FLAG_DELETE_ON_CLOSE (#1241).
            flags |= if options & 0x1000 != 0 { 0x0400_0000 } else { 0 };
            // FILE_OPEN_REPARSE_POINT: FILE_FLAG_OPEN_REPARSE_POINT (#1680).
            flags |= options & symlink::FILE_FLAG_OPEN_REPARSE_POINT;
            // A pipe or NUL opened without FILE_SYNCHRONOUS_IO_ALERT or
            // _NONALERT does overlapped I/O: CreateFile's
            // FILE_FLAG_OVERLAPPED, so that it binds to a completion port
            // (`eof1191.c bind1247`, #1251). (Files keep what they did:
            // their reads do not pend.)
            let pipe = path.get(..9).is_some_and(|start| start.eq_ignore_ascii_case("\\\\.\\pipe\\"));
            if options & FILE_SYNCHRONOUS_IO == 0 && (pipe || crate::win32::crt::is_null_device(path.as_bytes())) {
                flags |= 0x4000_0000;
            }
            // A drive's file or folder: what is there says why not, with
            // the native API's own statuses (#2333).
            let refused = crate::win32::file_errors::on_drive(path.as_bytes())
                .then(|| crate::win32::crt::resolve(ctx, path.as_bytes(), crate::win32::security::FileOp::Read).ok())
                .flatten()
                .and_then(|host| crate::win32::file_errors::nt_open(path.as_bytes(), &host, options, disposition));
            if let Some(status) = refused {
                write_io_status(memory, arg(3), status, 0);
                return done(status);
            }
            let Some(text) = wide_copy(ctx, memory, &path) else {
                return done(STATUS_INVALID_PARAMETER);
            };
            // OBJECT_ATTRIBUTES.SecurityDescriptor: what a new file or
            // folder is made with, as CreateFile's SECURITY_ATTRIBUTES
            // give it (#452).
            let ptr = memory.ptr_size();
            let descriptor = memory.read_ptr_at(arg(2) + 4 * u64::from(ptr)).unwrap_or(0);
            let security = if descriptor == 0 { None } else { ctx.shared.borrow_mut().heap.alloc(3 * ptr) };
            if let Some(at) = security {
                let _ = memory.write_u32(at, 3 * ptr);
                let _ = memory.write_ptr(at + ptr, descriptor);
                let _ = memory.write_u32(at + 2 * ptr, 0);
            }
            let args = [text, p(1), share, security.unwrap_or(0), creation, flags, 0];
            // A pipe is `ipc`'s (its client end, #1251), as CreateFileW's is.
            // (OTW's own arguments, all low: none of the program's whole
            // ones may reach CreateFileW, `as_call`.)
            let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
            let handle = crate::win32::x64::as_call(ctx, &wide, || if pipe { kernel(ctx, memory, "CreateFileW", &args) } else { win32(ctx, memory, "CreateFileW", &args) });
            free(ctx, text);
            if let Some(at) = security {
                free(ctx, at);
            }
            if std::env::var_os("OTW_TRACE_ACCESS").is_some() {
                let (pid, error) = (ctx.shared.borrow().pid, ctx.shared.borrow().last_error);
                eprintln!("[access] process {pid:#x}: {name} {native} access {:#x} disposition {disposition}: handle {handle:#x}, error {error}", p(1));
            }
            if handle == u32::MAX {
                let status = status_of(ctx.shared.borrow().last_error);
                // A pipe's leaves the status block as it was
                // (`fib2152.c ntpipe rust-third-open`, #2152).
                if !pipe {
                    write_io_status(memory, arg(3), status, 0);
                }
                return done(status);
            }
            let _ = memory.write_ptr_at(arg(0), u64::from(handle));
            // Its options as FileModeInformation gives them back (a file's
            // or NUL's: `query`, #1599).
            if ctx.shared.borrow().files.contains_key(&handle) || crate::win32::crt::is_null_handle(ctx, handle) {
                query::note_mode(ctx, handle, Some(options & (0x2 | 0x4 | 0x8 | 0x10 | 0x20 | 0x1000 | query::OPEN_REPARSE)));
            }
            // OBJ_INHERIT (2) in OBJECT_ATTRIBUTES.Attributes: inheritable
            // (#298).
            let attributes_at = if memory.ptr_size() == 8 { 0x18 } else { 0xC };
            if memory.read_u32_at(arg(2) + attributes_at).unwrap_or(0) & 2 != 0 {
                if crate::win32::spawn::is_own(ctx, handle) {
                    crate::win32::spawn::set_own_inheritable(ctx, handle, true);
                } else {
                    let me = ctx.shared.borrow().pid;
                    crate::win32::kobj::with(|k| k.set_inheritable(me, handle, true));
                }
            }
            // FILE_OPENED 1, FILE_CREATED 2, FILE_OVERWRITTEN 3.
            let existed = ctx.shared.borrow().last_error == 183;
            let information = match (creation, existed) {
                (3, _) => 1,
                (1, _) => 2,
                (2 | 4, false) => 2,
                (5, _) | (2, true) => 3,
                _ => 1,
            };
            write_io_status(memory, arg(3), 0, information);
            done(0)
        }
        // (attributes, FILE_BASIC_INFORMATION or FILE_NETWORK_OPEN_INFORMATION):
        // GetFileAttributesEx.
        "NtQueryAttributesFile" | "NtQueryFullAttributesFile" => {
            // (The attributes and the out whole, #1960.)
            let Some(native) = object_name(memory, arg(0)) else {
                return done(STATUS_OBJECT_NAME_INVALID);
            };
            let Some(path) = win32_path(&native) else {
                return done(STATUS_OBJECT_PATH_NOT_FOUND);
            };
            let Some(text) = wide_copy(ctx, memory, &path) else {
                return done(STATUS_INVALID_PARAMETER);
            };
            // WIN32_FILE_ATTRIBUTE_DATA: attributes, three times, size.
            let data = ctx.shared.borrow_mut().heap.alloc(36).unwrap_or(0);
            let found = win32(ctx, memory, "GetFileAttributesExW", &[text, 0, data]) != 0;
            let info = memory.read_bytes(data, 36).unwrap_or_else(|| vec![0; 36]);
            free(ctx, text);
            free(ctx, data);
            if !found {
                return done(status_of(ctx.shared.borrow().last_error));
            }
            let attributes = &info[0..4];
            let (created, accessed, written) = (&info[4..12], &info[12..20], &info[20..28]);
            let size = u64::from(u32::from_le_bytes(info[28..32].try_into().expect("4 bytes"))) << 32
                | u64::from(u32::from_le_bytes(info[32..36].try_into().expect("4 bytes")));
            let mut out = Vec::new();
            out.extend_from_slice(created);
            out.extend_from_slice(accessed);
            out.extend_from_slice(written);
            out.extend_from_slice(written);
            if name == "NtQueryFullAttributesFile" {
                out.extend_from_slice(&((size + 4095) & !4095).to_le_bytes());
                out.extend_from_slice(&size.to_le_bytes());
            }
            out.extend_from_slice(attributes);
            out.extend_from_slice(&[0; 4]);
            let _ = memory.write_bytes_at(arg(1), &out);
            done(0)
        }
        // (section, process, &base, zero bits, commit size, &offset, &view
        // size, inherit, allocation type, protection): MapViewOfFile, in
        // this process (a sandbox's target maps its IPC memory so) or in
        // another (Firefox's launcher shares its trampolines with the
        // browser process it starts so, #208).
        "NtMapViewOfSection" => {
            // (The process handle needs PROCESS_VM_OPERATION; what is no
            // process, no section, no protection or past the section's
            // end is refused as on Windows: `xview`, #2349.)
            let target = match crate::win32::xview::target(ctx, p(1), true) {
                Ok(target) => target,
                Err(status) => return done(status),
            };
            // (The base, offset and size outs whole, #1960.)
            let offset = if arg(5) != 0 { memory.read_u64_at(arg(5)).unwrap_or(0) } else { 0 };
            let size = if arg(6) != 0 { memory.read_ptr_at(arg(6)).unwrap_or(0) } else { 0 };
            if let Some(status) = crate::win32::xview::refused(ctx, p(0), p(9), offset, size) {
                return done(status);
            }
            // A view the handle has not the rights for, or the section's
            // protection does not allow (#1368: `sync::access`).
            if let Err(status) = crate::win32::sync::access::check_view(ctx, p(0), p(9)) {
                return done(status);
            }
            let wanted = memory.read_ptr_at(arg(2)).unwrap_or(0);
            let mapped = match target {
                None => map_here(ctx, memory, p(0), p(9), offset, size, wanted),
                Some(pid) => crate::win32::remote::map_view(ctx, memory, p(0), pid, p(9), offset, size, wanted),
            };
            match mapped {
                Ok((view, length)) => {
                    let _ = memory.write_ptr_at(arg(2), view);
                    if arg(6) != 0 {
                        // The view's size, in whole pages (the rest of the section for 0).
                        let _ = memory.write_ptr_at(arg(6), length);
                    }
                    // (An image not where it was linked for says so.)
                    done(crate::win32::xview::mapped_status(ctx, p(0), view))
                }
                Err(error) => done(status_of(error)),
            }
        }
        "NtUnmapViewOfSection" => {
            let target = match view_process(ctx, p(0)) {
                Ok(target) => target,
                Err(status) => return done(status),
            };
            let unmapped = match target {
                None => unmap_here(ctx, memory, p(1)),
                Some(pid) => crate::win32::remote::unmap_view(ctx, memory, pid, arg(1)),
            };
            done(if unmapped { 0 } else { STATUS_NOT_MAPPED_VIEW })
        }
        // (section, process, offset, base, size, allocation type,
        // protection[, preferred node]): NtMapViewOfSection's, with the
        // address of the view or NULL and the last error.
        "MapViewOfFileNuma2" | "MapViewOfFile2" => {
            let fail = |code: u32| {
                ctx.shared.borrow_mut().last_error = code;
                Some(ApiOutcome::wide(0, count))
            };
            // (The last error is left as it was when the view is mapped:
            // `xmap2349.c`, #2349.)
            match crate::win32::xview::map_win32(ctx, memory, p(0), p(1), false, p(6), arg(2), arg(4), arg(3)) {
                Ok(view) => Some(ApiOutcome::wide(view, count)),
                Err(error) => fail(error),
            }
        }
        // (section, process, base, offset, size, allocation type,
        // protection, extended parameters, their count): the same, a NULL
        // process the caller's own (#2349).
        "MapViewOfFile3" | "MapViewOfFile3FromApp" => {
            match crate::win32::xview::map_win32(ctx, memory, p(0), p(1), true, p(6), arg(3), arg(4), arg(2)) {
                Ok(view) => Some(ApiOutcome::wide(view, count)),
                Err(error) => {
                    ctx.shared.borrow_mut().last_error = error;
                    Some(ApiOutcome::wide(0, count))
                }
            }
        }
        // (process, base, flags): BOOL.
        "UnmapViewOfFile2" => {
            let unmapped = match view_process(ctx, p(0)) {
                Ok(None) => unmap_here(ctx, memory, p(1)),
                Ok(Some(pid)) => crate::win32::remote::unmap_view(ctx, memory, pid, arg(1)),
                Err(_) => false,
            };
            if !unmapped {
                ctx.shared.borrow_mut().last_error = 487; // ERROR_INVALID_ADDRESS
            }
            Some(ApiOutcome::wide(u64::from(unmapped), count))
        }
        // (source process, handle, target process, &new, access,
        // attributes, options): DuplicateHandle.
        "NtDuplicateObject" => {
            // The new handle's out goes through a slot of OTW's and then to
            // the program's whole address (#1960).
            let target = ctx.shared.borrow_mut().heap.alloc(8).unwrap_or(0);
            let _ = memory.write_u64(target, 0);
            let inherit = u32::from(p(5) & 2 != 0);
            let duplicated = kernel(ctx, memory, "DuplicateHandle", &[p(0), p(1), p(2), target, p(4), inherit, p(6)]) != 0; // guard: values (handles, access, options)
            if duplicated && arg(3) != 0 {
                let handle = memory.read_ptr(target).unwrap_or(0);
                let _ = memory.write_ptr_at(arg(3), handle);
            }
            free(ctx, target);
            done(if duplicated { 0 } else { 0xC000_0008 }) // STATUS_INVALID_HANDLE
        }
        // (to signal, to wait for, alertable, &timeout in 100 ns, negative
        // for relative): SignalObjectAndWait.
        "NtSignalAndWaitForSingleObject" => {
            // (A positive timeout is a system time, #1412.)
            let milliseconds = crate::win32::ntnative::timeout_milliseconds(memory, arg(3));
            // Alertable, it is a native wait (#1419): STATUS_USER_APC for
            // calls queued, STATUS_ALERTED for an alert, as NtWaitFor*.
            done(match signal_and_wait(ctx, memory, p(0), p(1), milliseconds, p(2) & 0xFF != 0, true) {
                Ok(result) => result,
                Err(status) => status,
            })
        }
        // (to signal, to wait for, milliseconds, alertable): the object
        // signalled (an event, a mutex released, a semaphore released
        // once), then the wait.
        "SignalObjectAndWait" => {
            let result = signal_and_wait(ctx, memory, p(0), p(1), p(2), p(3) != 0, false).unwrap_or(u32::MAX);
            Some(ApiOutcome::wide(u64::from(result), count))
        }
        _ => None,
    }
}

/// STATUS_OBJECT_TYPE_MISMATCH: an object that cannot be signalled.
const STATUS_OBJECT_TYPE_MISMATCH: u32 = 0xC000_0024;
/// STATUS_MUTANT_NOT_OWNED and STATUS_SEMAPHORE_LIMIT_EXCEEDED.
const STATUS_MUTANT_NOT_OWNED: u32 = 0xC000_0046;
const STATUS_SEMAPHORE_LIMIT_EXCEEDED: u32 = 0xC000_0047;

/// SignalObjectAndWait's work: WAIT_OBJECT_0, WAIT_TIMEOUT,
/// WAIT_IO_COMPLETION (STATUS_USER_APC) or, for `native`
/// (NtSignalAndWaitForSingleObject), STATUS_ALERTED; Err(NTSTATUS) with
/// the last error set when it fails (KERNEL32's WAIT_FAILED).
///
/// As measured on Windows (apc1412.c, #1419, Server 2025 and 2022, 64-bit
/// and 32-bit alike): the object is signalled before the wait looks at
/// anything, so it is signalled when queued calls or an alert end the wait
/// early. Alertable, queued calls are all made and end it with
/// STATUS_USER_APC, also over a signalled object and with a zero timeout;
/// an alert ends the NT call with STATUS_ALERTED (before queued calls,
/// which stay queued). KERNEL32's call takes the alert and does the whole
/// call again, the signalling too (a semaphore counted up twice, a mutex
/// released a second time: WAIT_FAILED, ERROR_NOT_OWNER). Not alertable,
/// neither calls nor alert end it (the alert is kept). The errors of the
/// signalling come before any of it: a mutex not owned
/// (STATUS_MUTANT_NOT_OWNED, ERROR_NOT_OWNER), a semaphore at its maximum
/// (STATUS_SEMAPHORE_LIMIT_EXCEEDED, ERROR_TOO_MANY_POSTS), an object that
/// cannot be signalled (STATUS_OBJECT_TYPE_MISMATCH, ERROR_INVALID_HANDLE).
///
/// A thread that comes off the CPU in the wait makes the call again when
/// it next runs: that call only waits (signalled twice, a semaphore got an
/// extra count, and an auto-reset event a waiter had taken was set again:
/// a second "ping" to a sandbox broker, #127).
fn signal_and_wait(ctx: &ApiContext, memory: &mut dyn GuestMemory, signal: u32, wait: u32, milliseconds: u32, alertable: bool, native: bool) -> Result<u32, u32> {
    use crate::win32::sync;
    let thread = memory.current_thread();
    let call = [signal, wait, milliseconds];
    let mut again = sync::made_again(ctx, thread, "SignalObjectAndWait", &call).is_some();
    loop {
        if !again {
            signal_object(ctx, memory, signal, wait)?;
        }
        again = false;
        let result = sync::native::wait_objects(ctx, memory, vec![wait], false, alertable, milliseconds);
        if ctx.shared.borrow().sync.waits_for_thread(thread) {
            sync::came_off_in(ctx, thread, "SignalObjectAndWait", &call, 0);
        }
        if result == sync::native::STATUS_ALERTED && !native {
            // (KERNEL32 takes the alert and makes the call again.)
            continue;
        }
        if result == u32::MAX {
            return Err(sync::refuse::wait_status(ctx.shared.borrow().last_error));
        }
        return Ok(result);
    }
}

/// The signalling of SignalObjectAndWait: Err(NTSTATUS) with the last error
/// set when it fails.
fn signal_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, signal: u32, wait: u32) -> Result<(), u32> {
    use crate::win32::sync;
    // A handle the wait refuses fails the call before anything is
    // signalled; one to signal that is no event, mutex or semaphore
    // fails it with ERROR_INVALID_HANDLE, an event's without
    // EVENT_MODIFY_STATE with ERROR_ACCESS_DENIED (#1373, measured:
    // `sync::refuse`).
    if let Some(refusal) = sync::refuse::refusal(ctx, wait) {
        ctx.shared.borrow_mut().last_error = refusal.error();
        return Err(sync::refuse::wait_status(refusal.error()));
    }
    // By the object's kind (SetEvent answers TRUE for any handle that
    // is not an event: tried first, it left mutexes and semaphores
    // as they were).
    // (One shared with other processes too, #291.)
    const EVENT_MODIFY_STATE: u32 = 2;
    let kind = sync::refuse::signal_kind(ctx, signal);
    if kind == Some(sync::ObjectKind::Event) && sync::access::denies(ctx, signal, EVENT_MODIFY_STATE) {
        ctx.shared.borrow_mut().last_error = 5; // ERROR_ACCESS_DENIED
        return Err(sync::refuse::wait_status(5));
    }
    let signalled = match kind {
        Some(sync::ObjectKind::Mutex) => win32(ctx, memory, "ReleaseMutex", &[signal]),
        Some(sync::ObjectKind::Semaphore) => win32(ctx, memory, "ReleaseSemaphore", &[signal, 1, 0]),
        Some(sync::ObjectKind::Event) => kernel(ctx, memory, "SetEvent", &[signal]),
        _ => {
            ctx.shared.borrow_mut().last_error = 6; // ERROR_INVALID_HANDLE
            0
        }
    } != 0;
    if signalled {
        return Ok(());
    }
    // (ReleaseMutex of a mutex the thread does not own, or a semaphore at
    // its maximum, set their own errors.)
    let error = ctx.shared.borrow().last_error;
    Err(match (kind, error) {
        (Some(sync::ObjectKind::Mutex), 288) => STATUS_MUTANT_NOT_OWNED,
        (Some(sync::ObjectKind::Semaphore), 298) => STATUS_SEMAPHORE_LIMIT_EXCEEDED,
        // (A handle that is a valid object, but not to be signalled.)
        (None, 6) if sync::refuse::refusal(ctx, signal).is_none() => STATUS_OBJECT_TYPE_MISMATCH,
        _ => sync::refuse::wait_status(error),
    })
}

/// Where NTDLL's stub for `name` is, if NTDLL has it: 32 bytes each in a
/// 64-bit x64 process, 16 in an ARM64 one, 16 in a 32-bit one
/// (`nt::STUB_SIZE32`).
fn stub_of(ctx: &ApiContext, memory: &dyn GuestMemory, name: &str) -> Option<u32> {
    let index = ctx.shared.borrow().nt.services.iter().position(|&n| n == name)? as u32;
    let size = if memory.ptr_size() != 8 {
        crate::win32::nt::STUB_SIZE32
    } else if arm64(ctx, memory) {
        16
    } else {
        32
    };
    Some(crate::kernel::memory::NTDLL_HANDLE + 0x8000 + index * size)
}

fn arm64(ctx: &ApiContext, memory: &dyn GuestMemory) -> bool {
    memory.is_arm64() || ctx.shared.borrow().arm64
}

/// Whether the process's NTDLL stub for `name` was patched (a sandbox's
/// broker intercepts it): its code is no longer OTW's. A 64-bit stub
/// begins `mov r10, rcx; mov eax`; an ARM64 one `ldr x16, #8; br x16`.
/// A 32-bit one (#360) is `mov eax,
/// index; mov edx, Wow64SystemServiceCall; call edx`, and Chromium's
/// 32-bit interception keeps its `mov eax, index` and `mov edx`: it puts
/// its own thunk in EDX and jumps (`jmp edx`), so the stub is OTW's only
/// while EDX is still the service call and the call a `call edx`.
pub fn intercepted(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str) -> Option<u32> {
    let stub = stub_of(ctx, memory, name)?;
    if memory.ptr_size() == 8 {
        let code = memory.read_bytes(stub, 8)?;
        let ours = if arm64(ctx, memory) { code == [0x50, 0, 0, 0x58, 0, 0x02, 0x1F, 0xD6] } else { code[..4] == [0x4C, 0x8B, 0xD1, 0xB8] };
        return (!ours).then_some(stub);
    }
    let code = memory.read_bytes(stub, 12)?;
    let service_call = crate::kernel::memory::NTDLL_HANDLE + crate::win32::nt::SERVICE_CALL32;
    let ours = code[5] == 0xBA && code[6..10] == service_call.to_le_bytes() && code[10..12] == [0xFF, 0xD2];
    (!ours).then_some(stub)
}

/// The NTDLL functions a sandbox's broker may intercept in its target to
/// broker what the target's token refuses.
pub const BROKERED: &[&str] = &[
    "NtCreateFile", "NtOpenFile", "NtQueryAttributesFile", "NtQueryFullAttributesFile", "NtSetInformationFile",
    "NtOpenKey", "NtOpenKeyEx", "NtCreateKey", "NtCreateSection", "NtOpenProcess", "NtOpenThread",
];

/// Which of [`BROKERED`] the process's broker intercepts.
pub fn interceptions(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Vec<&'static str> {
    BROKERED.iter().copied().filter(|name| intercepted(ctx, memory, name).is_some()).collect()
}

/// The head of `brokered_open`'s block at `block`: the name's
/// UNICODE_STRING (its `length` bytes at `text`), and at 0x10 the
/// OBJECT_ATTRIBUTES naming it (no root, OBJ_CASE_INSENSITIVE), each with
/// pointers of the process's width (`wide`: 8 bytes; else 4, and the
/// attributes 24 bytes long, not 48).
fn object_attributes(wide: bool, block: u32, text: u32, length: u16) -> Vec<u8> {
    let mut head = vec![0u8; 0x80];
    head[0..2].copy_from_slice(&length.to_le_bytes());
    head[2..4].copy_from_slice(&(length + 2).to_le_bytes());
    if wide {
        head[8..16].copy_from_slice(&u64::from(text).to_le_bytes());
        head[0x10..0x14].copy_from_slice(&48u32.to_le_bytes());
        head[0x20..0x28].copy_from_slice(&u64::from(block).to_le_bytes());
        head[0x28..0x2C].copy_from_slice(&0x40u32.to_le_bytes());
    } else {
        head[4..8].copy_from_slice(&text.to_le_bytes());
        head[0x10..0x14].copy_from_slice(&24u32.to_le_bytes());
        head[0x18..0x1C].copy_from_slice(&block.to_le_bytes());
        head[0x1C..0x20].copy_from_slice(&0x40u32.to_le_bytes());
    }
    head
}

/// A native file name for a Win32 path, as KERNEL32 makes it: `C:\x` is
/// `\??\C:\x`, `\\.\pipe\x` is `\??\pipe\x`, `\\server\share` is
/// `\??\UNC\server\share` (relative paths made absolute first).
pub fn native_file_name(ctx: &ApiContext, path: &str) -> String {
    let absolute = String::from_utf8_lossy(&crate::win32::crt::absolute(ctx, path.as_bytes())).into_owned();
    if absolute.starts_with("\\\\.\\") || absolute.starts_with("\\\\?\\") {
        format!("\\??\\{}", &absolute[4..])
    } else if let Some(unc) = absolute.strip_prefix("\\\\") {
        format!("\\??\\UNC\\{unc}")
    } else {
        format!("\\??\\{absolute}")
    }
}

/// The block an intercepted call is made with, in the process's heap: at
/// 0x10 the OBJECT_ATTRIBUTES naming the object (none: zeros), at 0x40
/// the IO_STATUS_BLOCK, at 0x50 the handle (or key) the call gives, at
/// 0x58 a disposition, 0x80..0x100 for what the call writes back
/// (FILE_NETWORK_OPEN_INFORMATION, FILE_RENAME_INFORMATION's head), the
/// name's UTF-16 after it (the rename's target name too).
struct Block(u32);

impl Block {
    const HEAD: u32 = 0x100;

    fn new(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str) -> Option<Self> {
        let wide = memory.ptr_size() == 8;
        let units: Vec<u16> = name.encode_utf16().collect();
        let block = ctx.shared.borrow_mut().heap.alloc(Self::HEAD + units.len() as u32 * 2 + 2)?;
        let text = block + Self::HEAD;
        let mut head = object_attributes(wide, block, text, (units.len() * 2) as u16);
        head.resize(Self::HEAD as usize, 0);
        if units.is_empty() {
            // No name: no OBJECT_ATTRIBUTES either.
            head[..0x40].fill(0);
        }
        let bytes: Vec<u8> = units.iter().chain([&0]).flat_map(|u| u.to_le_bytes()).collect();
        memory.write_bytes(block, &head)?;
        memory.write_bytes(text, &bytes)?;
        Some(Self(block))
    }
    fn attributes(&self) -> u32 {
        self.0 + 0x10
    }
    fn io_status(&self) -> u32 {
        self.0 + 0x40
    }
    fn handle(&self) -> u32 {
        self.0 + 0x50
    }
    fn disposition(&self) -> u32 {
        self.0 + 0x58
    }
    fn out(&self) -> u32 {
        self.0 + 0x80
    }
    fn free(self, ctx: &ApiContext) {
        free(ctx, self.0);
    }
}

/// Call the process's patched NTDLL function `name` (its broker's
/// interception), which asks the broker for what the process's token
/// refuses: its NTSTATUS. `None` when the broker does not intercept it,
/// or when this is already a system service the interception called (the
/// original it calls must not go to the broker again).
fn call_intercepted(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<u32> {
    if ctx.shared.borrow().nt.in_service {
        return None;
    }
    let stub = intercepted(ctx, memory, name)?;
    let status = memory.call_guest_at(u64::from(stub), args).unwrap_or(u64::from(STATUS_ACCESS_DENIED)) as u32;
    if std::env::var_os("OTW_TRACE_ACCESS").is_some() {
        eprintln!("[access] process {:#x}: {name} through the broker: status {status:#x}", ctx.shared.borrow().pid);
    }
    Some(status)
}

/// CreateFile of a file the process may not open itself, in a sandboxed
/// process whose NtCreateFile its broker intercepts: what Windows'
/// CreateFile would do, call NtCreateFile (the interception, which asks
/// the broker). The handle, or `None` (then CreateFile fails as it
/// would have, access denied).
pub fn brokered_open(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &str, access: u32, share: u32, disposition: u32, flags: u32) -> Option<u32> {
    if ctx.shared.borrow().nt.in_service || intercepted(ctx, memory, "NtCreateFile").is_none() {
        return None;
    }
    let native = native_file_name(ctx, path);
    let block = Block::new(ctx, memory, &native)?;
    // As KERNEL32 asks: SYNCHRONIZE and FILE_READ_ATTRIBUTES too,
    // synchronous, not a directory unless asked for one.
    let directory = flags & 0x0200_0000 != 0;
    let options: u32 = 0x20 | if directory { 0 } else { 0x40 };
    let args = [
        u64::from(block.handle()),
        u64::from(access | 0x10_0000 | 0x80),
        u64::from(block.attributes()),
        u64::from(block.io_status()),
        0,
        u64::from(flags & 0xFFFF),
        u64::from(share),
        u64::from(nt_disposition(disposition)),
        u64::from(options),
        0,
        0,
    ];
    let status = call_intercepted(ctx, memory, "NtCreateFile", &args).unwrap_or(STATUS_ACCESS_DENIED);
    let opened = memory.read_ptr(block.handle()).unwrap_or(0) as u32;
    block.free(ctx);
    if std::env::var_os("OTW_TRACE_ACCESS").is_some() {
        eprintln!("[access] {native} through the broker: status {status:#x}, handle {opened:#x}");
    }
    (status == 0 && opened != 0).then_some(opened)
}

/// DELETE, SYNCHRONIZE, FILE_READ_ATTRIBUTES: how DeleteFile and MoveFile
/// open the file they delete or move.
pub const OPEN_TO_DELETE: u32 = 0x1_0000 | 0x10_0000 | 0x80;
/// FILE_LIST_DIRECTORY, SYNCHRONIZE: how FindFirstFile opens the folder
/// it lists.
pub const OPEN_TO_LIST: u32 = 0x1 | 0x10_0000;
/// FILE_READ_DATA, FILE_EXECUTE, SYNCHRONIZE: how the loader opens a DLL
/// to map it.
pub const OPEN_TO_LOAD: u32 = 0x1 | 0x20 | 0x10_0000;
/// NtOpenFile's options: FILE_DIRECTORY_FILE, FILE_SYNCHRONOUS_IO_NONALERT,
/// FILE_NON_DIRECTORY_FILE, FILE_OPEN_FOR_BACKUP_INTENT.
pub const FOR_A_FOLDER: u32 = 0x1 | 0x20 | 0x4000;
pub const FOR_A_FILE: u32 = 0x20 | 0x40;

/// What Windows' KERNEL32 or loader opens with NtOpenFile (to delete a
/// file, list a folder, map a DLL), for a sandboxed process whose token
/// refuses it: the open through the broker's interception of NtOpenFile
/// (or of NtCreateFile, FILE_OPEN). The handle, valid in this process,
/// or `None` (then the call fails as it would have, access denied).
pub fn brokered_open_existing(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &str, access: u32, share: u32, options: u32) -> Option<u32> {
    if ctx.shared.borrow().nt.in_service {
        return None;
    }
    let by_open = intercepted(ctx, memory, "NtOpenFile").is_some();
    if !by_open && intercepted(ctx, memory, "NtCreateFile").is_none() {
        return None;
    }
    let block = Block::new(ctx, memory, &native_file_name(ctx, path))?;
    let (handle, attributes, io_status) = (u64::from(block.handle()), u64::from(block.attributes()), u64::from(block.io_status()));
    let status = if by_open {
        call_intercepted(ctx, memory, "NtOpenFile", &[handle, u64::from(access), attributes, io_status, u64::from(share), u64::from(options)])
    } else {
        call_intercepted(ctx, memory, "NtCreateFile", &[handle, u64::from(access), attributes, io_status, 0, 0x80, u64::from(share), 1, u64::from(options), 0, 0])
    };
    let opened = memory.read_ptr(block.handle()).unwrap_or(0) as u32;
    block.free(ctx);
    (status == Some(0) && opened != 0).then_some(opened)
}

/// What NtQueryAttributesFile and NtQueryFullAttributesFile say of a
/// file: GetFileAttributesEx's WIN32_FILE_ATTRIBUTE_DATA.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attributes {
    pub attributes: u32,
    pub created: u64,
    pub accessed: u64,
    pub written: u64,
    pub size: u64,
}

impl Attributes {
    /// WIN32_FILE_ATTRIBUTE_DATA (36 bytes).
    pub fn win32_data(&self) -> Vec<u8> {
        let mut data = self.attributes.to_le_bytes().to_vec();
        for time in [self.created, self.accessed, self.written] {
            data.extend_from_slice(&time.to_le_bytes());
        }
        data.extend_from_slice(&((self.size >> 32) as u32).to_le_bytes());
        data.extend_from_slice(&(self.size as u32).to_le_bytes());
        data
    }
}

/// GetFileAttributes(Ex) of a file a sandboxed process's token may not
/// ask about: what Windows' KERNEL32 does, NtQueryFullAttributesFile (or
/// NtQueryAttributesFile, which has no size) through the broker's
/// interception, which asks the broker. `None` when the broker does not
/// intercept them or refuses.
pub fn brokered_attributes(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &str) -> Option<Attributes> {
    if ctx.shared.borrow().nt.in_service {
        return None;
    }
    let full = intercepted(ctx, memory, "NtQueryFullAttributesFile").is_some();
    if !full && intercepted(ctx, memory, "NtQueryAttributesFile").is_none() {
        return None;
    }
    let block = Block::new(ctx, memory, &native_file_name(ctx, path))?;
    let name = if full { "NtQueryFullAttributesFile" } else { "NtQueryAttributesFile" };
    let status = call_intercepted(ctx, memory, name, &[u64::from(block.attributes()), u64::from(block.out())]);
    // FILE_BASIC_INFORMATION: four times, the attributes;
    // FILE_NETWORK_OPEN_INFORMATION: four times, allocation size, end of
    // file, the attributes.
    let info = memory.read_bytes(block.out(), 56).unwrap_or_else(|| vec![0; 56]);
    block.free(ctx);
    if status != Some(0) {
        return None;
    }
    let u64_at = |at: usize| u64::from_le_bytes(info[at..at + 8].try_into().expect("8 bytes"));
    let (attributes_at, size) = if full { (48, u64_at(40)) } else { (32, 0) };
    Some(Attributes {
        attributes: u32::from_le_bytes(info[attributes_at..attributes_at + 4].try_into().expect("4 bytes")),
        created: u64_at(0),
        accessed: u64_at(8),
        written: u64_at(16),
        size,
    })
}

/// A rename the process's token refuses, of a file it has a handle to
/// that may delete it (one the broker opened for it): what Windows'
/// MoveFileEx does, NtSetInformationFile(FileRenameInformation) through
/// the broker's interception, which asks the broker. Whether it was
/// moved.
pub fn brokered_rename(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, to: &str, replace: bool) -> bool {
    if ctx.shared.borrow().nt.in_service || intercepted(ctx, memory, "NtSetInformationFile").is_none() {
        return false;
    }
    let target: Vec<u16> = native_file_name(ctx, to).encode_utf16().collect();
    // FILE_RENAME_INFORMATION: ReplaceIfExists, the root directory (none),
    // the name's length in bytes, the name; after the block's head.
    let ptr = memory.ptr_size();
    let Some(block) = Block::new(ctx, memory, &String::from_utf16_lossy(&target)) else {
        return false;
    };
    let info = block.0 + Block::HEAD - (2 * ptr + 4);
    let mut head = vec![0u8; (2 * ptr + 4) as usize];
    head[0] = u8::from(replace);
    head[2 * ptr as usize..].copy_from_slice(&(target.len() as u32 * 2).to_le_bytes());
    if memory.write_bytes(info, &head).is_none() {
        block.free(ctx);
        return false;
    }
    let length = 2 * ptr + 4 + target.len() as u32 * 2;
    let args = [u64::from(handle), u64::from(block.io_status()), u64::from(info), u64::from(length), 10];
    let status = call_intercepted(ctx, memory, "NtSetInformationFile", &args);
    block.free(ctx);
    status == Some(0)
}

/// RegOpenKeyEx or RegCreateKeyEx of a key a sandboxed process's token
/// refuses (`native`: `\REGISTRY\MACHINE\...`): what Windows' ADVAPI32
/// does, NtOpenKeyEx or NtOpenKey (NtCreateKey, `create`) through the
/// broker's interception, which asks the broker. The key's handle and,
/// for a key made, REG_CREATED_NEW_KEY (1) or REG_OPENED_EXISTING_KEY (2);
/// `None` when the broker does not intercept it or refuses.
pub fn brokered_key(ctx: &ApiContext, memory: &mut dyn GuestMemory, native: &str, access: u32, create: Option<u32>) -> Option<(u32, u32)> {
    if ctx.shared.borrow().nt.in_service {
        return None;
    }
    let name = match create {
        Some(_) => "NtCreateKey",
        None if intercepted(ctx, memory, "NtOpenKeyEx").is_some() => "NtOpenKeyEx",
        None => "NtOpenKey",
    };
    intercepted(ctx, memory, name)?;
    let block = Block::new(ctx, memory, native)?;
    let (key, attributes) = (u64::from(block.handle()), u64::from(block.attributes()));
    let args: Vec<u64> = match (name, create) {
        // (&key, access, attributes, title index, class, options, &disposition)
        ("NtCreateKey", options) => vec![key, u64::from(access), attributes, 0, 0, u64::from(options.unwrap_or(0)), u64::from(block.disposition())],
        // (&key, access, attributes, options)
        ("NtOpenKeyEx", _) => vec![key, u64::from(access), attributes, 0],
        _ => vec![key, u64::from(access), attributes],
    };
    let status = call_intercepted(ctx, memory, name, &args);
    let handle = memory.read_ptr(block.handle()).unwrap_or(0) as u32;
    let disposition = memory.read_u32(block.disposition()).unwrap_or(0);
    block.free(ctx);
    (status == Some(0) && handle != 0).then_some((handle, if create.is_some() { disposition } else { 0 }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// KERNEL32's SignalObjectAndWait, not alertable.
    fn signal_and_wait(ctx: &ApiContext, memory: &mut dyn GuestMemory, signal: u32, wait: u32, milliseconds: u32) -> u32 {
        super::signal_and_wait(ctx, memory, signal, wait, milliseconds, false, false).unwrap_or(u32::MAX)
    }
    use crate::win32::sync::Object;

    /// A worker thread (2) of a 64-bit process: it comes off the CPU when
    /// it waits.
    struct Worker(Vec<u8>);
    impl GuestMemory for Worker {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.0.get(va as usize..va as usize + len).map(<[u8]>::to_vec)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.0.get_mut(va as usize..va as usize + bytes.len())?.copy_from_slice(bytes);
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn current_thread(&self) -> u32 {
            2
        }
        fn suspend_thread(&mut self) -> bool {
            true
        }
    }

    /// The names in a buffer of FileFullDirectoryInformation entries,
    /// following NextEntryOffset, and each entry's (attributes, size).
    fn listed(memory: &mut Worker, at: u32) -> Vec<(String, u32, u64)> {
        let mut names = Vec::new();
        let mut entry = at;
        loop {
            let next = memory.read_u32(entry).unwrap();
            let length = memory.read_u32(entry + 60).unwrap() as usize;
            let units: Vec<u16> = memory.read_bytes(entry + 68, length).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let size = u64::from_le_bytes(memory.read_bytes(entry + 40, 8).unwrap().try_into().unwrap());
            names.push((String::from_utf16_lossy(&units), memory.read_u32(entry + 56).unwrap(), size));
            assert_eq!(next % 8, 0, "8-aligned");
            if next == 0 {
                return names;
            }
            entry += next;
        }
    }

    #[test]
    fn nt_query_directory_file_lists_a_folder_a_buffer_at_a_time() {
        // .NET's Directory.GetFiles (ILSpy's plugins, #58): a folder opened
        // with FILE_FLAG_BACKUP_SEMANTICS, FileFullDirectoryInformation (2)
        // into a buffer until STATUS_NO_MORE_FILES; "." and ".." first.
        let drive = crate::win32::crt::TestDir::drive("nt-query-directory");
        std::fs::create_dir_all(drive.join("App/Sub")).unwrap();
        std::fs::write(drive.join("App/beta.txt"), b"12345").unwrap();
        std::fs::write(drive.join("App/Alpha.Plugin.dll"), b"MZ").unwrap();
        let ctx = ApiContext::default();
        let mut memory = Worker(vec![0; 0x4000]);
        // (A Windows host opens a folder only with FILE_FLAG_BACKUP_SEMANTICS.)
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::custom_flags(&mut options, 0x0200_0000);
        let folder = crate::win32::crt::register_file(&ctx, options.open(drive.join("App")).unwrap()).unwrap();
        ctx.shared.borrow_mut().file_paths.insert(folder, b"C:\\App".to_vec());
        let query = |memory: &mut Worker, length: u64, single: u64, name: u64, restart: u64| {
            super::call(&ctx, memory, "NtQueryDirectoryFile", &[folder as u64, 0, 0, 0, 0x100, 0x1000, length, 2, single, name, restart]).unwrap().wide.unwrap() as u32
        };
        assert_eq!(query(&mut memory, 0x2000, 0, 0, 0), 0);
        let written = memory.read_u64(0x108).unwrap();
        assert!(written > 0 && written <= 0x2000);
        let names = listed(&mut memory, 0x1000);
        let names: Vec<(&str, u32, u64)> = names.iter().map(|(n, a, s)| (n.as_str(), *a, *s)).collect();
        assert_eq!(names, [(".", 0x10, 0), ("..", 0x10, 0), ("Alpha.Plugin.dll", 0x20, 2), ("beta.txt", 0x20, 5), ("Sub", 0x10, 0)]);
        // All of it was given: no more.
        assert_eq!(query(&mut memory, 0x2000, 0, 0, 0), STATUS_NO_MORE_FILES);
        assert_eq!(memory.read_u32(0x100), Some(STATUS_NO_MORE_FILES));
        // Again from the start, one at a time; a buffer too small for the
        // next entry keeps it for the next call.
        assert_eq!(query(&mut memory, 0x2000, 1, 0, 1), 0);
        assert_eq!(listed(&mut memory, 0x1000)[0].0, ".");
        assert_eq!(query(&mut memory, 0x2000, 1, 0, 0), 0);
        assert_eq!(listed(&mut memory, 0x1000)[0].0, "..");
        assert_eq!(query(&mut memory, 40, 0, 0, 0), STATUS_BUFFER_OVERFLOW);
        assert_eq!(query(&mut memory, 0x2000, 1, 0, 0), 0);
        assert_eq!(listed(&mut memory, 0x1000)[0].0, "Alpha.Plugin.dll");
        // A file name with wildcards, taken on a restart.
        let pattern: Vec<u8> = "*.plugin.dll".encode_utf16().flat_map(u16::to_le_bytes).collect();
        memory.write_bytes(0x300, &pattern).unwrap();
        memory.write_bytes(0x200, &(pattern.len() as u16).to_le_bytes()).unwrap();
        memory.write_bytes(0x202, &(pattern.len() as u16).to_le_bytes()).unwrap();
        memory.write_bytes(0x208, &0x300u64.to_le_bytes()).unwrap();
        assert_eq!(query(&mut memory, 0x2000, 0, 0x200, 1), 0);
        assert_eq!(listed(&mut memory, 0x1000).len(), 1);
        assert_eq!(query(&mut memory, 0x2000, 0, 0, 0), STATUS_NO_MORE_FILES);
        // A pattern matches an 8.3 name too (#775): ALPHAP~1.DLL is
        // Alpha.Plugin.dll's.
        let short: Vec<u8> = "alphap~1.*".encode_utf16().flat_map(u16::to_le_bytes).collect();
        memory.write_bytes(0x300, &short).unwrap();
        memory.write_bytes(0x200, &(short.len() as u16).to_le_bytes()).unwrap();
        assert_eq!(query(&mut memory, 0x2000, 0, 0x200, 1), 0);
        assert_eq!(listed(&mut memory, 0x1000).iter().map(|(n, _, _)| n.as_str()).collect::<Vec<_>>(), ["Alpha.Plugin.dll"]);
        // Nothing that matches: STATUS_NO_SUCH_FILE.
        let none: Vec<u8> = "*.exe".encode_utf16().flat_map(u16::to_le_bytes).collect();
        memory.write_bytes(0x300, &none).unwrap();
        memory.write_bytes(0x200, &(none.len() as u16).to_le_bytes()).unwrap();
        assert_eq!(query(&mut memory, 0x2000, 0, 0x200, 1), STATUS_NO_SUCH_FILE);
        // Other classes: FileNamesInformation's name at 12; an unknown class.
        let names = super::call(&ctx, &mut memory, "NtQueryDirectoryFile", &[folder as u64, 0, 0, 0, 0x100, 0x1000, 0x2000, 12, 1, 0, 1]).unwrap().wide.unwrap();
        assert_eq!((names, memory.read_u32(0x1008), memory.read_bytes(0x100C, 2)), (0, Some(2), Some(vec![b'.', 0])));
        assert_eq!(super::call(&ctx, &mut memory, "NtQueryDirectoryFile", &[folder as u64, 0, 0, 0, 0x100, 0x1000, 0x2000, 99, 0, 0, 1]).unwrap().wide, Some(u64::from(STATUS_INVALID_INFO_CLASS)));
        // Not an open handle.
        assert_eq!(super::call(&ctx, &mut memory, "NtQueryDirectoryFile", &[0x1234, 0, 0, 0, 0x100, 0x1000, 0x2000, 2, 0, 0, 1]).unwrap().wide, Some(u64::from(STATUS_INVALID_HANDLE)));
        // Closed, the folder's place in its listing goes with it: a handle
        // given the same number later starts afresh.
        assert!(ctx.shared.borrow().finds.contains_key(&folder));
        win32(&ctx, &mut memory, "CloseHandle", &[folder]);
        assert!(!ctx.shared.borrow().finds.contains_key(&folder));
    }

    #[test]
    fn signal_object_and_wait_made_again_only_waits() {
        // SignalObjectAndWait(semaphore, event) from a worker: it comes off
        // the CPU in the wait, and the call is made again when it runs
        // next. That call must not release the semaphore a second time
        // (#127).
        let ctx = ApiContext::default();
        let mut memory = Worker(vec![0; 0x100]);
        let (semaphore, event) = (0x5000_0004, 0x5000_0008);
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.sync.objects.insert(semaphore, Object::Semaphore { count: 0, max: 10 });
            shared.sync.objects.insert(event, Object::Event { manual: false, signaled: false });
        }
        let count = |ctx: &ApiContext| match ctx.shared.borrow().sync.objects.get(&semaphore) {
            Some(Object::Semaphore { count, .. }) => *count,
            _ => panic!("no semaphore"),
        };
        signal_and_wait(&ctx, &mut memory, semaphore, event, u32::MAX);
        assert_eq!(count(&ctx), 1);
        assert!(ctx.shared.borrow().sync.waits_for_thread(2), "off the CPU, waiting");
        signal_and_wait(&ctx, &mut memory, semaphore, event, u32::MAX);
        assert_eq!(count(&ctx), 1, "released once");
        assert!(ctx.shared.borrow().sync.waits_for_thread(2), "still waiting");
        // The event is set: the call made again returns, and a new call
        // signals again.
        ctx.shared.borrow_mut().sync.objects.insert(event, Object::Event { manual: false, signaled: true });
        assert_eq!(signal_and_wait(&ctx, &mut memory, semaphore, event, u32::MAX), 0);
        assert_eq!(count(&ctx), 1);
        assert!(!ctx.shared.borrow().sync.waits_for_thread(2));
        signal_and_wait(&ctx, &mut memory, semaphore, event, u32::MAX);
        assert_eq!(count(&ctx), 2);
    }

    #[test]
    fn signal_object_and_wait_releases_a_mutex() {
        // SetEvent answers TRUE for a handle that is no event: tried first,
        // it left the mutex owned.
        let ctx = ApiContext::default();
        let mut memory = Worker(vec![0; 0x100]);
        let (mutex, event) = (0x5000_0004, 0x5000_0008);
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.sync.objects.insert(mutex, Object::Mutex { owner: 2, count: 1, abandoned: false });
            shared.sync.objects.insert(event, Object::Event { manual: true, signaled: true });
        }
        assert_eq!(signal_and_wait(&ctx, &mut memory, mutex, event, 0), 0);
        assert!(matches!(ctx.shared.borrow().sync.objects.get(&mutex), Some(Object::Mutex { owner: 0, count: 0, .. })));
        // Not its owner any more: WAIT_FAILED, ERROR_NOT_OWNER.
        assert_eq!(signal_and_wait(&ctx, &mut memory, mutex, event, 0), u32::MAX);
        assert_eq!(ctx.shared.borrow().last_error, 288);
    }

    #[test]
    fn signal_object_and_wait_sets_an_auto_reset_event_once() {
        // Chromium's sandbox IPC: SignalObjectAndWait(ping, pong). The
        // broker's wait takes the ping while the caller is off the CPU; the
        // call made again must not ping a second time.
        let ctx = ApiContext::default();
        let mut memory = Worker(vec![0; 0x100]);
        let (ping, pong) = (0x5000_0004, 0x5000_0008);
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.sync.objects.insert(ping, Object::Event { manual: false, signaled: false });
            shared.sync.objects.insert(pong, Object::Event { manual: false, signaled: false });
        }
        let pinged = |ctx: &ApiContext| matches!(ctx.shared.borrow().sync.objects.get(&ping), Some(Object::Event { signaled: true, .. }));
        signal_and_wait(&ctx, &mut memory, ping, pong, 1000);
        assert!(pinged(&ctx));
        // The broker takes the ping.
        ctx.shared.borrow_mut().sync.objects.insert(ping, Object::Event { manual: false, signaled: false });
        signal_and_wait(&ctx, &mut memory, ping, pong, 1000);
        assert!(!pinged(&ctx), "no second ping");
    }

    #[test]
    fn native_paths_are_win32_paths() {
        assert_eq!(win32_path("\\??\\C:\\Program Files\\x.dll").as_deref(), Some("C:\\Program Files\\x.dll"));
        assert_eq!(win32_path("\\??\\pipe\\gecko-crash-server-pipe.1").as_deref(), Some("\\\\.\\pipe\\gecko-crash-server-pipe.1"));
        assert_eq!(win32_path("\\Device\\NamedPipe\\a").as_deref(), Some("\\\\.\\pipe\\a"));
        assert_eq!(win32_path("\\??\\UNC\\server\\share").as_deref(), Some("\\\\server\\share"));
        assert_eq!(win32_path("\\Device\\KsecDD"), None);
        // The MSYS2 runtime's /dev/null (#1894).
        assert_eq!(win32_path("\\Device\\Null").as_deref(), Some("\\\\.\\NUL"));
        assert_eq!(win32_path("\\device\\null").as_deref(), Some("\\\\.\\NUL"));
        // A volume and the disk are devices, not a drive's folder (#1990).
        assert_eq!(win32_path("\\??\\C:").as_deref(), Some("\\\\.\\C:"));
        assert_eq!(win32_path("\\??\\PhysicalDrive0").as_deref(), Some("\\\\.\\PhysicalDrive0"));
        assert_eq!(win32_path("\\??\\C:\\").as_deref(), Some("C:\\"));
        assert_eq!(win32_path("C:\\a").as_deref(), Some("C:\\a"));
    }

    #[test]
    fn dispositions_map_both_ways() {
        // FILE_OPEN, FILE_CREATE, FILE_OPEN_IF, FILE_OVERWRITE, FILE_OVERWRITE_IF.
        for (nt, win32) in [(1, 3), (2, 1), (3, 4), (4, 5), (5, 2)] {
            assert_eq!(win32_disposition(nt), Some(win32));
            assert_eq!(nt_disposition(win32), nt);
        }
        assert_eq!(win32_disposition(0), Some(2), "FILE_SUPERSEDE");
        assert_eq!(win32_disposition(9), None);
    }

    #[test]
    fn errors_become_statuses() {
        assert_eq!(status_of(5), STATUS_ACCESS_DENIED);
        assert_eq!(status_of(2), STATUS_OBJECT_NAME_NOT_FOUND);
        assert_eq!(status_of(32), STATUS_SHARING_VIOLATION);
        assert_eq!(status_of(0), 0);
    }

    /// A 32-bit sandboxed process whose broker intercepts NtCreateFile:
    /// the interception's calls, and the handle it gives.
    struct Sandboxed32 {
        inner: crate::win32::nt6::testing::Sparse,
        calls: Vec<(u64, Vec<u64>, Vec<u8>, String)>,
    }

    impl GuestMemory for Sandboxed32 {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.inner.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.inner.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.inner.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            4
        }
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            // What the interception reads: OBJECT_ATTRIBUTES (24 bytes),
            // and the name through its UNICODE_STRING.
            let attributes = self.read_bytes(args[2] as u32, 24)?;
            let name_at = u32::from_le_bytes(attributes[8..12].try_into().ok()?);
            let length = u16::from_le_bytes(self.read_bytes(name_at, 2)?.try_into().ok()?);
            let text = self.read_u32(name_at + 4)?;
            let units: Vec<u16> = self.read_bytes(text, length as usize)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            self.calls.push((func, args.to_vec(), attributes, String::from_utf16_lossy(&units)));
            // The handle, four bytes, and the next four left alone.
            self.write_u32(args[0] as u32, 0x1234)?;
            Some(0)
        }
    }

    #[test]
    fn a_32_bit_processs_patched_nt_create_file_is_called_with_4_byte_structures() {
        // #360: 32-bit Firefox's GPU process could not write WebRender's
        // shader cache: CreateFile of a file its restricted token may not
        // write never reached its broker, as in a 64-bit process.
        use crate::kernel::memory::NTDLL_HANDLE;
        use crate::win32::nt::{export_stub32, STUB_SIZE32, SERVICE_CALL32};
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().nt.services = vec!["NtClose", "NtCreateFile"];
        let mut m = Sandboxed32 { inner: crate::win32::nt6::testing::x86().1, calls: Vec::new() };
        let stub = NTDLL_HANDLE + 0x8000 + STUB_SIZE32;
        let _ = m.write_bytes(stub, &export_stub32("NtCreateFile", 1, 0, NTDLL_HANDLE, stub, 11));
        assert_eq!(intercepted(&ctx, &mut m, "NtCreateFile"), None, "OTW's own stub");
        assert_eq!(brokered_open(&ctx, &mut m, "C:\\profile\\shader-cache\\x", 0x4000_0000, 7, 2, 0x80), None);
        assert!(m.calls.is_empty());
        // Chromium's patch: the same `mov eax, 1`, its thunk in EDX, `jmp edx`.
        let mut patched = vec![0xB8, 1, 0, 0, 0, 0xBA];
        patched.extend_from_slice(&0x0123_4560u32.to_le_bytes());
        patched.extend_from_slice(&[0xFF, 0xE2]);
        let _ = m.write_bytes(stub, &patched);
        assert_eq!(intercepted(&ctx, &mut m, "NtCreateFile"), Some(stub));
        assert_ne!(0x0123_4560, NTDLL_HANDLE + SERVICE_CALL32);
        let opened = brokered_open(&ctx, &mut m, "C:\\profile\\shader-cache\\x", 0x4000_0000, 7, 2, 0x80);
        assert_eq!(opened, Some(0x1234));
        let (func, args, attributes, name) = m.calls.pop().unwrap();
        assert_eq!(func, u64::from(stub));
        assert_eq!(args.len(), 11);
        assert_eq!(name, "\\??\\C:\\profile\\shader-cache\\x");
        // Length 24, no root, the name, OBJ_CASE_INSENSITIVE.
        assert_eq!(u32::from_le_bytes(attributes[0..4].try_into().unwrap()), 24);
        assert_eq!(u32::from_le_bytes(attributes[4..8].try_into().unwrap()), 0);
        assert_eq!(u32::from_le_bytes(attributes[12..16].try_into().unwrap()), 0x40);
        // GENERIC_WRITE with SYNCHRONIZE and FILE_READ_ATTRIBUTES; share;
        // FILE_OVERWRITE_IF; synchronous, not a directory.
        assert_eq!(args[1], 0x4010_0080);
        assert_eq!((args[6], args[7], args[8]), (7, 5, 0x60));
    }

    /// KERNEL32's or ADVAPI32's `name`, with `strings` written at 0x1000,
    /// 0x1400, ... and their addresses before `rest`.
    fn api(ctx: &ApiContext, m: &mut testing::Brokered, dll: &str, name: &str, strings: &[&str], rest: &[u32]) -> (u32, u32) {
        let mut args = Vec::new();
        for (i, text) in strings.iter().enumerate() {
            let at = 0x1000 + 0x400 * i as u32;
            let _ = m.write_bytes(at, &[text.as_bytes(), &[0]].concat());
            args.push(at);
        }
        args.extend_from_slice(rest);
        ctx.shared.borrow_mut().last_error = 0;
        let value = crate::win32::dispatch_with_memory(ctx, m, dll, &ImportName::ByName(name.into()), &args, 0).unwrap().value;
        (value, ctx.shared.borrow().last_error)
    }

    /// A drive with Firefox's folder, a profile and a user's secret, and a
    /// content process (`testing::user_and_lockdown`) on it.
    fn sandboxed_drive(tag: &str) -> (crate::win32::crt::TestDir, ApiContext, crate::win32::security::Token) {
        let drive = crate::win32::crt::TestDir::drive(tag);
        let root = drive.to_path_buf();
        for dir in ["Program Files/Mozilla Firefox/fonts", "profile/cache", "Users/U", "WINDOWS"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        std::fs::write(root.join("Program Files/Mozilla Firefox/fonts/TwemojiMozilla.ttf"), [7u8; 1234]).unwrap();
        std::fs::write(root.join("Program Files/Mozilla Firefox/late.dll"), b"MZ late").unwrap();
        std::fs::write(root.join("profile/cache/old.bin"), b"old").unwrap();
        std::fs::write(root.join("profile/cache/gone.bin"), b"gone").unwrap();
        std::fs::write(root.join("Users/U/secret.txt"), b"secret").unwrap();
        let (user, lockdown) = testing::user_and_lockdown();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().token = lockdown;
        (drive, ctx, user)
    }

    const FONT: &str = "C:\\Program Files\\Mozilla Firefox\\fonts\\TwemojiMozilla.ttf";
    const FIREFOX: &str = "\\??\\C:\\Program Files\\Mozilla Firefox\\";

    #[test]
    fn file_attributes_a_sandbox_refuses_are_asked_of_its_broker() {
        // #68: GetFileAttributes(Ex) of a file its token may not ask about
        // goes through the broker's interception of
        // NtQueryFullAttributesFile, as Windows' KERNEL32 does, and is
        // answered as far as the broker's policy allows.
        let (_drive, ctx, user) = sandboxed_drive("ntfile-broker-attributes");
        // No interception: refused, and nobody asked.
        let mut m = testing::Brokered::new(&ctx, user.clone(), &[], &[FIREFOX]);
        assert_eq!(api(&ctx, &mut m, "KERNEL32.dll", "GetFileAttributesA", &[FONT], &[]), (u32::MAX, 5));
        assert!(m.calls.is_empty());
        let mut m = testing::Brokered::new(&ctx, user, &["NtQueryFullAttributesFile"], &[FIREFOX]);
        assert_eq!(api(&ctx, &mut m, "KERNEL32.dll", "GetFileAttributesA", &[FONT], &[]), (0x20, 0));
        assert_eq!(m.calls, [("NtQueryFullAttributesFile".to_string(), format!("\\??\\{FONT}"))]);
        // GetFileAttributesExW: the size too.
        let units: Vec<u8> = FONT.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
        let _ = m.write_bytes(0x3000, &units);
        let ex = crate::win32::dispatch_with_memory(&ctx, &mut m, "KERNEL32.dll", &ImportName::ByName("GetFileAttributesExW".into()), &[0x3000, 0, 0x3800], 0).unwrap();
        assert_eq!(ex.value, 1);
        assert_eq!(m.read_u32(0x3800), Some(0x20));
        assert_eq!(m.read_u32(0x3800 + 32), Some(1234), "nFileSizeLow");
        // What the policy does not allow stays refused.
        assert_eq!(api(&ctx, &mut m, "KERNEL32.dll", "GetFileAttributesA", &["C:\\Users\\U\\secret.txt"], &[]), (u32::MAX, 5));
        assert_eq!(m.calls.len(), 3);
        // A file that is not there is not found, without asking.
        assert_eq!(api(&ctx, &mut m, "KERNEL32.dll", "GetFileAttributesA", &["C:\\Program Files\\Mozilla Firefox\\none.txt"], &[]), (u32::MAX, 2));
        assert_eq!(m.calls.len(), 3);
    }

    #[test]
    fn deletes_and_moves_a_sandbox_refuses_are_asked_of_its_broker() {
        // #68: DeleteFile and MoveFileEx open the file to delete with
        // NtOpenFile, and MoveFileEx renames it with
        // NtSetInformationFile(FileRenameInformation), each through the
        // broker's interception.
        let (drive, ctx, user) = sandboxed_drive("ntfile-broker-moves");
        let root = drive.to_path_buf();
        let mut m = testing::Brokered::new(&ctx, user, &["NtOpenFile", "NtSetInformationFile"], &["\\??\\C:\\profile\\"]);
        assert_eq!(api(&ctx, &mut m, "KERNEL32.dll", "DeleteFileA", &["C:\\profile\\cache\\gone.bin"], &[]), (1, 0));
        assert!(!root.join("profile/cache/gone.bin").exists());
        assert_eq!(m.calls, [("NtOpenFile".to_string(), "\\??\\C:\\profile\\cache\\gone.bin".to_string())]);
        assert_eq!(api(&ctx, &mut m, "KERNEL32.dll", "DeleteFileA", &["C:\\Users\\U\\secret.txt"], &[]), (0, 5));
        assert!(root.join("Users/U/secret.txt").exists());
        // MOVEFILE_REPLACE_EXISTING.
        m.calls.clear();
        assert_eq!(api(&ctx, &mut m, "KERNEL32.dll", "MoveFileExA", &["C:\\profile\\cache\\old.bin", "C:\\profile\\cache\\new.bin"], &[1]), (1, 0));
        assert!(!root.join("profile/cache/old.bin").exists());
        assert_eq!(std::fs::read(root.join("profile/cache/new.bin")).unwrap(), b"old");
        let names: Vec<&str> = m.calls.iter().map(|(f, _)| f.as_str()).collect();
        assert_eq!(names, ["NtOpenFile", "NtSetInformationFile"]);
        assert_eq!(m.calls[1].1, "\\??\\C:\\profile\\cache\\new.bin");
        // Out of the profile: the broker refuses the rename.
        assert_eq!(api(&ctx, &mut m, "KERNEL32.dll", "MoveFileExA", &["C:\\profile\\cache\\new.bin", "C:\\Users\\U\\stolen.bin"], &[1]), (0, 5));
        assert!(root.join("profile/cache/new.bin").exists());
        assert!(!root.join("Users/U/stolen.bin").exists());
    }

    #[test]
    fn a_folder_a_sandbox_may_not_list_is_opened_by_its_broker() {
        // #68: FindFirstFile opens the folder with NtOpenFile: Firefox's
        // processes list its bundled fonts (`C:\Program Files\Mozilla
        // Firefox\fonts`), which their tokens may not.
        let (_drive, ctx, user) = sandboxed_drive("ntfile-broker-find");
        let pattern = "C:\\Program Files\\Mozilla Firefox\\fonts\\*.ttf";
        let mut m = testing::Brokered::new(&ctx, user.clone(), &[], &[FIREFOX]);
        assert_eq!(api(&ctx, &mut m, "KERNEL32.dll", "FindFirstFileA", &[pattern], &[0x3000]), (u32::MAX, 5));
        let mut m = testing::Brokered::new(&ctx, user, &["NtOpenFile"], &[FIREFOX]);
        let (search, _) = api(&ctx, &mut m, "KERNEL32.dll", "FindFirstFileA", &[pattern], &[0x3000]);
        assert_ne!(search, u32::MAX);
        assert_eq!(crate::win32::read_cstr(&mut m, 0x3000 + 44), b"TwemojiMozilla.ttf");
        assert_eq!(m.calls, [("NtOpenFile".to_string(), "\\??\\C:\\Program Files\\Mozilla Firefox\\fonts".to_string())]);
        // Elsewhere: refused by the policy.
        assert_eq!(api(&ctx, &mut m, "KERNEL32.dll", "FindFirstFileA", &["C:\\Users\\U\\*"], &[0x3000]), (u32::MAX, 5));
    }

    #[test]
    fn registry_keys_a_sandbox_refuses_are_asked_of_its_broker() {
        // #68: RegOpenKeyEx of a key its token refuses goes through the
        // broker's interception of NtOpenKeyEx; the key the broker opens
        // is read through its handle, not written.
        let (_drive, ctx, user) = sandboxed_drive("ntfile-broker-keys");
        let lockdown = ctx.shared.borrow().token.clone();
        // An administrator registers a class.
        let mut admin = user.clone();
        admin.user.admin = true;
        admin.elevated = true;
        ctx.shared.borrow_mut().token = admin;
        let mut m = testing::Brokered::new(&ctx, user.clone(), &[], &[]);
        const HKLM: u32 = 0x8000_0002;
        const OUT: u32 = 0x3000;
        let clsid = "SOFTWARE\\Classes\\CLSID\\{5d2d43f1-0001-4c1e-9b39-c0d8e4f1a2b3}";
        let _ = m.write_bytes(0x1000, &[clsid.as_bytes(), &[0]].concat());
        let made = crate::win32::dispatch_with_memory(&ctx, &mut m, "ADVAPI32.dll", &ImportName::ByName("RegCreateKeyExA".into()), &[HKLM, 0x1000, 0, 0, 0, 0xF003F, 0, OUT, 0], 0).unwrap().value;
        assert_eq!(made, 0);
        let key = m.read_u32(OUT).unwrap();
        let _ = m.write_bytes(0x2000, b"InprocServer32\0");
        let _ = m.write_bytes(0x1400, b"C:\\mf.dll\0");
        let set = crate::win32::dispatch_with_memory(&ctx, &mut m, "ADVAPI32.dll", &ImportName::ByName("RegSetValueExA".into()), &[key, 0x2000, 0, 1, 0x1400, 10], 0).unwrap().value;
        assert_eq!(set, 0);
        ctx.shared.borrow_mut().token = lockdown;

        let open = |m: &mut testing::Brokered, path: &str| {
            let _ = m.write_bytes(0x1000, &[path.as_bytes(), &[0]].concat());
            let _ = m.write_u64(OUT, 0);
            // KEY_READ.
            let status = crate::win32::dispatch_with_memory(&ctx, m, "ADVAPI32.dll", &ImportName::ByName("RegOpenKeyExA".into()), &[HKLM, 0x1000, 0, 0x2_0019, OUT], 0).unwrap().value;
            (status, m.read_u32(OUT).unwrap())
        };
        // No interception: refused.
        let mut m = testing::Brokered::new(&ctx, user.clone(), &[], &["\\registry\\machine\\software\\classes\\clsid\\"]);
        assert_eq!(open(&mut m, clsid).0, 5);
        let mut m = testing::Brokered::new(&ctx, user, &["NtOpenKeyEx"], &["\\registry\\machine\\software\\classes\\clsid\\"]);
        let (status, key) = open(&mut m, clsid);
        assert_eq!(status, 0);
        assert_eq!(m.calls, [("NtOpenKeyEx".to_string(), format!("\\REGISTRY\\MACHINE\\{clsid}"))]);
        // Read through the handle; KEY_READ does not write.
        let _ = m.write_bytes(0x2000, b"InprocServer32\0");
        let _ = m.write_bytes(0x1400, b"C:\\mf.dll\0");
        let _ = m.write_u32(0x3100, 0x100);
        let query = crate::win32::dispatch_with_memory(&ctx, &mut m, "ADVAPI32.dll", &ImportName::ByName("RegQueryValueExA".into()), &[key, 0x2000, 0, 0, 0x3200, 0x3100], 0).unwrap().value;
        assert_eq!(query, 0);
        assert_eq!(crate::win32::read_cstr(&mut m, 0x3200), b"C:\\mf.dll");
        let set = crate::win32::dispatch_with_memory(&ctx, &mut m, "ADVAPI32.dll", &ImportName::ByName("RegSetValueExA".into()), &[key, 0x2000, 0, 1, 0x1400, 10], 0).unwrap().value;
        assert_eq!(set, 5);
        // Outside the policy: refused.
        assert_eq!(open(&mut m, "SOFTWARE\\Microsoft").0, 5);
        assert_eq!(m.calls.len(), 2);
        // Closed, the handle's grant goes with it.
        assert_eq!(crate::win32::dispatch_with_memory(&ctx, &mut m, "ADVAPI32.dll", &ImportName::ByName("RegCloseKey".into()), &[key], 0).unwrap().value, 0);
        assert_eq!(crate::win32::registry::granted(key), None);
    }

    #[test]
    fn nt_create_file_makes_a_file_with_its_object_attributes_descriptor() {
        // #452: OBJECT_ATTRIBUTES.SecurityDescriptor is what NtCreateFile
        // makes a new file with, as CreateFile's SECURITY_ATTRIBUTES: its
        // DACL (nothing inherited) and its label; without one the file
        // inherits.
        use crate::win32::security::{descriptor, object_acl};
        let _drive = crate::win32::crt::TestDir::drive("nt-create-descriptor-452");
        let (ctx, mut m) = crate::win32::nt6::testing::x64();
        let create = |m: &mut crate::win32::nt6::testing::Sparse, name: &str, descriptor: u64| {
            let units: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
            m.write_bytes(0x2100, &units).unwrap();
            m.write_bytes(0x2000, &[(units.len() as u16).to_le_bytes(), (units.len() as u16 + 2).to_le_bytes()].concat()).unwrap();
            m.write_u64(0x2008, 0x2100).unwrap();
            // OBJECT_ATTRIBUTES: length, root, name, OBJ_CASE_INSENSITIVE,
            // descriptor, quality of service.
            m.write_u32(0x2040, 48).unwrap();
            for (at, value) in [(0x2048, 0), (0x2050, 0x2000), (0x2058, 0x40), (0x2060, descriptor), (0x2068, 0)] {
                m.write_u64(at, value).unwrap();
            }
            // GENERIC_READ|GENERIC_WRITE|SYNCHRONIZE, FILE_CREATE,
            // FILE_SYNCHRONOUS_IO_NONALERT.
            super::call(&ctx, m, "NtCreateFile", &[0x3000, 0xC010_0000, 0x2040, 0x3010, 0, 0x80, 0, 2, 0x20, 0, 0]).unwrap().wide.unwrap() as u32
        };
        m.write_bytes(0x2400, &descriptor::from_sddl("D:P(A;;FA;;;SY)(A;;FA;;;BA)S:(ML;;NW;;;LW)").unwrap()).unwrap();
        assert_eq!(create(&mut m, "\\??\\C:\\Otw452Nt.txt", 0x2400), 0);
        let made = object_acl::file("C:\\Otw452Nt.txt").unwrap();
        let dacl = object_acl::dacl(&made).unwrap().unwrap();
        assert_eq!(crate::win32::security::acl::parse(&dacl).unwrap().len(), 2);
        assert!(object_acl::protected(&made) && object_acl::shown_protected(&made));
        assert_eq!(object_acl::label(&made).map(|l| l.rid), Some(0x1000));
        assert_eq!(create(&mut m, "\\??\\C:\\Otw452Plain.txt", 0), 0);
        assert_eq!(object_acl::dacl(&object_acl::file("C:\\Otw452Plain.txt").unwrap()), None);
        object_acl::forget_tree(&made);
    }

    #[test]
    fn object_attributes_have_the_processs_pointer_width() {
        let wide = object_attributes(true, 0x1000, 0x1080, 10);
        assert_eq!(&wide[0..4], &[10, 0, 12, 0]);
        assert_eq!(u64::from_le_bytes(wide[8..16].try_into().unwrap()), 0x1080);
        assert_eq!(u32::from_le_bytes(wide[0x10..0x14].try_into().unwrap()), 48);
        assert_eq!(u64::from_le_bytes(wide[0x20..0x28].try_into().unwrap()), 0x1000);
        let narrow = object_attributes(false, 0x1000, 0x1080, 10);
        assert_eq!(&narrow[0..8], &[10, 0, 12, 0, 0x80, 0x10, 0, 0]);
        assert_eq!(u32::from_le_bytes(narrow[0x10..0x14].try_into().unwrap()), 24);
        assert_eq!(u32::from_le_bytes(narrow[0x18..0x1C].try_into().unwrap()), 0x1000);
        assert_eq!(u32::from_le_bytes(narrow[0x1C..0x20].try_into().unwrap()), 0x40);
    }
}

/// A sandboxed process and its broker, for tests: the process's NTDLL
/// stubs, some patched as Chromium's broker patches them, and the broker
/// behind them, deciding by a policy of name prefixes as Chromium's
/// policy rules do.
#[cfg(any(test, feature = "testing"))]
pub mod testing {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;
    use crate::kernel::memory::NTDLL_HANDLE;
    use crate::win32::nt6::testing::Sparse;
    use crate::win32::security::{token, Sid, Token};

    pub const SERVICES: &[&str] = &[
        "NtClose", "NtCreateFile", "NtOpenFile", "NtQueryAttributesFile", "NtQueryFullAttributesFile", "NtSetInformationFile",
        "NtOpenKey", "NtOpenKeyEx", "NtCreateKey",
    ];

    /// The user, and the token Firefox's sandbox (content, level 8 and
    /// up) leaves its content process with: every group deny-only, the
    /// NULL SID (and a random one) restricting, untrusted integrity.
    pub fn user_and_lockdown() -> (Token, Token) {
        let user = Token::user("U", Sid::new(5, &[21, 1, 2, 3, 1000]), false, "C:\\Users\\U", false);
        let groups: Vec<Sid> = user.groups().into_iter().map(|(sid, _)| sid).filter(|sid| sid.authority != 16).collect();
        let mut lockdown = user.restricted(&groups, true, &[Sid::new(0, &[0]), Sid::new(5, &[21, 9, 9, 9, 4242])]);
        assert!(lockdown.set_integrity(token::UNTRUSTED));
        (user, lockdown)
    }

    /// A 64-bit sandboxed process whose broker intercepts `patched`.
    pub struct Brokered {
        pub memory: Sparse,
        ctx: ApiContext,
        /// The token the broker opens things with (the user's).
        user: Token,
        /// What the broker's policy allows: native names beginning so
        /// (case ignored).
        allows: Vec<String>,
        /// Each call that reached an interception: the function and the
        /// name it asked about.
        pub calls: Vec<(String, String)>,
    }

    impl Brokered {
        pub fn new(ctx: &ApiContext, user: Token, patched: &[&str], allows: &[&str]) -> Self {
            ctx.shared.borrow_mut().nt.services = SERVICES.to_vec();
            let mut memory = Sparse::new(8);
            for (index, name) in SERVICES.iter().enumerate() {
                let stub = NTDLL_HANDLE + 0x8000 + index as u32 * 32;
                let code = if patched.contains(name) { vec![0x48, 0xB8, 1, 2, 3, 4] } else { crate::win32::nt::export_stub(name, index as u32, 0x1000) };
                let _ = memory.write_bytes(stub, &code);
            }
            Self { memory, ctx: ctx.clone(), user, allows: allows.iter().map(|a| a.to_ascii_lowercase()).collect(), calls: Vec::new() }
        }

        /// `name`'s original (OTW's system service), as the process with
        /// its token (`as_broker`: as the broker, with the user's).
        fn original(&mut self, name: &str, args: &[u64], as_broker: bool) -> u32 {
            let ctx = self.ctx.clone();
            let mine = ctx.shared.borrow().token.clone();
            if as_broker {
                ctx.shared.borrow_mut().token = self.user.clone();
            }
            let outer = std::mem::replace(&mut ctx.shared.borrow_mut().nt.in_service, true);
            let outcome = super::call(&ctx, self, name, args).or_else(|| crate::win32::ntnative::call(&ctx, self, name, args));
            ctx.shared.borrow_mut().nt.in_service = outer;
            ctx.shared.borrow_mut().token = mine;
            outcome.and_then(|o| o.wide).unwrap_or(u64::from(STATUS_INVALID_PARAMETER)) as u32
        }
    }

    impl GuestMemory for Brokered {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        /// An interception, as Chromium's: the original first; refused,
        /// the broker, which does it itself if its policy allows the name
        /// and gives the process what it opened.
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            let index = (func as u32).checked_sub(NTDLL_HANDLE + 0x8000)? / 32;
            let name = *SERVICES.get(index as usize)?;
            let named = match name {
                "NtQueryAttributesFile" | "NtQueryFullAttributesFile" => object_name(self, args[0]),
                "NtSetInformationFile" => {
                    let length = self.read_u32(args[2] as u32 + 16).unwrap_or(0) as usize;
                    let units: Vec<u16> = self.read_bytes(args[2] as u32 + 20, length)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                    Some(String::from_utf16_lossy(&units))
                }
                _ => object_name(self, args[2]),
            }
            .unwrap_or_default();
            self.calls.push((name.to_string(), named.clone()));
            let status = self.original(name, args, false);
            if status != STATUS_ACCESS_DENIED {
                return Some(u64::from(status));
            }
            let lower = named.to_ascii_lowercase();
            if !self.allows.iter().any(|allowed| lower.starts_with(allowed.as_str())) {
                return Some(u64::from(STATUS_ACCESS_DENIED));
            }
            let status = self.original(name, args, true);
            if status == 0 && matches!(name, "NtOpenKey" | "NtOpenKeyEx" | "NtCreateKey") {
                // The broker's key, duplicated into the process (and its
                // own closed), as Chromium's broker hands it over.
                let key = self.read_ptr(args[0] as u32).unwrap_or(0) as u32;
                let copy = crate::win32::registry::duplicate_key(key)?;
                crate::win32::registry::close_key(key);
                let _ = self.write_ptr(args[0] as u32, u64::from(copy));
            }
            Some(u64::from(status))
        }
    }
}
