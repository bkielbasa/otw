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

impl MessageFilter {
    /// Whether a message numbered `message` is in the range.
    fn wants(&self, message: u32) -> bool {
        self.min == 0 && self.max == 0 || (self.min..=self.max).contains(&message)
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

/// [`next_timer_due`], for a GetMessage call with this filter.
pub fn next_timer_due_for(gui: &GuiState, thread: u32, filter: MessageFilter) -> Option<u64> {
    gui.timers.iter().filter(|t| timer_for(gui, t, thread) && filter.takes_timer(t)).map(|t| t.due).chain(hover_for_filter(gui, thread, filter)).min()
}

pub(super) fn timer_for(gui: &GuiState, timer: &GuestTimer, thread: u32) -> bool {
    (timer.thread == 0 || timer.thread == thread) && owned_by(gui, timer.hwnd, thread)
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
    if min == 0 && max == 0 {
        return true;
    }
    message.message >= min && message.message <= max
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
    let mut idle_rounds = 0u32;
    let thread = memory.current_thread();
    loop {
        // The thread answers (`procs`: not "not responding").
        crate::win32::procs::pumped(ctx, memory, thread);
        advance_timed_script(ctx, memory);
        // Messages other threads sent to this thread's windows come first.
        deliver_sent(ctx, memory);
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
            let gui = &mut shared.gui;
            deactivation_waits_for(gui, thread) && std::mem::take(&mut gui.pending_deactivate)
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
                // Only the taskbar's activation brings a minimized window
                // back (#698).
                if minimized && restore {
                    // As Windows' taskbar does: WM_SYSCOMMAND SC_RESTORE,
                    // whose DefWindowProc restores it (#683).
                    send(ctx, memory, target, WM_SYSCOMMAND, 0xF120, 0);
                }
                activate(ctx, memory, target, 1);
            }
        }
        // Another process's posted WM_DROPFILES: its block made here (#1565).
        crate::win32::xmsg::dropfiles::materialize(ctx, memory);
        // A key or mouse message from the input queue that goes past the
        // thread's WH_KEYBOARD or WH_MOUSE hooks first (#801).
        let mut hooked_input = None;
        {
            let mut shared = ctx.shared.borrow_mut();
            let gui = &mut shared.gui;
            let position = gui.thread_posted.iter().position(|(t, m)| *t == thread && matches_filter(m, hwnd, min, max, gui));
            if let Some(position) = position {
                let message = gui.thread_posted[position].1;
                if remove {
                    gui.thread_posted.remove(position);
                }
                return Some(message);
            }
            'queues: for queue_index in 0..2 {
                let queue = if queue_index == 0 {
                    &gui.posted
                } else {
                    &gui.queue
                };
                let position = queue
                    .iter()
                    .position(|m| matches_filter(m, hwnd, min, max, gui) && owned_by(gui, m.hwnd, thread));
                if let Some(position) = position {
                    let message = if queue_index == 0 {
                        gui.posted[position]
                    } else {
                        gui.queue[position]
                    };
                    if remove {
                        if queue_index == 0 {
                            gui.posted.remove(position);
                        } else {
                            gui.queue.remove(position);
                            // Input taken: GetKeyState follows it.
                            crate::win32::keystate::taken(gui, &message);
                        }
                    }
                    if queue_index == 1 && crate::win32::inputhook::input_hooked(gui, thread, message.message) {
                        hooked_input = Some(message);
                        break 'queues;
                    }
                    return Some(message);
                }
            }
        }
        if let Some(message) = hooked_input {
            if !crate::win32::inputhook::input_refused(ctx, memory, message, remove) {
                return Some(message);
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
        let event = take_input_for(ctx, thread);
        if let Some(event) = event {
            route_input(ctx, memory, event);
            continue;
        }
        let quit = {
            let shared = ctx.shared.borrow();
            let mine = shared.gui.quit_thread == 0 || shared.gui.quit_thread == thread;
            (shared.gui.quit && mine).then_some(shared.gui.quit_code)
        };
        if let Some(code) = quit {
            if remove {
                ctx.shared.borrow_mut().gui.quit = false;
            }
            return Some(GuestMessage {
                hwnd: 0,
                message: WM_QUIT,
                wparam: code,
                lparam: 0,
            });
        }
        let wants_paint = min == 0 && max == 0 || (min..=max).contains(&WM_PAINT);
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
        {
            let mut shared = ctx.shared.borrow_mut();
            let now = shared.ticks();
            if let Some(message) = take_hover(&mut shared.gui, now, thread, MessageFilter { hwnd, min, max }, remove) {
                return Some(message);
            }
        }
        let wants_timer = min == 0 && max == 0 || (min..=max).contains(&WM_TIMER);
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
        if crate::win32::sync::run_ready_threads(ctx, memory) {
            idle_rounds = 0;
            continue;
        }
        if !memory.has_host() && !memory.is_worker() && feed_script(ctx) {
            idle_rounds = 0;
            continue;
        }
        if !memory.has_host() && !memory.is_worker() && !ctx.shared.borrow().helper && !ctx.shared.borrow().gui.script_lent {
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
        // Ended from outside (its user logged off): the kernel ends it as
        // soon as this call returns.
        if crate::win32::kobj::terminated(ctx.shared.borrow().pid) {
            return Some(GuestMessage { hwnd: 0, message: WM_QUIT, wparam: 0, lparam: 0 });
        }
        let started = std::time::Instant::now();
        crate::win32::procs::waits(ctx, thread);
        if memory.parks_for_messages() {
            // Sleep without the process's lock until a message can have
            // come. The pump below only slept a millisecond, and the wait
            // after it slept up to 10 ms more with the lock held: VLC's
            // Qt thread in GetMessageW held vlc.exe's lock 60-70% of the
            // time, and its decoder threads queued for it (#176).
            crate::win32::sync::park_for_messages(ctx, memory, thread, MessageFilter { hwnd, min, max });
            continue;
        }
        memory.sync_memory();
        memory.pump(true);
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
        return memory
            .call_guest_wide(
                message.lparam,
                &[u64::from(message.hwnd), u64::from(WM_TIMER), id, u64::from(now)],
            )
            .unwrap_or(0) as u32;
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
    let view = crate::win32::x64::View::new(memory, &crate::win32::x64::MSG, va);
    let values = [message.hwnd, message.message, message.wparam, message.lparam, time, x as u32, y as u32];
    for (index, value) in values.into_iter().enumerate() {
        view.set(memory, index, value);
    }
}

/// Write the MSG a message loop's GetMessage or PeekMessage fetched: a
/// character message's wParam in the code page for the A function, as
/// UTF-16 for the W one (`wide`), #691.
pub(super) fn write_fetched(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u32, message: GuestMessage, wide: bool) {
    let code_page = crate::win32::unicode::input_code_page(ctx);
    let wparam = crate::win32::unicode::fetched_wparam(message.message, message.wparam, wide, code_page);
    write_message(ctx, memory, va, GuestMessage { wparam, ..message });
}

pub fn read_message(memory: &mut dyn GuestMemory, va: u32) -> GuestMessage {
    let view = crate::win32::x64::View::new(memory, &crate::win32::x64::MSG, va);
    GuestMessage {
        hwnd: view.get32(memory, 0),
        message: view.get32(memory, 1),
        wparam: view.get32(memory, 2),
        lparam: view.get32(memory, 3),
    }
}
