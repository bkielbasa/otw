//! GetQueueStatus (and GetInputState, which asks it for keys and mouse
//! buttons): the kinds of message waiting for the calling thread (the
//! answer's high word) and the kinds that came since the thread last
//! looked (its low word), #2204.
//!
//! GTK 3's Win32 backend (GDK) takes its window messages only while
//! GetQueueStatus(QS_ALLINPUT) is not 0 (its event source's prepare and
//! check); with the 0 OTW answered, Inkscape 1.4's start screen never
//! took a click (the click stayed raw input nobody looked for), and GLib
//! woke from MsgWaitForMultipleObjects for messages it then left alone.
//!
//! As Windows answered (scripts/windows-oracle/qs2204.c, runs on Server
//! 2025, x64 and x86; testdata/qs2204-windows.txt):
//! - a posted message (to a window or the thread) is QS_POSTMESSAGE, and
//!   QS_ALLPOSTMESSAGE when asked; a message another thread sent and the
//!   thread has not carried out is QS_SENDMESSAGE and QS_POSTMESSAGE; a
//!   due timer QS_TIMER and QS_POSTMESSAGE (one not due yet nothing); a
//!   window to paint QS_PAINT; a key QS_KEY; a pointer move QS_MOUSEMOVE
//!   and a button QS_MOUSEBUTTON, as soon as the input comes, before any
//!   look turns it into a message;
//! - both words only show the kinds the call asks for;
//! - a kind is new (low word) when one came since the last look: a
//!   GetQueueStatus for that kind, or any PeekMessage or GetMessage (one
//!   for another range too). A second message of a kind still waiting is
//!   new again; one taken away is not.
//!
//! Not as Windows: a kind is counted (posted messages by when they were
//! posted), so one taken and another of the same kind come between two
//! looks shows as not new; and after KillTimer of a due timer Windows
//! still answers QS_TIMER until the next PeekMessage or GetMessage, OTW
//! no longer does.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub const QS_KEY: u32 = 0x0001;
pub const QS_MOUSEMOVE: u32 = 0x0002;
pub const QS_MOUSEBUTTON: u32 = 0x0004;
pub const QS_POSTMESSAGE: u32 = 0x0008;
pub const QS_TIMER: u32 = 0x0010;
pub const QS_PAINT: u32 = 0x0020;
pub const QS_SENDMESSAGE: u32 = 0x0040;
pub const QS_HOTKEY: u32 = 0x0080;
pub const QS_ALLPOSTMESSAGE: u32 = 0x0100;

/// Where messages come from, each with the kinds it shows as.
const POSTED: usize = 0;
const SENT: usize = 1;
const KEYS: usize = 2;
const MOVES: usize = 3;
const BUTTONS: usize = 4;
const PAINT: usize = 5;
const TIMERS: usize = 6;
/// WM_HOTKEY among the posted messages (#2438, hotkey2438.c: a hot key
/// waiting alone is 0x0088, QS_HOTKEY and QS_POSTMESSAGE).
const HOTKEYS: usize = 7;
const SOURCES: usize = 8;
const MASKS: [u32; SOURCES] = [
    QS_POSTMESSAGE | QS_ALLPOSTMESSAGE,
    QS_SENDMESSAGE | QS_POSTMESSAGE,
    QS_KEY,
    QS_MOUSEMOVE,
    QS_MOUSEBUTTON,
    QS_PAINT,
    QS_TIMER | QS_POSTMESSAGE,
    QS_HOTKEY,
];

/// One source now: whether something waits, and a level that grows when
/// something comes (a count, or for posted messages when the last was
/// posted).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Source {
    waiting: bool,
    level: u64,
}

impl Source {
    fn add(&mut self, count: u64) {
        self.waiting |= count != 0;
        self.level += count;
    }
}

/// The kind of input a queued message is (None: not input, it shows as
/// posted).
fn input_kind(message: u32) -> Option<usize> {
    match message {
        WM_KEYFIRST..=WM_KEYLAST => Some(KEYS),
        WM_MOUSEMOVE | WM_NCMOUSEMOVE => Some(MOVES),
        0x0201..=0x020E | 0x00A1..=0x00AD => Some(BUTTONS),
        _ => None,
    }
}

const WM_KEYFIRST: u32 = 0x0100;
const WM_KEYLAST: u32 = 0x0109;
const WM_NCMOUSEMOVE: u32 = 0x00A0;

/// What waits for `thread` now, source by source. `hooked`: a low-level
/// hook of the thread's waits for it to look (it is called as a message
/// sent to the thread).
fn sources(gui: &GuiState, now: u64, thread: u32, hooked: bool) -> [Source; SOURCES] {
    let mut s = [Source::default(); SOURCES];
    // Posted, by when: the last one's number (one put back in front has
    // none: it waits, but it is not new).
    // (A hot key is a posted message, and a kind of its own too.)
    let mut posted = |message: u32, seq: u64| {
        for source in [Some(POSTED), (message == crate::win32::hotkey::WM_HOTKEY).then_some(HOTKEYS)].into_iter().flatten() {
            s[source].waiting = true;
            s[source].level = s[source].level.max(seq);
        }
    };
    for index in 0..gui.posted.len() {
        if owned_by(gui, gui.posted[index].hwnd, thread) {
            posted(gui.posted[index].message, gui.posted.seq(index));
        }
    }
    for index in 0..gui.thread_posted.len() {
        if gui.thread_posted[index].0 == thread {
            posted(gui.thread_posted[index].1.message, gui.thread_posted.seq(index));
        }
    }
    if gui.quit && (gui.quit_thread == 0 || gui.quit_thread == thread) {
        s[POSTED].waiting = true;
        s[POSTED].level = s[POSTED].level.max(1);
    }
    let sent = gui.sent.iter().filter(|m| !m.taken && gui.window(m.hwnd).is_some_and(|w| w.thread == thread)).count()
        + gui.sent.iter().filter(|m| m.from == thread && m.callback.is_some() && m.result.is_some()).count()
        + usize::from(activation_waits_for(gui, thread))
        + usize::from(deactivation_waits_for(gui, thread))
        + usize::from(hooked);
    s[SENT].add(sent as u64);
    // Input already made messages of, and input still raw (Windows'
    // raw input thread queues it at once; OTW makes its message when
    // the thread looks).
    for message in gui.queue.iter().filter(|m| owned_by(gui, m.hwnd, thread)) {
        match input_kind(message.message) {
            Some(kind) => s[kind].add(1),
            None => s[POSTED].waiting = true,
        }
    }
    for event in gui.input.iter().filter(|e| input_thread(gui, e).is_none_or(|owner| owner == thread)) {
        match event {
            RawInput::Key { .. } => s[KEYS].add(1),
            RawInput::Move { .. } => s[MOVES].add(1),
            RawInput::Button { .. } | RawInput::Wheel { .. } => s[BUTTONS].add(1),
            RawInput::Layout { .. } => s[POSTED].waiting = true,
        }
    }
    let paint = gui
        .windows
        .iter()
        .filter(|w| (!w.update.is_empty() || w.internal_paint) && owned_by(gui, w.hwnd, thread) && is_visible_chain(gui, w.hwnd))
        .count();
    s[PAINT].add(paint as u64);
    let timers = gui.timers.iter().filter(|t| t.due <= now && timer_for(gui, t, thread)).count()
        + usize::from(hover_for(gui, thread).is_some_and(|due| due <= now));
    s[TIMERS].add(timers as u64);
    s
}

/// GetQueueStatus(`flags`) for `thread`: the kinds waiting (high word)
/// and those new since its last look (low word), both of `flags` only;
/// the kinds asked for are looked at now.
pub fn status(gui: &mut GuiState, now: u64, thread: u32, flags: u32, hooked: bool) -> u32 {
    let now_sources = sources(gui, now, thread, hooked);
    let (mut waiting, mut new) = (0, 0);
    for (index, source) in now_sources.iter().enumerate() {
        let mask = MASKS[index] & flags;
        if source.waiting {
            waiting |= mask;
        }
        for bit in (0..16).filter(|bit| mask & (1 << bit) != 0) {
            let seen = gui.queue_seen.entry((thread, index as u8, bit)).or_insert(0);
            if source.level > *seen {
                new |= 1 << bit;
            }
            *seen = source.level;
        }
    }
    (waiting << 16) | new
}

/// A PeekMessage or GetMessage of `thread` looked at its queue: nothing
/// waiting is new any more, whatever the call's range or kinds.
pub fn looked(gui: &mut GuiState, now: u64, thread: u32) {
    let now_sources = sources(gui, now, thread, false);
    for (index, source) in now_sources.iter().enumerate() {
        for bit in (0..16).filter(|bit| MASKS[index] & (1 << bit) != 0) {
            gui.queue_seen.insert((thread, index as u8, bit), source.level);
        }
    }
}

/// GetQueueStatus(`flags`), as the calling thread makes it.
pub fn get_queue_status(ctx: &ApiContext, memory: &mut dyn GuestMemory, flags: u32) -> u32 {
    let thread = memory.current_thread();
    // What other processes sent or posted this one's windows.
    crate::win32::xmsg::take(ctx);
    let hooked = crate::win32::llhook::waits_for(ctx.shared.borrow().pid, thread);
    let mut shared = ctx.shared.borrow_mut();
    let now = shared.ticks();
    status(&mut shared.gui, now, thread, flags, hooked)
}
