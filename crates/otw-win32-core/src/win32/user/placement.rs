//! SetWindowPlacement (#3020): the normal place and the show state of a
//! window in one call, as `place3020.c` measured it on Windows Server 2025
//! and 2022 (the table in `placement_tests.rs`).
//!
//! The rectangle is the window's normal place and nothing else: a window
//! that is maximized, or becomes so, is at its maximized place, and at the
//! rectangle once it is restored. Qt shows a window maximized and then
//! sets its placement, to say where it goes back to; OTW moved the
//! maximized window there (Audacity 4, twelve pixels off the left edge).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::GuestMemoryAt;

/// WPF_RESTORETOMAXIMIZED: a minimized window goes back to maximized.
const RESTORE_TO_MAXIMIZED: u32 = 2;
/// SWP_NOZORDER | SWP_NOACTIVATE.
const PLACE: u32 = 0x4 | 0x10;

/// What the call makes of a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Becomes {
    /// At its normal place.
    Normal,
    /// Maximized: SW_SHOWMAXIMIZED, or maximized already and shown (or
    /// hidden) as it is.
    Maximized,
    /// Minimized, by a command that says so or as it was: the flags say
    /// whether it goes back to maximized.
    Minimized { to_max: bool },
}

fn becomes(maximized: bool, minimized: bool, show: u32, flags: u32) -> Becomes {
    let as_it_is = matches!(show, 0 | 5 | 8);
    match show {
        3 => Becomes::Maximized,
        2 | 6 | 7 | 11 => Becomes::Minimized { to_max: flags & RESTORE_TO_MAXIMIZED != 0 },
        _ if as_it_is && minimized => Becomes::Minimized { to_max: flags & RESTORE_TO_MAXIMIZED != 0 },
        _ if as_it_is && maximized => Becomes::Maximized,
        _ => Becomes::Normal,
    }
}

/// The rectangle asked for, kept on the work area: one that would be off
/// the screen keeps the current position.
fn on_screen(gui: &GuiState, rect: Rect, current: Rect) -> Rect {
    let (sw, sh) = gui.screen;
    let work = work_area(gui);
    let sane_size = rect.width() > 0 && rect.height() > 0 && rect.width() <= 4 * sw && rect.height() <= 4 * sh;
    let (width, height) = if sane_size { (rect.width().min(sw), rect.height().min(work.height())) } else { (current.width(), current.height()) };
    let visible = rect.intersect(&work).width() >= 32 && rect.intersect(&work).height() >= 16;
    let (x, y) = if visible && sane_size { (rect.left, rect.top) } else { (current.left, current.top) };
    let x = x.clamp(work.left, (work.right - width).max(work.left));
    let y = y.clamp(work.top, (work.bottom - height).max(work.top));
    Rect::sized(x, y, width, height)
}

/// Whether a top-level window of `style`, maximized as large as the
/// screen, fills the work area and leaves the taskbar free: one that is
/// not WS_POPUP (#954), and a WS_POPUP one with a caption, a sizing frame
/// and a maximize box, as Qt's frameless windows have (#3020).
pub(super) fn fits_work_area(style: u32) -> bool {
    const WHOLE: u32 = WS_CAPTION | WS_THICKFRAME | WS_MAXIMIZEBOX;
    style & WS_CHILD == 0 && (style & WS_POPUP == 0 || style & WHOLE == WHOLE)
}

/// Where a maximized window (or one minimized from there) goes back to.
pub(super) fn set_restore_rect(window: &mut GuestWindow, rect: Rect) {
    window.props.retain(|(name, _)| name != "OTW_RESTORE" && name != "OTW_RESTORE_SIZE");
    let pair = |high: i32, low: i32| ((high as u32 & 0xFFFF) << 16) | (low as u32 & 0xFFFF);
    window.props.push(("OTW_RESTORE".into(), pair(rect.left, rect.top)));
    window.props.push(("OTW_RESTORE_SIZE".into(), pair(rect.width(), rect.height())));
}

/// SetWindowPlacement(window, &WINDOWPLACEMENT).
pub(super) fn set_window_placement(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, placement: u64) -> u32 {
    let flags = memory.read_u32_at(placement + 4).unwrap_or(0);
    let show = memory.read_u32_at(placement + 8).unwrap_or(1);
    let asked = gdi::read_rect_at(memory, placement + 28).unwrap_or_default();
    let found = {
        let shared = ctx.shared.borrow();
        shared.gui.window(hwnd).map(|w| {
            let current = restore_rect(w).filter(|_| w.maximized).unwrap_or(Rect::sized(w.x, w.y, w.width, w.height));
            (w.maximized, w.minimized, !w.visible, on_screen(&shared.gui, asked, current))
        })
    };
    let Some((maximized, minimized, hidden, rect)) = found else { return 1 };
    let place = |memory: &mut dyn GuestMemory| {
        set_window_pos(ctx, memory, hwnd, 0, rect.left, rect.top, rect.width(), rect.height(), PLACE);
    };
    let goes_back_there = || {
        if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
            set_restore_rect(window, rect);
        }
    };
    match becomes(maximized, minimized, show, flags) {
        Becomes::Maximized => {
            if maximized {
                goes_back_there();
            } else {
                place(memory);
            }
            // (Minimized from maximized: SW_RESTORE maximizes it again.)
            show_window(ctx, memory, hwnd, if maximized && minimized { 9 } else { show });
        }
        Becomes::Minimized { to_max } => {
            match (maximized, to_max) {
                (true, true) => goes_back_there(),
                (false, true) => {
                    place(memory);
                    show_window(ctx, memory, hwnd, 3);
                }
                (true, false) => {
                    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                        window.maximized = false;
                    }
                    place(memory);
                }
                (false, false) => place(memory),
            }
            // (Minimized already and only shown or hidden, but made
            // maximized just now for its way back: minimized again.)
            if !to_max || maximized || !matches!(show, 0 | 5 | 8) {
                show_window(ctx, memory, hwnd, show);
            } else {
                show_window(ctx, memory, hwnd, 7);
                if show == 0 {
                    show_window(ctx, memory, hwnd, 0);
                }
            }
        }
        Becomes::Normal if maximized => {
            goes_back_there();
            show_window(ctx, memory, hwnd, 1);
        }
        Becomes::Normal => {
            if placement_shows_first(hidden, show) {
                show_window(ctx, memory, hwnd, show);
            }
            place(memory);
            if show != 0 || ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.visible) {
                show_window(ctx, memory, hwnd, show);
            }
        }
    }
    1
}
