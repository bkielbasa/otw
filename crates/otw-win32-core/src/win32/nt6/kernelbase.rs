//! KERNEL32's, ADVAPI32's and NTDLL's functions VS Code's copilot-runtime
//! addon imports (#2152), as measured on Windows
//! (`scripts/windows-oracle/fib2152.c`, run 51783810050, Server 2025 and
//! 2022, x64 and x86; `testdata/fib2152-windows.txt`):
//!
//! - ReOpenFile opens the file a handle names again (CreateFile's sharing
//!   against the handles open, the file pointer at 0); flags with a file
//!   attribute or the security bits (SECURITY_SQOS_PRESENT):
//!   ERROR_INVALID_PARAMETER; NULL: ERROR_BAD_PATHNAME; a folder:
//!   ERROR_ACCESS_DENIED; a pipe end: ERROR_PIPE_BUSY; any other handle:
//!   ERROR_INVALID_HANDLE;
//! - GetBinaryTypeW looks at the file: a PE program is SCS_32BIT_BINARY
//!   (0) or SCS_64BIT_BINARY (6) by its machine, a PE DLL
//!   ERROR_BAD_EXE_FORMAT; any other MZ file, and a file named .exe or
//!   .com, SCS_DOS_BINARY (1); a .pif SCS_PIF_BINARY (3); an empty file
//!   or anything else ERROR_BAD_EXE_FORMAT; CreateFile's errors for what
//!   cannot be opened (a folder: ERROR_ACCESS_DENIED);
//! - HeapValidate: TRUE for the heap or one of its blocks, FALSE for an
//!   address inside a block or one freed, the last error left as it was;
//!   HeapCompact: the largest free block, the last error left as it was
//!   (OTW's heaps are one heap: each answers for all);
//! - SetSecurityDescriptorControl sets the bits of `mask` (to `bits`):
//!   only SE_DACL_UNTRUSTED to SE_SACL_PROTECTED (0x40-0x2000) may be,
//!   and `bits` only within `mask`, else ERROR_INVALID_PARAMETER; the
//!   descriptor's revision is not looked at;
//! - RtlDllShutdownInProgress: TRUE while the DLLs are told of the
//!   process's end (`dll_notices`, #2620); RtlAcquirePebLock and
//!   RtlReleasePebLock enter and leave the critical section the PEB's
//!   FastPebLock points to (made, unowned, the first time);
//! - NtTerminateProcess: another process ends with the code
//!   (STATUS_SUCCESS; STATUS_PROCESS_IS_TERMINATING once it has ended),
//!   NULL ends the calling process's other threads with it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{fail, set_error, win32};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_BAD_PATHNAME: u32 = 161;
const ERROR_BAD_EXE_FORMAT: u32 = 193;
const ERROR_PIPE_BUSY: u32 = 231;

const STATUS_SUCCESS: u64 = 0;
const STATUS_INVALID_HANDLE: u64 = 0xC000_0008;
const STATUS_ACCESS_DENIED: u64 = 0xC000_0022;
const STATUS_PROCESS_IS_TERMINATING: u64 = 0xC000_010A;
const STATUS_OBJECT_TYPE_MISMATCH: u64 = 0xC000_0024;

const INVALID_HANDLE_VALUE: u64 = u32::MAX as u64;

/// GetBinaryType's answers.
pub const SCS_32BIT_BINARY: u32 = 0;
pub const SCS_DOS_BINARY: u32 = 1;
pub const SCS_PIF_BINARY: u32 = 3;
pub const SCS_64BIT_BINARY: u32 = 6;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "RtlDllShutdownInProgress" | "RtlAcquirePebLock" | "RtlReleasePebLock" => 0,
        "GetBinaryTypeW" | "HeapCompact" | "NtTerminateProcess" | "ZwTerminateProcess" => 2,
        "HeapValidate" | "SetSecurityDescriptorControl" => 3,
        "ReOpenFile" => 4,
        "VirtualAlloc2FromApp" | "NtAllocateVirtualMemoryEx" | "ZwAllocateVirtualMemoryEx" => 7,
        _ => return crate::win32::ipc::ntpipe::arg_count(name),
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    Some(match name {
        "ReOpenFile" => reopen(ctx, memory, arg(0) as u32, arg(1) as u32, arg(2) as u32, arg(3) as u32),
        "GetBinaryTypeW" => match binary_type(ctx, memory, arg(0)) {
            Ok(kind) => {
                let _ = memory.write_u32_at(arg(1), kind);
                1
            }
            Err(error) => fail(ctx, error),
        },
        // (heap, flags, block): the heap whole, or one of its blocks.
        "HeapValidate" => {
            if arg(0) == 0 {
                return Some(0);
            }
            let block = arg(2);
            u64::from(block == 0 || u32::try_from(block).ok().and_then(|block| crate::win32::crt_pool::size_of(ctx, memory, block)).is_some())
        }
        "HeapCompact" => {
            if arg(0) == 0 {
                return Some(0);
            }
            u64::from(ctx.shared.borrow().heap.largest_free())
        }
        "SetSecurityDescriptorControl" => match set_control(memory, arg(0), arg(1) as u16, arg(2) as u16) {
            Ok(()) => 1,
            Err(error) => fail(ctx, error),
        },
        "RtlDllShutdownInProgress" => crate::win32::dll_notices::shutting_down(ctx).is_some().into(),
        "RtlAcquirePebLock" | "RtlReleasePebLock" => {
            if let Some(lock) = peb_lock(ctx, memory) {
                let section = if name == "RtlAcquirePebLock" { "EnterCriticalSection" } else { "LeaveCriticalSection" };
                let error = ctx.shared.borrow().last_error;
                win32(ctx, memory, "KERNEL32.dll", section, &[lock]);
                set_error(ctx, error);
            }
            0
        }
        "NtTerminateProcess" | "ZwTerminateProcess" => terminate(ctx, memory, arg(0), arg(1) as u32),
        // VirtualAlloc2 for an app: no executable pages.
        "VirtualAlloc2FromApp" => {
            if arg(4) as u32 & PAGE_EXECUTE_ANY != 0 {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            super::alloc2::virtual_alloc2(ctx, memory, a)
        }
        "NtAllocateVirtualMemoryEx" | "ZwAllocateVirtualMemoryEx" => allocate_ex(ctx, memory, a),
        // `ipc::ntpipe`: CreateNamedPipeW's pipe.
        "NtCreateNamedPipeFile" | "ZwCreateNamedPipeFile" => u64::from(crate::win32::ipc::ntpipe::create(ctx, memory, a)),
        _ => return None,
    })
}

// ── VirtualAlloc2FromApp, NtAllocateVirtualMemoryEx ──────────────────

/// PAGE_EXECUTE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE,
/// PAGE_EXECUTE_WRITECOPY.
const PAGE_EXECUTE_ANY: u32 = 0xF0;

const STATUS_INVALID_PARAMETER: u64 = 0xC000_000D;
const STATUS_NO_MEMORY: u64 = 0xC000_0017;
const STATUS_CONFLICTING_ADDRESSES: u64 = 0xC000_0018;
const STATUS_INVALID_PAGE_PROTECTION: u64 = 0xC000_0045;
const STATUS_NOT_SUPPORTED: u64 = 0xC000_00BB;

/// The allocation types NtAllocateVirtualMemory knows: MEM_COMMIT,
/// MEM_RESERVE, MEM_REPLACE_PLACEHOLDER, MEM_RESERVE_PLACEHOLDER,
/// MEM_RESET, MEM_TOP_DOWN, MEM_WRITE_WATCH, MEM_PHYSICAL, MEM_RESET_UNDO,
/// MEM_LARGE_PAGES.
const MEM_TYPES: u32 = 0x1000 | 0x2000 | 0x4000 | 0x4_0000 | 0x8_0000 | 0x10_0000 | 0x20_0000 | 0x40_0000 | 0x100_0000 | 0x2000_0000;

/// NtAllocateVirtualMemoryEx(process, &base, &size, type, protection,
/// parameters, count): VirtualAlloc2's, its answer as an NTSTATUS and the
/// base and size written back (the size whole pages).
fn allocate_ex(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let (process, base_at, size_at, kind, protect, parameters, count) = (arg(0), arg(1), arg(2), arg(3) as u32, arg(4) as u32, arg(5), arg(6) as u32);
    let size = memory.read_ptr_at(size_at).unwrap_or(0);
    if size == 0 || (parameters == 0) != (count == 0) || kind & !MEM_TYPES != 0 {
        return STATUS_INVALID_PARAMETER;
    }
    if protect == 0 {
        return STATUS_INVALID_PAGE_PROTECTION;
    }
    if process != 0 && super::own_process(ctx, process).is_none() {
        return STATUS_INVALID_HANDLE;
    }
    let base = memory.read_ptr_at(base_at).unwrap_or(0);
    let error = ctx.shared.borrow().last_error;
    let at = super::alloc2::virtual_alloc2(ctx, memory, &[process, base, size, u64::from(kind), u64::from(protect), parameters, u64::from(count)]);
    let failed = ctx.shared.borrow().last_error;
    set_error(ctx, error);
    if at == 0 {
        return match failed {
            ERROR_INVALID_HANDLE => STATUS_INVALID_HANDLE,
            ERROR_INVALID_PARAMETER => STATUS_INVALID_PARAMETER,
            487 => STATUS_CONFLICTING_ADDRESSES,
            50 => STATUS_NOT_SUPPORTED,
            _ => STATUS_NO_MEMORY,
        };
    }
    let _ = memory.write_ptr_at(base_at, at);
    let _ = memory.write_ptr_at(size_at, (size + 0xFFF) & !0xFFF);
    STATUS_SUCCESS
}

// ── ReOpenFile ───────────────────────────────────────────────────────

/// ReOpenFile's flags that may not be given: the file attributes and the
/// security quality-of-service bits.
const NOT_FLAGS: u32 = 0x001F_FFFF;
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;

fn reopen(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, access: u32, share: u32, flags: u32) -> u64 {
    if flags & NOT_FLAGS != 0 {
        set_error(ctx, ERROR_INVALID_PARAMETER);
        return INVALID_HANDLE_VALUE;
    }
    if handle == 0 {
        set_error(ctx, ERROR_BAD_PATHNAME);
        return INVALID_HANDLE_VALUE;
    }
    let path = ctx.shared.borrow().file_paths.get(&handle).cloned();
    let Some(path) = path else {
        let me = ctx.shared.borrow().pid;
        let pipe = crate::win32::kobj::with(|k| matches!(k.get(me, handle), Some(crate::win32::kobj::Object::PipeEnd { .. })));
        set_error(ctx, if pipe { ERROR_PIPE_BUSY } else { ERROR_INVALID_HANDLE });
        return INVALID_HANDLE_VALUE;
    };
    // A folder's handle is not opened again.
    let folder = crate::win32::crt::resolve(ctx, &path, crate::win32::security::FileOp::Read).is_ok_and(|host| host.is_dir());
    if folder {
        set_error(ctx, ERROR_ACCESS_DENIED);
        return INVALID_HANDLE_VALUE;
    }
    let Some(name) = low_copy(ctx, memory, &String::from_utf8_lossy(&path)) else {
        set_error(ctx, crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES);
        return INVALID_HANDLE_VALUE;
    };
    const OPEN_EXISTING: u32 = 3;
    let opened = win32(ctx, memory, "KERNEL32.dll", "CreateFileW", &[name, access, share, 0, OPEN_EXISTING, flags & !FILE_FLAG_BACKUP_SEMANTICS, 0]);
    ctx.shared.borrow_mut().heap.free(name);
    if opened == u32::MAX { INVALID_HANDLE_VALUE } else { u64::from(opened) }
}

/// `text` in UTF-16 with its terminator in the process's heap (below
/// 4 GiB).
fn low_copy(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &str) -> Option<u32> {
    let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let at = ctx.shared.borrow_mut().heap.alloc(bytes.len() as u32)?;
    memory.write_bytes(at, &bytes)?;
    Some(at)
}

// ── GetBinaryType ────────────────────────────────────────────────────

fn binary_type(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: u64) -> Result<u32, u32> {
    let text = String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, path));
    let name = low_copy(ctx, memory, &text).ok_or(crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES)?;
    const GENERIC_READ: u32 = 0x8000_0000;
    const SHARE_ALL: u32 = 7;
    const OPEN_EXISTING: u32 = 3;
    let file = win32(ctx, memory, "KERNEL32.dll", "CreateFileW", &[name, GENERIC_READ, SHARE_ALL, 0, OPEN_EXISTING, 0, 0]);
    ctx.shared.borrow_mut().heap.free(name);
    if file == u32::MAX {
        return Err(ctx.shared.borrow().last_error);
    }
    let head = read_head(ctx, memory, file);
    let error = ctx.shared.borrow().last_error;
    win32(ctx, memory, "KERNEL32.dll", "CloseHandle", &[file]);
    set_error(ctx, error);
    let extension = text.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).filter(|e| !e.contains('\\')).unwrap_or_default();
    binary_type_of(&head, &extension)
}

/// The first 1 KiB of an open file.
fn read_head(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u32) -> Vec<u8> {
    const SIZE: u32 = 0x400;
    let Some(buffer) = ctx.shared.borrow_mut().heap.alloc(SIZE + 4) else { return Vec::new() };
    let read = win32(ctx, memory, "KERNEL32.dll", "ReadFile", &[file, buffer, SIZE, buffer + SIZE, 0]);
    let got = if read != 0 { memory.read_u32(buffer + SIZE).unwrap_or(0).min(SIZE) } else { 0 };
    let head = memory.read_bytes(buffer, got as usize).unwrap_or_default();
    ctx.shared.borrow_mut().heap.free(buffer);
    head
}

/// What GetBinaryType answers for a file starting with `head`, named
/// with `extension` (lower case).
pub fn binary_type_of(head: &[u8], extension: &str) -> Result<u32, u32> {
    if extension == "pif" {
        return Ok(SCS_PIF_BINARY);
    }
    if head.is_empty() {
        return Err(ERROR_BAD_EXE_FORMAT);
    }
    if head.starts_with(b"MZ") {
        return match pe_kind(head) {
            Some(Pe::Dll) => Err(ERROR_BAD_EXE_FORMAT),
            Some(Pe::Program32) => Ok(SCS_32BIT_BINARY),
            Some(Pe::Program64) => Ok(SCS_64BIT_BINARY),
            None => Ok(SCS_DOS_BINARY),
        };
    }
    if extension == "exe" || extension == "com" {
        return Ok(SCS_DOS_BINARY);
    }
    Err(ERROR_BAD_EXE_FORMAT)
}

enum Pe {
    Dll,
    Program32,
    Program64,
}

/// A PE image's kind, from its headers: None for an MZ file that is not
/// one (no signature, a machine or optional header not known).
fn pe_kind(head: &[u8]) -> Option<Pe> {
    let word = |at: usize| head.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let pe = head.get(0x3C..0x40).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))? as usize;
    if head.get(pe..pe + 4)? != b"PE\0\0" {
        return None;
    }
    let machine = word(pe + 4)?;
    let characteristics = word(pe + 22)?;
    let magic = word(pe + 24)?;
    if magic != 0x10B && magic != 0x20B {
        return None;
    }
    let wide = match machine {
        0x014C | 0x01C4 => false,
        0x8664 | 0xAA64 | 0x0200 => true,
        _ => return None,
    };
    Some(if characteristics & 0x2000 != 0 {
        Pe::Dll
    } else if wide {
        Pe::Program64
    } else {
        Pe::Program32
    })
}

// ── SetSecurityDescriptorControl ─────────────────────────────────────

/// The control bits a program may set: SE_DACL_UNTRUSTED,
/// SE_SERVER_SECURITY, SE_DACL_AUTO_INHERIT_REQ, SE_SACL_AUTO_INHERIT_REQ,
/// SE_DACL_AUTO_INHERITED, SE_SACL_AUTO_INHERITED, SE_DACL_PROTECTED,
/// SE_SACL_PROTECTED.
const SETTABLE: u16 = 0x3FC0;

fn set_control(memory: &mut dyn GuestMemory, descriptor: u64, mask: u16, bits: u16) -> Result<(), u32> {
    if mask & !SETTABLE != 0 || bits & !mask != 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let at = descriptor + 2;
    let control = memory.read_u16_at(at).ok_or(ERROR_INVALID_PARAMETER)?;
    let control = (control & !mask) | (bits & mask);
    memory.write_bytes_at(at, &control.to_le_bytes()).ok_or(ERROR_INVALID_PARAMETER)
}

// ── The PEB's lock ───────────────────────────────────────────────────

/// The critical section the PEB's FastPebLock points to, made (unowned:
/// LockCount -1) the first time it is asked for.
fn peb_lock(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<u32> {
    let wide = memory.ptr_size() == 8;
    let teb = u64::from(memory.current_tib());
    let (peb_at, lock_at, size) = if wide { (0x60, 0x38, 40) } else { (0x30, 0x1C, 24) };
    let peb = memory.read_ptr_at(teb + peb_at)?;
    if peb == 0 {
        return None;
    }
    let lock = memory.read_ptr_at(peb + lock_at).unwrap_or(0);
    if lock != 0 {
        return u32::try_from(lock).ok();
    }
    let section = ctx.shared.borrow_mut().heap.alloc(size)?;
    let mut bytes = vec![0u8; size as usize];
    let count_at = if wide { 8 } else { 4 };
    bytes[count_at..count_at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    memory.write_bytes(section, &bytes)?;
    memory.write_ptr_at(peb + lock_at, u64::from(section))?;
    Some(section)
}

// ── NtTerminateProcess ───────────────────────────────────────────────

/// NtTerminateProcess(NtCurrentProcess(), code): the process ends as
/// TerminateProcess ends it (on the real kernel `terminate::exit_call`
/// sees the call first).
pub fn exits(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<crate::win32::ApiOutcome> {
    if !matches!(name, "NtTerminateProcess" | "ZwTerminateProcess") || a.first().is_none_or(|&handle| handle as u32 != u32::MAX) {
        return None;
    }
    let code = a.get(1).copied().unwrap_or(0) as u32;
    let import = crate::kernel::pe::ImportName::ByName("TerminateProcess".into());
    let outcome = crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &import, &[u32::MAX, code], 0)?;
    Some(crate::win32::ApiOutcome { arg_count: 2, wide: Some(STATUS_SUCCESS), ..outcome })
}

fn terminate(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u64, code: u32) -> u64 {
    if handle == 0 {
        crate::win32::sync::end_other_threads(ctx, memory, code);
        return STATUS_SUCCESS;
    }
    if crate::win32::sync::process_id(ctx, handle as u32).is_none() {
        // A handle to another kind of object (`event-handle: status
        // 0xc0000024`), or none.
        let other = ctx.shared.borrow().sync.has(handle as u32) || crate::win32::ipc::is_shared_object(ctx, handle as u32);
        return if other { STATUS_OBJECT_TYPE_MISMATCH } else { STATUS_INVALID_HANDLE };
    }
    let error = ctx.shared.borrow().last_error;
    // An ended one: STILL_ACTIVE no more.
    let Some(at) = ctx.shared.borrow_mut().heap.alloc(4) else { return STATUS_INVALID_HANDLE };
    let asked = win32(ctx, memory, "KERNEL32.dll", "GetExitCodeProcess", &[handle as u32, at]) != 0;
    let exit = memory.read_u32(at).unwrap_or(0);
    ctx.shared.borrow_mut().heap.free(at);
    const STILL_ACTIVE: u32 = 0x103;
    let status = if asked && exit != STILL_ACTIVE {
        STATUS_PROCESS_IS_TERMINATING
    } else if win32(ctx, memory, "KERNEL32.dll", "TerminateProcess", &[handle as u32, code]) != 0 {
        STATUS_SUCCESS
    } else if ctx.shared.borrow().last_error == ERROR_ACCESS_DENIED {
        STATUS_ACCESS_DENIED
    } else {
        STATUS_INVALID_HANDLE
    };
    set_error(ctx, error);
    status
}

#[cfg(test)]
#[path = "kernelbase_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "fib2152_high_tests.rs"]
mod high_tests;
