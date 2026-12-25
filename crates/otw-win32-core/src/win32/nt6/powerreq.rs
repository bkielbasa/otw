//! KERNEL32's power requests (PowerCreateRequest, PowerSetRequest,
//! PowerClearRequest) and POWRPROF's PowerRegisterSuspendResumeNotification
//! and its Unregister (#2197: VS Code's Code.exe imports the first,
//! Electron's power save blocker keeps the display or the system awake
//! with them; Chromium looks the second up in powrprof.dll).
//!
//! As measured on Windows (`scripts/windows-oracle/vsc2197.c`, sections
//! `power` and `ppow`, Server 2025 and 2022, x86 and x64 alike;
//! `testdata/vsc2197-windows.txt`):
//!
//! - PowerCreateRequest(context): a handle (4-aligned, its handle flags
//!   0; waiting on it fails with ERROR_ACCESS_DENIED). The context's
//!   Version must be POWER_REQUEST_CONTEXT_VERSION (0) and its Flags have
//!   exactly one of POWER_REQUEST_CONTEXT_SIMPLE_STRING (1) and
//!   _DETAILED_STRING (2) (other bits are not looked at), a simple string
//!   neither NULL nor empty: else INVALID_HANDLE_VALUE with
//!   ERROR_INVALID_PARAMETER. No context at all gives a handle.
//! - PowerSetRequest(request, type): types 0-3 (display, system, away
//!   mode, execution) count up, each on its own; another type
//!   ERROR_NOT_SUPPORTED. PowerClearRequest counts down; at 0
//!   ERROR_NOT_SUPPORTED. NULL, a handle of another kind (an event) or a
//!   closed one: ERROR_INVALID_HANDLE. CloseHandle closes it.
//! - PowerRegisterSuspendResumeNotification(flags, recipient, &handle):
//!   only DEVICE_NOTIFY_CALLBACK (2), its DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS'
//!   callback NULL too: ERROR_SUCCESS and an 8-aligned handle, the last
//!   error left alone; a window (0), 1 or 4: ERROR_INVALID_PARAMETER, the
//!   handle out untouched. PowerUnregisterSuspendResumeNotification:
//!   ERROR_SUCCESS once, then (and for NULL) ERROR_INVALID_PARAMETER. The
//!   handles are USER32's RegisterSuspendResumeNotification's: each
//!   Unregister takes the other's.
//!
//! OTW's machine never sleeps and its display never turns off: what is
//! asked is kept and never acts. Where Windows faults (no parameters or no
//! handle out for powrprof), OTW answers ERROR_INVALID_PARAMETER;
//! DuplicateHandle of a request, ERROR_ACCESS_DENIED on Windows, is OTW's
//! ERROR_INVALID_HANDLE.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use super::{fail, set_error};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_NOT_SUPPORTED: u32 = 50;
const ERROR_INVALID_PARAMETER: u32 = 87;
const DEVICE_NOTIFY_CALLBACK: u64 = 2;
const INVALID_HANDLE_VALUE: u64 = u64::MAX;

/// The process's power requests: each handle's counts of the four types.
#[derive(Default)]
pub struct Requests(pub BTreeMap<u32, [u32; 4]>);

/// Whether `handle` is one of the process's power requests.
pub fn is_request(shared: &crate::win32::SharedState, handle: u32) -> bool {
    shared.ext.find::<Requests>().is_some_and(|r| r.0.contains_key(&handle))
}

/// CloseHandle of a power request: true if it was one.
pub fn close(ctx: &ApiContext, handle: u32) -> bool {
    ctx.shared.borrow_mut().ext.find_mut::<Requests>().is_some_and(|r| r.0.remove(&handle).is_some())
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "PowerCreateRequest" | "PowerUnregisterSuspendResumeNotification" => 1,
        "PowerSetRequest" | "PowerClearRequest" => 2,
        "PowerRegisterSuspendResumeNotification" => 3,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    Some(match name {
        "PowerCreateRequest" => match create(ctx, memory, arg(0)) {
            Ok(handle) => u64::from(handle),
            Err(error) => {
                set_error(ctx, error);
                if memory.ptr_size() == 8 { INVALID_HANDLE_VALUE } else { u64::from(u32::MAX) }
            }
        },
        "PowerSetRequest" | "PowerClearRequest" => match change(ctx, arg(0) as u32, arg(1), name == "PowerSetRequest") {
            Ok(()) => 1,
            Err(error) => fail(ctx, error),
        },
        // (flags, recipient, &handle): an error code; the last error stays.
        "PowerRegisterSuspendResumeNotification" => {
            if arg(0) != DEVICE_NOTIFY_CALLBACK || arg(1) == 0 || arg(2) == 0 {
                return Some(u64::from(ERROR_INVALID_PARAMETER));
            }
            let handle = crate::win32::powernotify::register_suspend(ctx);
            match memory.write_ptr_at(arg(2), handle) {
                Some(()) => 0,
                None => {
                    crate::win32::powernotify::unregister_suspend(ctx, handle);
                    u64::from(ERROR_INVALID_PARAMETER)
                }
            }
        }
        _ => {
            if crate::win32::powernotify::unregister_suspend(ctx, arg(0)) {
                0
            } else {
                u64::from(ERROR_INVALID_PARAMETER)
            }
        }
    })
}

/// PowerCreateRequest's REASON_CONTEXT (Version, Flags, then the reason:
/// a simple string's pointer, or a detailed string's module, id, count
/// and strings).
fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, context: u64) -> Result<u32, u32> {
    if context != 0 {
        let version = memory.read_u32_at(context).ok_or(ERROR_INVALID_PARAMETER)?;
        let flags = memory.read_u32_at(context + 4).ok_or(ERROR_INVALID_PARAMETER)?;
        if version != 0 || flags & 3 == 0 || flags & 3 == 3 {
            return Err(ERROR_INVALID_PARAMETER);
        }
        if flags & 1 != 0 {
            let text = memory.read_ptr_at(context + 8).unwrap_or(0);
            if text == 0 || memory.read_u16_at(text).unwrap_or(0) == 0 {
                return Err(ERROR_INVALID_PARAMETER);
            }
        }
    }
    let mut shared = ctx.shared.borrow_mut();
    let handle = shared.alloc_kernel_handle().ok_or(ERROR_INVALID_PARAMETER)?;
    shared.ext.get_mut::<Requests>().0.insert(handle, [0; 4]);
    Ok(handle)
}

fn change(ctx: &ApiContext, handle: u32, kind: u64, set: bool) -> Result<(), u32> {
    let mut shared = ctx.shared.borrow_mut();
    let Some(counts) = shared.ext.get_mut::<Requests>().0.get_mut(&handle) else { return Err(ERROR_INVALID_HANDLE) };
    let Some(count) = counts.get_mut(kind as usize).filter(|_| kind < 4) else { return Err(ERROR_NOT_SUPPORTED) };
    if set {
        *count += 1;
    } else if *count == 0 {
        return Err(ERROR_NOT_SUPPORTED);
    } else {
        *count -= 1;
    }
    Ok(())
}

#[cfg(test)]
#[path = "powerreq_tests.rs"]
mod tests;
