//! NTDLL's native functions a sandbox's broker intercepts in its target
//! and its target calls (Chromium's `g_nt`), over KERNEL32's and
//! ADVAPI32's: processes, threads and their tokens, sections, keys,
//! memory, waits and heaps.
//!
//! The broker needs each of them exported as a system call stub to patch
//! (see `nt::export_stub`); the target's interceptions call the original,
//! which comes here as a system service.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::sync::limits::limited;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const STATUS_SUCCESS: u32 = 0;
const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;
const STATUS_ACCESS_DENIED: u32 = 0xC000_0022;
const STATUS_OBJECT_NAME_NOT_FOUND: u32 = 0xC000_0034;
const STATUS_NOT_IMPLEMENTED: u32 = 0xC000_0002;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "NtOpenProcess" | "NtOpenThread" => 4,
        "NtOpenProcessToken" => 3,
        "NtOpenProcessTokenEx" | "NtOpenThreadToken" => 4,
        "NtOpenThreadTokenEx" => 5,
        "NtSetInformationThread" => 4,
        "NtImpersonateAnonymousToken" => 1,
        "NtQueryInformationToken" => 5,
        "NtAdjustPrivilegesToken" => 6,
        "NtOpenSection" => 3,
        "NtOpenKey" => 3,
        "NtOpenKeyEx" => 4,
        "NtCreateKey" => 7,
        "NtSetInformationFile" => 5,
        "NtAllocateVirtualMemory" => 6,
        "NtFreeVirtualMemory" => 4,
        "NtProtectVirtualMemory" => 5,
        "NtWaitForSingleObject" => 3,
        "NtWaitForMultipleObjects" | "ZwWaitForMultipleObjects" => 5,
        "NtDelayExecution" => 2,
        "NtAlertThread" => 1,
        "NtSuspendProcess" | "NtResumeProcess" => 1,
        "NtTestAlert" => 0,
        "NtQueueApcThread" => 5,
        "RtlCreateHeap" => 6,
        "RtlDestroyHeap" => 1,
        // What a run of the conformance tests found missing (#2255).
        _ => return crate::win32::ntdll_more::arg_count(name),
    })
}

fn win32(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
}

const STATUS_INVALID_PARAMETER_1: u32 = 0xC000_00EF;
const STATUS_INVALID_PARAMETER_MIX: u32 = 0xC000_0030;

/// A native wait's timeout in milliseconds, from the LARGE_INTEGER `at`
/// points to: NULL waits for ever (INFINITE); a negative one is relative,
/// in 100 ns; a positive one is a system time (a FILETIME, the clock
/// GetSystemTimeAsFileTime reads), waited for until then, 0 once it is
/// past (#1412: it counted as 0, and a wait until a given time returned
/// at once). Every Nt call taking its timeout so (the waits,
/// NtDelayExecution, NtSignalAndWaitForSingleObject, NtWaitForKeyedEvent)
/// reads it here.
/// `at` is the program's whole address (#1919).
pub(crate) fn timeout_milliseconds(memory: &mut dyn GuestMemory, at: impl Into<u64>) -> u32 {
    let at = at.into();
    if at == 0 {
        return u32::MAX;
    }
    let timeout = memory.read_u64_at(at).unwrap_or(0) as i64;
    native_timeout_ms(timeout, crate::win32::clock::now_filetime())
}

/// `timeout` (relative if negative, else a system time) in milliseconds
/// from `now` (a FILETIME), rounded up: a wait lasts at least the time
/// asked; never INFINITE.
fn native_timeout_ms(timeout: i64, now: u64) -> u32 {
    let units = if timeout < 0 { timeout.unsigned_abs() } else { (timeout as u64).saturating_sub(now) };
    units.div_ceil(10_000).min(u64::from(u32::MAX - 1)) as u32
}

/// VirtualAlloc, VirtualFree or VirtualProtect as a 64-bit program calls
/// it (`nt`'s, which serves reservations above 4 GiB), its value whole.
fn virtual_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u64 {
    crate::win32::nt::call(ctx, memory, name, args).map_or(0, |o| o.wide.unwrap_or(u64::from(o.value)))
}

pub(crate) fn kernel(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
    if let Some(outcome) = crate::win32::ipc::call(ctx, memory, name, &wide) {
        return outcome.value;
    }
    win32(ctx, memory, "KERNEL32.dll", name, args)
}

fn last_error(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().last_error
}

/// A scratch pointer-sized slot in the process's heap.
fn slot(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow_mut().heap.alloc(8).unwrap_or(0)
}

pub(crate) fn free(ctx: &ApiContext, at: u32) {
    ctx.shared.borrow_mut().heap.free(at);
}

/// A slot for what a call gives through the program's out pointer `out`,
/// or 0 (NULL, which the call refuses as before) for none.
fn slot_for(ctx: &ApiContext, out: u64) -> u32 {
    if out == 0 {
        0
    } else {
        slot(ctx)
    }
}

/// OBJECT_ATTRIBUTES' root handle and name. The structure, its
/// UNICODE_STRING and the string's buffer at their whole addresses: a
/// 64-bit program's may be above 4 GiB (the MSYS2 runtime's are, #1919).
pub(crate) fn object(memory: &mut dyn GuestMemory, attributes: u64) -> (u32, Option<String>) {
    let ptr = u64::from(memory.ptr_size());
    if attributes == 0 {
        return (0, None);
    }
    let root = memory.read_ptr_at(attributes + ptr).unwrap_or(0) as u32;
    let name = memory.read_ptr_at(attributes + 2 * ptr).unwrap_or(0);
    if name == 0 {
        return (root, None);
    }
    let Some(head) = memory.read_bytes_at(name, 2) else {
        return (root, None);
    };
    let length = u16::from_le_bytes([head[0], head[1]]) as usize;
    let buffer = memory.read_ptr_at(name + ptr).unwrap_or(0);
    let units: Vec<u16> = memory.read_bytes_at(buffer, length).unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    (root, Some(String::from_utf16_lossy(&units)))
}

/// The text of the UNICODE_STRING at `at` (its whole address); empty for
/// none.
pub(crate) fn unicode_string_at(memory: &mut dyn GuestMemory, at: u64) -> String {
    if at == 0 {
        return String::new();
    }
    let length = memory.read_bytes_at(at, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]) as usize);
    let buffer = memory.read_ptr_at(at + u64::from(memory.ptr_size())).unwrap_or(0);
    let units: Vec<u16> = memory.read_bytes_at(buffer, length).unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    String::from_utf16_lossy(&units)
}

/// A native key path as (root HKEY, subkey): `\Registry\Machine\x` is
/// HKEY_LOCAL_MACHINE's x, `\Registry\User\x` HKEY_USERS'.
pub fn registry_key(native: &str) -> Option<(u32, String)> {
    let lower = native.to_ascii_lowercase();
    for (prefix, root) in [("\\registry\\machine", 0x8000_0002u32), ("\\registry\\user", 0x8000_0003)] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            if rest.is_empty() || rest.starts_with('\\') {
                let keep = &native[native.len() - rest.len()..];
                return Some((root, keep.trim_start_matches('\\').to_string()));
            }
        }
    }
    None
}

pub(crate) fn wide_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &str) -> u32 {
    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let at = ctx.shared.borrow_mut().heap.alloc(units.len() as u32 * 2).unwrap_or(0);
    let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
    let _ = memory.write_bytes(at, &bytes);
    at
}

/// The status for a registry function's error.
fn registry_status(error: u32) -> u32 {
    match error {
        0 => STATUS_SUCCESS,
        2 => STATUS_OBJECT_NAME_NOT_FOUND,
        5 => STATUS_ACCESS_DENIED,
        6 => STATUS_INVALID_HANDLE,
        // ERROR_KEY_DELETED: STATUS_KEY_DELETED (#2209).
        1018 => 0xC000_017C,
        _ => STATUS_INVALID_PARAMETER,
    }
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    if let Some(outcome) = crate::win32::ntdll_more::call(ctx, memory, name, a) {
        return Some(outcome);
    }
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let done = |status: u32| Some(ApiOutcome::wide(u64::from(status), count));
    let ptr = memory.ptr_size();
    // The program's pointers whole (`arg`): a 64-bit program's structures
    // and outs may be above 4 GiB (#1919). What KERNEL32 and ADVAPI32 give
    // through an out pointer goes to a slot of OTW's first (`slot`).
    match name {
        // (&handle, access, attributes, &CLIENT_ID{process, thread}).
        "NtOpenProcess" | "NtOpenThread" => {
            if arg(3) == 0 {
                return done(STATUS_INVALID_PARAMETER);
            }
            let id = memory.read_ptr_at(arg(3) + if name == "NtOpenThread" { u64::from(ptr) } else { 0 }).unwrap_or(0) as u32;
            let open = if name == "NtOpenThread" { "OpenThread" } else { "OpenProcess" };
            let handle = kernel(ctx, memory, open, &[p(1), 0, id]);
            if handle == 0 {
                // (Asked for no right, or one its security refuses.)
                let denied = ctx.shared.borrow().last_error == 5;
                return done(if denied { 0xC000_0022 } else { STATUS_INVALID_PARAMETER }); // STATUS_ACCESS_DENIED
            }
            let _ = memory.write_ptr_at(arg(0), u64::from(handle));
            done(STATUS_SUCCESS)
        }
        // (process, access, [attributes,] &token).
        // The handle's access, the statuses and the Ex calls' OBJ_INHERIT:
        // `tokopen` (#2371).
        "NtOpenProcessToken" | "NtOpenProcessTokenEx" => {
            let (out, attributes) = if name == "NtOpenProcessToken" { (arg(2), 0) } else { (arg(3), p(2)) };
            let token = slot_for(ctx, out);
            let opened = win32(ctx, memory, "ADVAPI32.dll", "OpenProcessToken", &[p(0), p(1), token]) != 0; // guard: values (a handle, the access, OTW's slot)
            done(crate::win32::tokopen::opened(ctx, memory, opened, p(0), token, out, attributes))
        }
        // (thread, access, as self, [attributes,] &token).
        "NtOpenThreadToken" | "NtOpenThreadTokenEx" => {
            let (out, attributes) = if name == "NtOpenThreadToken" { (arg(3), 0) } else { (arg(4), p(3)) };
            let token = slot_for(ctx, out);
            let opened = out != 0 && win32(ctx, memory, "ADVAPI32.dll", "OpenThreadToken", &[p(0), p(1), p(2), token]) != 0; // guard: values (a handle, the access, a BOOL, OTW's slot)
            done(crate::win32::tokopen::opened(ctx, memory, opened, p(0), token, out, attributes))
        }
        // (thread, class, information, length): ThreadImpersonationToken
        // (5) is SetThreadToken; the rest (hiding from debuggers, …) is
        // accepted.
        "NtSetInformationThread" => {
            if p(1) != 5 {
                return done(STATUS_SUCCESS);
            }
            let token = memory.read_ptr_at(arg(2)).unwrap_or(0) as u32;
            let thread = slot(ctx);
            let _ = memory.write_ptr(thread, u64::from(p(0)));
            let set = win32(ctx, memory, "ADVAPI32.dll", "SetThreadToken", &[thread, token]) != 0;
            free(ctx, thread);
            done(if set { STATUS_SUCCESS } else { STATUS_INVALID_HANDLE })
        }
        // (token, class, buffer, length, &length needed): GetTokenInformation
        // (#1894: the MSYS2 runtime asks for its user and primary group).
        "NtQueryInformationToken" => {
            // (ADVAPI32 takes the buffer and the count whole, `with_whole`.)
            let given = crate::win32::x64::with_whole(ctx, &[arg(0), arg(1), arg(2), arg(3), arg(4)], || {
                win32(ctx, memory, "ADVAPI32.dll", "GetTokenInformation", &[p(0), p(1), p(2), p(3), p(4)]) // guard: values (whole in the scope)
            });
            if given != 0 {
                return done(STATUS_SUCCESS);
            }
            done(match last_error(ctx) {
                122 => 0xC000_0023, // STATUS_BUFFER_TOO_SMALL
                24 => 0xC000_0004,  // STATUS_INFO_LENGTH_MISMATCH
                87 => 0xC000_0003,  // STATUS_INVALID_INFO_CLASS
                5 => STATUS_ACCESS_DENIED,
                _ => STATUS_INVALID_HANDLE,
            })
        }
        // (token, disable all, &new state, length, &previous state,
        // &length needed): AdjustTokenPrivileges; a privilege the token
        // lacks is STATUS_NOT_ALL_ASSIGNED, a success (ERROR_NOT_ALL_ASSIGNED).
        "NtAdjustPrivilegesToken" => {
            ctx.shared.borrow_mut().last_error = 0;
            let adjusted = crate::win32::x64::with_whole(ctx, &[arg(0), arg(1), arg(2), arg(3), arg(4), arg(5)], || {
                win32(ctx, memory, "ADVAPI32.dll", "AdjustTokenPrivileges", &[p(0), p(1), p(2), p(3), p(4), p(5)]) // guard: values (whole in the scope)
            });
            if adjusted == 0 {
                return done(match last_error(ctx) {
                    122 => 0xC000_0023,
                    5 => STATUS_ACCESS_DENIED,
                    _ => STATUS_INVALID_HANDLE,
                });
            }
            done(if last_error(ctx) == 1300 { 0x0000_0106 } else { STATUS_SUCCESS })
        }
        // (thread): there is no anonymous logon to act as.
        "NtImpersonateAnonymousToken" => done(STATUS_ACCESS_DENIED),
        // (&section, access, attributes): only the sections other
        // processes made by name (`kobj`); not \KnownDlls.
        "NtOpenSection" => {
            let (root, name) = object(memory, arg(2));
            // A name in an object directory (Cygwin's, #1894): `ntobject`.
            if root != 0 {
                return crate::win32::ntobject::call(ctx, memory, "NtOpenSection", a);
            }
            let Some(name) = name else {
                return done(STATUS_INVALID_PARAMETER);
            };
            let short = name.rsplit('\\').next().unwrap_or(&name).to_string();
            if name.to_ascii_lowercase().starts_with("\\knowndlls") {
                return done(STATUS_OBJECT_NAME_NOT_FOUND);
            }
            let text = wide_text(ctx, memory, &short);
            let handle = kernel(ctx, memory, "OpenFileMappingW", &[p(1), 0, text]); // guard: values (the access; the name is OTW's)
            free(ctx, text);
            if handle == 0 {
                let denied = ctx.shared.borrow().last_error == 5;
                return done(if denied { STATUS_ACCESS_DENIED } else { STATUS_OBJECT_NAME_NOT_FOUND });
            }
            // The access asked for as it is, without OpenFileMapping's
            // translation of FILE_MAP_COPY and FILE_MAP_EXECUTE (#1368).
            use crate::win32::sync::access;
            if let Some(granted) = access::on_open(access::Kind::Section, p(1)) {
                access::set_of(ctx, access::Kind::Section, handle, granted);
            }
            let _ = memory.write_ptr_at(arg(0), u64::from(handle));
            done(STATUS_SUCCESS)
        }
        // (&key, access, attributes[, options]) and NtCreateKey (&key,
        // access, attributes, title index, class, options, &disposition):
        // RegOpenKeyEx and RegCreateKeyEx.
        "NtOpenKey" | "NtOpenKeyEx" | "NtCreateKey" => {
            let (root, key_name) = object(memory, arg(2));
            let key_name = key_name.unwrap_or_default();
            let (hkey, subkey) = if root != 0 {
                (root, key_name)
            } else {
                match registry_key(&key_name) {
                    Some(found) => found,
                    None => return done(STATUS_OBJECT_NAME_NOT_FOUND),
                }
            };
            let text = wide_text(ctx, memory, &subkey);
            let out = slot(ctx);
            let disposition = if name == "NtCreateKey" { slot_for(ctx, arg(6)) } else { 0 };
            // (p(1) the access, p(5) the options: values.)
            let error = if name == "NtCreateKey" {
                win32(ctx, memory, "ADVAPI32.dll", "RegCreateKeyExW", &[hkey, text, 0, 0, p(5), p(1), 0, out, disposition]) // guard: values
            } else {
                win32(ctx, memory, "ADVAPI32.dll", "RegOpenKeyExW", &[hkey, text, 0, p(1), out]) // guard: values
            };
            let key = memory.read_ptr(out).unwrap_or(0);
            free(ctx, text);
            free(ctx, out);
            if disposition != 0 {
                // (A DWORD, in the slot's low half.)
                let value = memory.read_u32(disposition).unwrap_or(0);
                if error == 0 {
                    let _ = memory.write_u32_at(arg(6), value);
                }
                free(ctx, disposition);
            }
            if error == 0 {
                let _ = memory.write_ptr_at(arg(0), key);
            }
            done(registry_status(error))
        }
        // (file, &io status, information, length, class): `ntfile::set`
        // (a rename, a link, the times and attributes, the disposition, the
        // position, the end, a pipe's modes, a completion port, #1599).
        // A socket's is its leaf's (#1596).
        "NtSetInformationFile" => crate::win32::ntfile::query::leaf_answer(ctx, memory, name, a).or_else(|| done(crate::win32::ntfile::set::set_information(ctx, memory, a))),
        // (process, &base, zero bits, &size, type, protection).
        "NtAllocateVirtualMemory" => {
            if p(0) != u32::MAX {
                return done(STATUS_INVALID_HANDLE);
            }
            // The base and size whole, as VirtualAlloc takes them (a
            // reservation above 4 GiB, #1919).
            let base = memory.read_ptr_at(arg(1)).unwrap_or(0);
            let size = memory.read_ptr_at(arg(3)).unwrap_or(0);
            let at = virtual_call(ctx, memory, "VirtualAlloc", &[base, size, arg(4), arg(5)]);
            if at == 0 {
                return done(0xC000_0017); // STATUS_NO_MEMORY
            }
            let rounded = if base == 0 {
                (size + 0xFFF) & !0xFFF
            } else {
                ((base.saturating_add(size) + 0xFFF) & !0xFFF).saturating_sub(at)
            };
            let _ = memory.write_ptr_at(arg(1), at);
            let _ = memory.write_ptr_at(arg(3), rounded);
            done(STATUS_SUCCESS)
        }
        // (process, &base, &size, type).
        "NtFreeVirtualMemory" => {
            if p(0) != u32::MAX {
                return done(STATUS_INVALID_HANDLE);
            }
            let base = memory.read_ptr_at(arg(1)).unwrap_or(0);
            let size = memory.read_ptr_at(arg(2)).unwrap_or(0);
            let freed = virtual_call(ctx, memory, "VirtualFree", &[base, size, arg(3)]) != 0;
            if freed && p(3) == 0x4000 && size != 0 {
                let aligned = base & !0xFFF;
                let end = (base.saturating_add(size) + 0xFFF) & !0xFFF;
                let _ = memory.write_ptr_at(arg(1), aligned);
                let _ = memory.write_ptr_at(arg(2), end.saturating_sub(aligned));
            }
            done(if freed { STATUS_SUCCESS } else { STATUS_INVALID_PARAMETER })
        }
        // (process, &base, &size, protection, &old).
        "NtProtectVirtualMemory" => {
            if p(0) != u32::MAX {
                return done(STATUS_INVALID_HANDLE);
            }
            let base = memory.read_ptr_at(arg(1)).unwrap_or(0);
            let size = memory.read_ptr_at(arg(2)).unwrap_or(0);
            // A view's refusals have their own status (#1378).
            if let (Ok(low), Ok(length)) = (u32::try_from(base), u32::try_from(size)) {
                if let Some(Err(refusal)) = crate::win32::vmem::views::check_protect(ctx, low, length, p(3)) {
                    return done(refusal.status.unwrap_or(STATUS_INVALID_PARAMETER));
                }
            }
            let changed = virtual_call(ctx, memory, "VirtualProtect", &[base, size, arg(3), arg(4)]) != 0;
            if changed {
                let aligned = base & !0xFFF;
                let end = (base.saturating_add(size.max(1)) + 0xFFF) & !0xFFF;
                let _ = memory.write_ptr_at(arg(1), aligned);
                let _ = memory.write_ptr_at(arg(2), end.saturating_sub(aligned));
            }
            done(if changed { STATUS_SUCCESS } else { STATUS_INVALID_PARAMETER })
        }
        // (handle, alertable, &timeout): the one wait, alertable (#1412:
        // the calls queued end it with STATUS_USER_APC, NtAlertThread with
        // STATUS_ALERTED).
        "NtWaitForSingleObject" => {
            let alertable = p(1) & 0xFF != 0;
            let result = limited(ctx, memory, "NtWaitForSingleObject", a, |memory| timeout_milliseconds(memory, arg(2)), |memory, limit| {
                crate::win32::sync::native::wait_objects(ctx, memory, vec![p(0)], false, alertable, limit.ms())
            });
            // (STATUS_INVALID_HANDLE, or STATUS_ACCESS_DENIED for a handle
            // without SYNCHRONIZE or of a kind that cannot be waited on,
            // #1373.)
            done(if result == u32::MAX { crate::win32::sync::refuse::wait_status(ctx.shared.borrow().last_error) } else { result })
        }
        // (count, &handles, wait type: 0 all, 1 any, alertable, &timeout):
        // the NTSTATUS (#1381; a count of 0 or over 64 is
        // STATUS_INVALID_PARAMETER_1, one object twice in a wait for all
        // STATUS_INVALID_PARAMETER_MIX, measured in #1373).
        "NtWaitForMultipleObjects" | "ZwWaitForMultipleObjects" => {
            if !(1..=64).contains(&p(0)) {
                return done(STATUS_INVALID_PARAMETER_1);
            }
            let all = p(2) == 0;
            let alertable = p(3) & 0xFF != 0;
            let handles: Vec<u32> = (0..p(0)).map(|i| memory.read_ptr_at(arg(1) + u64::from(i * ptr)).unwrap_or(0) as u32).collect();
            if all && crate::win32::sync::refuse::names_twice(ctx, &handles) {
                return done(STATUS_INVALID_PARAMETER_MIX);
            }
            let result = limited(ctx, memory, "NtWaitForMultipleObjects", a, |memory| timeout_milliseconds(memory, arg(4)), |memory, limit| {
                crate::win32::sync::native::wait_objects(ctx, memory, handles, all, alertable, limit.ms())
            });
            done(if result == u32::MAX { crate::win32::sync::refuse::wait_status(ctx.shared.borrow().last_error) } else { result })
        }
        // (alertable, &interval): a positive interval is a system time.
        "NtDelayExecution" => {
            let yield_only = arg(1) != 0 && memory.read_u64_at(arg(1)) == Some(0);
            done(limited(ctx, memory, "NtDelayExecution", a, |memory| timeout_milliseconds(memory, arg(1)), |memory, limit| {
                crate::win32::sync::native::delay(ctx, memory, p(0) & 0xFF != 0, limit.ms(), yield_only)
            }))
        }
        // (thread).
        "NtAlertThread" => done(crate::win32::sync::native::alert_thread(ctx, memory, p(0))),
        "NtTestAlert" => done(crate::win32::sync::native::test_alert(ctx, memory)),
        // (process): every thread of another process suspended or resumed
        // once (#1108).
        "NtSuspendProcess" | "NtResumeProcess" => done(crate::win32::sync::nt_suspend_process(ctx, memory, p(0), name == "NtSuspendProcess")),
        // (thread, routine, first, second, third): `routine(first, second,
        // third)` on its next alertable wait.
        "NtQueueApcThread" => done(crate::win32::sync::native::queue_apc(ctx, memory, p(0), arg(1), [arg(2), arg(3), arg(4)])),
        // (flags, base, reserve, commit, lock, parameters): HeapCreate.
        "RtlCreateHeap" => Some(ApiOutcome::wide(u64::from(win32(ctx, memory, "KERNEL32.dll", "HeapCreate", &[p(0) & 0x4_0000, p(3), p(2)])), count)),
        "RtlDestroyHeap" => {
            win32(ctx, memory, "KERNEL32.dll", "HeapDestroy", &[p(0)]);
            Some(ApiOutcome::wide(0, count))
        }
        _ => {
            let _ = STATUS_NOT_IMPLEMENTED;
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_key_paths_are_registry_roots() {
        assert_eq!(registry_key("\\Registry\\Machine\\Software\\Classes"), Some((0x8000_0002, "Software\\Classes".to_string())));
        assert_eq!(registry_key("\\REGISTRY\\USER\\S-1-5-21-1_Classes"), Some((0x8000_0003, "S-1-5-21-1_Classes".to_string())));
        assert_eq!(registry_key("\\Registry\\Machine"), Some((0x8000_0002, String::new())));
        assert_eq!(registry_key("\\Registry\\MachineX"), None);
        assert_eq!(registry_key("\\Device\\KsecDD"), None);
    }

    #[test]
    fn a_positive_timeout_is_a_system_time_and_a_negative_one_relative() {
        const NOW: u64 = 133_000_000_000_000_000;
        // Relative, in 100 ns: rounded up to the millisecond.
        assert_eq!(native_timeout_ms(-10_000, NOW), 1);
        assert_eq!(native_timeout_ms(-1, NOW), 1);
        assert_eq!(native_timeout_ms(-25_000_000, NOW), 2_500);
        // Absolute: until then; at once once past (and 0, 1601).
        assert_eq!(native_timeout_ms((NOW + 3_000_000) as i64, NOW), 300);
        assert_eq!(native_timeout_ms(NOW as i64, NOW), 0);
        assert_eq!(native_timeout_ms((NOW - 10_000_000) as i64, NOW), 0);
        assert_eq!(native_timeout_ms(0, NOW), 0);
        // Never INFINITE, however far.
        assert_eq!(native_timeout_ms(i64::MIN, NOW), u32::MAX - 1);
        assert_eq!(native_timeout_ms(i64::MAX, NOW), u32::MAX - 1);
    }

    #[test]
    fn every_function_has_its_arguments_counted() {
        for name in ["NtOpenProcessTokenEx", "NtOpenThreadTokenEx", "NtSetInformationThread", "NtOpenKey", "NtCreateKey", "NtSetInformationFile", "RtlCreateHeap"] {
            assert!(arg_count(name).is_some(), "{name}");
        }
    }
}
