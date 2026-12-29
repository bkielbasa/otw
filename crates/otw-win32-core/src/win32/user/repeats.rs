//! A key-down's repeat count, and Alt's messages as PM_NOREMOVE shows them
//! (#2287).
//!
//! Measured on Windows Server 2025 and 2022 (windows-oracle
//! `altmenu2286.c`, `testdata/altmenu2286-windows.txt`): a key that goes
//! down again while its key-down is the last key message of the queue and
//! not taken makes no message of its own. The count in the low word of
//! the waiting one goes up by one, whether PM_NOREMOVE has shown it or not
//! and with a pointer move or a posted message between; the rest of its
//! lParam stays the first press's, and its one WM_CHAR carries the same
//! lParam. It must be the same key: the scan code, the extended flag and
//! (KEYEVENTF_UNICODE) the character. A key-up or another key between
//! keeps the two apart.
//!
//! OTW makes messages of the raw input lazily, so the later press is
//! looked for each time the thread looks at its queue ([`merge`]).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::RawInput;

const COUNT: u32 = 0xFFFF;
const PREVIOUS: u32 = 1 << 30;

fn pointer_move(message: &GuestMessage) -> bool {
    matches!(message.message, WM_MOUSEMOVE | WM_NCMOUSEMOVE)
}

/// Where in the raw input the key waits that goes down again for the last
/// key message of `thread`'s queue (pointer moves passed over), if one
/// does.
fn again(gui: &GuiState, thread: u32) -> Option<usize> {
    let last = gui.queue.iter().rev().find(|m| !pointer_move(m))?;
    if !matches!(last.message, WM_KEYDOWN | WM_SYSKEYDOWN) || !owned_by(gui, last.hwnd, thread) {
        return None;
    }
    let (at, event) = gui.input.iter().enumerate().find(|(_, e)| !matches!(e, RawInput::Move { .. }))?;
    (matches!(event, RawInput::Key { down: true, .. }) && Some(*event) == gui.last_key_down).then_some(at)
}

/// The keys waiting in the raw input that go down again for `thread`'s
/// last key message, counted in it.
pub(super) fn merge(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32) {
    loop {
        let event = {
            let mut shared = ctx.shared.borrow_mut();
            let Some(event) = again(&shared.gui, thread).and_then(|at| shared.gui.input.remove(at)) else { return };
            crate::win32::keystate::held::delivered(&event);
            shared.gui.last_input = shared.ticks();
            event
        };
        let before = ctx.shared.borrow().gui.queue.len();
        route_input(ctx, memory, event);
        let gui = &mut ctx.shared.borrow_mut().gui;
        if gui.queue.len() != before + 1 || !count(gui) {
            return;
        }
    }
}

/// The key-down just queued counted in the key message before it, when the
/// two are the same but for the count and previous-state bit (the first
/// press's stays, #2577) and typed the same. Whether it was.
fn count(gui: &mut GuiState) -> bool {
    let Some(again) = gui.queue.back().copied() else { return false };
    let Some(at) = (0..gui.queue.len() - 1).rev().find(|&at| !pointer_move(&gui.queue[at])) else { return false };
    let first = gui.queue[at];
    let mask = !(COUNT | PREVIOUS);
    let same = (first.hwnd, first.message, first.wparam, first.lparam & mask) == (again.hwnd, again.message, again.wparam, again.lparam & mask);
    if !same || first.lparam & COUNT == COUNT {
        return false;
    }
    // (Both are key-downs from the input: `keystate::queued` has them, the
    // second one last.)
    let last = gui.queued_keys.len().saturating_sub(1);
    let Some(second) = gui.queued_keys.back().filter(|q| q.message == again).map(|q| q.press) else { return false };
    let Some(one) = (0..last).rev().find(|&at| gui.queued_keys[at].message == first) else { return false };
    let press = gui.queued_keys[one].press;
    // What each typed (a dead key pressed twice types its accent the
    // second time: two messages).
    let typed = |gui: &GuiState, press: u32| -> Vec<(u32, u32)> { gui.pending_chars.iter().chain(gui.later_chars.iter()).filter(|c| c.key == press).map(|c| (c.message, c.wparam)).collect() };
    if typed(gui, press) != typed(gui, second) {
        return false;
    }
    gui.queue.pop_back();
    gui.queued_keys.pop_back();
    gui.pending_chars.retain(|c| c.key != second);
    gui.later_chars.retain(|c| c.key != second);
    let lparam = first.lparam + 1;
    gui.queue[at].lparam = lparam;
    gui.queued_keys[one].message.lparam = lparam;
    let GuiState { pending_chars, later_chars, .. } = gui;
    for c in pending_chars.iter_mut().chain(later_chars.iter_mut()).filter(|c| c.key == press) {
        c.msg.lparam = lparam;
    }
    true
}

/// `message` as PM_NOREMOVE shows it: the context bit (29) of Alt's own
/// message is Alt as the thread has it before that message, so its release
/// has it (0xE0380001, taken 0xC0380001) and its press under Ctrl has not
/// (0x00380001, taken 0x20380001).
pub(super) fn shown(gui: &GuiState, message: GuestMessage) -> GuestMessage {
    if message.wparam != 0x12 {
        return message;
    }
    let held = gui.keys[0x12] & 0x80 != 0;
    let lparam = match message.message {
        WM_KEYUP | WM_SYSKEYUP if held => message.lparam | 1 << 29,
        WM_KEYDOWN if !held => message.lparam & !(1 << 29),
        _ => return message,
    };
    GuestMessage { lparam, ..message }
}
