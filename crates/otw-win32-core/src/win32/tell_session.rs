//! WTSRegisterSessionNotification and WM_WTSSESSION_CHANGE (#2438), as
//! Windows Server 2025 and 2022 answered `tell2438.c` (run 52309194658,
//! `testdata/tell2438-windows.txt`):
//!
//! - A window of the calling process registers, for this session or all
//!   (flags 0 or 1), as often as it is asked; a message-only one too.
//!   Other flags, no window and a handle that is no window are
//!   ERROR_INVALID_PARAMETER; another process's window is
//!   ERROR_WINDOW_OF_OTHER_THREAD.
//! - WTSUnRegisterSessionNotification takes one registration back each
//!   time, and fails with ERROR_FILE_NOT_FOUND when the window has none
//!   left (ERROR_INVALID_PARAMETER for a handle that is no window).
//! - The session locked: WM_WTSSESSION_CHANGE with wParam
//!   WTS_SESSION_LOCK (7) and lParam the session's id, posted to the
//!   registered windows only.
//!
//! The registrations are the session's: the shell, which locks the
//! computer and opens it again, tells them ([`changed`]). Not measured (a
//! runner cannot unlock): WTS_SESSION_UNLOCK (8), which goes the same
//! way here; and whether a window registered twice is told twice (here
//! once). Logging off ends the session's programs and logging on starts
//! with none, so neither has anybody to tell.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::Mutex;

use crate::win32::xmsg::{self, Kind, Message};
use crate::win32::{kobj, ApiContext};

pub const WM_WTSSESSION_CHANGE: u32 = 0x02B1;
pub const WTS_SESSION_LOCK: u32 = 7;
pub const WTS_SESSION_UNLOCK: u32 = 8;
/// The one session's id (WTSQuerySessionInformation's WTS_SESSION_ID).
pub const SESSION_ID: u32 = 1;
const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_WINDOW_OF_OTHER_THREAD: u32 = 1408;

/// Each registration: the window's process and the window.
static WATCHERS: Mutex<Vec<(u32, u32)>> = Mutex::new(Vec::new());

#[cfg(any(test, feature = "testing"))]
std::thread_local! {
    /// A unit test's own registrations.
    static TEST_WATCHERS: std::cell::RefCell<Vec<(u32, u32)>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn with<R>(f: impl FnOnce(&mut Vec<(u32, u32)>) -> R) -> R {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_WATCHERS.with(|w| f(&mut w.borrow_mut()));
    }
    f(&mut WATCHERS.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
}

/// Whether `hwnd` is a window of the calling process (Ok), of another
/// one, or none.
fn own_window(ctx: &ApiContext, hwnd: u32) -> Result<u32, u32> {
    let shared = ctx.shared.borrow();
    if hwnd != 0 && shared.gui.windows.iter().any(|w| w.hwnd == hwnd) {
        return Ok(shared.pid);
    }
    let me = shared.pid;
    drop(shared);
    match kobj::with(|k| k.window_process(hwnd)) {
        Some(pid) if hwnd != 0 && pid != me => Err(ERROR_WINDOW_OF_OTHER_THREAD),
        _ => Err(ERROR_INVALID_PARAMETER),
    }
}

/// WTSRegisterSessionNotification(window, flags).
pub fn register(ctx: &ApiContext, hwnd: u32, flags: u32) -> Result<(), u32> {
    if flags > 1 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let pid = own_window(ctx, hwnd)?;
    with(|w| w.push((pid, hwnd)));
    Ok(())
}

/// WTSUnRegisterSessionNotification(window): one registration less.
pub fn unregister(ctx: &ApiContext, hwnd: u32) -> Result<(), u32> {
    let pid = own_window(ctx, hwnd).map_err(|_| ERROR_INVALID_PARAMETER)?;
    with(|w| match w.iter().position(|&one| one == (pid, hwnd)) {
        Some(index) => {
            w.remove(index);
            Ok(())
        }
        None => Err(ERROR_FILE_NOT_FOUND),
    })
}

/// A window is gone, and its registrations with it.
pub fn window_destroyed(pid: u32, hwnd: u32) {
    with(|w| w.retain(|&one| one != (pid, hwnd)));
}

pub fn process_ended(pid: u32) {
    with(|w| w.retain(|one| one.0 != pid));
}

/// The session changed (`what`: WTS_SESSION_LOCK, WTS_SESSION_UNLOCK):
/// each registered window is posted WM_WTSSESSION_CHANGE, and its
/// process woken. How many windows.
pub fn changed(what: u32) -> usize {
    let mut windows = with(|w| w.clone());
    windows.sort_unstable();
    windows.dedup();
    for &(pid, hwnd) in &windows {
        xmsg::deliver_to(pid, Message { id: 0, high: (0, 0), from: 0, thread: 0, hwnd, message: WM_WTSSESSION_CHANGE, wparam: what, lparam: SESSION_ID, wide: true, kind: Kind::Posted, data: None });
    }
    windows.len()
}

#[cfg(test)]
pub fn testing_reset() {
    with(|w| w.clear());
}
