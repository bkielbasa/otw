//! Raw input taken by modal loops, drag detection and idle waits.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Modal tracking loops ─────────────────────────────────────────────────

/// The next raw input event, noting when it came (GetLastInputInfo).
/// The thread whose message loop turns raw input `event` into a message,
/// None when any may. A mouse event goes to the thread of the window under
/// the pointer (or of the one with the mouse captured): making its message
/// calls that window's procedure (WM_NCHITTEST, WM_SETCURSOR,
/// WM_MOUSEACTIVATE), and a window procedure runs on its window's thread,
/// as Windows sends these. Taken by whichever thread looked for messages
/// first, they ran Qt's window procedure on a thread of VLC's that was not
/// Qt's (#137). The wheel is the window's under the pointer whoever has
/// the capture, and asks it for WM_NCHITTEST too (#2710). Keys are only
/// queued: any thread may.
pub fn input_thread(gui: &GuiState, event: &RawInput) -> Option<u32> {
    let (x, y, capture) = match *event {
        RawInput::Move { x, y } | RawInput::Button { x, y, .. } => (x, y, gui.capture),
        RawInput::Wheel { x, y, .. } => (x, y, 0),
        _ => return None,
    };
    let target = if capture != 0 && gui.window(capture).is_some() {
        capture
    } else {
        child_at(gui, top_level_at(gui, x, y)?, x, y)
    };
    gui.window(target).map(|w| w.thread).filter(|&thread| thread != 0 && crate::win32::tid::alive(thread))
}

/// Whether the next raw input event is `thread`'s to route.
pub(super) fn input_waits_for(gui: &GuiState, thread: u32) -> bool {
    gui.input.front().is_some_and(|event| input_thread(gui, event).is_none_or(|owner| owner == thread))
}

/// The next raw input event, if it is `thread`'s to route (`input_thread`).
pub fn take_input_for(ctx: &ApiContext, thread: u32) -> Option<RawInput> {
    if !input_waits_for(&ctx.shared.borrow().gui, thread) {
        return None;
    }
    take_input(ctx)
}

pub fn take_input(ctx: &ApiContext) -> Option<RawInput> {
    let mut shared = ctx.shared.borrow_mut();
    // (But a key that is a program's hot key, where no desktop asked: #2438.)
    let event = crate::win32::hotkey::next_input(&mut shared.gui);
    if let Some(event) = &event {
        // (Delivered now: the script's keys are the keyboard's from here.)
        crate::win32::keystate::held::delivered(event);
        shared.gui.last_input = shared.ticks();
        // Input: the program is not idle (#412).
        shared.gui.wait_idle_rounds = 0;
    }
    event
}

/// Wait for the next raw input event while a modal loop owns the mouse.
/// Returns `None` if the process is stopping.
pub fn next_raw_input(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
) -> Option<RawInput> {
    next_raw_input_until(ctx, memory, |_| false)
}

/// The next raw input event while the left button is held (a press on a
/// caption, a frame or a scroll bar being followed). `None` once it is
/// up: another of the program's threads may have taken the release from
/// the input and made it a message (any thread looking for messages takes
/// input), and waiting for it here would drag the window until the next
/// click.
pub fn next_raw_input_held(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<RawInput> {
    next_raw_input_until(ctx, memory, left_button_up)
}

/// [`next_raw_input`] for a modal loop that hands out its thread's other
/// messages meanwhile (`code`: its MSGF_*; [`hand_out_posted`]).
pub fn next_raw_input_handing(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: u32) -> Option<RawInput> {
    next_raw_input_handing_out(ctx, memory, |_| false, None, Handing::All(Some(code)))
}

/// [`next_raw_input_held`], handing out the thread's other messages
/// meanwhile (a window moved or sized by the mouse, a scroll bar held, its
/// thumb dragged).
pub fn next_raw_input_held_handing(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: u32) -> Option<RawInput> {
    next_raw_input_handing_out(ctx, memory, left_button_up, None, Handing::All(Some(code)))
}

/// [`next_raw_input_held`], carrying out what other threads send
/// meanwhile but nothing else: a caption button held answers a
/// SendMessage from another thread, the posted messages, paints and
/// timers wait for the program's own loop (#1696, ncmouse1600.c round
/// r1696, run 51351884421).
pub fn next_raw_input_held_answering(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<RawInput> {
    next_raw_input_handing_out(ctx, memory, left_button_up, None, Handing::Sent)
}

pub(super) fn left_button_up(gui: &GuiState) -> bool {
    !crate::win32::keystate::button_held(gui, 0x01)
}

/// What a modal loop's wait for input with a timer ended with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Waited {
    Input(RawInput),
    /// The time went by without input (a host is attached): the loop's
    /// timer (ole32's drag loop moves on every 50 ms, #665).
    Tick,
    /// The process is stopping, or (no host) the script ran out.
    Stopped,
    /// One of the thread's other messages was handed out meanwhile
    /// ([`next_drag_input`]).
    Handed(HandedOut),
}

/// ole32's drag loop's wait: the next raw input event, Tick once
/// `timeout_us` went by without one (with a host attached), or Handed
/// once one of the thread's other messages was handed out (the source is
/// asked again after each). As Windows' DoDragDrop (#1696, ncmouse1600.c
/// round r1696, run 51351884421): what other threads send is carried
/// out, the messages posted to the thread's windows, its timers (a
/// TIMERPROC called) and paints dispatched, none shown to the thread's
/// message filter hooks; a message posted to the thread itself goes
/// nowhere, but WM_QUIT, which ends the drag (`HandedOut::Quit`).
pub fn next_drag_input(ctx: &ApiContext, memory: &mut dyn GuestMemory, timeout_us: u64) -> Waited {
    let until = crate::win32::clock::uptime_us().saturating_add(timeout_us);
    match next_got(ctx, memory, |_| false, Some(until), Handing::All(None)) {
        Some(Got::Input(event)) => Waited::Input(event),
        Some(Got::Handed(handed)) => Waited::Handed(handed),
        None if !memory.stopping() && memory.has_host() && crate::win32::clock::uptime_us() >= until => Waited::Tick,
        None => Waited::Stopped,
    }
}

/// The next raw input event while the left button is held, waiting
/// until `until_us` (`clock::uptime_us`): Tick when that time came with
/// the button still held (a host attached), Stopped once it is up, the
/// process stops or (no host) the input ran out. What other threads send
/// is carried out meanwhile, nothing else (the caption's wait before its
/// press is a move: #1696, ncmouse1600.c round r1696, run 51351884421).
pub(super) fn next_raw_input_held_until(ctx: &ApiContext, memory: &mut dyn GuestMemory, until_us: u64) -> Waited {
    match next_raw_input_handing_out(ctx, memory, left_button_up, Some(until_us), Handing::Sent) {
        Some(event) => Waited::Input(event),
        None if !memory.stopping() && memory.has_host() && !left_button_up(&ctx.shared.borrow().gui) && crate::win32::clock::uptime_us() >= until_us => Waited::Tick,
        None => Waited::Stopped,
    }
}

fn right_button_up(gui: &GuiState) -> bool {
    !crate::win32::keystate::button_held(gui, 0x02)
}

/// How far (each way, SM_CXDRAG and SM_CYDRAG) the pointer goes with a
/// button held before a press is a drag.
pub const DRAG_WIDTH: i32 = 4;
pub const DRAG_HEIGHT: i32 = 4;

/// DragDetect's loop (#742), for `button` (0 left, 1 right) pressed at
/// screen point `at`: true once the pointer leaves the SM_CXDRAG x
/// SM_CYDRAG rectangle around it with the button held; false when the
/// button is let go (or another pressed), Esc is pressed, or the button is
/// already up. As user32's (and comctl32's list view's own, for the right
/// button), it takes the mouse input meanwhile: the release and the moves
/// are never messages. Mouse messages already queued for the thread come
/// first, as PeekMessage would give them.
pub fn drag_detect(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: (i32, i32), button: u8) -> bool {
    drag_detect_by(ctx, memory, at, button, Handing::Nothing)
}

/// [`drag_detect`] for comctl32's own drag detection (a list view's
/// item or empty space pressed), which hands out the thread's other
/// messages meanwhile past its message filter hooks with `code`
/// (MSGF_COMMCTRL_BEGINDRAG, 0x4200: #1696, ncmouse1600.c round r1696,
/// run 51351884421), as [`hand_out_posted`].
pub fn drag_detect_handing(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: (i32, i32), button: u8, code: u32) -> bool {
    drag_detect_by(ctx, memory, at, button, Handing::All(Some(code)))
}

fn drag_detect_by(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: (i32, i32), button: u8, handing: Handing) -> bool {
    let near = |(x, y): (i32, i32)| (at.0 - DRAG_WIDTH..at.0 + DRAG_WIDTH).contains(&x) && (at.1 - DRAG_HEIGHT..at.1 + DRAG_HEIGHT).contains(&y);
    let (up, downs) = if button == 1 { (WM_RBUTTONUP, [WM_LBUTTONDOWN, WM_MBUTTONDOWN]) } else { (WM_LBUTTONUP, [WM_RBUTTONDOWN, WM_MBUTTONDOWN]) };
    let thread = memory.current_thread();
    loop {
        let queued = {
            let mut shared = ctx.shared.borrow_mut();
            let gui = &mut shared.gui;
            let position = gui.queue.iter().position(|m| (WM_MOUSEMOVE..=WM_MBUTTONDBLCLK).contains(&m.message) && owned_by(gui, m.hwnd, thread));
            position.and_then(|p| gui.queue.remove(p)).map(|m| {
                // Taken: GetKeyState follows a button's.
                crate::win32::keystate::taken(gui, &m);
                (m.message, rtl::client_to_screen(gui, m.hwnd, lo(m.lparam), hi(m.lparam)))
            })
        };
        let Some((message, point)) = queued else { break };
        match message {
            WM_MOUSEMOVE if !near(point) => return true,
            m if m == up || downs.contains(&m) => return false,
            _ => {}
        }
    }
    let stop: fn(&GuiState) -> bool = if button == 1 { right_button_up } else { left_button_up };
    while let Some(event) = next_raw_input_handing_out(ctx, memory, stop, None, handing) {
        match event {
            RawInput::Move { x, y } if !near((x, y)) => return true,
            RawInput::Button { button: b, down, .. } if b == button && !down => return false,
            RawInput::Button { down: true, .. } => return false,
            RawInput::Key { vk: 0x1B, down: true, .. } => return false,
            _ => {}
        }
    }
    false
}

/// What a loop following the left button held gets next (a list view's
/// marquee, #764).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Held {
    /// The pointer moved to this screen point.
    Move(i32, i32),
    /// The time went by without input (a host is attached): the loop's
    /// timer (the marquee scrolls held past the list's edge).
    Tick,
    /// The button was let go or another pressed, or the process is
    /// stopping, or (no host) the input ran out.
    Released,
}

/// The next event while the left button is held, waiting at most
/// `timeout_us`, taken as DragDetect's loop takes them: the thread's
/// mouse messages already queued first, then the raw input; the moves
/// and the release are never messages. The thread's other messages are
/// handed out meanwhile past its message filter hooks with `code` (a
/// list view's marquee: MSGF_COMMCTRL_DRAGSELECT, 0x4202, #1696,
/// ncmouse1600.c round r1696, run 51351884421).
pub fn next_held(ctx: &ApiContext, memory: &mut dyn GuestMemory, timeout_us: u64, code: u32) -> Held {
    let thread = memory.current_thread();
    loop {
        let queued = {
            let mut shared = ctx.shared.borrow_mut();
            let gui = &mut shared.gui;
            let position = gui.queue.iter().position(|m| (WM_MOUSEMOVE..=WM_MBUTTONDBLCLK).contains(&m.message) && owned_by(gui, m.hwnd, thread));
            position.and_then(|p| gui.queue.remove(p)).map(|m| {
                // Taken: GetKeyState follows a button's.
                crate::win32::keystate::taken(gui, &m);
                (m.message, rtl::client_to_screen(gui, m.hwnd, lo(m.lparam), hi(m.lparam)))
            })
        };
        match queued {
            Some((WM_MOUSEMOVE, (x, y))) => return Held::Move(x, y),
            Some(_) => return Held::Released,
            None => break,
        }
    }
    let until = crate::win32::clock::uptime_us().saturating_add(timeout_us);
    loop {
        match next_raw_input_handing_out(ctx, memory, left_button_up, Some(until), Handing::All(Some(code))) {
            Some(RawInput::Move { x, y }) => return Held::Move(x, y),
            Some(RawInput::Button { .. }) => return Held::Released,
            Some(_) => {}
            None if !memory.stopping() && memory.has_host() && !left_button_up(&ctx.shared.borrow().gui) && crate::win32::clock::uptime_us() >= until => return Held::Tick,
            None => return Held::Released,
        }
    }
}

fn next_raw_input_until(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    stop: fn(&GuiState) -> bool,
) -> Option<RawInput> {
    next_raw_input_by(ctx, memory, stop, None)
}

fn next_raw_input_by(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    stop: fn(&GuiState) -> bool,
    until_us: Option<u64>,
) -> Option<RawInput> {
    next_raw_input_handing_out(ctx, memory, stop, until_us, Handing::Nothing)
}

/// What a modal loop does with its thread's other messages while it
/// waits for input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Handing {
    /// Nothing (DragDetect's loop); OTW paints the windows meanwhile.
    Nothing,
    /// What other threads send is carried out, nothing else.
    Sent,
    /// Sent and posted messages, paints and timers, past the thread's
    /// message filter hooks with this MSGF_* code (None: none, ole32's
    /// drag loop).
    All(Option<u32>),
}

/// What a modal loop's wait gave.
enum Got {
    Input(RawInput),
    Handed(HandedOut),
}

/// [`next_raw_input_by`], handing out the thread's other messages
/// meanwhile as `handing` says: sent and posted ones before the input,
/// paints and timers when there is none ([`hand_out_posted`],
/// [`hand_out_generated`]).
fn next_raw_input_handing_out(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    stop: fn(&GuiState) -> bool,
    until_us: Option<u64>,
    handing: Handing,
) -> Option<RawInput> {
    loop {
        match next_got(ctx, memory, stop, until_us, handing)? {
            Got::Input(event) => return Some(event),
            Got::Handed(_) => {}
        }
    }
}

/// The next raw input event, or what was handed out before it came.
fn next_got(ctx: &ApiContext, memory: &mut dyn GuestMemory, stop: fn(&GuiState) -> bool, until_us: Option<u64>, handing: Handing) -> Option<Got> {
    loop {
        if memory.stopping() || stop(&ctx.shared.borrow().gui) {
            return None;
        }
        match handing {
            Handing::All(code) => {
                if let Some(handed) = hand_out_posted_with(ctx, memory, code) {
                    return Some(Got::Handed(handed));
                }
            }
            Handing::Sent => {
                if deliver_sent(ctx, memory) | send_callbacks(ctx, memory) {
                    return Some(Got::Handed(HandedOut::Sent));
                }
            }
            Handing::Nothing => {}
        }
        if let Some(event) = take_raw(ctx, memory) {
            return Some(Got::Input(event));
        }
        if let Handing::All(code) = handing {
            if let Some(handed) = hand_out_generated_with(ctx, memory, code) {
                return Some(Got::Handed(handed));
            }
        }
        // Keep painting while the modal loop runs (but a loop that only
        // answers sent messages: Windows' paints wait for it, #1696).
        if handing != Handing::Sent {
            flush_paints(ctx, memory);
        }
        if !wait_raw(ctx, memory, until_us) {
            return None;
        }
    }
}

/// The next raw input event, if one is there now: the pointer and the
/// keys' states follow it at once (a modal loop takes it, it is never a
/// message).
pub fn take_raw(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<RawInput> {
    // (Once the low-level hooks let it go, #801, #803.)
    crate::win32::llhook::release(ctx, memory);
    let event = take_input(ctx)?;
    let mut shared = ctx.shared.borrow_mut();
    match event {
        RawInput::Move { x, y } => shared.gui.cursor = (x, y),
        RawInput::Button { x, y, button, down } => {
            shared.gui.cursor = (x, y);
            let vk = [0x01u32, 0x02, 0x04][button.min(2) as usize];
            crate::win32::keystate::at_once(&mut shared.gui, vk, down);
        }
        // Taken by the modal loop, never a message: both states
        // follow at once.
        RawInput::Key { vk, down, .. } => crate::win32::keystate::at_once(&mut shared.gui, vk, down),
        RawInput::Wheel { x, y, .. } => shared.gui.cursor = (x, y),
        // A switch during the loop: the program has it at once.
        RawInput::Layout { hkl, .. } => {
            shared.gui.keyboard_layout = hkl;
            shared.gui.shown.set_layout(hkl);
        }
    }
    Some(event)
}

/// A modal loop with nothing to do waits a moment for input (or, with
/// no host, takes the next scripted step). False when it is to stop:
/// the script ran out with no host, or `until_us` came.
pub fn wait_raw(ctx: &ApiContext, memory: &mut dyn GuestMemory, until_us: Option<u64>) -> bool {
    if !memory.has_host() {
        if feed_script(ctx) {
            return true;
        }
        // Input held for a low-level hook of another thread (#803).
        if !ctx.shared.borrow().gui.held.is_empty() {
            crate::win32::user::deliver_sent(ctx, memory);
            crate::kernel::lock::unlocked(|| std::thread::sleep(std::time::Duration::from_millis(1)));
            return true;
        }
        return false;
    }
    // A modal loop (a menu, a window being moved) waits for input as
    // GetMessage does: the thread answers, it is not "Not
    // responding" (an icon's menu left open, #556).
    crate::win32::procs::waits(ctx, memory.current_thread());
    if until_us.is_some_and(|until| crate::win32::clock::uptime_us() >= until) {
        return false;
    }
    // What another process asked of this one while a menu, a drag or
    // a window being moved waits for input (#1533): served, it looks
    // for input again.
    if crate::win32::remote::serve(ctx, memory) {
        return true;
    }
    memory.pump(true);
    true
}

/// What [`hand_out_posted`] or [`hand_out_generated`] handed out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandedOut {
    /// A message another thread sent (or a SendMessageCallback's answer).
    Sent,
    /// A message posted to one of the thread's windows or to the thread,
    /// dispatched.
    Posted,
    /// A WM_PAINT or a WM_TIMER, dispatched.
    Generated,
    /// A message a message filter hook took (answered nonzero): not
    /// dispatched.
    Filtered,
    /// WM_QUIT posted to the thread, with its wParam, taken by a loop
    /// without hooks (ole32's drag loop: it ends, and posts it again).
    Quit(u32),
}

/// Whether a posted message is input a modal loop would take as its own
/// (a key or a mouse message): left in the queue by [`hand_out_posted`].
pub fn input_message(message: u32) -> bool {
    (WM_KEYDOWN..=0x0109).contains(&message) || (WM_MOUSEMOVE..=0x020E).contains(&message)
}

/// A modal loop of the system's (`code`: its MSGF_*) hands out its
/// thread's messages while it is up, as on Windows (#1664, ncmouse1600.c
/// round r1664, run 51337067752: the menu loop, a move loop by keys or
/// by the caption, a scroll bar's): what other threads sent is carried
/// out; then the first message posted to the thread or to one of its
/// windows (keys and mouse messages aside) goes to the thread's message
/// filter hooks with `code` and, unless one took it, to its window. A
/// message posted to the thread itself goes nowhere after the hooks
/// (WM_QUIT too: the menu loop does not end, nor is it posted again).
pub fn hand_out_posted(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: u32) -> Option<HandedOut> {
    hand_out_posted_with(ctx, memory, Some(code))
}

/// [`hand_out_posted`], with no hooks shown anything when `code` is None
/// (ole32's drag loop, which takes a WM_QUIT posted to the thread as
/// `HandedOut::Quit`).
fn hand_out_posted_with(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: Option<u32>) -> Option<HandedOut> {
    let thread = memory.current_thread();
    if deliver_sent(ctx, memory) | send_callbacks(ctx, memory) {
        return Some(HandedOut::Sent);
    }
    let message = {
        let mut shared = ctx.shared.borrow_mut();
        let gui = &mut shared.gui;
        // (The thread's own and its windows' in the order posted, #1687.)
        first_posted(gui, thread, |_| true, |m| m.hwnd != 0 && !input_message(m.message))?.take(gui)
    }?;
    let Some(code) = code else {
        if message.hwnd == 0 && message.message == WM_QUIT {
            return Some(HandedOut::Quit(message.wparam));
        }
        if message.hwnd != 0 {
            dispatch_message(ctx, memory, message);
        }
        return Some(HandedOut::Posted);
    };
    if crate::win32::inputhook::filter_message(ctx, memory, code, message) {
        return Some(HandedOut::Filtered);
    }
    if message.hwnd != 0 {
        dispatch_message(ctx, memory, message);
    }
    Some(HandedOut::Posted)
}

/// A modal loop's thread with no input waiting: a window of it to paint
/// or a timer of it due is handed out (the message filter hooks with
/// `code` first, as [`hand_out_posted`]): Generated, or Filtered when a
/// hook took it; None with neither. A timer with a TIMERPROC calls it.
pub fn hand_out_generated(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: u32) -> Option<HandedOut> {
    hand_out_generated_with(ctx, memory, Some(code))
}

/// [`hand_out_generated`], past no hooks when `code` is None.
fn hand_out_generated_with(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: Option<u32>) -> Option<HandedOut> {
    let thread = memory.current_thread();
    let paint = next_paint(&mut ctx.shared.borrow_mut(), 0, thread);
    let message = match paint {
        Some(hwnd) => GuestMessage { hwnd, message: WM_PAINT, wparam: 0, lparam: 0 },
        None => {
            let mut shared = ctx.shared.borrow_mut();
            let now = shared.ticks();
            let index = shared.gui.timers.iter().position(|t| t.due <= now && timer_for(&shared.gui, t, thread))?;
            let timer = shared.gui.timers[index];
            shared.gui.timers[index].due = now + timer.interval.max(10) as u64;
            drop(shared);
            // (A 64-bit program's id whole, #307.)
            crate::win32::x64::in_flight(ctx, timer.hwnd, WM_TIMER, timer.id, u64::from(timer.proc_va));
            GuestMessage { hwnd: timer.hwnd, message: WM_TIMER, wparam: timer.id as u32, lparam: timer.proc_va }
        }
    };
    if code.is_some_and(|code| crate::win32::inputhook::filter_message(ctx, memory, code, message)) {
        return Some(HandedOut::Filtered);
    }
    dispatch_message(ctx, memory, message);
    Some(HandedOut::Generated)
}

/// A key message posted to one of `thread`'s windows (WM_KEYDOWN,
/// WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP), taken from the queue: the
/// menu loop takes it as its input (#1664, run 51337067752: WM_KEYDOWN
/// VK_DOWN posted to the owner selects the popup's first item, VK_ESCAPE
/// closes it).
pub fn take_posted_key(ctx: &ApiContext, thread: u32) -> Option<GuestMessage> {
    let mut shared = ctx.shared.borrow_mut();
    let gui = &mut shared.gui;
    let position = gui.posted.iter().position(|m| m.hwnd != 0 && owned_by(gui, m.hwnd, thread) && (WM_KEYDOWN..=WM_SYSKEYUP).contains(&m.message) && m.message != WM_CHAR && m.message != 0x0103)?;
    gui.posted.remove(position)
}

/// The scripted input (`OTW_INPUT`), read on first use.
pub fn script(gui: &mut GuiState) -> &mut std::collections::VecDeque<String> {
    gui.script.get_or_insert_with(|| {
        let text = std::env::var("OTW_INPUT").unwrap_or_default();
        // (Its keys are the keyboard's as they are delivered, #2088.)
        if !text.trim().is_empty() {
            crate::win32::keystate::held::fed_by_script();
        }
        text.split(';').map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect()
    })
}

/// A host display is attached, or scripted input is still pending.
pub fn interactive(ctx: &ApiContext, memory: &dyn GuestMemory) -> bool {
    if memory.has_host() {
        return true;
    }
    // A program its parent lent the script to takes it up when it first
    // looks for input; a box or a dialog is that (#142: Firefox's stub
    // installer, whose message loop only peeks and waits alertably, put
    // up its failure box with the script still lent, waiting in the
    // kernel objects with nothing in it, and waited for it forever).
    crate::win32::spawn::reclaim_script(ctx);
    let shared = ctx.shared.borrow();
    let pending = match &shared.gui.script {
        Some(script) => !script.is_empty() || shared.gui.script_wait > 0 || shared.gui.script_until.is_some(),
        None => std::env::var_os("OTW_INPUT").is_some(),
    };
    // Lent to a program this one started, it comes back when that ends.
    // A helper is lent none, but what a process above it has left goes to
    // the helper's dialog once that is in front (#2939: Thunderbird's save
    // dialog, in a process of its own, was cancelled before it came up).
    pending || shared.gui.script_lent || !shared.gui.input.is_empty() || crate::win32::kobj::with(|k| k.script_above(shared.pid))
}

/// What a thread that waits for its messages does after a round of the
/// wait with nothing to do (`idle_round`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleRound {
    /// Waits on.
    Wait,
    /// Idle long enough: WM_QUIT is posted to it, and the wait ends.
    Quit,
    /// Idle long enough once more, after it took WM_QUIT twice without
    /// ending (a Qt window with unsaved changes refuses to close): the
    /// process ends, as GetMessage's and WaitMessage's idle exit do.
    End,
}

/// `OTW_IDLE_EXIT=n`: the headless runner ends a program whose message
/// loop sat idle `n` rounds (read once per process).
pub fn idle_limit(gui: &mut GuiState) -> Option<u32> {
    *gui.idle_limit.get_or_insert_with(|| std::env::var("OTW_IDLE_EXIT").ok().and_then(|v| v.parse::<u32>().ok()))
}

/// Whether the headless runner counts this process's idle rounds: it has
/// an input script (`OTW_INPUT`, whose `w n` waits n rounds) or an idle
/// exit (`OTW_IDLE_EXIT=n`). Its waiting threads then look every 10 ms,
/// as each round always was; any other process sleeps until it is woken
/// (#2251).
pub fn counts_rounds(ctx: &ApiContext, memory: &dyn GuestMemory) -> bool {
    if memory.has_host() {
        return false;
    }
    let mut shared = ctx.shared.borrow_mut();
    let gui = &mut shared.gui;
    idle_limit(gui).is_some() || gui.script_wait > 0 || gui.script_until.is_some() || gui.script_lent || gui.script.as_ref().is_some_and(|s| !s.is_empty()) || std::env::var_os("OTW_INPUT").is_some()
}

/// Whether a round of `thread`'s wait counts towards the headless idle
/// exit (`idle_round`) when nothing came during it: an endless wait for
/// messages only (no handles: a wait for an object waits for something),
/// by a thread of a 64-bit program with a window shown, nothing left of
/// the script, and nothing else of the program running meanwhile (the
/// caller looks at that). A 64-bit Qt program waits so in
/// MsgWaitForMultipleObjectsEx once idle, never in GetMessage, and ran on
/// after the script for good (#412). Programs without a window (Firefox's
/// background agent, helpers) and 32-bit ones, whose script is not fed
/// in that wait either, are not ended there.
pub fn idle_wait_counts(ctx: &ApiContext, memory: &dyn GuestMemory, thread: u32, endless: bool, handles: usize) -> bool {
    if !endless || handles != 0 || memory.has_host() || memory.is_worker() {
        return false;
    }
    {
        let shared = ctx.shared.borrow();
        if !shared.x64 || shared.helper || shared.gui.script_lent {
            return false;
        }
    }
    if interactive(ctx, memory) {
        ctx.shared.borrow_mut().gui.wait_idle_rounds = 0;
        return false;
    }
    let shared = ctx.shared.borrow();
    // A thread told WM_QUIT that hid its windows instead (qBittorrent
    // closes to the tray: Qt's quit asks its windows to close, and its
    // window hides and refuses, #1906) still waits for nothing: the next
    // Quit finds them hidden and ends it, the one after ends the process.
    shows_window(&shared.gui, thread) || (shared.gui.idle_exits > 0 && shared.gui.quit_thread == thread)
}

/// Whether `thread` has a top-level window shown.
fn shows_window(gui: &GuiState, thread: u32) -> bool {
    gui.windows.iter().any(|w| w.thread == thread && w.parent == 0 && w.visible)
}

/// One more idle round of `thread`'s wait for its messages (`limit`:
/// `idle_limit`). The rounds add up across waits until input comes
/// (`take_input`): the program's own timers end each wait now and then
/// (NotepadNext's caret, every 500 ms) without it doing anything for
/// anyone (#412).
pub fn idle_round(gui: &mut GuiState, thread: u32, limit: Option<u32>) -> IdleRound {
    let Some(limit) = limit else {
        return IdleRound::Wait;
    };
    gui.wait_idle_rounds += 1;
    if gui.wait_idle_rounds < limit {
        return IdleRound::Wait;
    }
    gui.wait_idle_rounds = 0;
    gui.idle_exits += 1;
    if gui.idle_exits >= 3 {
        return IdleRound::End;
    }
    // As PostQuitMessage(0) from the thread itself.
    gui.quit = true;
    gui.quit_thread = thread;
    gui.quit_code = 0;
    gui.arrived();
    IdleRound::Quit
}

/// Deliver all pending WM_PAINT messages synchronously.
pub fn flush_paints(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    for _ in 0..64 {
        let target = next_paint(&mut ctx.shared.borrow_mut(), 0, memory.current_thread());
        let Some(target) = target else {
            break;
        };
        dispatch_message(
            ctx,
            memory,
            GuestMessage {
                hwnd: target,
                message: WM_PAINT,
                wparam: 0,
                lparam: 0,
            },
        );
    }
}
