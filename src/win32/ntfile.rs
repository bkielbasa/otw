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
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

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
        "UnmapViewOfFile2" => 3,
        "NtDuplicateObject" => 7,
        "NtSignalAndWaitForSingleObject" | "SignalObjectAndWait" => 4,
        _ => return None,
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
        123 => STATUS_OBJECT_NAME_INVALID,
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
            return Some(rest.to_string());
        }
    }
    if native.len() > 18 && native[..18].eq_ignore_ascii_case("\\Device\\NamedPipe\\") {
        return Some(format!("\\\\.\\pipe\\{}", &native[18..]));
    }
    if native.starts_with('\\') {
        return None;
    }
    Some(native.to_string())
}

/// OBJECT_ATTRIBUTES' name, as a native path (a relative name with a root
/// directory handle is not supported).
fn object_name(memory: &mut dyn GuestMemory, attributes: u32) -> Option<String> {
    let ptr = memory.ptr_size();
    if attributes == 0 {
        return None;
    }
    let root = memory.read_ptr(attributes + ptr).unwrap_or(0);
    let name = memory.read_ptr(attributes + 2 * ptr).unwrap_or(0) as u32;
    if root != 0 || name == 0 {
        return None;
    }
    let length = memory.read_bytes(name, 2).map(|b| u16::from_le_bytes([b[0], b[1]]))?;
    let buffer = memory.read_ptr(name + ptr)? as u32;
    let bytes = memory.read_bytes(buffer, length as usize)?;
    let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    Some(String::from_utf16_lossy(&units))
}

fn win32<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, name: &str, args: &[u32]) -> u32 {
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

fn write_io_status(memory: &mut dyn GuestMemory, at: u32, status: u32, information: u64) {
    if at != 0 {
        let ptr = memory.ptr_size();
        let _ = memory.write_ptr(at, u64::from(status));
        let _ = memory.write_ptr(at + ptr, information);
    }
}

const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
const STATUS_NOT_MAPPED_VIEW: u32 = 0xC000_0019;

/// The process a view is mapped in or unmapped from: None for the
/// caller's own (the current-process pseudo handle, or a handle to
/// itself), else the other process's id; STATUS_INVALID_HANDLE for a
/// handle that names no process.
fn view_process(ctx: &ApiContext, handle: u32) -> Result<Option<u32>, u32> {
    if handle == u32::MAX {
        return Ok(None);
    }
    let me = ctx.shared.borrow().pid;
    match crate::win32::sync::process_id(ctx, handle) {
        Some(pid) if pid == me => Ok(None),
        Some(pid) => Ok(Some(pid)),
        None => Err(STATUS_INVALID_HANDLE),
    }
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
    let view = kernel(ctx, memory, "MapViewOfFileEx", &args);
    if view == 0 {
        let error = ctx.shared.borrow().last_error;
        return Err(if error == 0 { 87 } else { error });
    }
    if size != 0 {
        return Ok((u64::from(view), (size + 0xFFF) & !0xFFF));
    }
    // The rest of the section, in whole pages: a section processes share
    // knows its size.
    let me = ctx.shared.borrow().pid;
    let shared = crate::win32::kobj::with(|k| match k.get(me, section) {
        Some(crate::win32::kobj::Object::Section { size, .. } | crate::win32::kobj::Object::ReservedSection { size, .. }) => Some(*size),
        _ => None,
    });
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

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let done = |status: u32| Some(ApiOutcome::wide(u64::from(status), count));
    match name {
        // (&handle, access, attributes, &io status, allocation size, file
        // attributes, share, disposition, options, EA, EA length) and
        // NtOpenFile (&handle, access, attributes, &io status, share,
        // options): CreateFile.
        "NtCreateFile" | "NtOpenFile" => {
            let (file_attributes, share, disposition, options) =
                if name == "NtCreateFile" { (p(5), p(6), p(7), p(8)) } else { (0x80, p(4), 1, p(5)) };
            let Some(native) = object_name(memory, p(2)) else {
                return done(STATUS_OBJECT_NAME_INVALID);
            };
            let Some(path) = win32_path(&native) else {
                return done(STATUS_OBJECT_PATH_NOT_FOUND);
            };
            let Some(creation) = win32_disposition(disposition) else {
                return done(STATUS_INVALID_PARAMETER);
            };
            // A directory opens with FILE_FLAG_BACKUP_SEMANTICS.
            let flags = file_attributes | if options & FILE_DIRECTORY_FILE != 0 { 0x0200_0000 } else { 0 };
            let Some(text) = wide_copy(ctx, memory, &path) else {
                return done(STATUS_INVALID_PARAMETER);
            };
            let handle = win32(ctx, memory, "CreateFileW", &[text, p(1), share, 0, creation, flags, 0]);
            free(ctx, text);
            if std::env::var_os("OTW_TRACE_ACCESS").is_some() {
                let (pid, error) = (ctx.shared.borrow().pid, ctx.shared.borrow().last_error);
                eprintln!("[access] process {pid:#x}: {name} {native} access {:#x} disposition {disposition}: handle {handle:#x}, error {error}", p(1));
            }
            if handle == u32::MAX {
                let status = status_of(ctx.shared.borrow().last_error);
                write_io_status(memory, p(3), status, 0);
                return done(status);
            }
            let _ = memory.write_ptr(p(0), u64::from(handle));
            // OBJ_INHERIT (2) in OBJECT_ATTRIBUTES.Attributes: inheritable
            // (#298).
            let attributes_at = if memory.ptr_size() == 8 { 0x18 } else { 0xC };
            if memory.read_u32(p(2) + attributes_at).unwrap_or(0) & 2 != 0 {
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
            write_io_status(memory, p(3), 0, information);
            done(0)
        }
        // (attributes, FILE_BASIC_INFORMATION or FILE_NETWORK_OPEN_INFORMATION):
        // GetFileAttributesEx.
        "NtQueryAttributesFile" | "NtQueryFullAttributesFile" => {
            let Some(native) = object_name(memory, p(0)) else {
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
            let _ = memory.write_bytes(p(1), &out);
            done(0)
        }
        // (section, process, &base, zero bits, commit size, &offset, &view
        // size, inherit, allocation type, protection): MapViewOfFile, in
        // this process (a sandbox's target maps its IPC memory so) or in
        // another (Firefox's launcher shares its trampolines with the
        // browser process it starts so, #208).
        "NtMapViewOfSection" => {
            let target = match view_process(ctx, p(1)) {
                Ok(target) => target,
                Err(status) => return done(status),
            };
            let offset = if p(5) != 0 { memory.read_u64(p(5)).unwrap_or(0) } else { 0 };
            let size = if p(6) != 0 { memory.read_ptr(p(6)).unwrap_or(0) } else { 0 };
            let wanted = memory.read_ptr(p(2)).unwrap_or(0);
            let mapped = match target {
                None => map_here(ctx, memory, p(0), p(9), offset, size, wanted),
                Some(pid) => crate::win32::remote::map_view(ctx, p(0), pid, p(9), offset, size, wanted),
            };
            match mapped {
                Ok((view, length)) => {
                    let _ = memory.write_ptr(p(2), view);
                    if p(6) != 0 {
                        // The view's size, in whole pages (the rest of the section for 0).
                        let _ = memory.write_ptr(p(6), length);
                    }
                    done(0)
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
                Some(pid) => crate::win32::remote::unmap_view(pid, arg(1)),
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
            let target = match view_process(ctx, p(1)) {
                Ok(target) => target,
                Err(_) => return fail(6), // ERROR_INVALID_HANDLE
            };
            let mapped = match target {
                None => map_here(ctx, memory, p(0), p(6), arg(2), arg(4), arg(3)),
                Some(pid) => crate::win32::remote::map_view(ctx, p(0), pid, p(6), arg(2), arg(4), arg(3)),
            };
            match mapped {
                Ok((view, _)) => {
                    ctx.shared.borrow_mut().last_error = 0;
                    Some(ApiOutcome::wide(view, count))
                }
                Err(error) => fail(error),
            }
        }
        // (process, base, flags): BOOL.
        "UnmapViewOfFile2" => {
            let unmapped = match view_process(ctx, p(0)) {
                Ok(None) => unmap_here(ctx, memory, p(1)),
                Ok(Some(pid)) => crate::win32::remote::unmap_view(pid, arg(1)),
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
            let target = if p(3) != 0 { p(3) } else { ctx.shared.borrow_mut().heap.alloc(8).unwrap_or(0) };
            let inherit = u32::from(p(5) & 2 != 0);
            let duplicated = kernel(ctx, memory, "DuplicateHandle", &[p(0), p(1), p(2), target, p(4), inherit, p(6)]) != 0;
            if p(3) == 0 {
                free(ctx, target);
            }
            done(if duplicated { 0 } else { 0xC000_0008 }) // STATUS_INVALID_HANDLE
        }
        // (to signal, to wait for, alertable, &timeout in 100 ns, negative
        // for relative): SignalObjectAndWait.
        "NtSignalAndWaitForSingleObject" => {
            let milliseconds = if p(3) == 0 {
                u32::MAX
            } else {
                let timeout = memory.read_u64(p(3)).unwrap_or(0) as i64;
                if timeout < 0 { ((-timeout) / 10_000).min(u32::MAX as i64 - 1) as u32 } else { 0 }
            };
            let result = signal_and_wait(ctx, memory, p(0), p(1), milliseconds);
            done(if result == u32::MAX { 0xC000_0008 } else { result })
        }
        // (to signal, to wait for, milliseconds, alertable): the object
        // signalled (an event, a mutex released, a semaphore released
        // once), then the wait.
        "SignalObjectAndWait" => {
            let result = signal_and_wait(ctx, memory, p(0), p(1), p(2));
            Some(ApiOutcome::wide(u64::from(result), count))
        }
        _ => None,
    }
}

/// SignalObjectAndWait's work: WAIT_OBJECT_0, WAIT_TIMEOUT or WAIT_FAILED.
///
/// A thread that comes off the CPU in the wait makes the call again when
/// it next runs: that call only waits (signalled twice, a semaphore got an
/// extra count, and an auto-reset event a waiter had taken was set again:
/// a second "ping" to a sandbox broker, #127).
fn signal_and_wait(ctx: &ApiContext, memory: &mut dyn GuestMemory, signal: u32, wait: u32, milliseconds: u32) -> u32 {
    use crate::win32::sync;
    let thread = memory.current_thread();
    let call = [signal, wait, milliseconds];
    if sync::made_again(ctx, thread, "SignalObjectAndWait", &call).is_none() {
        // By the object's kind (SetEvent answers TRUE for any handle that
        // is not an event: tried first, it left mutexes and semaphores
        // as they were).
        // (One shared with other processes too, #291.)
        let signalled = match sync::object_kind(ctx, signal) {
            Some(sync::ObjectKind::Mutex) => win32(ctx, memory, "ReleaseMutex", &[signal]),
            Some(sync::ObjectKind::Semaphore) => win32(ctx, memory, "ReleaseSemaphore", &[signal, 1, 0]),
            _ => kernel(ctx, memory, "SetEvent", &[signal]),
        } != 0;
        if !signalled {
            // (ReleaseMutex of a mutex the thread does not own, or a
            // semaphore at its maximum, set their own errors.)
            return u32::MAX;
        }
    }
    let result = win32(ctx, memory, "WaitForSingleObject", &[wait, milliseconds]);
    if ctx.shared.borrow().sync.waits_for_thread(thread) {
        sync::came_off_in(ctx, thread, "SignalObjectAndWait", &call, 0);
    }
    result
}

/// Where NTDLL's stub for `name` is, if NTDLL has it: 32 bytes each in a
/// 64-bit process, 16 in a 32-bit one (`nt::STUB_SIZE32`).
fn stub_of(ctx: &ApiContext, name: &str, wide: bool) -> Option<u32> {
    let index = ctx.shared.borrow().nt.services.iter().position(|&n| n == name)? as u32;
    let size = if wide { 32 } else { crate::win32::nt::STUB_SIZE32 };
    Some(crate::kernel::memory::NTDLL_HANDLE + 0x8000 + index * size)
}

/// Whether the process's NTDLL stub for `name` was patched (a sandbox's
/// broker intercepts it): its code is no longer OTW's. A 64-bit stub
/// begins `mov r10, rcx; mov eax`. A 32-bit one (#360) is `mov eax,
/// index; mov edx, Wow64SystemServiceCall; call edx`, and Chromium's
/// 32-bit interception keeps its `mov eax, index` and `mov edx`: it puts
/// its own thunk in EDX and jumps (`jmp edx`), so the stub is OTW's only
/// while EDX is still the service call and the call a `call edx`.
pub fn intercepted<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, name: &str) -> Option<u32> {
    let wide = memory.ptr_size() == 8;
    let stub = stub_of(ctx, name, wide)?;
    if wide {
        let code = memory.read_bytes(stub, 4)?;
        return (code != [0x4C, 0x8B, 0xD1, 0xB8]).then_some(stub);
    }
    let code = memory.read_bytes(stub, 12)?;
    let service_call = crate::kernel::memory::NTDLL_HANDLE + crate::win32::nt::SERVICE_CALL32;
    let ours = code[5] == 0xBA && code[6..10] == service_call.to_le_bytes() && code[10..12] == [0xFF, 0xD2];
    (!ours).then_some(stub)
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

/// CreateFile of a file the process may not open itself, in a sandboxed
/// process whose NtCreateFile its broker intercepts: what Windows'
/// CreateFile would do, call NtCreateFile (the interception, which asks
/// the broker). The handle, or `None` (then CreateFile fails as it
/// would have, access denied).
pub fn brokered_open<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, path: &str, access: u32, share: u32, disposition: u32, flags: u32) -> Option<u32> {
    if ctx.shared.borrow().nt.in_service {
        return None;
    }
    let wide = memory.ptr_size() == 8;
    let stub = intercepted(ctx, memory, "NtCreateFile")?;
    let absolute = String::from_utf8_lossy(&crate::win32::crt::absolute(ctx, path.as_bytes())).into_owned();
    let native = if absolute.starts_with("\\\\.\\") || absolute.starts_with("\\\\?\\") {
        format!("\\??\\{}", &absolute[4..])
    } else if let Some(unc) = absolute.strip_prefix("\\\\") {
        format!("\\??\\UNC\\{unc}")
    } else {
        format!("\\??\\{absolute}")
    };
    let units: Vec<u16> = native.encode_utf16().collect();
    // The name, its UNICODE_STRING, OBJECT_ATTRIBUTES, the IO status and
    // the handle, in one block.
    let block = ctx.shared.borrow_mut().heap.alloc(0x80 + units.len() as u32 * 2 + 2)?;
    let text = block + 0x80;
    let bytes: Vec<u8> = units.iter().chain([&0]).flat_map(|u| u.to_le_bytes()).collect();
    let head = object_attributes(wide, block, text, (units.len() * 2) as u16);
    memory.write_bytes(block, &head)?;
    memory.write_bytes(text, &bytes)?;
    let (attributes, io_status, handle) = (block + 0x10, block + 0x40, block + 0x50);
    // As KERNEL32 asks: SYNCHRONIZE and FILE_READ_ATTRIBUTES too,
    // synchronous, not a directory unless asked for one.
    let directory = flags & 0x0200_0000 != 0;
    let options: u32 = 0x20 | if directory { 0 } else { 0x40 };
    let args = [
        u64::from(handle),
        u64::from(access | 0x10_0000 | 0x80),
        u64::from(attributes),
        u64::from(io_status),
        0,
        u64::from(flags & 0xFFFF),
        u64::from(share),
        u64::from(nt_disposition(disposition)),
        u64::from(options),
        0,
        0,
    ];
    let status = memory.call_guest_at(u64::from(stub), &args).unwrap_or(u64::from(STATUS_ACCESS_DENIED)) as u32;
    let opened = memory.read_ptr(handle).unwrap_or(0) as u32;
    free(ctx, block);
    if std::env::var_os("OTW_TRACE_ACCESS").is_some() {
        eprintln!("[access] {native} through the broker: status {status:#x}, handle {opened:#x}");
    }
    (status == 0 && opened != 0).then_some(opened)
}

#[cfg(test)]
mod tests {
    use super::*;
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
