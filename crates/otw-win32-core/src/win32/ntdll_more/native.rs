//! The native names of what KERNEL32 and ADVAPI32 do, and the loader's
//! queries, as Windows answered `conf2255 nt`:
//!
//! - NtSuspendThread / NtResumeThread(thread, &previous count): the count
//!   pointer is optional; a handle that is none is STATUS_INVALID_HANDLE
//!   and nothing is written. NtTerminateThread ends the thread with the
//!   status as its exit code.
//! - NtDeleteFile(OBJECT_ATTRIBUTES): STATUS_OBJECT_NAME_NOT_FOUND for a
//!   file that is not there, STATUS_OBJECT_PATH_SYNTAX_BAD without a name.
//! - NtUnlockFile: STATUS_RANGE_NOT_LOCKED for a range that is not locked.
//! - NtCreateIoCompletion, NtSetIoCompletion, NtRemoveIoCompletion: a
//!   port's packets; an empty port after the timeout is STATUS_TIMEOUT.
//!   (The packet's status is not kept: KERNEL32's packets have none, so a
//!   removed packet's IO_STATUS_BLOCK says STATUS_SUCCESS.)
//! - LdrAddRefDll: STATUS_DLL_NOT_FOUND for a base that is no module's,
//!   STATUS_INVALID_PARAMETER for flags other than 1 (pin).
//!   LdrFindEntryForAddress: the module's LDR_DATA_TABLE_ENTRY, or
//!   STATUS_DLL_NOT_FOUND with the pointer untouched. LdrGetDllHandle:
//!   the loaded module of that name, with or without ".dll".
//! - RtlQueueWorkItem, RtlRegisterWait, RtlDeregisterWait(Ex) and
//!   RtlDeleteTimer are QueueUserWorkItem, RegisterWaitForSingleObject,
//!   UnregisterWait(Ex) and DeleteTimerQueueTimer, with a status.
//! - RtlMakeSelfRelativeSD copies a descriptor of either form;
//!   RtlAbsoluteToSelfRelativeSD refuses a self-relative one
//!   (STATUS_BAD_DESCRIPTOR_FORMAT); both report the size needed with
//!   STATUS_BUFFER_TOO_SMALL. RtlValidSecurityDescriptor: revision 1.
//! - RtlSetThreadErrorMode's bits are 0x10, 0x20 and 0x40 (KERNEL32's 1,
//!   2 and 0x8000); others are STATUS_INVALID_PARAMETER_1.
//! - RtlWow64EnableFsRedirection(Ex) is STATUS_NOT_IMPLEMENTED in a
//!   64-bit process.
//! - RtlLcidToLocaleName / RtlLocaleNameToLcid: STATUS_INVALID_PARAMETER_1
//!   for a locale that is none (a neutral name unless flag 2 allows it).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::unicode;

const STATUS_NOT_IMPLEMENTED: u32 = 0xC000_0002;
const STATUS_PENDING: u32 = 0x103;
const K32: &str = "KERNEL32.dll";
const ADVAPI: &str = "ADVAPI32.dll";

/// The LDR_DATA_TABLE_ENTRYs made for LdrFindEntryForAddress: a module's
/// base and its entry.
#[derive(Default)]
struct Entries(Vec<(u32, u32)>);

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "NtFlushProcessWriteBuffers" | "NtGetCurrentProcessorNumber" | "RtlGetThreadErrorMode" => 0,
        "NtDeleteFile" | "RtlDeregisterWait" | "RtlFreeSid" | "RtlValidSecurityDescriptor" | "RtlWow64EnableFsRedirection" => 1,
        // (A 64-bit x86 program's try is its own code, `native::kernel_native`;
        // a 32-bit and an ARM64 program's come here, #2485.)
        "RtlTryAcquireSRWLockExclusive" | "RtlTryAcquireSRWLockShared" | "RtlExitUserProcess" => 1,
        "NtSuspendThread" | "NtResumeThread" | "NtTerminateThread" | "LdrAddRefDll"
        | "LdrFindEntryForAddress" | "RtlDeregisterWaitEx" | "RtlSetThreadErrorMode" | "RtlWow64EnableFsRedirectionEx"
        | "RtlZeroMemory" => 2,
        "RtlQueueWorkItem" | "RtlDeleteTimer" | "RtlMakeSelfRelativeSD" | "RtlAbsoluteToSelfRelativeSD"
        | "RtlLocaleNameToLcid" | "RtlFillMemory" | "RtlMoveMemory" => 3,
        "NtCreateIoCompletion" | "LdrGetDllHandle" | "RtlLcidToLocaleName" => 4,
        "NtUnlockFile" | "NtSetIoCompletion" | "NtRemoveIoCompletion" => 5,
        "RtlRegisterWait" => 6,
        "RtlAllocateAndInitializeSid" => 11,
        _ => return None,
    })
}

/// RtlExitUserProcess(status): what ExitProcess, which is forwarded to it
/// on Windows, does; the process ends with the status as the call returns.
pub(super) fn exit_process(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> Option<ApiOutcome> {
    let outcome = crate::win32::dispatch_with_memory(ctx, memory, K32, &ImportName::ByName("ExitProcess".into()), &[super::arg(a, 0) as u32], 0)?;
    Some(ApiOutcome { arg_count: 1, ..outcome })
}

/// The status of a BOOL a Win32 function gave.
fn status_of_bool(ctx: &ApiContext, ok: u64) -> u32 {
    if ok as u32 != 0 {
        return STATUS_SUCCESS;
    }
    match last_error(ctx) {
        997 => STATUS_PENDING,
        error => status_of(error),
    }
}

/// A native timeout (`at`: a LARGE_INTEGER or NULL) in milliseconds.
fn timeout_ms(memory: &mut dyn GuestMemory, at: u64) -> u32 {
    if at == 0 {
        return u32::MAX;
    }
    let ticks = memory.read_u64_at(at).unwrap_or(0) as i64;
    let relative = if ticks <= 0 { ticks.unsigned_abs() } else { (ticks as u64).saturating_sub(crate::win32::clock::now_filetime()) };
    relative.div_ceil(10_000).min(u64::from(u32::MAX - 1)) as u32
}

/// The loaded module (base, size) that `address` is in.
pub(super) fn module_at(ctx: &ApiContext, address: u32) -> Option<(u32, u32)> {
    ctx.modules.borrow().iter().find(|m| m.contains(address) && !m.going).map(|m| (m.image_base, m.size))
}

/// The module at `base` was unloaded: its LDR_DATA_TABLE_ENTRY and the
/// names in it go with it.
pub fn forget_module(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: u32) {
    let entry = {
        let mut shared = ctx.shared.borrow_mut();
        let entries = &mut shared.ext.get_mut::<Entries>().0;
        entries.iter().position(|&(of, _)| of == base).map(|at| entries.remove(at).1)
    };
    let Some(entry) = entry else { return };
    let ptr = u64::from(memory.ptr_size());
    // (Each name's Buffer, after its two lengths.)
    for name in [9, 11] {
        let buffer = memory.read_ptr_at(u64::from(entry) + (name + 1) * ptr).unwrap_or(0);
        free(ctx, buffer as u32);
    }
    free(ctx, entry);
}

/// The loaded module named `name` (with or without ".dll", any case; a
/// path's last part), or the system's DLL of that name, which is not among
/// the program's modules: KERNEL32 knows its handle.
pub(super) fn module_named(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str) -> Option<u32> {
    let wanted = name.rsplit(['\\', '/']).next().unwrap_or(name).to_ascii_lowercase();
    let with_dll = if wanted.contains('.') { wanted.clone() } else { format!("{wanted}.dll") };
    let loaded = ctx.modules.borrow().iter().find(|m| m.name.eq_ignore_ascii_case(&wanted) || m.name.eq_ignore_ascii_case(&with_dll)).map(|m| m.image_base);
    if loaded.is_some() || wanted.is_empty() {
        return loaded;
    }
    let text = alloc_wide(ctx, memory, &with_dll.encode_utf16().collect::<Vec<u16>>());
    let error = last_error(ctx);
    let base = win32(ctx, memory, K32, "GetModuleHandleW", &[text.into()]) as u32;
    ctx.shared.borrow_mut().last_error = error;
    free(ctx, text);
    (base != 0).then_some(base)
}

/// The module's LDR_DATA_TABLE_ENTRY: three list links (each to itself),
/// DllBase, EntryPoint, SizeOfImage, FullDllName, BaseDllName.
fn ldr_entry(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: u32, size: u32) -> u32 {
    if let Some(&(_, entry)) = ctx.shared.borrow_mut().ext.get_mut::<Entries>().0.iter().find(|(b, _)| *b == base) {
        return entry;
    }
    let (name, path, entry_point) = {
        let modules = ctx.modules.borrow();
        let Some(module) = modules.iter().find(|m| m.image_base == base) else { return 0 };
        (module.name.clone(), String::from_utf8_lossy(&module.path).into_owned(), module.entry)
    };
    let ptr = u64::from(memory.ptr_size());
    let entry = alloc(ctx, 16 * ptr as usize);
    if entry == 0 {
        return 0;
    }
    let at = u64::from(entry);
    let _ = memory.fill_bytes_at(at, 0, 16 * ptr as usize);
    for link in 0..3 {
        let _ = memory.write_ptr_at(at + 2 * link * ptr, at + 2 * link * ptr);
        let _ = memory.write_ptr_at(at + (2 * link + 1) * ptr, at + 2 * link * ptr);
    }
    let public = crate::win32::vmem::images::public_base(memory, base);
    let _ = memory.write_ptr_at(at + 6 * ptr, public);
    let entry_public = if entry_point == 0 { 0 } else { crate::win32::vmem::images::public_address(ctx, memory, entry_point) };
    let _ = memory.write_ptr_at(at + 7 * ptr, entry_public);
    let _ = memory.write_u32_at(at + 8 * ptr, size);
    let full = if path.is_empty() { name.clone() } else { path };
    for (index, text) in [full, name].into_iter().enumerate() {
        let wide: Vec<u16> = text.encode_utf16().collect();
        let buffer = alloc_wide(ctx, memory, &wide);
        set_counted(memory, at + (9 + 2 * index as u64) * ptr, (wide.len() * 2) as u16, (wide.len() * 2 + 2) as u16, u64::from(buffer));
    }
    ctx.shared.borrow_mut().ext.get_mut::<Entries>().0.push((base, entry));
    entry
}

/// A security descriptor's parts, each a SID's or an ACL's bytes: SACL,
/// DACL, owner, group, as a self-relative one keeps them.
pub(super) fn descriptor_parts(memory: &mut dyn GuestMemory, sd: u64) -> Option<(u16, [Vec<u8>; 4])> {
    let header = memory.read_bytes_at(sd, 4)?;
    let control = u16::from_le_bytes([header[2], header[3]]);
    let ptr = u64::from(memory.ptr_size());
    // (Owner, group, SACL, DACL in the structure.)
    let mut at = [0u64; 4];
    for (index, slot) in at.iter_mut().enumerate() {
        *slot = if control & 0x8000 != 0 {
            match memory.read_u32_at(sd + 4 + 4 * index as u64)? {
                0 => 0,
                offset => sd + u64::from(offset),
            }
        } else {
            memory.read_ptr_at(sd + ptr + ptr * index as u64)?
        };
    }
    let sid = |memory: &mut dyn GuestMemory, va: u64| match va {
        0 => Some(Vec::new()),
        va => {
            let count = memory.read_bytes_at(va, 2)?[1];
            memory.read_bytes_at(va, 8 + 4 * usize::from(count))
        }
    };
    let acl = |memory: &mut dyn GuestMemory, va: u64, present: bool| match va {
        va if va != 0 && present => {
            let size = read_u16(memory, va + 2);
            memory.read_bytes_at(va, usize::from(size))
        }
        _ => Some(Vec::new()),
    };
    let sacl = acl(memory, at[2], control & 0x10 != 0)?;
    let dacl = acl(memory, at[3], control & 0x4 != 0)?;
    Some((control, [sacl, dacl, sid(memory, at[0])?, sid(memory, at[1])?]))
}

/// The self-relative form of the parts.
fn self_relative(control: u16, parts: &[Vec<u8>; 4]) -> Vec<u8> {
    let mut out = vec![1, 0];
    out.extend_from_slice(&(control | 0x8000).to_le_bytes());
    out.resize(20, 0);
    // (The offsets' order in the header: owner, group, SACL, DACL.)
    for (part, slot) in parts.iter().zip([12usize, 16, 4, 8]) {
        if part.is_empty() {
            continue;
        }
        let offset = out.len() as u32;
        out[slot..slot + 4].copy_from_slice(&offset.to_le_bytes());
        out.extend_from_slice(part);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    out
}

/// RtlSetThreadErrorMode's bits as KERNEL32's, and back.
fn error_mode_to_win32(mode: u32) -> u32 {
    (mode >> 4 & 3) | if mode & 0x40 != 0 { 0x8000 } else { 0 }
}

fn error_mode_from_win32(mode: u32) -> u32 {
    (mode & 3) << 4 | if mode & 0x8000 != 0 { 0x40 } else { 0 }
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let arg = |i: usize| super::arg(a, i);
    let status = |s: u32| Some(u64::from(s));
    let ptr = u64::from(memory.ptr_size());
    match name {
        "NtFlushProcessWriteBuffers" => status(STATUS_SUCCESS),
        // TryAcquireSRWLock*'s native names: a BOOLEAN.
        "RtlTryAcquireSRWLockExclusive" | "RtlTryAcquireSRWLockShared" => {
            Some(u64::from(crate::win32::sync::srw_try(memory, arg(0), name.ends_with("Exclusive"))))
        }
        "NtGetCurrentProcessorNumber" => Some(win32(ctx, memory, K32, "GetCurrentProcessorNumber", &[]) & 0xFFFF_FFFF),
        "NtSuspendThread" | "NtResumeThread" => {
            let function = if name == "NtSuspendThread" { "SuspendThread" } else { "ResumeThread" };
            let previous = win32(ctx, memory, K32, function, &[arg(0)]) as u32;
            if previous == u32::MAX {
                return status(match last_error(ctx) {
                    5 => STATUS_ACCESS_DENIED,
                    _ => STATUS_INVALID_HANDLE,
                });
            }
            if arg(1) != 0 {
                let _ = memory.write_u32_at(arg(1), previous);
            }
            status(STATUS_SUCCESS)
        }
        "NtTerminateThread" => {
            // (No handle: the calling thread, its pseudo handle.)
            let thread = if arg(0) == 0 { 0xFFFF_FFFE } else { arg(0) };
            let ok = win32(ctx, memory, K32, "TerminateThread", &[thread, arg(1)]);
            status(status_of_bool(ctx, ok))
        }
        "NtDeleteFile" => {
            let name_at = memory.read_ptr_at(arg(0) + 2 * ptr).unwrap_or(0);
            if name_at == 0 {
                return status(STATUS_OBJECT_PATH_SYNTAX_BAD);
            }
            let text = counted_wide(memory, name_at);
            let dos = super::path::dos_of_nt(&text);
            // What is there says how (#2333): a folder goes too, if it
            // holds nothing (STATUS_SUCCESS either way); anything
            // read-only is STATUS_CANNOT_DELETE.
            use crate::win32::file_errors::NtDelete;
            let guest = String::from_utf16_lossy(&dos).into_bytes();
            let found = crate::win32::file_errors::on_drive(&guest)
                .then(|| crate::win32::crt::resolve(ctx, &guest, crate::win32::security::FileOp::Read).ok())
                .flatten()
                .map(|host| crate::win32::file_errors::nt_delete(&host));
            if let Some(NtDelete::Status(refused)) = found {
                return status(refused);
            }
            let scratch = alloc_wide(ctx, memory, &dos);
            if found == Some(NtDelete::Folder) {
                win32(ctx, memory, K32, "RemoveDirectoryW", &[u64::from(scratch)]);
                free(ctx, scratch);
                return status(STATUS_SUCCESS);
            }
            let ok = win32(ctx, memory, K32, "DeleteFileW", &[u64::from(scratch)]);
            free(ctx, scratch);
            status(status_of_bool(ctx, ok))
        }
        // (file, &IO_STATUS_BLOCK, &offset, &length, key)
        "NtUnlockFile" => {
            let offset = memory.read_u64_at(arg(2)).unwrap_or(0);
            let length = memory.read_u64_at(arg(3)).unwrap_or(0);
            let ok = win32(ctx, memory, K32, "UnlockFile", &[arg(0), offset & 0xFFFF_FFFF, offset >> 32, length & 0xFFFF_FFFF, length >> 32]);
            if ok as u32 == 0 {
                return status(if last_error(ctx) == 6 { STATUS_INVALID_HANDLE } else { STATUS_RANGE_NOT_LOCKED });
            }
            if arg(1) != 0 {
                let _ = memory.write_ptr_at(arg(1), 0);
                let _ = memory.write_ptr_at(arg(1) + ptr, 0);
            }
            status(STATUS_SUCCESS)
        }
        // (&port, access, OBJECT_ATTRIBUTES, threads)
        "NtCreateIoCompletion" => {
            if arg(0) == 0 {
                return status(STATUS_ACCESS_VIOLATION);
            }
            let invalid = if ptr == 8 { u64::MAX } else { 0xFFFF_FFFF };
            let port = win32(ctx, memory, K32, "CreateIoCompletionPort", &[invalid, 0, 0, arg(3)]);
            if port == 0 {
                return status(status_of(last_error(ctx)));
            }
            let _ = memory.write_ptr_at(arg(0), port);
            status(STATUS_SUCCESS)
        }
        // (port, key, value, status, information)
        "NtSetIoCompletion" => {
            let ok = win32(ctx, memory, K32, "PostQueuedCompletionStatus", &[arg(0), arg(4), arg(1), arg(2)]);
            status(status_of_bool(ctx, ok))
        }
        // (port, &key, &value, &IO_STATUS_BLOCK, &timeout)
        "NtRemoveIoCompletion" => {
            let wait = timeout_ms(memory, arg(4));
            let scratch = u64::from(alloc(ctx, 32));
            let _ = memory.fill_bytes_at(scratch, 0, 32);
            ctx.shared.borrow_mut().last_error = 0;
            let ok = win32(ctx, memory, K32, "GetQueuedCompletionStatus", &[arg(0), scratch, scratch + 8, scratch + 16, u64::from(wait)]);
            let bytes = memory.read_u32_at(scratch).unwrap_or(0);
            let key = memory.read_ptr_at(scratch + 8).unwrap_or(0);
            let value = memory.read_ptr_at(scratch + 16).unwrap_or(0);
            free(ctx, scratch as u32);
            if ok as u32 == 0 && value == 0 {
                return status(match last_error(ctx) {
                    6 => STATUS_INVALID_HANDLE,
                    _ => STATUS_TIMEOUT,
                });
            }
            let _ = memory.write_ptr_at(arg(1), key);
            let _ = memory.write_ptr_at(arg(2), value);
            if arg(3) != 0 {
                let _ = memory.write_ptr_at(arg(3), 0);
                let _ = memory.write_ptr_at(arg(3) + ptr, u64::from(bytes));
            }
            status(STATUS_SUCCESS)
        }
        "LdrAddRefDll" => {
            if arg(0) & !1 != 0 {
                return status(STATUS_INVALID_PARAMETER);
            }
            let base = crate::win32::vmem::images::internal_address(ctx, memory, arg(1));
            if !module_at(ctx, base).is_some_and(|(found, _)| found == base) {
                return status(STATUS_DLL_NOT_FOUND);
            }
            // (LDR_ADDREF_DLL_PIN is GetModuleHandleEx's pin, #2451.)
            crate::win32::modrefs::handle_given(ctx, base, arg(0) as u32);
            status(STATUS_SUCCESS)
        }
        "LdrFindEntryForAddress" => {
            let address = crate::win32::vmem::images::internal_address(ctx, memory, arg(0));
            let Some((base, size)) = module_at(ctx, address) else { return status(STATUS_DLL_NOT_FOUND) };
            let entry = ldr_entry(ctx, memory, base, size);
            if entry == 0 {
                return status(STATUS_NO_MEMORY);
            }
            let _ = memory.write_ptr_at(arg(1), u64::from(entry));
            status(STATUS_SUCCESS)
        }
        // (search path, &flags, &name, &module)
        "LdrGetDllHandle" => {
            let text = String::from_utf16_lossy(&counted_wide(memory, arg(2)));
            let Some(base) = module_named(ctx, memory, &text) else { return status(STATUS_DLL_NOT_FOUND) };
            let public = crate::win32::vmem::images::public_base(memory, base);
            let _ = memory.write_ptr_at(arg(3), public);
            status(STATUS_SUCCESS)
        }
        "RtlQueueWorkItem" => {
            let ok = win32(ctx, memory, K32, "QueueUserWorkItem", &[arg(0), arg(1), arg(2)]);
            status(status_of_bool(ctx, ok))
        }
        "RtlRegisterWait" => {
            let ok = win32(ctx, memory, K32, "RegisterWaitForSingleObject", &a[..6.min(a.len())]);
            status(status_of_bool(ctx, ok))
        }
        "RtlDeregisterWait" => {
            let ok = win32(ctx, memory, K32, "UnregisterWait", &[arg(0)]);
            status(status_of_bool(ctx, ok))
        }
        "RtlDeregisterWaitEx" => {
            let ok = win32(ctx, memory, K32, "UnregisterWaitEx", &[arg(0), arg(1)]);
            status(status_of_bool(ctx, ok))
        }
        "RtlDeleteTimer" => {
            let ok = win32(ctx, memory, K32, "DeleteTimerQueueTimer", &[arg(0), arg(1), arg(2)]);
            status(status_of_bool(ctx, ok))
        }
        "RtlAllocateAndInitializeSid" => {
            let ok = win32(ctx, memory, ADVAPI, "AllocateAndInitializeSid", &a[..11.min(a.len())]);
            status(if ok as u32 != 0 { STATUS_SUCCESS } else { STATUS_NO_MEMORY })
        }
        "RtlFreeSid" => {
            win32(ctx, memory, ADVAPI, "FreeSid", &[arg(0)]);
            Some(0)
        }
        "RtlValidSecurityDescriptor" => Some(u64::from(arg(0) != 0 && memory.read_bytes_at(arg(0), 4).is_some_and(|header| header[0] == 1))),
        // (descriptor, buffer, &size)
        "RtlMakeSelfRelativeSD" | "RtlAbsoluteToSelfRelativeSD" => {
            let Some((control, parts)) = descriptor_parts(memory, arg(0)) else { return status(STATUS_ACCESS_VIOLATION) };
            if name == "RtlAbsoluteToSelfRelativeSD" && control & 0x8000 != 0 {
                return status(STATUS_BAD_DESCRIPTOR_FORMAT);
            }
            let bytes = self_relative(control, &parts);
            let room = memory.read_u32_at(arg(2)).unwrap_or(0);
            if (room as usize) < bytes.len() {
                let _ = memory.write_u32_at(arg(2), bytes.len() as u32);
                return status(STATUS_BUFFER_TOO_SMALL);
            }
            let _ = memory.write_bytes_at(arg(1), &bytes);
            status(STATUS_SUCCESS)
        }
        "RtlGetThreadErrorMode" => Some(u64::from(error_mode_from_win32(win32(ctx, memory, K32, "GetThreadErrorMode", &[]) as u32))),
        "RtlSetThreadErrorMode" => {
            if arg(0) as u32 & !0x70 != 0 {
                return status(STATUS_INVALID_PARAMETER_1);
            }
            let old = win32(ctx, memory, K32, "GetThreadErrorMode", &[]) as u32;
            win32(ctx, memory, K32, "SetThreadErrorMode", &[u64::from(error_mode_to_win32(arg(0) as u32)), 0]);
            if arg(1) != 0 {
                let _ = memory.write_u32_at(arg(1), error_mode_from_win32(old));
            }
            status(STATUS_SUCCESS)
        }
        "RtlWow64EnableFsRedirection" | "RtlWow64EnableFsRedirectionEx" => {
            if ptr == 8 {
                return status(STATUS_NOT_IMPLEMENTED);
            }
            // (Ex: the value turns redirection off, the old one is given.)
            let off = if name == "RtlWow64EnableFsRedirection" { arg(0) as u8 == 0 } else { arg(0) != 0 };
            let scratch = u64::from(alloc(ctx, 8));
            let _ = memory.fill_bytes_at(scratch, 0, 8);
            win32(ctx, memory, K32, "Wow64DisableWow64FsRedirection", &[scratch]);
            let old = memory.read_u32_at(scratch).unwrap_or(0);
            if !off {
                win32(ctx, memory, K32, "Wow64RevertWow64FsRedirection", &[0]);
            }
            free(ctx, scratch as u32);
            if name == "RtlWow64EnableFsRedirectionEx" && arg(1) != 0 {
                let _ = memory.write_u32_at(arg(1), u32::from(old != 0));
            }
            status(STATUS_SUCCESS)
        }
        // (lcid, &name, flags, allocate)
        "RtlLcidToLocaleName" => {
            // The table's name (`nt6::locales`, #2298). Refused: an
            // identifier that is no locale's, the neutral, unspecified and
            // custom default ones (0, 0x1000, 0x2000), and a neutral
            // locale's without flag 2.
            use crate::win32::nt6::locales;
            let (lcid, neutral_allowed) = (arg(0) as u32, arg(2) & 2 != 0);
            if lcid == 0x1400 {
                return status(0xC000_0001); // LOCALE_CUSTOM_UI_DEFAULT: STATUS_UNSUCCESSFUL
            }
            let row = locales::by_lcid(lcid, neutral_allowed).filter(|_| !matches!(lcid, 0 | 0x1000 | 0x2000));
            let Some(row) = row.filter(|_| neutral_allowed || !locales::is_neutral_lcid(lcid)) else {
                return status(STATUS_INVALID_PARAMETER_1);
            };
            let text: Vec<u16> = row.name.encode_utf16().collect();
            if arg(3) as u8 != 0 {
                let buffer = alloc_wide(ctx, memory, &text);
                set_counted(memory, arg(1), (text.len() * 2) as u16, (text.len() * 2 + 2) as u16, u64::from(buffer));
                return status(STATUS_SUCCESS);
            }
            let (_, maximum, buffer) = counted(memory, arg(1));
            if (text.len() + 1) * 2 > maximum as usize {
                return status(STATUS_BUFFER_TOO_SMALL);
            }
            let mut bytes = wide_bytes(&text);
            bytes.extend_from_slice(&[0, 0]);
            let _ = memory.write_bytes_at(buffer, &bytes);
            write_u16(memory, arg(1), (text.len() * 2) as u16);
            status(STATUS_SUCCESS)
        }
        // (name, &lcid, flags)
        "RtlLocaleNameToLcid" => {
            // A locale Windows has data for (`nt6::locales`, #2298: one
            // only shaped like a locale's name is refused here); a
            // neutral one only with flag 2, as its neutral identifier.
            let name = String::from_utf16_lossy(&unicode::read_wstr_at(memory, arg(0)));
            let Some(row) = crate::win32::nt6::locales::by_name(&name) else {
                return status(STATUS_INVALID_PARAMETER_1);
            };
            if row.neutral && arg(2) & 2 == 0 {
                return status(STATUS_INVALID_PARAMETER_1);
            }
            let lcid = if row.neutral { row.neutral_lcid } else { row.lcid };
            let _ = memory.write_u32_at(arg(1), lcid);
            status(STATUS_SUCCESS)
        }
        "RtlFillMemory" => {
            if arg(1) <= 0x7FFF_FFFF {
                let _ = memory.fill_bytes_at(arg(0), arg(2) as u8, arg(1) as usize);
            }
            Some(0)
        }
        "RtlZeroMemory" => {
            if arg(1) <= 0x7FFF_FFFF {
                let _ = memory.fill_bytes_at(arg(0), 0, arg(1) as usize);
            }
            Some(0)
        }
        "RtlMoveMemory" => {
            // (More than the address space's half is no block of memory.)
            let bytes = if arg(2) > 0x7FFF_FFFF { Vec::new() } else { memory.read_bytes_at(arg(1), arg(2) as usize).unwrap_or_default() };
            let _ = memory.write_bytes_at(arg(0), &bytes);
            Some(0)
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "native_tests.rs"]
mod tests;
