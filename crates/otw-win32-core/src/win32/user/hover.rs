//! The pointer entering and leaving windows: TrackMouseEvent, WM_MOUSELEAVE and WM_MOUSEHOVER.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub const WM_MOUSELEAVE: u32 = 0x02A3;
pub const WM_NCMOUSELEAVE: u32 = 0x02A2;
pub const WM_MOUSEHOVER: u32 = 0x02A1;
pub const WM_NCMOUSEHOVER: u32 = 0x02A0;
pub(super) const SPI_GETMOUSEHOVERWIDTH: u32 = 0x62;
const SPI_SETMOUSEHOVERWIDTH: u32 = 0x63;
const SPI_GETMOUSEHOVERHEIGHT: u32 = 0x64;
const SPI_SETMOUSEHOVERHEIGHT: u32 = 0x65;
const SPI_GETMOUSEHOVERTIME: u32 = 0x66;
pub(super) const SPI_SETMOUSEHOVERTIME: u32 = 0x67;

/// The hover rectangle and time (SPI_GETMOUSEHOVERWIDTH, HEIGHT, TIME;
/// Windows' 4 x 4 pixels and 400 ms until a program sets others): what
/// `TrackMouseEvent` TME_HOVER waits for. WinForms reads them
/// (SystemInformation.MouseHoverTime / MouseHoverSize) for its own hover
/// timers, and 0 there is an error (#757).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HoverSettings {
    pub width: u32,
    pub height: u32,
    pub time: u32,
}

impl Default for HoverSettings {
    fn default() -> Self {
        Self { width: 4, height: 4, time: 400 }
    }
}

/// SystemParametersInfo's hover actions: Some(answer) for one of them.
pub(super) fn hover_parameter(gui: &mut GuiState, memory: &mut dyn GuestMemory, action: u32, value: u32, data: u64) -> Option<u32> {
    use crate::win32::GuestMemoryAt;
    let settings = gui.ext.get_mut::<HoverSettings>();
    let field = match action {
        SPI_GETMOUSEHOVERWIDTH | SPI_SETMOUSEHOVERWIDTH => &mut settings.width,
        SPI_GETMOUSEHOVERHEIGHT | SPI_SETMOUSEHOVERHEIGHT => &mut settings.height,
        SPI_GETMOUSEHOVERTIME | SPI_SETMOUSEHOVERTIME => &mut settings.time,
        _ => return None,
    };
    if action & 1 != 0 {
        // SET: uiParam is the new value (a time below the minimum,
        // USER_TIMER_MINIMUM, is taken as it).
        *field = if action == SPI_SETMOUSEHOVERTIME { value.max(10) } else { value };
        return Some(1);
    }
    if data == 0 {
        return Some(0);
    }
    // (pvParam whole, #2375.)
    let _ = memory.write_u32_at(data, *field);
    Some(1)
}

fn post_leave(gui: &mut GuiState, hwnd: u32, nonclient: bool) {
    if std::env::var_os("OTW_TRACE_INPUT").is_some() {
        eprintln!("[input] mouse leaves {hwnd:#x} (non-client {nonclient})");
    }
    if gui.window(hwnd).is_some() {
        let message = if nonclient { WM_NCMOUSELEAVE } else { WM_MOUSELEAVE };
        gui.queue.push_back(GuestMessage { hwnd, message, wparam: 0, lparam: 0 });
    }
}

/// The pointer is over `target` (its client area or not): the window
/// `TrackMouseEvent` watches gets WM_MOUSELEAVE once the pointer is
/// elsewhere (WM_NCMOUSELEAVE for a watch of its non-client area, once the
/// pointer is off its frame), and the watch ends (themed buttons stop
/// showing the pointer over them; WinForms' MouseLeave). Hover tracking
/// of another window, or of the other area, ends too. `target` 0: the
/// pointer is over none of the program's windows.
pub fn mouse_left(gui: &mut GuiState, target: u32, client: bool) {
    let watched = gui.mouse_leave;
    if watched != 0 && !(watched == target && client) {
        gui.mouse_leave = 0;
        post_leave(gui, watched, false);
    }
    let watched = gui.mouse_leave_nc;
    if watched != 0 && !(watched == target && !client) {
        gui.mouse_leave_nc = 0;
        post_leave(gui, watched, true);
    }
    if gui.mouse_hover.is_some_and(|h| h.hwnd != target || h.nonclient == client) {
        gui.mouse_hover = None;
    }
}

/// The pointer moved to (`x`, `y`) over `target`, hit-test code `hit`
/// (`route_input`): the watches it left end ([`mouse_left`]), and a hover
/// that is still tracked starts again once the pointer leaves its hover
/// rectangle.
pub(super) fn pointer_moved(gui: &mut GuiState, target: u32, hit: i32, x: i32, y: i32, now: u64) {
    mouse_left(gui, target, hit == HTCLIENT);
    gui.pointer_over = Some((target, hit));
    let settings = *gui.ext.get::<HoverSettings>();
    let slack = ((settings.width / 2) as i32, (settings.height / 2) as i32);
    if let Some(hover) = &mut gui.mouse_hover {
        hover.hit = hit;
        if (x - hover.at.0).abs() > slack.0 || (y - hover.at.1).abs() > slack.1 {
            hover.at = (x, y);
            hover.due = now + u64::from(hover.time);
        }
    }
}

/// The pointer left all of this program's windows: it is over the
/// shell's (the taskbar, the desktop) or another program's now (#699).
/// Every watch ends with its WM_MOUSELEAVE or WM_NCMOUSELEAVE, as on
/// Windows, whatever is under the pointer; moves not yet routed are
/// dropped (they would bring the watch back). Whether a message was
/// posted (the program is to be woken).
pub fn pointer_left_program(gui: &mut GuiState) -> bool {
    gui.input.retain(|e| !matches!(e, RawInput::Move { .. }));
    pointer_gone(gui)
}

/// The pointer is over none of the program's windows: every watch ends.
pub(super) fn pointer_gone(gui: &mut GuiState) -> bool {
    gui.pointer_over = Some((0, 0));
    let before = gui.queue.len();
    mouse_left(gui, 0, false);
    gui.queue.len() != before
}

/// Window `hwnd` was hidden or minimized: with the pointer no longer over
/// it, a watch of it or of one of its children ends (Windows: once the
/// window is not under the pointer, WM_MOUSELEAVE, #699).
pub(super) fn window_left_pointer(gui: &mut GuiState, hwnd: u32) {
    let gone = |w: u32| w != 0 && (w == hwnd || is_descendant(gui, w, hwnd));
    let (client, nonclient) = (gone(gui.mouse_leave), gone(gui.mouse_leave_nc));
    let hover = gui.mouse_hover.is_some_and(|h| gone(h.hwnd));
    let pointer = gui.pointer_over.is_some_and(|(w, _)| gone(w));
    if client {
        let watched = std::mem::take(&mut gui.mouse_leave);
        post_leave(gui, watched, false);
    }
    if nonclient {
        let watched = std::mem::take(&mut gui.mouse_leave_nc);
        post_leave(gui, watched, true);
    }
    if hover {
        gui.mouse_hover = None;
    }
    if pointer {
        gui.pointer_over = Some((0, 0));
    }
}

/// The hover message of a tracked hover that is due, for `thread`: once,
/// and the hover tracking ends.
pub(super) fn take_hover(gui: &mut GuiState, now: u64, thread: u32, filter: MessageFilter, remove: bool) -> Option<GuestMessage> {
    let hover = gui.mouse_hover.filter(|h| h.due <= now && owned_by(gui, h.hwnd, thread))?;
    if gui.window(hover.hwnd).is_none() {
        gui.mouse_hover = None;
        return None;
    }
    let message = hover_message(gui, hover);
    if !matches_filter(&message, filter.hwnd, filter.min, filter.max, gui) {
        return None;
    }
    if remove {
        gui.mouse_hover = None;
    }
    Some(message)
}

fn hover_message(gui: &GuiState, hover: crate::win32::MouseHover) -> GuestMessage {
    if hover.nonclient {
        GuestMessage { hwnd: hover.hwnd, message: WM_NCMOUSEHOVER, wparam: hover.hit as u32, lparam: make_long(hover.at.0, hover.at.1) }
    } else {
        let (x, y) = rtl::screen_to_client(gui, hover.hwnd, hover.at.0, hover.at.1);
        GuestMessage { hwnd: hover.hwnd, message: WM_MOUSEHOVER, wparam: key_flags(gui), lparam: make_long(x, y) }
    }
}

pub(super) fn hover_for(gui: &GuiState, thread: u32) -> Option<u64> {
    gui.mouse_hover.filter(|h| owned_by(gui, h.hwnd, thread)).map(|h| h.due)
}

/// [`hover_for`], for a GetMessage call with this filter.
pub(super) fn hover_for_filter(gui: &GuiState, thread: u32, filter: MessageFilter) -> Option<u64> {
    let hover = gui.mouse_hover.filter(|h| owned_by(gui, h.hwnd, thread) && gui.window(h.hwnd).is_some())?;
    matches_filter(&hover_message(gui, hover), filter.hwnd, filter.min, filter.max, gui).then_some(hover.due)
}

/// TrackMouseEvent(&TRACKMOUSEEVENT { cbSize, dwFlags, hwndTrack,
/// dwHoverTime }): TME_LEAVE watches the window's client area
/// (WM_MOUSELEAVE, see [`mouse_left`]), with TME_NONCLIENT its non-client
/// area (WM_NCMOUSELEAVE); TME_HOVER asks for WM_MOUSEHOVER (or
/// WM_NCMOUSEHOVER) once the pointer rests on it; TME_CANCEL stops, and
/// TME_QUERY says what is watched. A leave watch asked for a window the
/// pointer is not over (any more) gets its message at once, as on
/// Windows. The window handle is at 8 in both the 32- and 64-bit
/// structure; the hover time after it (12, or 16 in the 64-bit one).
/// (The structure at its whole address: a 64-bit program's may be above
/// 4 GiB, #2080.)
pub fn track_mouse_event(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64) -> u32 {
    use crate::win32::GuestMemoryAt;
    const TME_HOVER: u32 = 1;
    const TME_LEAVE: u32 = 2;
    const TME_NONCLIENT: u32 = 0x10;
    const TME_QUERY: u32 = 0x4000_0000;
    const TME_CANCEL: u32 = 0x8000_0000;
    let Some(flags) = memory.read_u32_at(va + 4) else { return 0 };
    let size = memory.read_u32_at(va).unwrap_or(16);
    let time_at = if size >= 24 { 16 } else { 12 };
    let hwnd = memory.read_u32_at(va + 8).unwrap_or(0);
    if std::env::var_os("OTW_TRACE_INPUT").is_some() {
        eprintln!("[input] TrackMouseEvent {flags:#x} {hwnd:#x}");
    }
    let mut shared = ctx.shared.borrow_mut();
    let shared = &mut *shared;
    let now = shared.ticks();
    let gui = &mut shared.gui;
    let nonclient = flags & TME_NONCLIENT != 0;
    if flags & TME_QUERY != 0 {
        let (watched, mut found) = match (gui.mouse_leave, gui.mouse_leave_nc) {
            (0, 0) => (0, 0),
            (0, nc) => (nc, TME_LEAVE | TME_NONCLIENT),
            (client, _) => (client, TME_LEAVE),
        };
        let mut hover_time = 0;
        let watched = match gui.mouse_hover {
            Some(h) if watched == 0 || watched == h.hwnd => {
                found |= TME_HOVER | if h.nonclient { TME_NONCLIENT } else { 0 };
                hover_time = h.time;
                h.hwnd
            }
            _ => watched,
        };
        let _ = memory.write_u32_at(va + 4, found);
        let _ = memory.write_u32_at(va + 8, watched);
        if size >= 24 {
            let _ = memory.write_u32_at(va + 12, 0);
        }
        let _ = memory.write_u32_at(va + time_at, hover_time);
        return 1;
    }
    if flags & TME_CANCEL != 0 {
        if flags & TME_LEAVE != 0 {
            let watch = if nonclient { &mut gui.mouse_leave_nc } else { &mut gui.mouse_leave };
            if *watch == hwnd {
                *watch = 0;
            }
        }
        if flags & TME_HOVER != 0 && gui.mouse_hover.is_some_and(|h| h.hwnd == hwnd) {
            gui.mouse_hover = None;
        }
        return 1;
    }
    if flags & (TME_LEAVE | TME_HOVER) != 0 && gui.window(hwnd).is_none() {
        shared.last_error = 1400; // ERROR_INVALID_WINDOW_HANDLE
        return 0;
    }
    // Whether the pointer is over the area asked for (unknown before the
    // program saw the pointer at all: taken as over).
    let over = gui.pointer_over.is_none_or(|(w, hit)| w == hwnd && (hit == HTCLIENT) != nonclient);
    if flags & TME_LEAVE != 0 {
        if over {
            if nonclient {
                gui.mouse_leave_nc = hwnd;
            } else {
                gui.mouse_leave = hwnd;
            }
        } else {
            // The pointer is elsewhere (it left before the program asked,
            // #699): the leave comes at once.
            if nonclient && gui.mouse_leave_nc == hwnd {
                gui.mouse_leave_nc = 0;
            } else if !nonclient && gui.mouse_leave == hwnd {
                gui.mouse_leave = 0;
            }
            post_leave(gui, hwnd, nonclient);
        }
    }
    if flags & TME_HOVER != 0 && over {
        // HOVER_DEFAULT (and 0, as Wine has it): the system's hover time.
        let asked = memory.read_u32_at(va + time_at).unwrap_or(u32::MAX);
        let time = if asked == u32::MAX || asked == 0 { gui.ext.get::<HoverSettings>().time } else { asked };
        let hit = gui.pointer_over.map_or(if nonclient { 2 } else { HTCLIENT }, |(_, hit)| hit);
        gui.mouse_hover = Some(crate::win32::MouseHover { hwnd, nonclient, time, at: gui.cursor, hit, due: now + u64::from(time) });
    }
    1
}
