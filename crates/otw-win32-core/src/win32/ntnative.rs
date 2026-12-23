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
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

const STATUS_SUCCESS: u32 = 0;
const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;
const STATUS_ACCESS_DENIED: u32 = 0xC000_0022;
const STATUS_OBJECT_NAME_NOT_FOUND: u32 = 0xC000_0034;
const STATUS_NO_TOKEN: u32 = 0xC000_007C;
const STATUS_NOT_IMPLEMENTED: u32 = 0xC000_0002;
const STATUS_INVALID_INFO_CLASS: u32 = 0xC000_0003;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "NtOpenProcess" | "NtOpenThread" => 4,
        "NtOpenProcessToken" => 3,
        "NtOpenProcessTokenEx" | "NtOpenThreadToken" => 4,
        "NtOpenThreadTokenEx" => 5,
        "NtSetInformationThread" => 4,
        "NtImpersonateAnonymousToken" => 1,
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
        _ => return None,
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
pub(crate) fn timeout_milliseconds(memory: &mut dyn GuestMemory, at: u32) -> u32 {
    if at == 0 {
        return u32::MAX;
    }
    let timeout = memory.read_u64(at).unwrap_or(0) as i64;
    native_timeout_ms(timeout, crate::win32::clock::now_filetime())
}

/// `timeout` (relative if negative, else a system time) in milliseconds
/// from `now` (a FILETIME), rounded up: a wait lasts at least the time
/// asked; never INFINITE.
fn native_timeout_ms(timeout: i64, now: u64) -> u32 {
    let units = if timeout < 0 { timeout.unsigned_abs() } else { (timeout as u64).saturating_sub(now) };
    units.div_ceil(10_000).min(u64::from(u32::MAX - 1)) as u32
}

fn kernel(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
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

fn free(ctx: &ApiContext, at: u32) {
    ctx.shared.borrow_mut().heap.free(at);
}

/// OBJECT_ATTRIBUTES' root handle and name.
fn object(memory: &mut dyn GuestMemory, attributes: u32) -> (u32, Option<String>) {
    let ptr = memory.ptr_size();
    if attributes == 0 {
        return (0, None);
    }
    let root = memory.read_ptr(attributes + ptr).unwrap_or(0) as u32;
    let name = memory.read_ptr(attributes + 2 * ptr).unwrap_or(0) as u32;
    if name == 0 {
        return (root, None);
    }
    let Some(head) = memory.read_bytes(name, 2) else {
        return (root, None);
    };
    let length = u16::from_le_bytes([head[0], head[1]]) as usize;
    let buffer = memory.read_ptr(name + ptr).unwrap_or(0) as u32;
    let units: Vec<u16> = memory.read_bytes(buffer, length).unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    (root, Some(String::from_utf16_lossy(&units)))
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

fn wide_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &str) -> u32 {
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
        _ => STATUS_INVALID_PARAMETER,
    }
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let done = |status: u32| Some(ApiOutcome::wide(u64::from(status), count));
    let ptr = memory.ptr_size();
    match name {
        // (&handle, access, attributes, &CLIENT_ID{process, thread}).
        "NtOpenProcess" | "NtOpenThread" => {
            if p(3) == 0 {
                return done(STATUS_INVALID_PARAMETER);
            }
            let id = memory.read_ptr(p(3) + if name == "NtOpenThread" { ptr } else { 0 }).unwrap_or(0) as u32;
            let open = if name == "NtOpenThread" { "OpenThread" } else { "OpenProcess" };
            let handle = kernel(ctx, memory, open, &[p(1), 0, id]);
            if handle == 0 {
                // (Asked for no right, or one its security refuses.)
                let denied = ctx.shared.borrow().last_error == 5;
                return done(if denied { 0xC000_0022 } else { STATUS_INVALID_PARAMETER }); // STATUS_ACCESS_DENIED
            }
            let _ = memory.write_ptr(p(0), u64::from(handle));
            done(STATUS_SUCCESS)
        }
        // (process, access, [attributes,] &token).
        "NtOpenProcessToken" | "NtOpenProcessTokenEx" => {
            let out = if name == "NtOpenProcessToken" { p(2) } else { p(3) };
            let opened = win32(ctx, memory, "ADVAPI32.dll", "OpenProcessToken", &[p(0), p(1), out]) != 0;
            done(if opened { STATUS_SUCCESS } else { STATUS_INVALID_HANDLE })
        }
        // (thread, access, as self, [attributes,] &token).
        "NtOpenThreadToken" | "NtOpenThreadTokenEx" => {
            let out = if name == "NtOpenThreadToken" { p(3) } else { p(4) };
            if win32(ctx, memory, "ADVAPI32.dll", "OpenThreadToken", &[p(0), p(1), p(2), out]) != 0 {
                return done(STATUS_SUCCESS);
            }
            done(if last_error(ctx) == 1008 { STATUS_NO_TOKEN } else { STATUS_INVALID_HANDLE })
        }
        // (thread, class, information, length): ThreadImpersonationToken
        // (5) is SetThreadToken; the rest (hiding from debuggers, …) is
        // accepted.
        "NtSetInformationThread" => {
            if p(1) != 5 {
                return done(STATUS_SUCCESS);
            }
            let token = memory.read_ptr(p(2)).unwrap_or(0) as u32;
            let thread = slot(ctx);
            let _ = memory.write_ptr(thread, u64::from(p(0)));
            let set = win32(ctx, memory, "ADVAPI32.dll", "SetThreadToken", &[thread, token]) != 0;
            free(ctx, thread);
            done(if set { STATUS_SUCCESS } else { STATUS_INVALID_HANDLE })
        }
        // (thread): there is no anonymous logon to act as.
        "NtImpersonateAnonymousToken" => done(STATUS_ACCESS_DENIED),
        // (&section, access, attributes): only the sections other
        // processes made by name (`kobj`); not \KnownDlls.
        "NtOpenSection" => {
            let (_, name) = object(memory, p(2));
            let Some(name) = name else {
                return done(STATUS_INVALID_PARAMETER);
            };
            let short = name.rsplit('\\').next().unwrap_or(&name).to_string();
            if name.to_ascii_lowercase().starts_with("\\knowndlls") {
                return done(STATUS_OBJECT_NAME_NOT_FOUND);
            }
            let text = wide_text(ctx, memory, &short);
            let handle = kernel(ctx, memory, "OpenFileMappingW", &[p(1), 0, text]);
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
            let _ = memory.write_ptr(p(0), u64::from(handle));
            done(STATUS_SUCCESS)
        }
        // (&key, access, attributes[, options]) and NtCreateKey (&key,
        // access, attributes, title index, class, options, &disposition):
        // RegOpenKeyEx and RegCreateKeyEx.
        "NtOpenKey" | "NtOpenKeyEx" | "NtCreateKey" => {
            let (root, key_name) = object(memory, p(2));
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
            let error = if name == "NtCreateKey" {
                let disposition = if p(6) != 0 { p(6) } else { 0 };
                win32(ctx, memory, "ADVAPI32.dll", "RegCreateKeyExW", &[hkey, text, 0, 0, p(5), p(1), 0, out, disposition])
            } else {
                win32(ctx, memory, "ADVAPI32.dll", "RegOpenKeyExW", &[hkey, text, 0, p(1), out])
            };
            let key = memory.read_ptr(out).unwrap_or(0);
            free(ctx, text);
            free(ctx, out);
            if error == 0 {
                let _ = memory.write_ptr(p(0), key);
            }
            done(registry_status(error))
        }
        // (file, &io status, information, length, class): a rename (10,
        // FILE_RENAME_INFORMATION) moves the file the handle was opened
        // on; FILE_BASIC_INFORMATION (4) sets its times (#738); the rest
        // is not done through here.
        "NtSetInformationFile" => {
            if p(4) == 4 {
                if p(3) < 40 {
                    return done(0xC000_0004); // STATUS_INFO_LENGTH_MISMATCH
                }
                return done(match crate::win32::kernel32::set_basic_information(ctx, memory, p(0), p(2)) {
                    Ok(()) => STATUS_SUCCESS,
                    Err(6) => STATUS_INVALID_HANDLE,
                    Err(87) => STATUS_INVALID_PARAMETER,
                    Err(_) => STATUS_ACCESS_DENIED,
                });
            }
            if p(4) != 10 {
                return done(STATUS_INVALID_INFO_CLASS);
            }
            let Some(from) = ctx.shared.borrow().file_paths.get(&p(0)).cloned() else {
                return done(STATUS_INVALID_HANDLE);
            };
            // ReplaceIfExists, the root directory, the name's length, the name.
            let replace = memory.read_bytes(p(2), 1).is_some_and(|b| b[0] != 0);
            let length = memory.read_u32(p(2) + 2 * ptr).unwrap_or(0) as usize;
            let units: Vec<u16> = memory.read_bytes(p(2) + 2 * ptr + 4, length.min(0x8000)).unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let native = String::from_utf16_lossy(&units);
            let Some(to) = crate::win32::ntfile::win32_path(&native) else {
                return done(STATUS_INVALID_PARAMETER);
            };
            let mut from_text = from.clone();
            from_text.push(0);
            // (UTF-8, whole: MoveFileExA takes OTW's own call's so, #706.)
            let mut to_text = to.into_bytes();
            to_text.push(0);
            let block = ctx.shared.borrow_mut().heap.alloc((from_text.len() + to_text.len()) as u32).unwrap_or(0);
            let _ = memory.write_bytes(block, &from_text);
            let _ = memory.write_bytes(block + from_text.len() as u32, &to_text);
            let moved = win32(ctx, memory, "KERNEL32.dll", "MoveFileExA", &[block, block + from_text.len() as u32, u32::from(replace)]) != 0;
            free(ctx, block);
            done(if moved { STATUS_SUCCESS } else { crate::win32::ntfile::status_of(last_error(ctx)) })
        }
        // (process, &base, zero bits, &size, type, protection).
        "NtAllocateVirtualMemory" => {
            if p(0) != u32::MAX {
                return done(STATUS_INVALID_HANDLE);
            }
            let base = memory.read_ptr(p(1)).unwrap_or(0) as u32;
            let size = memory.read_ptr(p(3)).unwrap_or(0) as u32;
            let at = win32(ctx, memory, "KERNEL32.dll", "VirtualAlloc", &[base, size, p(4), p(5)]);
            if at == 0 {
                return done(0xC000_0017); // STATUS_NO_MEMORY
            }
            let _ = memory.write_ptr(p(1), u64::from(at));
            let _ = memory.write_ptr(p(3), u64::from((size + 0xFFF) & !0xFFF));
            done(STATUS_SUCCESS)
        }
        // (process, &base, &size, type).
        "NtFreeVirtualMemory" => {
            if p(0) != u32::MAX {
                return done(STATUS_INVALID_HANDLE);
            }
            let base = memory.read_ptr(p(1)).unwrap_or(0) as u32;
            let size = memory.read_ptr(p(2)).unwrap_or(0) as u32;
            let freed = win32(ctx, memory, "KERNEL32.dll", "VirtualFree", &[base, size, p(3)]) != 0;
            done(if freed { STATUS_SUCCESS } else { STATUS_INVALID_PARAMETER })
        }
        // (process, &base, &size, protection, &old).
        "NtProtectVirtualMemory" => {
            if p(0) != u32::MAX {
                return done(STATUS_INVALID_HANDLE);
            }
            let base = memory.read_ptr(p(1)).unwrap_or(0) as u32;
            let size = memory.read_ptr(p(2)).unwrap_or(0) as u32;
            // A view's refusals have their own status (#1378).
            if let Some(Err(refusal)) = crate::win32::vmem::views::check_protect(ctx, base, size, p(3)) {
                return done(refusal.status.unwrap_or(STATUS_INVALID_PARAMETER));
            }
            let changed = win32(ctx, memory, "KERNEL32.dll", "VirtualProtect", &[base, size, p(3), p(4)]) != 0;
            done(if changed { STATUS_SUCCESS } else { STATUS_INVALID_PARAMETER })
        }
        // (handle, alertable, &timeout): the one wait, alertable (#1412:
        // the calls queued end it with STATUS_USER_APC, NtAlertThread with
        // STATUS_ALERTED).
        "NtWaitForSingleObject" => {
            let milliseconds = timeout_milliseconds(memory, p(2));
            let alertable = p(1) & 0xFF != 0;
            let result = crate::win32::sync::native::wait_objects(ctx, memory, vec![p(0)], false, alertable, milliseconds);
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
            let milliseconds = timeout_milliseconds(memory, p(4));
            let all = p(2) == 0;
            let alertable = p(3) & 0xFF != 0;
            let handles: Vec<u32> = (0..p(0)).map(|i| memory.read_ptr(p(1) + i * ptr).unwrap_or(0) as u32).collect();
            if all && crate::win32::sync::refuse::names_twice(ctx, &handles) {
                return done(STATUS_INVALID_PARAMETER_MIX);
            }
            let result = crate::win32::sync::native::wait_objects(ctx, memory, handles, all, alertable, milliseconds);
            done(if result == u32::MAX { crate::win32::sync::refuse::wait_status(ctx.shared.borrow().last_error) } else { result })
        }
        // (alertable, &interval): a positive interval is a system time.
        "NtDelayExecution" => {
            let milliseconds = timeout_milliseconds(memory, p(1));
            let yield_only = p(1) != 0 && memory.read_u64(p(1)) == Some(0);
            done(crate::win32::sync::native::delay(ctx, memory, p(0) & 0xFF != 0, milliseconds, yield_only))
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
        "RtlCreateHeap" => Some(ApiOutcome::wide(u64::from(win32(ctx, memory, "KERNEL32.dll", "HeapCreate", &[0, p(3), p(2)])), count)),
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
