//! What a wait in MsgWaitForMultipleObjects(Ex) asks for besides its
//! handles (#2497): the kinds of input its wake mask names, and whether
//! input the thread already looked at counts (MWMO_INPUTAVAILABLE).
//! Which input that is: `user::queuestatus::asked`.
//!
//! As Windows answered (scripts/windows-oracle/mwmo2497.c;
//! testdata/mwmo2497-windows.txt):
//! - the input is looked at first, before the handles (a set one, one
//!   that is no handle) and the calls queued to the thread;
//! - with MWMO_WAITALL and handles it is one more thing to wait for: the
//!   wait ends, with 0, once every handle is signalled and the input is
//!   there, and takes nothing until then;
//! - input the mask does not name neither ends the wait nor is carried
//!   out in it: a message sent to the thread waits, with its sender.
//!
//! The thread asleep meanwhile is woken by whatever comes for its
//! process's messages, looks once, and sleeps on if it was not asked for.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::user::queuestatus;

pub(super) const MWMO_WAITALL: u32 = 1;
pub(super) const MWMO_ALERTABLE: u32 = 2;
pub(super) const MWMO_INPUTAVAILABLE: u32 = 4;
/// The flags MsgWaitForMultipleObjectsEx takes: these three and two more
/// bits that changed nothing; any other fails it.
pub(super) const MWMO_KNOWN: u32 = 0x1F;

/// The wake mask (QS_* bits) and MWMO_INPUTAVAILABLE of a wait.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Asked {
    pub(super) mask: u32,
    pub(super) available: bool,
}

impl Wait {
    /// Whether the wait ends for all its handles and input together
    /// (MWMO_WAITALL with handles).
    pub(super) fn needs_both(&self) -> bool {
        self.messages && self.all && !self.handles.is_empty()
    }

    /// Whether a window of the thread's to paint ends it.
    pub(super) fn asks_paint(&self) -> bool {
        self.asked.is_some_and(|asked| asked.mask & queuestatus::QS_PAINT != 0)
    }
}

/// Whether input that ends `wait`, one for messages, is there for
/// `thread` (any at all for a wait with no wake mask: GetMessage's).
pub(super) fn input_ends(ctx: &ApiContext, wait: &Wait, thread: u32) -> bool {
    match wait.asked {
        Some(Asked { mask, available }) => queuestatus::asked(ctx, thread, mask, available),
        None => messages_waiting(ctx, thread),
    }
}

/// When (in ticks) time alone next brings `thread` input that may end
/// `wait`. (A timer already due that does not end a wait with a mask is
/// one it did not ask for or saw before: the sleep is not cut to nothing
/// for it.)
pub(super) fn next_input_due(gui: &crate::win32::GuiState, wait: &Wait, thread: u32, now: u64) -> Option<u64> {
    match wait.asked {
        Some(Asked { mask, .. }) => queuestatus::next_due(gui, now, thread, mask),
        None => crate::win32::user::next_timer_due(gui, thread),
    }
}
