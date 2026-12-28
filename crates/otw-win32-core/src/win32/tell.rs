//! What one program changes for the whole session, told to the windows of
//! the other processes (#2438), as Windows Server 2022 and 2025 answered
//! `scripts/windows-oracle/tell2438.c` (two processes; run 52309194658,
//! `testdata/tell2438-windows.txt`):
//!
//! - SetSysColors: WM_SYSCOLORCHANGE to every top-level window of every
//!   process (shown or not, enabled or not, the ones another window owns
//!   and those of other threads too; no child and no message-only
//!   window), also when it sets no colour at all. The caller's own
//!   windows get it before the call returns; the other processes' get it
//!   as a message sent without waiting (InSendMessageEx: ISMEX_NOTIFY)
//!   when their threads next look, and the call does not wait for them.
//! - BroadcastSystemMessage(Ex) goes to the same windows, the other
//!   processes' first and the caller's last (none of its own with
//!   BSF_IGNORECURRENTTASK). BSF_POSTMESSAGE posts it (the owned windows
//!   too, unlike PostMessage to HWND_BROADCAST) and BSF_SENDNOTIFYMESSAGE
//!   sends it without waiting: both answer 1 at once. Any other flags
//!   send it and wait for each window in turn (ISMEX_SEND). A query
//!   (BSF_QUERY, with BSF_POSTMESSAGE too) is sent and waited for, and
//!   stops at the first window that answers BROADCAST_QUERY_DENY: 0, that
//!   window in the BSMINFO, the windows after it not asked.
//!
//! - WM_TIMECHANGE: [`time_changed`].
//! - WM_WTSSESSION_CHANGE: [`session`].
//!
//! The functions themselves are where they were (`smallapi`,
//! `user::broadcast_system`, `clock::api`); here is what they share.
//! Not told: the time or zone the shell's own Date and time page sets.
//!
//! Not as Windows: what a sent broadcast answers when a window of the
//! runner's own programs refuses it (0 with ERROR_ACCESS_DENIED there;
//! here nobody refuses, 1), and BSF_FORCEIFHUNG's answer of 32.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// Session notifications: the computer locked and opened again.
#[path = "tell_session.rs"]
pub mod session;

use crate::win32::xmsg::{self, Kind, Message};
use crate::win32::{ApiContext, GuestMemory};

/// The top-level windows of the other processes the calling one may
/// reach (`xmsg::broadcast_reach`), each with its process, the newest
/// first.
pub fn others(ctx: &ApiContext) -> Vec<(u32, u32)> {
    // (Another crate's unit tests share the system's list of windows
    // with each other, and are no part of each other's session: none.)
    #[cfg(all(not(test), feature = "testing"))]
    if crate::unit_tests() {
        return Vec::new();
    }
    xmsg::broadcast_reach(ctx.shared.borrow().pid)
}

/// Tell every window of [`others`] of something the caller changed for
/// the whole session: `message` posted (`Kind::Posted`) or sent without
/// waiting (`Kind::Notify`), each process woken for it.
pub fn tell_others(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind, message: u32, wparam: u32, lparam: u32) {
    let me = ctx.shared.borrow().pid;
    let thread = memory.current_thread();
    for (hwnd, pid) in others(ctx) {
        xmsg::deliver_to(pid, Message { id: 0, high: (0, 0), from: me, thread, hwnd, message, wparam, lparam, wide: true, kind, data: None });
    }
}

const WM_TIMECHANGE: u32 = 0x001E;

/// The clock or the time zone was set (SetSystemTime, SetLocalTime,
/// SetTimeZoneInformation, SetDynamicTimeZoneInformation; each also when
/// it set what there was): WM_TIMECHANGE, wParam and lParam 0, posted to
/// every top-level window of every process, the caller's and the owned
/// ones too; nobody is waited for (tell2438.c, #2438).
pub fn time_changed(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    tell_others(ctx, memory, Kind::Posted, WM_TIMECHANGE, 0, 0);
    let own = crate::win32::user::broadcast_windows(&ctx.shared.borrow().gui, false);
    for hwnd in own {
        let _ = crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", crate::kernel::pe::ImportName::named("PostMessageW"), &[hwnd, WM_TIMECHANGE, 0, 0], 0);
    }
}

#[cfg(test)]
#[path = "tell_tests.rs"]
mod tests;
