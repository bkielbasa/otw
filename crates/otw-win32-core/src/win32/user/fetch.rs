//! Message retrieval: GetMessage and PeekMessage's queue, filters and dispatch.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Message retrieval ────────────────────────────────────────────────────

/// Whether a window's messages go to `thread`'s message loop: each thread
/// gets the messages of the windows it created.
pub fn owned_by(gui: &GuiState, hwnd: u32, thread: u32) -> bool {
    hwnd == 0 || gui.window(hwnd).is_none_or(|w| w.thread == 0 || w.thread == thread)
}

/// Whether `thread` has messages waiting (posted, queued, quit, a due
/// timer or a window to paint).
pub fn messages_for(gui: &GuiState, now: u64, thread: u32) -> bool {
    gui.posted.iter().chain(&gui.queue).any(|m| owned_by(gui, m.hwnd, thread))
        || gui.thread_posted.iter().any(|(t, _)| *t == thread)
        || gui.sent.iter().any(|s| !s.taken && gui.window(s.hwnd).is_some_and(|w| w.thread == thread))
        || gui.sent.iter().any(|s| s.from == thread && s.callback.is_some() && s.result.is_some())
        || input_waits_for(gui, thread)
        || activation_waits_for(gui, thread)
        || deactivation_waits_for(gui, thread)
        || display_waits_for(gui, thread)
        || (gui.quit && (gui.quit_thread == 0 || gui.quit_thread == thread))
        || gui.timers.iter().any(|t| t.due <= now && timer_for(gui, t, thread))
        || hover_for(gui, thread).is_some_and(|due| due <= now)
}

/// When the first of `thread`'s window timers is due (ticks), if it has
/// any (a hover it tracks counts).
pub fn next_timer_due(gui: &GuiState, thread: u32) -> Option<u64> {
    gui.timers.iter().filter(|t| timer_for(gui, t, thread)).map(|t| t.due).chain(hover_for(gui, thread)).min()
}

/// What a GetMessage or PeekMessage call takes: messages of the window
/// `hwnd` (and its children; 0: any) numbered `min..=max` (both 0: any).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MessageFilter {
    pub hwnd: u32,
    pub min: u32,
    pub max: u32,
}

/// Whether a GetMessage or PeekMessage call with the range `min`, `max`
/// takes a message numbered `message`, as Windows does for posted
/// messages, input, WM_PAINT and WM_TIMER alike (#2367,
/// `scripts/windows-oracle/gui2366.c`, part `range`, run 51925434994,
/// Server 2025 and 2022, 32-bit and 64-bit programs): both 0, every
/// message; a maximum of 0, those from the minimum up (1..0 all but
/// WM_NULL, 0xFFFF..0 the messages 0xFFFF and 0x18001); a minimum above
/// the maximum, those outside the two, neither of them (0x8002..0x8001
/// all but WM_APP+1 and WM_APP+2; 0x113..0xF neither WM_PAINT, a key
/// nor WM_TIMER); else those from the minimum to the maximum. The
/// numbers are compared whole (0..0xFFFF leaves a message 0x18001).
/// OTW took nothing with a minimum above the maximum, and a GetMessage
/// with one waited without end.
pub fn in_range(min: u32, max: u32, message: u32) -> bool {
    match (min, max) {
        (0, 0) => true,
        (_, 0) => message >= min,
        _ if min > max => message < max || message > min,
        _ => (min..=max).contains(&message),
    }
}

/// The window a GetMessage or PeekMessage call names, as the fetch
/// knows it: 0 any; (HWND)-1, 1 and 0xFFFF (HWND_BROADCAST) the
/// thread's own messages (`u32::MAX`); a window; None for a value that
/// is no window (2, 0xFFFE, -2, -3, a destroyed one), which PeekMessage
/// answers FALSE and GetMessage -1 for, with
/// ERROR_INVALID_WINDOW_HANDLE, at once, whatever waits. The desktop
/// window and another thread's are windows: nothing of theirs ever
/// comes, and GetMessage waits (#2367, gui2366.c parts `peekwindow` and
/// `getwindow`, run 51925434994). OTW's GetMessage waited for a window
/// 0xFFFF with the thread's message there.
pub fn window_filter(ctx: &ApiContext, hwnd: u32) -> Option<u32> {
    match hwnd {
        0 => Some(0),
        1 | HWND_BROADCAST | u32::MAX => Some(u32::MAX),
        _ => (!names_no_window(ctx, hwnd)).then_some(hwnd),
    }
}

/// What GetMessage answers at once for arguments Windows refuses: FALSE
/// with ERROR_INVALID_PARAMETER for a range with a bit above 0x1FFFF in
/// its minimum or in its maximum, but for a maximum of 0xFFFFFFFF
/// (0x20000..0, 0..0x20000, 0xFFFFFFFF..0, 0..0x80000000; not
/// 0..0xFFFFFFFF, 0x10000..0x1FFFF; PeekMessage takes them all as
/// numbers); -1 with ERROR_INVALID_WINDOW_HANDLE for a window that is
/// none ([`window_filter`]). gui2366.c parts `getrange` and `getwindow`
/// (the two together were not measured: the range is looked at first
/// here).
pub fn get_refused(ctx: &ApiContext, hwnd: u32, min: u32, max: u32) -> Option<u32> {
    const ABOVE: u32 = 0xFFFE_0000;
    if min & ABOVE != 0 || (max & ABOVE != 0 && max != u32::MAX) {
        ctx.shared.borrow_mut().last_error = 87; // ERROR_INVALID_PARAMETER
        return Some(0);
    }
    if window_filter(ctx, hwnd).is_none() {
        ctx.shared.borrow_mut().last_error = crate::win32::xmsg::ERROR_INVALID_WINDOW_HANDLE;
        return Some(u32::MAX);
    }
    None
}

impl MessageFilter {
    /// Whether a message numbered `message` is in the range.
    fn wants(&self, message: u32) -> bool {
        in_range(self.min, self.max, message)
    }

    /// Whether the window timer `timer` gives this call its WM_TIMER.
    fn takes_timer(&self, timer: &GuestTimer) -> bool {
        (self.hwnd == 0 || timer.hwnd == self.hwnd) && self.wants(WM_TIMER)
    }
}

/// [`messages_for`], for a GetMessage call with this filter: only what
/// [`fetch_message`] would take, or must handle (sent messages, input to
/// route, WM_QUIT). With a message for another of the thread's windows
/// waiting, a
/// GetMessage for its one window (.NET's SystemEvents thread, on its
/// broadcast window) must sleep, not look again at once (#440).
pub fn messages_for_filter(gui: &GuiState, now: u64, thread: u32, filter: MessageFilter) -> bool {
    let MessageFilter { hwnd, min, max } = filter;
    gui.posted.iter().chain(&gui.queue).any(|m| owned_by(gui, m.hwnd, thread) && matches_filter(m, hwnd, min, max, gui))
        || gui.thread_posted.iter().any(|(t, m)| *t == thread && matches_filter(m, hwnd, min, max, gui))
        || gui.sent.iter().any(|s| !s.taken && gui.window(s.hwnd).is_some_and(|w| w.thread == thread))
        || gui.sent.iter().any(|s| s.from == thread && s.callback.is_some() && s.result.is_some())
        || input_waits_for(gui, thread)
        || activation_waits_for(gui, thread)
        || deactivation_waits_for(gui, thread)
        || display_waits_for(gui, thread)
        || (gui.quit && (gui.quit_thread == 0 || gui.quit_thread == thread))
        || gui.timers.iter().any(|t| t.due <= now && timer_for(gui, t, thread) && filter.takes_timer(t))
        || hover_for_filter(gui, thread, filter).is_some_and(|due| due <= now)
}

/// Whether the taskbar's activation (or restore) waits for `thread`, the
/// thread of the window it is for (#683): a thread waiting in
/// MsgWaitForMultipleObjects (Firefox's main thread) wakes for it.
pub(super) fn activation_waits_for(gui: &GuiState, thread: u32) -> bool {
    gui.pending_activate.is_some_and(|hwnd| owned_by(gui, hwnd, thread))
}

/// Whether the program's loss of the foreground waits for `thread`, the
/// thread of its active window (#713): WM_ACTIVATE, WM_ACTIVATEAPP and
/// WM_KILLFOCUS run that window's procedure, which on Windows runs on the
/// window's own thread. Firefox's other threads pump messages too; when
/// one of them took it after a drag, Gecko ran its main window's
/// deactivation off the main thread and died (MOZ_RELEASE_ASSERT
/// NS_IsMainThread, or a null event queue in nsThread::DispatchToQueue).
pub fn deactivation_waits_for(gui: &GuiState, thread: u32) -> bool {
    gui.pending_deactivate && owned_by(gui, gui.active_hwnd, thread)
}

/// Whether the program's active window is the foreground window: a loss
/// of the foreground it did not hear of yet was before that.
fn has_foreground_back(pid: u32, active: u32) -> bool {
    let foreground = crate::win32::foreground::current();
    active != 0 && (foreground.pid, foreground.hwnd) == (pid, active)
}

/// Whether either of them waits for `thread`: its menu bar's loop gives
/// way to it (`menu::foreground_leaves`, #2286).
pub fn activation_change_waits_for(gui: &GuiState, thread: u32) -> bool {
    activation_waits_for(gui, thread) || deactivation_waits_for(gui, thread)
}

/// Whether the screen's new size waits for `thread` (a top-level window
/// of its own not told yet, `display_changed`): Windows sends
/// WM_DISPLAYCHANGE, and a sent message ends a
/// MsgWaitForMultipleObjects. It was woken and waited on until some
/// other message came (#2374).
pub(super) fn display_waits_for(gui: &GuiState, thread: u32) -> bool {
    gui.display_pending.iter().any(|&hwnd| owned_by(gui, hwnd, thread))
}

/// [`next_timer_due`], for a GetMessage call with this filter.
pub fn next_timer_due_for(gui: &GuiState, thread: u32, filter: MessageFilter) -> Option<u64> {
    gui.timers.iter().filter(|t| timer_for(gui, t, thread) && filter.takes_timer(t)).map(|t| t.due).chain(hover_for_filter(gui, thread, filter)).min()
}

pub(super) fn timer_for(gui: &GuiState, timer: &GuestTimer, thread: u32) -> bool {
    (timer.thread == 0 || timer.thread == thread) && owned_by(gui, timer.hwnd, thread)
}

/// Which of a thread's posted messages it takes next: one posted to the
/// thread itself or one posted to one of its windows, whichever was
/// posted first (Windows keeps one queue of them, #1687, ncmouse1600.c
/// rounds r1664 and r1696, runs 51338294033 and 51351884421).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstPosted {
    /// `GuiState::thread_posted`'s, at this index.
    Thread(usize),
    /// `GuiState::posted`'s, at this index.
    Window(usize),
}

impl FirstPosted {
    pub fn message(self, gui: &GuiState) -> GuestMessage {
        match self {
            FirstPosted::Thread(index) => gui.thread_posted[index].1,
            FirstPosted::Window(index) => gui.posted[index],
        }
    }

    pub fn take(self, gui: &mut GuiState) -> Option<GuestMessage> {
        match self {
            FirstPosted::Thread(index) => gui.thread_posted.remove(index).map(|(_, m)| m),
            FirstPosted::Window(index) => gui.posted.remove(index),
        }
    }
}

/// The first of `thread`'s posted messages that `own` (one posted to the
/// thread) or `window` (one posted to a window of it) takes.
pub fn first_posted(gui: &GuiState, thread: u32, own: impl Fn(&GuestMessage) -> bool, window: impl Fn(&GuestMessage) -> bool) -> Option<FirstPosted> {
    let mine = gui.thread_posted.iter().position(|(t, m)| *t == thread && own(m));
    let theirs = gui.posted.iter().position(|m| owned_by(gui, m.hwnd, thread) && window(m));
    match (mine, theirs) {
        (Some(a), Some(b)) if gui.posted.seq(b) < gui.thread_posted.seq(a) => Some(FirstPosted::Window(b)),
        (Some(a), _) => Some(FirstPosted::Thread(a)),
        (None, b) => b.map(FirstPosted::Window),
    }
}

pub(super) fn matches_filter(message: &GuestMessage, hwnd: u32, min: u32, max: u32, gui: &GuiState) -> bool {
    // (HWND)-1: only the messages posted to no window (PostThreadMessage).
    if hwnd == u32::MAX {
        if message.hwnd != 0 {
            return false;
        }
    } else if hwnd != 0 && message.hwnd != hwnd && !is_descendant(gui, message.hwnd, hwnd) {
        return false;
    }
    in_range(min, max, message.message)
}

/// Core of GetMessageA/PeekMessageA. Returns the message, or `None` when
/// nothing is available (only for non-blocking peeks).
pub fn fetch_message(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    min: u32,
    max: u32,
    remove: bool,
    block: bool,
) -> Option<GuestMessage> {
    fetch_filtered(ctx, memory, MessageFilter { hwnd, min, max }, QS_ALL_KINDS, remove, block)
}

/// What PeekMessage's PM_QS_* flags (its high word, QS_* bits) let a call
/// take: posted messages and WM_QUIT with QS_POSTMESSAGE, input with
/// QS_KEY or a mouse bit, WM_PAINT with QS_PAINT, WM_TIMER with QS_TIMER;
/// sent messages are carried out whatever they say (#1687).
pub const QS_ALL_KINDS: u32 = 0xFFFF;
const QS_KINDS_INPUT: u32 = 0x0007 | 0x0400;
const QS_KINDS_POSTED: u32 = 0x0008;
const QS_KINDS_TIMER: u32 = 0x0010;
const QS_KINDS_PAINT: u32 = 0x0020;

/// PeekMessage's flags' PM_QS_* part: none is all.
pub fn peek_kinds(flags: u32) -> u32 {
    match flags >> 16 {
        0 => QS_ALL_KINDS,
        kinds => kinds,
    }
}

/// Whether a look for messages with `filter` and `kinds` keeps the
/// thread's windows answering (IsHungAppWindow FALSE; #2005). Measured
/// on Windows Server 2025 (scripts/windows-oracle/hung2005.c, runs
/// 51665993361 and 51666617823, x64 and x86 alike;
/// testdata/hung2005-windows.txt): a PeekMessage every 10 ms for 8 s
/// keeps a window answering with no message range (any window or one,
/// PM_REMOVE or PM_NOREMOVE, a message waiting or not) and with all the
/// kinds or PM_QS_INPUT; it is not responding after 5 s all the same
/// with a range (WM_APP+5 alone, nothing in it; WM_APP alone, a message
/// in it), with PM_QS_POSTMESSAGE or PM_QS_SENDMESSAGE alone. So do
/// GetQueueStatus, Sleep, WaitForSingleObject and a SendMessageTimeout
/// to a thread that does not answer; a wait in MsgWaitForMultipleObjects
/// or WaitMessage answers.
pub fn look_answers(filter: MessageFilter, kinds: u32) -> bool {
    filter.min == 0 && filter.max == 0 && kinds & QS_KINDS_INPUT != 0
}

/// [`fetch_message`] with `filter`, taking only the `kinds` of message
/// PeekMessage's PM_QS_* flags name ([`peek_kinds`]). In Windows' order
/// (ncmouse1600.c round r1696, run 51351884421, #1687): what other
/// threads sent is carried out first; then the messages posted to the
/// thread and its windows, in the order they were posted; then WM_QUIT
/// (PostQuitMessage: after messages posted after it, before input that
/// came before it); then input; then WM_PAINT; then WM_TIMER.
pub fn fetch_filtered(ctx: &ApiContext, memory: &mut dyn GuestMemory, filter: MessageFilter, kinds: u32, remove: bool, block: bool) -> Option<GuestMessage> {
    // ((HWND)1 and 0xFFFF are (HWND)-1, the thread's own messages:
    // gui2261b.c `peekfilter`, #2261; gui2366.c, #2367. GetMessage for
    // them waited for a window 1 or 0xFFFF.)
    let filter = MessageFilter { hwnd: if matches!(filter.hwnd, 1 | HWND_BROADCAST) { u32::MAX } else { filter.hwnd }, ..filter };
    let MessageFilter { hwnd, min, max } = filter;
    let mut idle_rounds = 0u32;
    let mut fed = false;
    let thread = memory.current_thread();
    let answers = look_answers(filter, kinds);
    loop {
        // The thread answers (`procs`: not "not responding"), if the look
        // is one that counts on Windows ([`look_answers`]).
        crate::win32::procs::looked(ctx, memory, thread, answers);
        // Nothing waiting of the kinds it looks at is new to
        // GetQueueStatus and MsgWaitForMultipleObjects after a look
        // (#2204, #2497).
        {
            let mut shared = ctx.shared.borrow_mut();
            let now = shared.ticks();
            super::queuestatus::looked(&mut shared.gui, now, thread, filter, kinds);
        }
        advance_timed_script(ctx, memory);
        // Raw input made for the process: its WM_INPUT messages (#1612).
        crate::win32::rawinput::take_delivered(ctx);
        // Messages other threads sent to this thread's windows come first;
        // a PeekMessage with PM_QS_* flags that carried one out gives
        // nothing more (PM_QS_PAINT, round r1696, #1687).
        if deliver_sent(ctx, memory) && kinds != QS_ALL_KINDS && !block {
            return None;
        }
        // Then the callbacks of messages this one sent with
        // SendMessageCallback that were answered.
        send_callbacks(ctx, memory);
        // Sound played meanwhile (MM_WOM_DONE to a window).
        crate::win32::dlls::registry::poll(ctx, &mut *memory);
        if memory.stopping() {
            return Some(GuestMessage {
                hwnd: 0,
                message: WM_QUIT,
                wparam: 0,
                lparam: 0,
            });
        }
        // Another program came to the front: the active window's thread
        // hears it (#713).
        let deactivate = {
            let mut shared = ctx.shared.borrow_mut();
            let pid = shared.pid;
            let gui = &mut shared.gui;
            let waits = deactivation_waits_for(gui, thread) && std::mem::take(&mut gui.pending_deactivate);
            // (Too late once the program took the foreground back itself:
            // PrusaSlicer, busy under the shell's question, showed its
            // wizard then, and the wizard had no keys, #3036.)
            waits && !(gui.pending_activate.is_none() && has_foreground_back(pid, gui.active_hwnd))
        };
        if deactivate {
            deactivate_program(ctx, memory);
        }
        // The screen changed size: this thread's windows hear of it.
        display_changed(ctx, memory);
        // Pending activation requested by the host (taskbar), taken by
        // the thread that owns the window: its window procedure runs on
        // that thread, as on Windows (Firefox's other threads pump
        // messages too, and Gecko crashed when its main window's restore
        // ran on one of them, #683).
        let pending = {
            let mut shared = ctx.shared.borrow_mut();
            let gui = &mut shared.gui;
            match gui.pending_activate {
                Some(target) if owned_by(gui, target, thread) => {
                    gui.pending_activate = None;
                    Some((target, std::mem::take(&mut gui.pending_restore)))
                }
                _ => None,
            }
        };
        if let Some((target, restore)) = pending {
            if is_window(ctx, target) {
                let minimized = ctx
                    .shared
                    .borrow()
                    .gui
                    .window(target)
                    .map(|w| w.minimized)
                    .unwrap_or(false);
                // The taskbar's goes to the last active popup (#3027),
                // as it was before the window came back.
                let popup = restore.then(|| super::last_popup::last_active_popup(&ctx.shared.borrow().gui, target));
                // Only the taskbar's activation brings a minimized window
                // back (#698).
                if minimized && restore {
                    // As Windows' taskbar does: WM_SYSCOMMAND SC_RESTORE,
                    // whose DefWindowProc restores it (#683).
                    send(ctx, memory, target, WM_SYSCOMMAND, 0xF120, 0);
                }
                let to = popup.map_or(target, |popup| super::last_popup::switch_target(&ctx.shared.borrow().gui, target, popup));
                let mut shared = ctx.shared.borrow_mut();
                if to == target || owned_by(&shared.gui, to, thread) {
                    drop(shared);
                    activate(ctx, memory, to, 1);
                } else {
                    // Another thread's popup: that thread's to activate.
                    shared.gui.pending_activate = Some(to);
                    shared.gui.arrived();
                }
            }
        }
        // Another process's posted WM_DROPFILES: its block made here (#1565).
        crate::win32::xmsg::dropfiles::materialize(ctx, memory);
        // A key that went down again before its message is taken: counted
        // in it (#2287).
        super::repeats::merge(ctx, memory, thread);
        // A key or mouse message from the input queue that goes past the
        // thread's WH_KEYBOARD or WH_MOUSE hooks first (#801).
        let mut hooked_input = None;
        {
            let mut shared = ctx.shared.borrow_mut();
            let now = shared.ticks();
            let gui = &mut shared.gui;
            // (One queue for the thread's own and its windows', #1687.)
            // (WM_INPUT waits among them, but is QS_RAWINPUT: PM_QS_INPUT
            // takes it, PM_QS_POSTMESSAGE does not, #2497.)
            let looked_at = |m: &GuestMessage| kinds & if m.message == crate::win32::rawinput::WM_INPUT { QS_KINDS_INPUT } else { QS_KINDS_POSTED } != 0 && matches_filter(m, hwnd, min, max, gui);
            let first = first_posted(gui, thread, looked_at, looked_at);
            if let Some(first) = first {
                let message = first.message(gui);
                if remove {
                    first.take(gui);
                }
                super::queuestatus::handed_posted(gui, thread, &message, remove);
                return Some(message);
            }
            // WM_QUIT once no posted message is left, before input,
            // whatever the call's window and range (one for win after
            // win's last posted message; none for w2 or (HWND)-1 with
            // win's waiting, nor for win with the thread's).
            let quit = kinds & QS_KINDS_POSTED != 0 && gui.quit && (gui.quit_thread == 0 || gui.quit_thread == thread) && first_posted(gui, thread, |_| true, |_| true).is_none();
            if quit {
                if remove {
                    gui.quit = false;
                    super::queuestatus::gone(gui, now, thread);
                }
                return Some(GuestMessage { hwnd: 0, message: WM_QUIT, wparam: gui.quit_code, lparam: 0 });
            }
            let position = (kinds & QS_KINDS_INPUT != 0).then(|| gui.queue.iter().position(|m| matches_filter(m, hwnd, min, max, gui) && owned_by(gui, m.hwnd, thread))).flatten();
            if let Some(position) = position {
                let message = gui.queue[position];
                if remove {
                    gui.queue.remove(position);
                    // Input taken: GetKeyState follows it.
                    crate::win32::keystate::taken(gui, &message);
                }
                super::queuestatus::handed_input(gui, now, thread, &message, remove);
                if !crate::win32::inputhook::input_hooked(gui, thread, message.message) {
                    return Some(if remove { message } else { super::repeats::shown(gui, message) });
                }
                hooked_input = Some(message);
            }
        }
        if let Some(message) = hooked_input {
            if !crate::win32::inputhook::input_refused(ctx, memory, message, remove) {
                return Some(if remove { message } else { super::repeats::shown(&ctx.shared.borrow().gui, message) });
            }
            // Refused: gone from the queue, PM_NOREMOVE or not, with a
            // key's characters (Wine's accept_hardware_message).
            let mut shared = ctx.shared.borrow_mut();
            let gui = &mut shared.gui;
            if !remove {
                if let Some(position) = gui.queue.iter().position(|m| *m == message) {
                    gui.queue.remove(position);
                    crate::win32::keystate::taken(gui, &message);
                }
            }
            if matches!(message.message, WM_KEYDOWN | WM_SYSKEYDOWN) {
                drop_key_chars(gui, message.hwnd, message.lparam);
            }
            continue;
        }
        // Raw input is converted lazily, one event at a time, by the
        // thread it is for, once the low-level hooks let it go (#801,
        // #803).
        crate::win32::llhook::release(ctx, memory);
        let event = if kinds & QS_KINDS_INPUT != 0 { take_input_for(ctx, thread) } else { None };
        if let Some(event) = event {
            route_input(ctx, memory, event);
            let mut shared = ctx.shared.borrow_mut();
            let now = shared.ticks();
            super::queuestatus::routed(&mut shared.gui, now, thread);
            continue;
        }
        let wants_paint = kinds & QS_KINDS_PAINT != 0 && in_range(min, max, WM_PAINT);
        if wants_paint {
            let target = next_paint(&mut ctx.shared.borrow_mut(), hwnd, thread);
            if let Some(target) = target {
                return Some(GuestMessage {
                    hwnd: target,
                    message: WM_PAINT,
                    wparam: 0,
                    lparam: 0,
                });
            }
        }
        // A pointer that rested on a window tracked for hover (#699).
        if kinds & QS_KINDS_TIMER != 0 {
            let mut shared = ctx.shared.borrow_mut();
            let now = shared.ticks();
            if let Some(message) = take_hover(&mut shared.gui, now, thread, MessageFilter { hwnd, min, max }, remove) {
                super::queuestatus::gone(&mut shared.gui, now, thread);
                return Some(message);
            }
        }
        let wants_timer = kinds & QS_KINDS_TIMER != 0 && in_range(min, max, WM_TIMER);
        if wants_timer {
            let mut shared = ctx.shared.borrow_mut();
            let now = shared.ticks();
            let due = shared
                .gui
                .timers
                .iter()
                .position(|t| t.due <= now && (hwnd == 0 || t.hwnd == hwnd) && timer_for(&shared.gui, t, thread));
            if let Some(index) = due {
                let timer = shared.gui.timers[index];
                if remove {
                    shared.gui.timers[index].due = now + timer.interval.max(10) as u64;
                }
                drop(shared);
                // An id that does not fit (a 64-bit program's pointer) goes
                // to the program whole, as a posted message's wParam does
                // (#307).
                crate::win32::x64::in_flight(ctx, timer.hwnd, WM_TIMER, timer.id, u64::from(timer.proc_va));
                return Some(GuestMessage {
                    hwnd: timer.hwnd,
                    message: WM_TIMER,
                    wparam: timer.id as u32,
                    lparam: timer.proc_va,
                });
            }
        }
        if !block {
            if idle_rounds == 0 {
                memory.pump(false);
                idle_rounds += 1;
                let has_more = {
                    let shared = ctx.shared.borrow();
                    !shared.gui.input.is_empty()
                        || !shared.gui.queue.is_empty()
                        || !shared.gui.posted.is_empty()
                        || activation_waits_for(&shared.gui, thread)
                        || deactivation_waits_for(&shared.gui, thread)
                };
                if has_more {
                    continue;
                }
            }
            return None;
        }
        // Nothing to do: other threads of the program run, then wait for
        // host input or the next timer.
        if run_others_or_script(ctx, memory) {
            idle_rounds = 0;
            fed = false;
            continue;
        }
        if !fed {
            match step_script_in_fetch(ctx, &*memory) {
                ScriptLook::Fed => {
                    idle_rounds = 0;
                    fed = true;
                    continue;
                }
                ScriptLook::Waiting => idle_rounds = 0,
                ScriptLook::None if !memory.has_host() && !memory.is_worker() && !ctx.shared.borrow().helper && !ctx.shared.borrow().gui.script_lent && !interactive(ctx, &*memory) => {
                    let idle_limit = std::env::var("OTW_IDLE_EXIT")
                        .ok()
                        .and_then(|v| v.parse::<u32>().ok());
                    idle_rounds += 1;
                    if let Some(limit) = idle_limit {
                        if idle_rounds >= limit {
                            let mut shared = ctx.shared.borrow_mut();
                            shared.gui.idle_exits += 1;
                            drop(shared);
                            crate::win32::user::dump_screenshot(ctx);
                            return Some(GuestMessage {
                                hwnd: 0,
                                message: WM_QUIT,
                                wparam: 0,
                                lparam: 0,
                            });
                        }
                    }
                }
                ScriptLook::None => idle_rounds = 0,
            }
        }
        // Ended from outside (TerminateProcess, its user logged off): it
        // ends as this call returns, a modal loop around it too (#2745).
        if crate::win32::sync::end_if_ended_by_another(ctx, memory) {
            return Some(GuestMessage { hwnd: 0, message: WM_QUIT, wparam: 0, lparam: 0 });
        }
        let started = std::time::Instant::now();
        crate::win32::procs::waits(ctx, thread);
        // (So does the headless runner outside its counted rounds: no
        // host window system brings it input, #2251.)
        if memory.parks_for_messages() || (!memory.has_host() && !counts_rounds(ctx, &*memory)) {
            // Sleep without the process's lock until a message can have
            // come. The pump below only slept a millisecond, and the wait
            // after it slept up to 10 ms more with the lock held: VLC's
            // Qt thread in GetMessageW held vlc.exe's lock 60-70% of the
            // time, and its decoder threads queued for it (#176).
            crate::win32::sync::park_for_messages(ctx, memory, thread, MessageFilter { hwnd, min, max });
            fed = false;
            continue;
        }
        memory.sync_memory();
        memory.pump(true);
        fed = false;
        // What another process asked of this one meanwhile (its memory,
        // a share: #1528, #1450): a thread that sits here for good
        // answers, as on Windows. Served, it looks for its messages again.
        if crate::win32::remote::serve(ctx, memory) {
            continue;
        }
        // The X11 pump can return at once; never spin while idle. Wake up in
        // time for the next timer.
        let idle = {
            let shared = ctx.shared.borrow();
            !input_waits_for(&shared.gui, thread)
                && shared.gui.queue.is_empty()
                && shared.gui.posted.is_empty()
                && !shared.gui.is_dirty()
        };
        if idle && started.elapsed() < std::time::Duration::from_millis(5) {
            let next_timer = {
                let shared = ctx.shared.borrow();
                let now = shared.ticks();
                shared
                    .gui
                    .timers
                    .iter()
                    .map(|t| t.due.saturating_sub(now))
                    .min()
            };
            let wait = next_timer.unwrap_or(10).clamp(1, 10);
            // Without the process's lock: any other thread of the program
            // that made a call meanwhile (malloc, a wait) waited up to
            // 10 ms for an idle thread's sleep (#204).
            let _doing = std::doing("wait: idle in GetMessage");
            crate::kernel::lock::unlocked(|| {
                memory.sync_memory();
                std::thread::sleep(std::time::Duration::from_millis(wait))
            });
            memory.sync_memory();
        }
    }
}

/// Dispatch one message to its window procedure.
pub fn dispatch_message(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    message: GuestMessage,
) -> u32 {
    if std::env::var_os("OTW_TRACE_MSG").is_some() {
        eprintln!(
            "[msg] dispatch {:#x} {:#06x} w={:#x} l={:#x}",
            message.hwnd, message.message, message.wparam, message.lparam
        );
    }
    if message.message == WM_TIMER && message.lparam != 0 {
        let now = ctx.shared.borrow().ticks() as u32;
        // A 64-bit program's id whole (#307).
        let (id, _) = crate::win32::x64::message_params(ctx, message.hwnd, WM_TIMER, message.wparam, message.lparam);
        return timerproc::call(ctx, memory, message.lparam, &[u64::from(message.hwnd), u64::from(WM_TIMER), id, u64::from(now)]);
    }
    if message.hwnd == 0 {
        return 0;
    }
    // (Dispatched, not sent: no WH_CALLWNDPROC hooks, #793.)
    let result = deliver(ctx, memory, message.hwnd, message.message, message.wparam, message.lparam, false);
    if message.message == crate::win32::kbdapi::WM_INPUTLANGCHANGEREQUEST {
        // Taken or refused: the desktop types in what it has now (#692).
        crate::win32::kbdapi::request_answered(ctx);
    }
    if message.message == WM_PAINT {
        // A window procedure that ignored WM_PAINT must not loop forever.
        let pending = ctx
            .shared
            .borrow()
            .gui
            .window(message.hwnd)
            .map(|w| !w.update.is_empty())
            .unwrap_or(false);
        if pending {
            let ps = scratch(ctx, 80);
            let hdc = begin_paint(ctx, memory, message.hwnd, ps);
            end_paint(ctx, message.hwnd, hdc);
            free_scratch(ctx, ps);
        }
    }
    result
}

pub fn write_message(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    va: u32,
    message: GuestMessage,
) {
    write_message_at(ctx, memory, u64::from(va), message);
}

/// `write_message` at a whole address: a 64-bit program's MSG may be
/// above 4 GiB (#2028).
pub fn write_message_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64, message: GuestMessage) {
    if va == 0 {
        return;
    }
    let (time, (x, y)) = {
        let mut shared = ctx.shared.borrow_mut();
        let time = shared.ticks() as u32;
        shared.gui.message_time = time;
        (time, shared.gui.cursor)
    };
    // MSG in the process's layout (pointer-sized hwnd, wParam, lParam).
    let view = crate::win32::x64::View::new_at(memory, &crate::win32::x64::MSG, va);
    let values = [message.hwnd, message.message, message.wparam, message.lparam, time, x as u32, y as u32];
    for (index, value) in values.into_iter().enumerate() {
        view.set(memory, index, value);
    }
}

/// Write the MSG a message loop's GetMessage or PeekMessage fetched: a
/// character message's wParam in the code page for the A function, as
/// UTF-16 for the W one (`wide`), #691.
pub(super) fn write_fetched(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64, message: GuestMessage, wide: bool) {
    let code_page = crate::win32::unicode::input_code_page(ctx);
    let wparam = crate::win32::unicode::fetched_wparam(message.message, message.wparam, wide, code_page);
    write_message_at(ctx, memory, va, GuestMessage { wparam, ..message });
}

pub fn read_message(memory: &mut dyn GuestMemory, va: u32) -> GuestMessage {
    read_message_at(memory, u64::from(va))
}

/// `read_message` at a whole address (#2028).
pub fn read_message_at(memory: &mut dyn GuestMemory, va: u64) -> GuestMessage {
    let view = crate::win32::x64::View::new_at(memory, &crate::win32::x64::MSG, va);
    GuestMessage {
        hwnd: view.get32(memory, 0),
        message: view.get32(memory, 1),
        wparam: view.get32(memory, 2),
        lparam: view.get32(memory, 3),
    }
}

#[cfg(test)]
#[path = "fetch_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "hung_tests.rs"]
mod hung_tests;

#[cfg(test)]
#[path = "fetch_filter_tests.rs"]
mod filter_tests;
