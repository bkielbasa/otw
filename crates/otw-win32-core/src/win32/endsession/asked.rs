//! Which of a program's windows are asked whether the session may end, and
//! what a window's answer counts as (#3054): one list for the desktop's
//! Shut down, Restart and Log off and for the Restart Manager's RmShutdown.
//!
//! Measured on Windows Server 2025 (scripts/windows-oracle/muse3054.c
//! `windows`, run 52763099750, notes/muse3054.md): RmShutdown sends
//! WM_QUERYENDSESSION and WM_ENDSESSION only to the top-level windows that
//! no window owns, of every thread, hidden and disabled ones too, the
//! newest first; not to an owned window, a message-only one, a thread's
//! default IME window or a child.
//!
//! Inferred, not measured: that the real end of a session asks the same
//! windows in the same order. Ending a session on the Windows runner would
//! end the run, so RmShutdown, which Windows documents as sending the same
//! two messages, stood in for it.
//!
//! Before #3054 the desktop asked every window without WS_CHILD, the
//! message-only and the owned ones too: 21 windows of MuseScore Studio
//! instead of 6, five of which never answer, so the program was listed as
//! not responding.
//!
//! Inferred as well: a window that was destroyed before its turn came has
//! not said no. The Restart Manager's side already took it so; the desktop
//! took the missing answer for a 0. LibreOffice's first window that is
//! asked closes every document window of the program before it answers 1
//! (vcl/win/window/salframe.cxx: WM_QUERYENDSESSION is handled once, by
//! Desktop::terminate), and the others, gone by then, made the program one
//! that refused.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::kobj::TopLevel;
use crate::win32::user::{HWND_MESSAGE, WS_CHILD};
use crate::win32::xmsg::Reply;
use crate::win32::GuestWindow;

/// The class of a thread's default IME window (`user/ime.rs`).
const IME_CLASS: &str = "IME";

/// What decides whether a window is asked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Kind {
    /// A child window (WS_CHILD).
    pub child: bool,
    /// Made with HWND_MESSAGE as its parent.
    pub message_only: bool,
    /// Another window owns it.
    pub owned: bool,
    /// A thread's default IME window.
    pub ime: bool,
}

impl Kind {
    /// Whether a window of this kind is asked and told.
    pub fn asked(self) -> bool {
        !(self.child || self.message_only || self.owned || self.ime)
    }
}

impl From<&GuestWindow> for Kind {
    fn from(w: &GuestWindow) -> Self {
        let message_only = w.parent == HWND_MESSAGE || w.owner == HWND_MESSAGE;
        Kind { child: w.style & WS_CHILD != 0, message_only, owned: w.owner != 0 && !message_only, ime: w.class.eq_ignore_ascii_case(IME_CLASS) }
    }
}

impl From<&TopLevel> for Kind {
    fn from(w: &TopLevel) -> Self {
        Kind { child: false, message_only: w.message_only, owned: w.owned, ime: w.class.eq_ignore_ascii_case(IME_CLASS) }
    }
}

/// The windows asked among a process's own (`GuiState::windows`, the
/// topmost last), the topmost first.
pub fn of_process(windows: &[GuestWindow]) -> Vec<u32> {
    windows.iter().rev().filter(|w| Kind::from(*w).asked()).map(|w| w.hwnd).collect()
}

/// The windows asked among a process's top-level windows as the other
/// processes know them (the oldest first), the newest first.
pub fn of_top_levels<'a>(windows: impl DoubleEndedIterator<Item = &'a TopLevel>) -> Vec<u32> {
    windows.rev().filter(|w| Kind::from(*w).asked()).map(|w| w.hwnd).collect()
}

/// What a window's reply to WM_QUERYENDSESSION counts as: its procedure's
/// result, and 1 (it is in nobody's way) when the window went before it
/// answered.
pub fn answer(reply: &Reply) -> u32 {
    if reply.gone {
        1
    } else {
        reply.result
    }
}
