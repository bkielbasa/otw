//! USER32's RegisterSuspendResumeNotification and its Unregister, and
//! RegisterPointerDeviceNotifications (#2132): Chromium's power monitor
//! asks for the machine's suspends and resumes, its pointer input for
//! pens and touch screens coming and going.
//!
//! As measured on Windows (windows-oracle `vsc2132.c`, run 51767167001
//! and round b 51767961324, Server 2025 and 2022, x86 and x64 alike;
//! replayed by `powernotify_tests`):
//!
//! - RegisterSuspendResumeNotification(recipient, flags):
//!   DEVICE_NOTIFY_WINDOW_HANDLE (0) takes any recipient (none, a made-up
//!   one, the desktop's) and gives a new 8-aligned handle each time, the
//!   last error 0; DEVICE_NOTIFY_CALLBACK (2) a
//!   DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS (its callback none too). Other
//!   flags (1, a service's, 3, 4): NULL, ERROR_INVALID_PARAMETER.
//! - UnregisterSuspendResumeNotification: TRUE for a handle of its own
//!   (its window destroyed or not), once; again, NULL or a power setting
//!   notification's handle FALSE, ERROR_INVALID_PARAMETER.
//! - RegisterPointerDeviceNotifications(window, range): TRUE for a window
//!   of the process's own (top-level, child, message-only), FALSE with
//!   the last error 0 for one already registered; no window (none,
//!   made-up, destroyed) FALSE and ERROR_INVALID_WINDOW_HANDLE; the
//!   desktop's or another process's window 5 (ERROR_ACCESS_DENIED as the
//!   result), the last error left.
//!
//! OTW's machine never sleeps and its pointer devices do not change: what
//! is registered is never told anything. A callback subscription without
//! parameters (Windows: an access violation) is ERROR_INVALID_PARAMETER.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeSet;

use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

const ERROR_ACCESS_DENIED: u64 = 5;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INVALID_WINDOW_HANDLE: u32 = 1400;
const DEVICE_NOTIFY_WINDOW_HANDLE: u64 = 0;
const DEVICE_NOTIFY_CALLBACK: u64 = 2;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "RegisterSuspendResumeNotification" | "RegisterPointerDeviceNotifications" => 2,
        "UnregisterSuspendResumeNotification" => 1,
        _ => return None,
    })
}

#[derive(Default)]
struct Registered {
    suspend: BTreeSet<u64>,
    made: u64,
    pointers: BTreeSet<u32>,
}

/// A new suspend and resume registration's handle (USER32's and
/// POWRPROF's are the same kind: each one's Unregister takes the other's,
/// `vsc2197.c ppow`, #2197).
pub fn register_suspend(ctx: &ApiContext) -> u64 {
    let mut shared = ctx.shared.borrow_mut();
    let registered = shared.ext.get_mut::<Registered>();
    registered.made += 1;
    let handle = 0x0E13_2000 + 0x10 * registered.made;
    registered.suspend.insert(handle);
    handle
}

/// Unregister the registration `handle`: false if it is none.
pub fn unregister_suspend(ctx: &ApiContext, handle: u64) -> bool {
    ctx.shared.borrow_mut().ext.get_mut::<Registered>().suspend.remove(&handle)
}

fn fail(ctx: &ApiContext, code: u32) -> u64 {
    ctx.shared.borrow_mut().last_error = code;
    0
}

/// `call` of a 64-bit program's whole arguments, a 32-bit one's widened.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let value = match name {
        "RegisterSuspendResumeNotification" => match arg(1) {
            DEVICE_NOTIFY_CALLBACK if arg(0) == 0 => fail(ctx, ERROR_INVALID_PARAMETER),
            DEVICE_NOTIFY_WINDOW_HANDLE | DEVICE_NOTIFY_CALLBACK => {
                let handle = register_suspend(ctx);
                ctx.shared.borrow_mut().last_error = 0;
                handle
            }
            _ => fail(ctx, ERROR_INVALID_PARAMETER),
        },
        "UnregisterSuspendResumeNotification" => {
            if unregister_suspend(ctx, arg(0)) {
                1
            } else {
                fail(ctx, ERROR_INVALID_PARAMETER)
            }
        }
        _ => {
            let hwnd = arg(0) as u32;
            let window = hwnd != 0 && crate::win32::nt6::win32(ctx, memory, "USER32.dll", "IsWindow", &[hwnd]) != 0;
            if !window {
                return Some(ApiOutcome::wide(fail(ctx, ERROR_INVALID_WINDOW_HANDLE), count));
            }
            let pid = ctx.shared.borrow().pid;
            let theirs = hwnd == crate::win32::user::DESKTOP_HWND || crate::win32::kobj::window_process(hwnd).is_some_and(|owner| owner != pid);
            if theirs {
                return Some(ApiOutcome::wide(ERROR_ACCESS_DENIED, count));
            }
            let new = ctx.shared.borrow_mut().ext.get_mut::<Registered>().pointers.insert(hwnd);
            if !new {
                return Some(ApiOutcome::wide(fail(ctx, 0), count));
            }
            1
        }
    };
    Some(ApiOutcome::wide(value, count))
}
