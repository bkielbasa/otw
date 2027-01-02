//! The loader's queries, jobs, file locks, locked pages, threads, encoded
//! pointers and system settings by their native names, as Windows
//! answered `ntdll2255 obj` where the documentation leaves something
//! open:
//!
//! - LdrGetProcedureAddress writes NULL for what is not there:
//!   STATUS_ENTRYPOINT_NOT_FOUND by name, STATUS_ORDINAL_NOT_FOUND by
//!   number; neither given is STATUS_INVALID_PARAMETER.
//! - LdrGetDllHandleEx takes flag 1 (no reference) or 2 (pinned), not
//!   both, and leaves the handle alone for a DLL not loaded.
//! - LdrFindResource_U tells apart what is missing: the type, the name or
//!   the language.
//! - NtIsProcessInJob answers with its status: STATUS_PROCESS_IN_JOB or
//!   STATUS_PROCESS_NOT_IN_JOB.
//! - NtLockVirtualMemory rounds the block to pages and writes it back.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::native::{module_at, module_named};
use super::*;
use crate::win32::smallapi::ntdll_image::nt_headers;
use crate::win32::vmem::images;
use crate::win32::{resenum, resfind};

const K32: &str = "KERNEL32.dll";
const STATUS_PROCESS_NOT_IN_JOB: u32 = 0x123;
const STATUS_PROCESS_IN_JOB: u32 = 0x124;
const STATUS_NO_YIELD_PERFORMED: u32 = 0x4000_0024;
const STATUS_INVALID_INFO_CLASS: u32 = 0xC000_0003;
const STATUS_INFO_LENGTH_MISMATCH: u32 = 0xC000_0004;
const STATUS_NOT_LOCKED: u32 = 0xC000_002A;
const STATUS_LOCK_NOT_GRANTED: u32 = 0xC000_0055;
const STATUS_INVALID_IMAGE_FORMAT: u32 = 0xC000_007B;
const STATUS_RESOURCE_DATA_NOT_FOUND: u32 = 0xC000_0089;
const STATUS_RESOURCE_TYPE_NOT_FOUND: u32 = 0xC000_008A;
const STATUS_RESOURCE_NAME_NOT_FOUND: u32 = 0xC000_008B;
const STATUS_INVALID_PARAMETER_3: u32 = 0xC000_00F1;
const STATUS_ORDINAL_NOT_FOUND: u32 = 0xC000_0138;
const STATUS_ENTRYPOINT_NOT_FOUND: u32 = 0xC000_0139;
const STATUS_RESOURCE_LANG_NOT_FOUND: u32 = 0xC000_0204;

/// Beyond the classes JOBOBJECTINFOCLASS has in any Windows SDK.
const MAX_JOB_CLASS: u32 = 64;

/// NtCreateThreadEx's THREAD_CREATE_FLAGS_CREATE_SUSPENDED, KERNEL32's.
const THREAD_CREATE_SUSPENDED: u32 = 1;
const CREATE_SUSPENDED: u64 = 4;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "NtYieldExecution" => 0,
        "LdrDisableThreadCalloutsForDll" | "NtQueryDefaultUILanguage" | "NtQueryInstallUILanguage" | "RtlEncodePointer"
        | "RtlDecodePointer" | "RtlEncodeSystemPointer" | "RtlDecodeSystemPointer" | "RtlFlsFree" | "RtlDoesFileExists_U"
        | "RtlInitializeSListHead" | "RtlFirstEntrySList" | "RtlExitUserThread" => 1,
        "LdrGetDllFullName" | "NtCancelIoFile" | "NtQueryDefaultLocale" | "NtSetThreadExecutionState" | "NtIsProcessInJob"
        | "NtAssignProcessToJobObject" | "NtTerminateJobObject" | "RtlFlsAlloc" | "RtlGetCurrentDirectory_U" => 2,
        "RtlImageRvaToSection" => 3,
        "LdrGetProcedureAddress" | "LdrFindResource_U" | "LdrAccessResource" | "NtLockVirtualMemory" | "NtUnlockVirtualMemory"
        | "NtSetInformationJobObject" | "RtlImageRvaToVa" | "RtlImageNtHeaderEx" => 4,
        "LdrGetDllHandleEx" | "LdrGetProcedureAddressEx" | "NtPowerInformation" | "NtQueryInformationJobObject" => 5,
        "NtLockFile" | "RtlCreateUserThread" => 10,
        "NtCreateThreadEx" => 11,
        _ => return None,
    })
}

/// RtlExitUserThread(code): ExitThread, which on Windows is forwarded to it.
pub(super) fn exit_thread(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> Option<ApiOutcome> {
    let outcome = crate::win32::dispatch_with_memory(ctx, memory, K32, &ImportName::ByName("ExitThread".into()), &[super::arg(a, 0) as u32], 0)?;
    Some(ApiOutcome { arg_count: 1, ..outcome })
}

/// The base of the loaded module whose handle is `module` (NULL: the
/// program's), as OTW keeps it.
fn module(ctx: &ApiContext, memory: &mut dyn GuestMemory, module: u64) -> Option<u32> {
    let base = if module == 0 { ctx.image_base } else { images::internal_address(ctx, memory, module) };
    let there = module_at(ctx, base).is_some_and(|(found, _)| found == base) || crate::win32::kernel32::process_module_name(ctx, base).is_some();
    there.then_some(base)
}

/// The module whose resources `handle` (LoadLibraryEx's for a data file
/// too) names; NULL is the program's own.
fn resource_module(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u64) -> u32 {
    if handle == 0 { ctx.image_base } else { images::internal_address(ctx, memory, handle) }
}

/// (module, name or NULL, ordinal, &address)
fn procedure(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    let arg = |i: usize| super::arg(a, i);
    let Some(base) = module(ctx, memory, arg(0)) else { return STATUS_DLL_NOT_FOUND };
    let ordinal = arg(2) & 0xFFFF;
    let found = if arg(1) != 0 {
        let mut name = counted_bytes(memory, arg(1));
        name.push(0);
        let at = alloc(ctx, name.len());
        let _ = memory.write_bytes(at, &name);
        let found = win32(ctx, memory, K32, "GetProcAddress", &[base.into(), at.into()]) as u32;
        free(ctx, at);
        found
    } else if ordinal != 0 {
        win32(ctx, memory, K32, "GetProcAddress", &[base.into(), ordinal]) as u32
    } else {
        return STATUS_INVALID_PARAMETER;
    };
    let address = if found == 0 { 0 } else { images::public_address(ctx, memory, found) };
    let _ = memory.write_ptr_at(arg(3), address);
    match (found, arg(1)) {
        (0, 0) => STATUS_ORDINAL_NOT_FOUND,
        (0, _) => STATUS_ENTRYPOINT_NOT_FOUND,
        _ => STATUS_SUCCESS,
    }
}

/// A job function of KERNEL32's (`sandbox::job`).
fn job(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u32 {
    let done = crate::win32::sandbox::call(ctx, memory, K32, name, args).is_some_and(|outcome| outcome.value != 0);
    if done {
        return STATUS_SUCCESS;
    }
    match last_error(ctx) {
        24 => STATUS_INFO_LENGTH_MISMATCH,
        122 => STATUS_BUFFER_TOO_SMALL,
        234 => STATUS_BUFFER_OVERFLOW,
        998 => STATUS_ACCESS_VIOLATION,
        1816 => 0xC000_0044, // STATUS_QUOTA_EXCEEDED
        error => status_of(error),
    }
}

/// NtLockVirtualMemory and NtUnlockVirtualMemory: (process, &address,
/// &size, MAP_PROCESS or MAP_SYSTEM).
fn lock_pages(ctx: &ApiContext, memory: &mut dyn GuestMemory, function: &str, a: &[u64]) -> u32 {
    let arg = |i: usize| super::arg(a, i);
    let kind = arg(3) as u32;
    if kind == 0 || kind & !3 != 0 {
        return STATUS_INVALID_PARAMETER;
    }
    // (Another process's pages: OTW cannot lock them.)
    if arg(0) as u32 != u32::MAX && win32(ctx, memory, K32, "GetProcessId", &[arg(0)]) as u32 != ctx.shared.borrow().pid {
        return STATUS_ACCESS_DENIED;
    }
    let (address, size) = (memory.read_ptr_at(arg(1)).unwrap_or(0), memory.read_ptr_at(arg(2)).unwrap_or(0));
    let first = address & !0xFFF;
    let whole = (address & 0xFFF).saturating_add(size).saturating_add(0xFFF) & !0xFFF;
    if win32(ctx, memory, K32, function, &[address, size]) as u32 == 0 {
        return match last_error(ctx) {
            158 => STATUS_NOT_LOCKED,
            998 => STATUS_ACCESS_VIOLATION,
            error => status_of(error),
        };
    }
    let _ = memory.write_ptr_at(arg(1), first);
    let _ = memory.write_ptr_at(arg(2), whole);
    STATUS_SUCCESS
}

/// NtLockFile(file, event, APC routine, its context, &IO_STATUS_BLOCK,
/// &offset, &length, key, fail at once, exclusive): the lock is had, or
/// not, when it returns.
fn lock_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    let arg = |i: usize| super::arg(a, i);
    let ptr = u64::from(memory.ptr_size());
    let offset = memory.read_u64_at(arg(5)).unwrap_or(0);
    let length = memory.read_u64_at(arg(6)).unwrap_or(0);
    // LOCKFILE_FAIL_IMMEDIATELY, LOCKFILE_EXCLUSIVE_LOCK; the offset in an
    // OVERLAPPED after its two pointers.
    let flags = u64::from(arg(8) as u8 != 0) | u64::from(arg(9) as u8 != 0) << 1;
    let overlapped = u64::from(alloc(ctx, 32));
    let _ = memory.fill_bytes_at(overlapped, 0, 32);
    let _ = memory.write_u64_at(overlapped + 2 * ptr, offset);
    let ok = win32(ctx, memory, K32, "LockFileEx", &[arg(0), flags, 0, length & 0xFFFF_FFFF, length >> 32, overlapped]) as u32 != 0;
    free(ctx, overlapped as u32);
    if !ok {
        return match last_error(ctx) {
            33 | 997 => STATUS_LOCK_NOT_GRANTED,
            error => status_of(error),
        };
    }
    let _ = memory.write_ptr_at(arg(4), 0);
    let _ = memory.write_ptr_at(arg(4) + ptr, 0);
    if arg(1) != 0 {
        win32(ctx, memory, K32, "SetEvent", &[arg(1)]);
    }
    STATUS_SUCCESS
}

/// CreateRemoteThread of what the native calls take. `most`: the stack's reserve (MaximumStackSize; 0: the header's), which
/// CreateThread takes in place of the commit (#2587).
fn create_thread(ctx: &ApiContext, memory: &mut dyn GuestMemory, [process, commit, most, start, parameter]: [u64; 5], suspended: bool, id_at: u64) -> Result<u64, u32> {
    const STACK_SIZE_PARAM_IS_A_RESERVATION: u64 = 0x1_0000;
    let (stack, reservation) = match most {
        0 => (commit, 0),
        _ => (ctx.shared.borrow().stack.reserve_for(commit, most), STACK_SIZE_PARAM_IS_A_RESERVATION),
    };
    let flags = reservation | if suspended { CREATE_SUSPENDED } else { 0 };
    match win32(ctx, memory, K32, "CreateRemoteThread", &[process, 0, stack, start, parameter, flags, id_at]) {
        0 => Err(status_of(last_error(ctx))),
        thread => Ok(thread),
    }
}

/// The header (40 bytes) of the section `rva` is in, of the image whose
/// IMAGE_NT_HEADERS are at `nt`.
fn section(memory: &mut dyn GuestMemory, nt: u64, rva: u32) -> Option<u64> {
    let count = read_u16(memory, nt + 6);
    let first = nt + 24 + u64::from(read_u16(memory, nt + 20));
    (0..u64::from(count)).map(|index| first + 40 * index).find(|&header| {
        let address = memory.read_u32_at(header + 12).unwrap_or(0);
        let size = memory.read_u32_at(header + 16).unwrap_or(0);
        rva >= address && rva - address < size
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let arg = |i: usize| super::arg(a, i);
    let status = |s: u32| Some(u64::from(s));
    let ptr = u64::from(memory.ptr_size());
    match name {
        // ── The loader ──
        "LdrGetProcedureAddress" | "LdrGetProcedureAddressEx" => status(procedure(ctx, memory, a)),
        "LdrDisableThreadCalloutsForDll" => {
            let Some(base) = module(ctx, memory, arg(0)).filter(|_| arg(0) != 0) else { return status(STATUS_DLL_NOT_FOUND) };
            win32(ctx, memory, K32, "DisableThreadLibraryCalls", &[base.into()]);
            status(STATUS_SUCCESS)
        }
        // (flags, search path, &characteristics, name, &module)
        "LdrGetDllHandleEx" => {
            if !matches!(arg(0) as u32, 0..=2) {
                return status(STATUS_INVALID_PARAMETER);
            }
            let text = String::from_utf16_lossy(&counted_wide(memory, arg(3)));
            let Some(base) = module_named(ctx, memory, &text) else { return status(STATUS_DLL_NOT_FOUND) };
            let public = images::public_base(memory, base);
            if arg(4) != 0 {
                let _ = memory.write_ptr_at(arg(4), public);
            }
            status(STATUS_SUCCESS)
        }
        "LdrGetDllFullName" => {
            let Some(base) = module(ctx, memory, arg(0)) else { return status(STATUS_DLL_NOT_FOUND) };
            const ROOM: usize = 0x8000;
            let scratch = u64::from(alloc(ctx, 2 * ROOM));
            win32(ctx, memory, K32, "GetModuleFileNameW", &[base.into(), scratch, ROOM as u64]);
            let mut path = wide_bytes(&crate::win32::unicode::read_wstr_at(memory, scratch));
            free(ctx, scratch as u32);
            let (_, maximum, buffer) = counted(memory, arg(1));
            // (As much of it as there is room for, too.)
            let short = path.len() > usize::from(maximum);
            path.truncate(usize::from(maximum));
            write_u16(memory, arg(1), path.len() as u16);
            if path.len() + 2 <= usize::from(maximum) {
                path.extend_from_slice(&[0, 0]);
            }
            let _ = memory.write_bytes_at(buffer, &path);
            status(if short { STATUS_BUFFER_TOO_SMALL } else { STATUS_SUCCESS })
        }
        // (module, {type, name, language}, 3, &entry)
        "LdrFindResource_U" => {
            if arg(2) as u32 != 3 {
                return status(STATUS_INVALID_PARAMETER_3);
            }
            let [kind, id, language] = [0, 1, 2].map(|index| memory.read_ptr_at(arg(1) + index * ptr).unwrap_or(0));
            let found = resenum::parse(memory, kind, true)
                .and_then(|kind| Ok((kind, resenum::parse(memory, id, true)?)))
                .and_then(|(kind, id)| {
                    let module = resource_module(ctx, memory, arg(0));
                    resfind::own_entry(ctx, memory, module, &kind, &id, language as u16)
                });
            let entry = match found {
                Ok((_, entry)) => images::public_address(ctx, memory, entry),
                Err(resfind::ERROR_RESOURCE_DATA_NOT_FOUND) => return status(STATUS_RESOURCE_DATA_NOT_FOUND),
                Err(resfind::ERROR_RESOURCE_TYPE_NOT_FOUND) => return status(STATUS_RESOURCE_TYPE_NOT_FOUND),
                Err(resfind::ERROR_RESOURCE_LANG_NOT_FOUND) => return status(STATUS_RESOURCE_LANG_NOT_FOUND),
                Err(_) => return status(STATUS_RESOURCE_NAME_NOT_FOUND),
            };
            let _ = memory.write_ptr_at(arg(3), entry);
            status(STATUS_SUCCESS)
        }
        // (module, entry, &data, &size): an IMAGE_RESOURCE_DATA_ENTRY's
        // place in the image and its size. FindResource's handle is the
        // data itself in OTW, whose size is kept.
        "LdrAccessResource" => {
            let entry = images::internal_address(ctx, memory, arg(1));
            let kept = ctx.shared.borrow().resource_sizes.get(&entry).copied();
            let (data, size) = match kept {
                Some(size) => (entry, size),
                None => {
                    let module = resource_module(ctx, memory, arg(0));
                    let (Some(rva), Some(size)) = (memory.read_u32_at(arg(1)), memory.read_u32_at(arg(1) + 4)) else { return status(STATUS_ACCESS_VIOLATION) };
                    let Some(data) = crate::win32::datafile::address(memory, module, rva) else { return status(STATUS_RESOURCE_DATA_NOT_FOUND) };
                    (data, size)
                }
            };
            if arg(2) != 0 {
                let data = images::public_address(ctx, memory, data);
                let _ = memory.write_ptr_at(arg(2), data);
            }
            if arg(3) != 0 {
                let _ = memory.write_u32_at(arg(3), size);
            }
            status(STATUS_SUCCESS)
        }
        // ── Images ──
        "RtlImageRvaToSection" => Some(section(memory, arg(0), arg(2) as u32).unwrap_or(0)),
        // (headers, base of the file as data, address, &last section)
        "RtlImageRvaToVa" => {
            let rva = arg(2) as u32;
            let Some(header) = section(memory, arg(0), rva) else { return Some(0) };
            if arg(3) != 0 {
                let _ = memory.write_ptr_at(arg(3), header);
            }
            let (address, raw) = (memory.read_u32_at(header + 12).unwrap_or(0), memory.read_u32_at(header + 20).unwrap_or(0));
            Some(arg(1) + u64::from(rva - address) + u64::from(raw))
        }
        // (flags: 1, the size is not looked at; base, size, &headers)
        "RtlImageNtHeaderEx" => {
            let flags = arg(0) as u32;
            if flags & !1 != 0 || arg(3) == 0 {
                return status(STATUS_INVALID_PARAMETER);
            }
            let checked = flags & 1 == 0;
            let _ = memory.write_ptr_at(arg(3), 0);
            if checked && arg(2) < 0x40 {
                return status(STATUS_INVALID_IMAGE_FORMAT);
            }
            let headers = nt_headers(memory, arg(1)).filter(|nt| !checked || nt - arg(1) + 24 <= arg(2));
            let Some(nt) = headers else { return status(STATUS_INVALID_IMAGE_FORMAT) };
            let _ = memory.write_ptr_at(arg(3), nt);
            status(STATUS_SUCCESS)
        }
        // ── Files ──
        "NtCancelIoFile" => {
            if win32(ctx, memory, K32, "CancelIo", &[arg(0)]) as u32 == 0 {
                return status(status_of(last_error(ctx)));
            }
            let _ = memory.write_ptr_at(arg(1), 0);
            let _ = memory.write_ptr_at(arg(1) + ptr, 0);
            status(STATUS_SUCCESS)
        }
        "NtLockFile" => status(lock_file(ctx, memory, a)),
        "RtlDoesFileExists_U" => {
            Some(u64::from(!crate::win32::unicode::read_wstr_at(memory, arg(0)).is_empty() && win32(ctx, memory, K32, "GetFileAttributesW", a) as u32 != u32::MAX))
        }
        // (bytes, buffer): the bytes written without the terminator, or
        // those needed with it.
        "RtlGetCurrentDirectory_U" => {
            let characters = u64::from(arg(0) as u32 / 2);
            Some(2 * (win32(ctx, memory, K32, "GetCurrentDirectoryW", &[characters, arg(1)]) & 0xFFFF_FFFF))
        }
        // ── Memory ──
        "NtLockVirtualMemory" => status(lock_pages(ctx, memory, "VirtualLock", a)),
        "NtUnlockVirtualMemory" => status(lock_pages(ctx, memory, "VirtualUnlock", a)),
        // ── Jobs ──
        // (job, class, information, its bytes[, &bytes written])
        // (KERNEL32's lets a class OTW does not keep pass; past the last
        // one there is none.)
        "NtSetInformationJobObject" if !(1..=MAX_JOB_CLASS).contains(&(arg(1) as u32)) => status(STATUS_INVALID_INFO_CLASS),
        "NtSetInformationJobObject" => status(job(ctx, memory, "SetInformationJobObject", a)),
        "NtQueryInformationJobObject" if !crate::win32::sandbox::job::known_query_class(arg(1) as u32) => status(STATUS_INVALID_INFO_CLASS),
        "NtQueryInformationJobObject" => status(job(ctx, memory, "QueryInformationJobObject", a)),
        "NtAssignProcessToJobObject" => status(job(ctx, memory, "AssignProcessToJobObject", a)),
        "NtTerminateJobObject" => status(job(ctx, memory, "TerminateJobObject", a)),
        // (process, job or NULL)
        "NtIsProcessInJob" => {
            let out = u64::from(alloc(ctx, 4));
            let known = job(ctx, memory, "IsProcessInJob", &[arg(0), arg(1), out]);
            let inside = memory.read_u32_at(out).unwrap_or(0) != 0;
            free(ctx, out as u32);
            status(match (known, inside) {
                (STATUS_SUCCESS, true) => STATUS_PROCESS_IN_JOB,
                (STATUS_SUCCESS, false) => STATUS_PROCESS_NOT_IN_JOB,
                (error, _) => error,
            })
        }
        // ── Threads ──
        "NtYieldExecution" => status(if win32(ctx, memory, K32, "SwitchToThread", &[]) as u32 != 0 { STATUS_SUCCESS } else { STATUS_NO_YIELD_PERFORMED }),
        // (&thread, access, attributes, process, start, parameter, flags,
        // zero bits, stack, its most, attribute list)
        "NtCreateThreadEx" => {
            let suspended = arg(6) as u32 & THREAD_CREATE_SUSPENDED != 0;
            match create_thread(ctx, memory, [arg(3), arg(8), arg(9), arg(4), arg(5)], suspended, 0) {
                Ok(thread) => {
                    let _ = memory.write_ptr_at(arg(0), thread);
                    status(STATUS_SUCCESS)
                }
                Err(error) => status(error),
            }
        }
        // (process, security descriptor, suspended, zero bits, stack's
        // most, stack, start, parameter, &thread, &CLIENT_ID)
        "RtlCreateUserThread" => {
            let id_at = u64::from(alloc(ctx, 4));
            let made = create_thread(ctx, memory, [arg(0), arg(5), arg(4), arg(6), arg(7)], arg(2) as u8 != 0, id_at);
            let id = memory.read_u32_at(id_at).unwrap_or(0);
            free(ctx, id_at as u32);
            let thread = match made {
                Ok(thread) => thread,
                Err(error) => return status(error),
            };
            if arg(8) != 0 {
                let _ = memory.write_ptr_at(arg(8), thread);
            } else {
                win32(ctx, memory, K32, "CloseHandle", &[thread]);
            }
            if arg(9) != 0 {
                let pid = ctx.shared.borrow().pid;
                let _ = memory.write_ptr_at(arg(9), pid.into());
                let _ = memory.write_ptr_at(arg(9) + ptr, id.into());
            }
            status(STATUS_SUCCESS)
        }
        "RtlFlsAlloc" => {
            let index = win32(ctx, memory, K32, "FlsAlloc", &[arg(0)]) as u32;
            if index == u32::MAX {
                return status(STATUS_NO_MEMORY);
            }
            let _ = memory.write_u32_at(arg(1), index);
            status(STATUS_SUCCESS)
        }
        "RtlFlsFree" => status(if win32(ctx, memory, K32, "FlsFree", a) as u32 != 0 { STATUS_SUCCESS } else { STATUS_INVALID_PARAMETER }),
        // ── Pointers and lists ──
        // (As it is, as KERNEL32's EncodePointer leaves it in OTW.)
        "RtlEncodePointer" | "RtlDecodePointer" | "RtlEncodeSystemPointer" | "RtlDecodeSystemPointer" => Some(arg(0)),
        "RtlInitializeSListHead" => {
            win32(ctx, memory, K32, "InitializeSListHead", a);
            Some(0)
        }
        // (The first entry: at the head's start, or the 64-bit one's second
        // half, whose four low bits are not its.)
        "RtlFirstEntrySList" => Some(if ptr == 8 { memory.read_u64_at(arg(0) + 8).unwrap_or(0) & !0xF } else { memory.read_ptr_at(arg(0)).unwrap_or(0) }),
        // ── Settings ──
        // (the user's rather than the system's, &LCID)
        "NtQueryDefaultLocale" => {
            let function = if arg(0) as u8 != 0 { "GetUserDefaultLCID" } else { "GetSystemDefaultLCID" };
            let lcid = win32(ctx, memory, K32, function, &[]) as u32;
            let _ = memory.write_u32_at(arg(1), lcid);
            status(STATUS_SUCCESS)
        }
        "NtQueryDefaultUILanguage" | "NtQueryInstallUILanguage" => {
            let function = if name == "NtQueryDefaultUILanguage" { "GetUserDefaultUILanguage" } else { "GetSystemDefaultUILanguage" };
            let language = win32(ctx, memory, K32, function, &[]) as u16;
            write_u16(memory, arg(0), language);
            status(STATUS_SUCCESS)
        }
        // (flags, &previous)
        "NtSetThreadExecutionState" => {
            let previous = win32(ctx, memory, K32, "SetThreadExecutionState", &[arg(0)]) as u32;
            if previous == 0 {
                return status(STATUS_INVALID_PARAMETER);
            }
            let _ = memory.write_u32_at(arg(1), previous);
            status(STATUS_SUCCESS)
        }
        "NtPowerInformation" => Some(win32(ctx, memory, "POWRPROF.dll", "CallNtPowerInformation", a) & 0xFFFF_FFFF),
        _ => None,
    }
}

#[cfg(test)]
#[path = "objects_tests.rs"]
mod tests;
