//! GetQueueStatus (and GetInputState, which asks it for keys and mouse
//! buttons): the kinds of message waiting for the calling thread (the
//! answer's high word) and the kinds that came since the thread last
//! looked (its low word), #2204; and which of them end a wait in
//! MsgWaitForMultipleObjects(Ex) (#2497, `sync::asked`): the new ones
//! its wake mask names, or with MWMO_INPUTAVAILABLE any waiting.
//!
//! GTK 3's Win32 backend (GDK) takes its window messages only while
//! GetQueueStatus(QS_ALLINPUT) is not 0 (its event source's prepare and
//! check); with the 0 OTW answered, Inkscape 1.4's start screen never
//! took a click (the click stayed raw input nobody looked for), and GLib
//! woke from MsgWaitForMultipleObjects for messages it then left alone.
//!
//! As Windows answered (scripts/windows-oracle/qs2204.c and mwmo2497.c,
//! runs on Server 2025 and 2022, x64 and x86;
//! testdata/qs2204-windows.txt, testdata/mwmo2497-windows.txt):
//! - a posted message (to a window or the thread, WM_QUIT, a character
//!   TranslateMessage made) is QS_POSTMESSAGE and QS_ALLPOSTMESSAGE,
//!   WM_HOTKEY QS_HOTKEY too; a message another thread sent and the
//!   thread has not carried out is QS_SENDMESSAGE; a due timer QS_TIMER
//!   (one not due yet nothing); a window to paint QS_PAINT; a key QS_KEY;
//!   a pointer move QS_MOUSEMOVE and a button QS_MOUSEBUTTON, as soon as
//!   the input comes, before any look turns it into a message; WM_INPUT
//!   QS_RAWINPUT alone. (In qs2204.c's run the sent message and the due
//!   timer came with QS_POSTMESSAGE: a message of Windows' own posted
//!   meanwhile. mwmo2497.c's many show without.)
//! - both words only show the kinds the call asks for;
//! - a kind is new (low word) when one came since the last look at it. A
//!   GetQueueStatus looks at the kinds it asks for; a PeekMessage or
//!   GetMessage at all of them, whatever its window; one for a range of
//!   messages at posted ones (not as QS_ALLPOSTMESSAGE) and the kinds
//!   the range has messages of, one with PM_QS_* flags at those kinds. A
//!   wait looks at none: two in a row both end;
//! - a second message of a kind still waiting is new again, but for a
//!   window to paint already and a timer due already;
//! - a WM_MOUSEMOVE handed out is new again at once, left in the queue or
//!   taken; and once a key, button, move or WM_INPUT was taken, a wait for
//!   any of QS_INPUT's kinds ends until the next PeekMessage or
//!   GetMessage, though nothing waits and GetQueueStatus says so.
//!
//! Not as Windows: PeekMessage with PM_NOREMOVE makes a due timer's
//! WM_TIMER a posted message there, QS_TIMER no more; QS_POSTMESSAGE
//! still shows after WM_QUIT was taken, until a look finds nothing; and
//! after KillTimer of a due timer Windows still answers QS_TIMER until
//! the next PeekMessage or GetMessage, OTW no longer does.
//!
//! How new is told: each source of messages has a level that grows when
//! something comes (when the last posted message came, a count of keys),
//! and each thread's last look at each of its kinds keeps the level it
//! saw. Where the level is a count, what is taken lowers what was seen
//! with it ([`gone`]), so that the next to come is new.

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
pub const QS_RAWINPUT: u32 = 0x0400;
/// Keys, the mouse, raw input, touch and the pointer.
const QS_INPUT: u32 = 0x1C07;
/// What a call for a message range looks at whatever the range is.
const QS_ANY_RANGE: u32 = QS_POSTMESSAGE | QS_HOTKEY | QS_SENDMESSAGE;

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
/// What Windows posts and OTW keeps elsewhere: WM_QUIT, a resting
/// pointer's WM_MOUSEHOVER, messages queued among the input (WM_ACTIVATE).
const OWN: usize = 8;
/// What the thread's next look does for the system, by sent messages on
/// Windows: an activation, the frame sizes another process set, a
/// low-level hook to call.
const OWED: usize = 9;
/// WM_INPUT.
const RAW: usize = 10;
const SOURCES: usize = 11;
const MASKS: [u32; SOURCES] = [
    QS_POSTMESSAGE | QS_ALLPOSTMESSAGE,
    QS_SENDMESSAGE,
    QS_KEY,
    QS_MOUSEMOVE,
    QS_MOUSEBUTTON,
    QS_PAINT,
    QS_TIMER,
    QS_HOTKEY,
    QS_POSTMESSAGE | QS_ALLPOSTMESSAGE,
    QS_SENDMESSAGE,
    QS_RAWINPUT,
];

/// `GuiState::queue_seen`'s entries that are no source: input was taken
/// and no look came since (a wait for input ends), a WM_MOUSEMOVE was
/// handed out (moves are new).
const INPUT_TAKEN: (u8, u8) = (0xFE, 0);
const MOVE_HANDED: (u8, u8) = (0xFD, 0);

/// One source now: whether something waits, and a level that grows when
/// something comes (a count; when the last posted message came, which
/// message the last sent is, when the last due timer was due).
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

    fn came(&mut self, when: u64) {
        self.waiting = true;
        self.level = self.level.max(when);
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

/// What waits for `thread` now, source by source. `owed`: a low-level
/// hook of the thread's waits for it to look, or its windows are to take
/// what another process set ([`owed`]).
fn sources(gui: &GuiState, now: u64, thread: u32, owed: bool) -> [Source; SOURCES] {
    let mut s = [Source::default(); SOURCES];
    // Posted, by when: the last one's number.
    // (A hot key is a posted message, and a kind of its own too.)
    let mut posted = |message: u32, came: u64| {
        if message == crate::win32::rawinput::WM_INPUT {
            return s[RAW].came(came);
        }
        s[POSTED].came(came);
        if message == crate::win32::hotkey::WM_HOTKEY {
            s[HOTKEYS].came(came);
        }
    };
    for index in 0..gui.posted.len() {
        if owned_by(gui, gui.posted[index].hwnd, thread) {
            posted(gui.posted[index].message, gui.posted.came(index));
        }
    }
    for index in 0..gui.thread_posted.len() {
        if gui.thread_posted[index].0 == thread {
            posted(gui.thread_posted[index].1.message, gui.thread_posted.came(index));
        }
    }
    let quit = gui.quit && (gui.quit_thread == 0 || gui.quit_thread == thread);
    s[OWN].add(u64::from(quit) + u64::from(hover_for(gui, thread).is_some_and(|due| due <= now)));
    for message in gui.sent.iter().filter(|m| !m.taken && gui.window(m.hwnd).is_some_and(|w| w.thread == thread)) {
        s[SENT].came(message.id);
    }
    let answered = gui.sent.iter().filter(|m| m.from == thread && m.callback.is_some() && m.result.is_some()).count();
    let changes = [activation_waits_for(gui, thread), deactivation_waits_for(gui, thread), display_waits_for(gui, thread), owed];
    s[OWED].add((answered + changes.into_iter().filter(|&waits| waits).count()) as u64);
    // Input already made messages of, and input still raw (Windows'
    // raw input thread queues it at once; OTW makes its message when
    // the thread looks).
    for message in gui.queue.iter().filter(|m| owned_by(gui, m.hwnd, thread)) {
        match input_kind(message.message) {
            Some(kind) => s[kind].add(1),
            None => s[OWN].add(1),
        }
    }
    for event in gui.input.iter().filter(|e| input_thread(gui, e).is_none_or(|owner| owner == thread)) {
        match event {
            RawInput::Key { .. } => s[KEYS].add(1),
            RawInput::Move { .. } => s[MOVES].add(1),
            RawInput::Button { .. } | RawInput::Wheel { .. } => s[BUTTONS].add(1),
            RawInput::Layout { .. } => s[OWN].add(1),
        }
    }
    let paint = gui
        .windows
        .iter()
        .filter(|w| (!w.update.is_empty() || w.internal_paint) && owned_by(gui, w.hwnd, thread) && is_visible_chain(gui, w.hwnd))
        .count();
    s[PAINT].add(paint as u64);
    // (By when it was due: its next time, once taken, is later.)
    for timer in gui.timers.iter().filter(|t| t.due <= now && timer_for(gui, t, thread)) {
        s[TIMERS].came(timer.due + 1);
    }
    s
}

/// Whether `thread` is owed what its next look does for the system: a
/// low-level hook of its to call (#803), the frame sizes or work area
/// another process set (#2374).
fn owed(ctx: &ApiContext, thread: u32) -> bool {
    crate::win32::llhook::waits_for(ctx.shared.borrow().pid, thread) || refit_waits_for(ctx, thread)
}

/// GetQueueStatus(`flags`) for `thread`: the kinds waiting (high word)
/// and those new since its last look (low word), both of `flags` only;
/// the kinds asked for are looked at now.
pub fn status(gui: &mut GuiState, now: u64, thread: u32, flags: u32, owed: bool) -> u32 {
    let now_sources = sources(gui, now, thread, owed);
    let (mut waiting, mut new) = (0, 0);
    if flags & QS_MOUSEMOVE != 0 && unmark(gui, thread, MOVE_HANDED) {
        new |= QS_MOUSEMOVE;
    }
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

/// The kinds a PeekMessage or GetMessage for `filter` with these PM_QS_*
/// `kinds` ([`peek_kinds`]) looks at.
fn looks_at(filter: MessageFilter, kinds: u32) -> u32 {
    let MessageFilter { min, max, .. } = filter;
    let flags = if kinds == QS_ALL_KINDS { u32::MAX } else { kinds & !QS_ALLPOSTMESSAGE | QS_SENDMESSAGE };
    if min == 0 && max == 0 {
        return flags;
    }
    let has = |messages: core::ops::RangeInclusive<u32>, kind: u32| if messages.into_iter().any(|m| in_range(min, max, m)) { kind } else { 0 };
    let range = QS_ANY_RANGE
        | has(WM_KEYFIRST..=WM_KEYLAST, QS_KEY)
        | has(WM_MOUSEMOVE..=WM_MOUSEMOVE, QS_MOUSEMOVE)
        | has(WM_NCMOUSEMOVE..=WM_NCMOUSEMOVE, QS_MOUSEMOVE)
        | has(0x0201..=0x020E, QS_MOUSEBUTTON)
        | has(0x00A1..=0x00AD, QS_MOUSEBUTTON)
        | has(WM_PAINT..=WM_PAINT, QS_PAINT)
        | has(WM_TIMER..=WM_TIMER, QS_TIMER)
        | has(crate::win32::rawinput::WM_INPUT..=crate::win32::rawinput::WM_INPUT, QS_RAWINPUT);
    flags & range
}

/// A PeekMessage or GetMessage of `thread` looks at its queue: nothing
/// waiting of the kinds it looks at ([`looks_at`]) is new any more.
pub fn looked(gui: &mut GuiState, now: u64, thread: u32, filter: MessageFilter, kinds: u32) {
    let kinds = looks_at(filter, kinds);
    unmark(gui, thread, INPUT_TAKEN);
    if kinds & QS_MOUSEMOVE != 0 {
        unmark(gui, thread, MOVE_HANDED);
    }
    let now_sources = sources(gui, now, thread, false);
    for (index, source) in now_sources.iter().enumerate() {
        for bit in (0..16).filter(|bit| MASKS[index] & kinds & (1 << bit) != 0) {
            gui.queue_seen.insert((thread, index as u8, bit), source.level);
        }
    }
}

fn mark(gui: &mut GuiState, thread: u32, (source, bit): (u8, u8)) {
    gui.queue_seen.insert((thread, source, bit), 1);
}

/// Take the mark back: whether it was there.
fn unmark(gui: &mut GuiState, thread: u32, (source, bit): (u8, u8)) -> bool {
    gui.queue_seen.remove(&(thread, source, bit)).is_some()
}

/// Something `thread` had waiting may have gone (it was taken): the next
/// of its kind to come is new, though no more wait than it saw.
pub fn gone(gui: &mut GuiState, now: u64, thread: u32) {
    let now_sources = sources(gui, now, thread, false);
    lower(gui, thread, &now_sources);
}

fn lower(gui: &mut GuiState, thread: u32, now_sources: &[Source; SOURCES]) {
    for (index, source) in now_sources.iter().enumerate() {
        for bit in (0..16).filter(|bit| MASKS[index] & (1 << bit) != 0) {
            if let Some(seen) = gui.queue_seen.get_mut(&(thread, index as u8, bit)) {
                *seen = (*seen).min(source.level);
            }
        }
    }
}

/// `thread` made a message of an event of the raw input, or nothing. (An
/// event no window is found for is any thread's: what the others saw of
/// the input is forgotten, so that what waits for them is new, at worst
/// once too often.)
pub fn routed(gui: &mut GuiState, now: u64, thread: u32) {
    gone(gui, now, thread);
    gui.queue_seen.retain(|&(other, source, _), _| other == thread || !matches!(source as usize, KEYS | MOVES | BUTTONS));
}

/// The input message `message` was handed to `thread`, taken (`remove`)
/// or left in the queue.
pub fn handed_input(gui: &mut GuiState, now: u64, thread: u32, message: &GuestMessage, remove: bool) {
    let kind = input_kind(message.message);
    if kind == Some(MOVES) {
        mark(gui, thread, MOVE_HANDED);
    }
    if remove {
        gone(gui, now, thread);
        if kind.is_some() {
            mark(gui, thread, INPUT_TAKEN);
        }
    }
}

/// The key `thread` took last was made a character (TranslateMessage):
/// input taken no longer ends a wait for input, the character one for
/// posted messages.
pub fn translated(gui: &mut GuiState, thread: u32) {
    unmark(gui, thread, INPUT_TAKEN);
}

/// The posted message `message` was handed to `thread`.
pub fn handed_posted(gui: &mut GuiState, thread: u32, message: &GuestMessage, remove: bool) {
    if remove && message.message == crate::win32::rawinput::WM_INPUT {
        mark(gui, thread, INPUT_TAKEN);
    }
}

/// Window `hwnd` is about to have something to paint: news to its thread
/// if it had nothing before.
pub fn to_paint(gui: &mut GuiState, hwnd: u32) {
    let Some(window) = gui.window(hwnd).filter(|w| w.update.is_empty() && !w.internal_paint) else { return };
    let owner = window.thread;
    gui.queue_seen.retain(|&(thread, source, _), _| source as usize != PAINT || (owner != 0 && thread != owner));
}

/// GetQueueStatus(`flags`), as the calling thread makes it.
pub fn get_queue_status(ctx: &ApiContext, memory: &mut dyn GuestMemory, flags: u32) -> u32 {
    let thread = memory.current_thread();
    // What other processes sent or posted this one's windows.
    crate::win32::xmsg::take(ctx);
    let owed = owed(ctx, thread);
    let mut shared = ctx.shared.borrow_mut();
    let now = shared.ticks();
    status(&mut shared.gui, now, thread, flags, owed)
}

/// Whether what waits for `thread` ends its wait in
/// MsgWaitForMultipleObjects for the kinds of `mask`: something new of
/// one, or with `available` (MWMO_INPUTAVAILABLE) anything of one. The
/// wait looks at nothing: what was new stays new.
pub fn asked(ctx: &ApiContext, thread: u32, mask: u32, available: bool) -> bool {
    // What other processes sent or posted this one's windows, and the raw
    // input made for it.
    crate::win32::xmsg::take(ctx);
    crate::win32::rawinput::take_delivered(ctx);
    let owed = owed(ctx, thread);
    let mut shared = ctx.shared.borrow_mut();
    let now = shared.ticks();
    let gui = &mut shared.gui;
    let now_sources = sources(gui, now, thread, owed);
    lower(gui, thread, &now_sources);
    let marked = |gui: &GuiState, (source, bit): (u8, u8)| gui.queue_seen.contains_key(&(thread, source, bit));
    if (mask & QS_INPUT != 0 && marked(gui, INPUT_TAKEN)) || (mask & QS_MOUSEMOVE != 0 && marked(gui, MOVE_HANDED)) {
        return true;
    }
    now_sources.iter().enumerate().any(|(index, source)| {
        let kinds = MASKS[index] & mask;
        // (What is owed goes with the next look, however often it was
        // seen: a wait that left it would never have it done.)
        kinds != 0
            && source.waiting
            && (available || index == OWED || (0..16).filter(|bit| kinds & (1 << bit) != 0).any(|bit| gui.queue_seen.get(&(thread, index as u8, bit)).is_none_or(|&seen| source.level > seen)))
    })
}

/// When (in ticks, after `now`) a timer of `thread`'s next brings it
/// something of the kinds of `mask`.
pub fn next_due(gui: &GuiState, now: u64, thread: u32, mask: u32) -> Option<u64> {
    let timers = gui.timers.iter().filter(|t| mask & MASKS[TIMERS] != 0 && timer_for(gui, t, thread)).map(|t| t.due);
    let hover = hover_for(gui, thread).filter(|_| mask & MASKS[OWN] != 0);
    timers.chain(hover).filter(|&due| due > now).min()
}
