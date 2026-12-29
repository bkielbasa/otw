//! A socket's selection and what is told of its events (#2667), a TCP or
//! UDP socket's (`events`) and an AF_UNIX one's (`unix::notify`) alike, as
//! `sel2667.c` saw them on Windows Server 2025 and 2022, 32-bit and 64-bit:
//!
//! - WSAEventSelect's record is the socket's, not the selection's: an
//!   event is recorded once, whether a selection asks for it or not, until
//!   its function re-enables it. Selected again (the same or another
//!   event, the same or other events, after none, after WSAAsyncSelect),
//!   what WSAEnumNetworkEvents gave is not given again; what was recorded
//!   and not given yet, and what no selection asked for before, sets the
//!   new event and is given. So FD_CONNECT is of a socket that connected
//!   before its first selection (0, or why it failed), once; not of an
//!   accepted one. WSAEnumNetworkEvents gives, and clears, the selected
//!   events only; a selection of none leaves the event as it is.
//! - Its function takes an event out of the record too, given or not: a
//!   receive FD_READ, accept FD_ACCEPT, a send that would block FD_WRITE
//!   (recorded again at once if it still holds).
//! - WSAAsyncSelect starts anew each time: what holds is posted again to
//!   the window and with the message it is given, whatever was posted
//!   before, the same selection repeated or not (Qt 6 waits for that
//!   FD_WRITE before its TLS hello); FD_CONNECT only as a connect ends.
//!   What was posted for the selection before stays in its queue. Neither
//!   call's events use up the other's.
//!
//! Not as Windows: a connect that ends while no events are selected is
//! told to the next WSAAsyncSelect (Windows posts nothing then), as the
//! host's may have ended in the call.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The events FD_MAX_EVENTS covers (iErrorCode's length).
pub(super) const EVENTS: usize = 10;

/// The order events are told in: FD_CONNECT first.
const ORDER: [u16; 6] = [FD_CONNECT, FD_READ, FD_WRITE, events::FD_OOB, FD_ACCEPT, FD_CLOSE];

/// How a selection tells the program.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Notify {
    Message { window: u32, message: u32 },
    Event(u32),
}

/// What holds of a socket now.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Now {
    pub(super) read: bool,
    pub(super) write: bool,
    /// The bytes and the connections there: more of them than before are
    /// news to WSAEventSelect.
    pub(super) bytes: usize,
    pub(super) pending: usize,
    /// The peer closed: FD_CLOSE's error.
    pub(super) close: Option<u32>,
    /// The socket's connect ended: its error.
    pub(super) connect: Option<u32>,
}

/// An event told to the program: how, the socket's handle, the event, its
/// error.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Notice {
    pub(super) notify: Notify,
    pub(super) asked: u32,
    pub(super) event: u32,
    pub(super) error: u32,
}

/// A socket's selection and what its events have done.
#[derive(Clone, Debug)]
pub(super) struct Selection {
    /// Its WSAEventSelect or WSAAsyncSelect: none with no events.
    notify: Option<Notify>,
    events: u32,
    /// The handle it was asked through (a copy's): its messages' wParam,
    /// the one FIONBIO is refused through.
    asked: u32,
    /// The events WSAEventSelect may record, and those this WSAAsyncSelect
    /// may post: each until its function re-enables it.
    armed: u32,
    postable: u32,
    /// WSAEventSelect's record: the events not given yet, every one's
    /// error.
    recorded: u32,
    errors: [u32; EVENTS],
    /// What was there when last recorded.
    bytes: usize,
    pending: usize,
    /// A connect under way: FD_CONNECT is posted when it ends.
    connecting: bool,
}

impl Selection {
    pub(super) fn new() -> Self {
        Self { notify: None, events: 0, asked: 0, armed: u32::MAX, postable: u32::MAX, recorded: 0, errors: [0; EVENTS], bytes: 0, pending: 0, connecting: false }
    }

    /// The selection of the socket `accepted`, which this one's accepted.
    pub(super) fn inherited(&self, accepted: u32) -> Self {
        Self { notify: self.notify, events: self.events, asked: accepted, ..Self::new() }
    }

    pub(super) fn selected(&self) -> bool {
        self.notify.is_some() && self.events != 0
    }

    /// Whether it was selected through `asked` (with events).
    pub(super) fn selected_through(&self, asked: u32) -> bool {
        self.events != 0 && self.asked == asked
    }

    /// WSAEventSelect or WSAAsyncSelect of the socket, a connect of its
    /// under way or not; `look` after.
    pub(super) fn select(&mut self, notify: Option<Notify>, events: u32, asked: u32, connecting: bool) {
        self.notify = notify;
        self.events = if notify.is_some() { events & 0x3ff } else { 0 };
        self.asked = asked;
        self.postable = u32::MAX;
        self.connecting = connecting;
    }

    /// The event to set for what was recorded before the selection.
    pub(super) fn left(&self) -> Option<u32> {
        match self.notify {
            Some(Notify::Event(event)) if self.recorded & self.events != 0 => Some(event),
            _ => None,
        }
    }

    /// The socket's function for `event` was called.
    pub(super) fn reenable(&mut self, event: u16) {
        let event = u32::from(event);
        self.armed |= event;
        self.postable |= event;
        self.recorded &= !event;
    }

    /// A connect of the socket was started (it may have ended).
    pub(super) fn connect_started(&mut self) {
        self.reenable(FD_CONNECT);
        self.reenable(FD_WRITE);
        self.connecting = true;
    }

    /// Record or post what is due, `now` being what holds: what to tell.
    pub(super) fn look(&mut self, now: &Now) -> Vec<Notice> {
        let Some(notify) = self.notify.filter(|_| self.selected()) else { return Vec::new() };
        let recording = matches!(notify, Notify::Event(_));
        let connected = now.connect.is_some() && self.connecting;
        let due = ORDER.into_iter().filter(|&event| {
            let holds = match event {
                FD_READ => now.read,
                FD_WRITE => now.write,
                FD_ACCEPT => now.pending > 0,
                FD_CONNECT => now.connect.is_some() && (recording || connected),
                FD_CLOSE => now.close.is_some(),
                _ => false,
            };
            // (New data and connections are recorded again.)
            let news = match event {
                FD_READ => now.bytes > self.bytes,
                FD_ACCEPT => now.pending > self.pending,
                _ => false,
            };
            let may = if recording { self.armed } else { self.postable };
            let e = u32::from(event);
            self.events & e != 0 && holds && (may & e != 0 || (recording && news))
        });
        let due: Vec<u16> = due.collect();
        if now.connect.is_some() {
            self.connecting = false;
        }
        // (What came while nothing asked for it is news to who does.)
        if recording && self.events & u32::from(FD_READ) != 0 {
            self.bytes = now.bytes;
        }
        if recording && self.events & u32::from(FD_ACCEPT) != 0 {
            self.pending = now.pending;
        }
        let mut notices = Vec::new();
        for event in due {
            let error = match event {
                FD_CONNECT => now.connect.unwrap_or(0),
                FD_CLOSE => now.close.unwrap_or(0),
                _ => 0,
            };
            let e = u32::from(event);
            if recording {
                self.armed &= !e;
                self.recorded |= e;
                self.errors[event.trailing_zeros() as usize] = error;
            } else {
                self.postable &= !e;
            }
            // (The event is set once for them all.)
            if !recording || notices.is_empty() {
                notices.push(Notice { notify, asked: self.asked, event: e, error });
            }
        }
        notices
    }

    /// WSAEnumNetworkEvents: the selected events recorded, no longer so,
    /// and the errors.
    pub(super) fn enumerate(&mut self) -> (u32, [u32; EVENTS]) {
        let given = match self.notify {
            Some(Notify::Event(_)) => self.recorded & self.events,
            _ => 0,
        };
        self.recorded &= !given;
        (given, self.errors)
    }
}

/// Tell the program: set the event, post the messages.
pub(super) fn tell(ctx: &ApiContext, notices: Vec<Notice>) {
    for notice in notices {
        match notice.notify {
            Notify::Event(event) => crate::win32::sync::signal(ctx, event),
            Notify::Message { window, message } => crate::win32::user::post(ctx, window, message, notice.asked, notice.event | (notice.error << 16)),
        }
    }
}

#[cfg(test)]
#[path = "selection_tests.rs"]
mod tests;
