//! The shell window of a desktop: SetShellWindow, SetShellWindowEx and
//! GetShellWindow (#2393; scripts/windows-oracle/msg2392.c `shell`, run
//! 52422482083). A desktop a program makes has none until a thread on it
//! gives it one, a top-level window that is not topmost; it keeps that one
//! until the window is destroyed. The window goes last in the Z order and
//! stays there wherever SetWindowPos places it, never topmost. The
//! default desktop's is the shell's own on Windows, so a program is
//! refused there; OTW's shell has no such window, and GetShellWindow
//! answers 0 on it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::desktop::{thread_desktop, DEFAULT_DESKTOP};
use super::{pid, refuse, with, ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER};
use crate::win32::user::{names_no_window, put_last, WS_CHILD, WS_EX_TOPMOST};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

const ERROR_INVALID_WINDOW_HANDLE: u32 = 1400;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetShellWindow" => 0,
        "SetShellWindow" => 1,
        "SetShellWindowEx" => 2,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let (me, thread) = (pid(ctx), memory.current_thread());
    let desktop = with(|r| thread_desktop(r, me, thread));
    let now = shell_window(ctx, desktop);
    if name == "GetShellWindow" {
        return Some(ApiOutcome::wide(u64::from(now), count));
    }
    // (SetShellWindowEx's second is the window with the desktop's icons,
    // which nothing here asks for.)
    let hwnd = args.first().copied().unwrap_or(0) as u32;
    if hwnd == 0 || names_no_window(ctx, hwnd) {
        return refuse(ctx, ERROR_INVALID_WINDOW_HANDLE, 0, count);
    }
    let kind = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.style & WS_CHILD != 0, w.ex_style & WS_EX_TOPMOST != 0));
    match kind {
        Some((false, false)) if desktop != DEFAULT_DESKTOP && now == 0 => {
            with(|r| r.objects.shell_windows.insert(desktop, hwnd));
            put_last(&mut ctx.shared.borrow_mut().gui, hwnd);
            Some(ApiOutcome::wide(1, count))
        }
        Some((true, _) | (_, true)) => refuse(ctx, ERROR_INVALID_PARAMETER, 0, count),
        _ => refuse(ctx, ERROR_ACCESS_DENIED, 0, count),
    }
}

/// The shell window of `desktop`, 0 for none (one whose process ended too).
fn shell_window(ctx: &ApiContext, desktop: u32) -> u32 {
    let hwnd = with(|r| r.objects.shell_windows.get(&desktop).copied()).unwrap_or(0);
    if hwnd != 0 && names_no_window(ctx, hwnd) {
        return 0;
    }
    hwnd
}

/// Window `hwnd` is destroyed: its desktop has no shell window (another
/// window may get its handle).
pub fn window_destroyed(hwnd: u32) {
    with(|r| r.objects.shell_windows.retain(|_, w| *w != hwnd));
}

/// Whether `hwnd` is a desktop's shell window.
pub fn is_shell_window(hwnd: u32) -> bool {
    with(|r| r.objects.shell_windows.values().any(|&w| w == hwnd))
}
