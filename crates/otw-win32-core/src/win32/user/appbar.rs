//! SHAppBarMessage: app bars, the windows a program docks to an edge of
//! the screen (toolbars, launchers), reserving it out of the work area
//! (#1540). As measured on Windows Server 2022 and 2025
//! (`scripts/windows-oracle/spi1590.c` round `appbar`, run 51343604689,
//! kept as `testdata/spi1590-windows.txt`):
//!
//! - ABM_NEW registers the window (TRUE; FALSE for one registered
//!   already; cbSize is not looked at; no window: TRUE, nothing kept).
//!   ABM_REMOVE, ABM_ACTIVATE and ABM_WINDOWPOSCHANGED answer TRUE, as do
//!   ABM_QUERYPOS and ABM_SETPOS of a window not registered, which change
//!   nothing.
//! - ABM_QUERYPOS moves the side of rc facing each bar there was before
//!   the window's (the taskbar first): below one at the top, above one at
//!   the bottom, right of one at the left, left of one at the right. The
//!   other sides stay, the rectangle upside down if it must; an edge
//!   past ABE_BOTTOM moves nothing.
//! - ABM_SETPOS moves rc so and reserves it: the work area is the screen
//!   less the taskbar and every bar placed, whatever SPI_SETWORKAREA set
//!   before. The other bars get their callback message with
//!   ABN_POSCHANGED, every maximised window is fitted to the new work
//!   area, and every top-level window gets WM_SETTINGCHANGE with wParam
//!   SPI_SETWORKAREA and lParam NULL. ABM_REMOVE gives the bar's room back
//!   the same way. (Server 2025 sends ABN_POSCHANGED to every bar, twice:
//!   OTW does as Server 2022.)
//! - ABM_GETTASKBARPOS: ABE_BOTTOM and OTW's taskbar; ABM_GETSTATE 0
//!   (neither auto-hidden nor always on top); ABM_GETAUTOHIDEBAR NULL.
//!
//! The bars are the session's, kept with the work area (`KeptParameters`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

#[cfg(test)]
#[path = "appbar_tests.rs"]
mod tests;

const ABM_NEW: u32 = 0;
const ABM_REMOVE: u32 = 1;
const ABM_QUERYPOS: u32 = 2;
const ABM_SETPOS: u32 = 3;
const ABM_GETSTATE: u32 = 4;
const ABM_GETTASKBARPOS: u32 = 5;
const ABM_ACTIVATE: u32 = 6;
const ABM_GETAUTOHIDEBAR: u32 = 7;
const ABM_WINDOWPOSCHANGED: u32 = 9;
const ABE_LEFT: u32 = 0;
const ABE_TOP: u32 = 1;
const ABE_RIGHT: u32 = 2;
const ABE_BOTTOM: u32 = 3;
/// The callback's wParam when a bar moved or went.
const ABN_POSCHANGED: u32 = 1;
const SPI_SETWORKAREA: u32 = 0x2F;
const WM_SETTINGCHANGE: u32 = 0x001A;

/// An app bar: its window and process, its callback message, and the
/// edge and rectangle ABM_SETPOS gave it (None: not placed yet).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppBar {
    pub hwnd: u32,
    pub pid: u32,
    pub callback: u32,
    pub edge: u32,
    pub rect: Option<Rect>,
}

/// OTW's taskbar: the screen's bottom `TASKBAR_HEIGHT`, an app bar at
/// the bottom before every other.
pub fn taskbar_rect(screen: (i32, i32)) -> Rect {
    Rect::new(0, screen.1 - taskbar_height(), screen.0, screen.1)
}

/// `rect`'s side facing a bar at `edge` occupying `bar` moved off it.
fn kept_off(mut rect: Rect, edge: u32, bar: Rect) -> Rect {
    match edge {
        ABE_TOP => rect.top = rect.top.max(bar.bottom),
        ABE_BOTTOM => rect.bottom = rect.bottom.min(bar.top),
        ABE_LEFT => rect.left = rect.left.max(bar.right),
        ABE_RIGHT => rect.right = rect.right.min(bar.left),
        _ => {}
    }
    rect
}

/// ABM_QUERYPOS: `rect` asked for at `edge` by the bar at `index` of
/// `bars`, kept off the taskbar and the bars placed before it.
pub fn query_pos(bars: &[AppBar], index: usize, edge: u32, rect: Rect, screen: (i32, i32)) -> Rect {
    if edge > ABE_BOTTOM {
        return rect;
    }
    let before = bars[..index].iter().filter_map(|bar| bar.rect.map(|r| (bar.edge, r)));
    core::iter::once((ABE_BOTTOM, taskbar_rect(screen))).chain(before).fold(rect, |rect, (edge, bar)| kept_off(rect, edge, bar))
}

/// The work area the bars leave: the screen less the taskbar and each
/// bar placed. None: no bar placed (the screen less the taskbar).
pub fn bars_work_area(bars: &[AppBar], screen: (i32, i32)) -> Option<Rect> {
    if bars.iter().all(|bar| bar.rect.is_none()) {
        return None;
    }
    let full = kept_off(Rect::new(0, 0, screen.0, screen.1), ABE_BOTTOM, taskbar_rect(screen));
    Some(bars.iter().filter_map(|bar| bar.rect.map(|r| (bar.edge, r))).fold(full, |work, (edge, bar)| kept_off(work, edge, bar)))
}

/// APPBARDATA's fields' offsets (hWnd, uCallbackMessage, uEdge, rc) in a
/// 32-bit and a 64-bit process.
fn offsets(ctx: &ApiContext) -> (u64, u64, u64, u64) {
    if crate::win32::ptr_size(ctx) == 8 {
        (8, 16, 20, 24)
    } else {
        (4, 8, 12, 16)
    }
}

/// SHAppBarMessage(dwMessage, pData), APPBARDATA at its whole address (a
/// 64-bit program's may be above 4 GiB, #2028).
pub fn sh_app_bar_message(ctx: &ApiContext, memory: &mut dyn GuestMemory, message: u32, data: u64) -> u32 {
    use crate::win32::gdi::{read_rect_at, write_rect_at};
    use crate::win32::GuestMemoryAt;
    follow_session(ctx);
    if data == 0 {
        return 0;
    }
    let (at_hwnd, at_callback, at_edge, at_rect) = offsets(ctx);
    let hwnd = memory.read_u32_at(data + at_hwnd).unwrap_or(0);
    let edge = memory.read_u32_at(data + at_edge).unwrap_or(0);
    let (bars, screen, me) = {
        let shared = ctx.shared.borrow();
        let bars = shared.gui.ext.find::<KeptParameters>().map(|kept| kept.app_bars.clone()).unwrap_or_default();
        (bars, shared.gui.screen, shared.pid)
    };
    let index = bars.iter().position(|bar| bar.hwnd == hwnd && hwnd != 0);
    match message {
        ABM_NEW => {
            if index.is_some() {
                return 0;
            }
            if hwnd != 0 {
                let callback = memory.read_u32_at(data + at_callback).unwrap_or(0);
                keep(ctx, |kept| kept.app_bars.push(AppBar { hwnd, pid: me, callback, edge: 0, rect: None }));
            }
            1
        }
        ABM_QUERYPOS | ABM_SETPOS => {
            let (Some(index), Some(asked)) = (index, read_rect_at(memory, data + at_rect)) else { return 1 };
            let rect = query_pos(&bars, index, edge, asked, screen);
            let _ = write_rect_at(memory, data + at_rect, rect);
            if message == ABM_SETPOS && edge <= ABE_BOTTOM {
                bars_changed(ctx, memory, hwnd, |bars| {
                    bars[index].edge = edge;
                    bars[index].rect = Some(rect);
                });
            }
            1
        }
        ABM_REMOVE => {
            if let Some(index) = index {
                bars_changed(ctx, memory, hwnd, |bars| {
                    bars.remove(index);
                });
            }
            1
        }
        ABM_GETTASKBARPOS => {
            let _ = memory.write_u32_at(data + at_edge, ABE_BOTTOM);
            let _ = write_rect_at(memory, data + at_rect, taskbar_rect(screen));
            1
        }
        ABM_GETSTATE | ABM_GETAUTOHIDEBAR => 0,
        ABM_ACTIVATE | ABM_WINDOWPOSCHANGED => 1,
        _ => 0,
    }
}

/// The session's bars changed by `change` (`moved`'s, which is not told):
/// the work area they leave kept, then the other bars told
/// (ABN_POSCHANGED), this process's maximised windows fitted to the work
/// area (another process's when it next looks for messages,
/// `refit_if_told`) and every top-level window sent WM_SETTINGCHANGE
/// (SPI_SETWORKAREA, NULL).
fn bars_changed(ctx: &ApiContext, memory: &mut dyn GuestMemory, moved: u32, change: impl FnOnce(&mut Vec<AppBar>)) {
    let screen = ctx.shared.borrow().gui.screen;
    let mut placed_before = true;
    keep(ctx, |kept| {
        placed_before = kept.app_bars.iter().any(|bar| bar.hwnd == moved && bar.rect.is_some());
        change(&mut kept.app_bars);
        kept.work_area = bars_work_area(&kept.app_bars, screen);
        kept.bars_moved += 1;
    });
    let bars = ctx.shared.borrow().gui.ext.find::<KeptParameters>().map(|kept| kept.app_bars.clone()).unwrap_or_default();
    // (A bar that goes before it was placed moves nobody; not measured.)
    if !placed_before && bars.iter().all(|bar| bar.hwnd != moved) {
        return;
    }
    let me = ctx.shared.borrow().pid;
    for bar in bars.iter().filter(|bar| bar.hwnd != moved) {
        notify_one(ctx, memory, me, bar.pid, [bar.hwnd, bar.callback, ABN_POSCHANGED, 0]);
    }
    fit_maximized_to_work_area(ctx, memory);
    let me = ctx.shared.borrow().pid;
    let others = crate::win32::xmsg::broadcast_reach(me);
    #[cfg(all(not(test), feature = "testing"))]
    let others = if crate::unit_tests() { Vec::new() } else { others };
    for (hwnd, pid) in others {
        notify_one(ctx, memory, me, pid, [hwnd, WM_SETTINGCHANGE, SPI_SETWORKAREA, 0]);
    }
    let own = broadcast_windows(&ctx.shared.borrow().gui, false);
    for hwnd in own {
        notify_one(ctx, memory, me, me, [hwnd, WM_SETTINGCHANGE, SPI_SETWORKAREA, 0]);
    }
}

/// `one` (hwnd, message, wParam, lParam without data) sent as
/// SendNotifyMessage sends it: to a window of process `pid`.
fn notify_one(ctx: &ApiContext, memory: &mut dyn GuestMemory, me: u32, pid: u32, one: [u32; 4]) {
    use crate::win32::xmsg;
    if pid != me {
        let [hwnd, message, wparam, lparam] = one;
        xmsg::deliver_to(pid, xmsg::Message { id: 0, from: me, thread: 0, hwnd, message, wparam, lparam, high: (0, 0), wide: true, kind: xmsg::Kind::Notify, data: None });
        return;
    }
    if !is_window(ctx, one[0]) {
        return;
    }
    if !notify_across_threads(ctx, memory, true, &one) {
        send_to_own(ctx, memory, true, one, (u64::from(one[2]), u64::from(one[3])));
    }
}

/// This process's maximised windows placed again on the work area, as a
/// display change places them.
pub(super) fn fit_maximized_to_work_area(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let maximized: Vec<(u32, i32)> = ctx.shared.borrow().gui.windows.iter().filter(|w| w.parent == 0 && w.style & WS_CHILD == 0 && w.maximized && !w.minimized).map(|w| (w.hwnd, w.metrics.frame_width(w.style, 0))).collect();
    let work = work_area(&ctx.shared.borrow().gui);
    for (hwnd, frame) in maximized {
        set_window_pos(ctx, memory, hwnd, 0, work.left - frame, work.top - frame, work.width() + 2 * frame, work.height() + 2 * frame, 0x0004 | 0x0010);
    }
}
