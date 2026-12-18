//! GetScrollBarInfo (#844), and where Windows puts a scroll bar's thumb.
//!
//! Measured on Windows Server 2022 and 2025 (the windows-oracle's
//! MIRROR guest, run 50324295889), whose bars are 17 thick:
//!
//! * a window's standard bar (OBJID_HSCROLL, OBJID_VSCROLL) or a scroll
//!   bar control (OBJID_CLIENT): 1, rcScrollBar its rectangle on the
//!   screen, dxyLineButton an arrow's length (the thickness, or half the
//!   bar's length when that is less), xyThumbTop and xyThumbBottom the
//!   thumb along the bar from its start — a mirrored window's horizontal
//!   bar's from its right end, the same numbers;
//! * a bar the window does not have (a control's OBJID_VSCROLL too): 1,
//!   everything 0 but rgstate[0], STATE_SYSTEM_INVISIBLE;
//! * OBJID_CLIENT of a window that is no scroll bar: 0, nothing written.
//!
//! rgstate[2], the part before the thumb, is STATE_SYSTEM_INVISIBLE with
//! the thumb at the start (so, it is taken, rgstate[4] with it at the
//! end).

use super::{rtl, window_screen_origin, GuestWindow, SCROLL_SIZE, WS_HSCROLL, WS_VSCROLL};
use crate::win32::{ApiContext, GuestMemory};

const OBJID_CLIENT: u32 = 0xFFFF_FFFC;
const OBJID_VSCROLL: u32 = 0xFFFF_FFFB;
const OBJID_HSCROLL: u32 = 0xFFFF_FFFA;
const STATE_SYSTEM_INVISIBLE: u32 = 0x8000;
/// The least a thumb with a page is long.
const THUMB_LEAST: i32 = 8;

/// a * b / c rounded to the nearest, as MulDiv.
fn mul_div(a: i32, b: i32, c: i32) -> i32 {
    if c == 0 {
        return 0;
    }
    let (n, c) = (a as i64 * b as i64, c as i64);
    (if (n < 0) != (c < 0) { (n - c / 2) / c } else { (n + c / 2) / c }) as i32
}

/// A bar's thumb along it, from and to: the bar `length` long and
/// `thickness` thick. With a page the thumb is the page's share of the
/// track (at least 8), without one it is as long as the bar is thick;
/// it stands the position's share of the way along what is left, each
/// rounded to the nearest. (Windows says so of a bar too short for a
/// thumb as well: 16..24 of one 40 long, 11..19 of one 30 long.)
pub fn thumb(length: i32, thickness: i32, min: i32, max: i32, pos: i32, page: u32) -> (i32, i32) {
    let arrow = thickness.min(length / 2);
    let track = length - 2 * arrow;
    let page = page.min(i32::MAX as u32) as i32;
    let size = if page == 0 { thickness } else { mul_div(track, page, max - min + 1).max(THUMB_LEAST) };
    let size = if track >= THUMB_LEAST { size.min(track) } else { size };
    let span = (max - min - (page.max(1) - 1)).max(1);
    let offset = mul_div(track - size, (pos - min).clamp(0, span), span);
    (arrow + offset, arrow + offset + size)
}

/// What GetScrollBarInfo says of one bar.
#[derive(Debug, PartialEq, Eq, Clone, Copy, Default)]
pub struct BarInfo {
    /// On the screen: left, top, right, bottom.
    pub rect: (i32, i32, i32, i32),
    pub line_button: i32,
    pub thumb: (i32, i32),
    pub states: [u32; 6],
}

/// `window`'s bar `object` (an OBJID), the window's corner at `origin`
/// on the screen; none where GetScrollBarInfo fails.
pub fn bar_info(window: &GuestWindow, origin: (i32, i32), object: u32) -> Option<BarInfo> {
    let control = window.class.eq_ignore_ascii_case("ScrollBar");
    let absent = BarInfo { states: [STATE_SYSTEM_INVISIBLE, 0, 0, 0, 0, 0], ..BarInfo::default() };
    let (rect, vertical, scroll) = match object {
        OBJID_CLIENT if control => ((0, 0, window.width, window.height), window.style & 1 != 0, window.scroll[0]),
        OBJID_CLIENT => return None,
        OBJID_HSCROLL | OBJID_VSCROLL => {
            let vertical = object == OBJID_VSCROLL;
            if window.style & if vertical { WS_VSCROLL } else { WS_HSCROLL } == 0 {
                return Some(absent);
            }
            let (v, h, _) = rtl::scroll_bar_rects(window, window.style);
            let Some(r) = (if vertical { v } else { h }) else { return Some(absent) };
            ((r.left, r.top, r.right, r.bottom), vertical, window.scroll[usize::from(vertical)])
        }
        _ => return None,
    };
    let length = if vertical { rect.3 - rect.1 } else { rect.2 - rect.0 };
    let (min, max, pos, page) = scroll;
    let line_button = SCROLL_SIZE.min(length / 2);
    let thumb = thumb(length, SCROLL_SIZE, min, max, pos, page);
    let mut states = [0; 6];
    // (Of a bar with room for a thumb: one 40 or 30 long says 0.)
    let room = length - 2 * line_button > THUMB_LEAST;
    if room && thumb.0 == line_button {
        states[2] = STATE_SYSTEM_INVISIBLE;
    }
    if room && thumb.1 == length - line_button {
        states[4] = STATE_SYSTEM_INVISIBLE;
    }
    Some(BarInfo { rect: (rect.0 + origin.0, rect.1 + origin.1, rect.2 + origin.0, rect.3 + origin.1), line_button, thumb, states })
}

/// GetScrollBarInfo(hwnd, object, SCROLLBARINFO*): 60 bytes in both
/// layouts (cbSize, rcScrollBar, dxyLineButton, xyThumbTop,
/// xyThumbBottom, reserved, rgstate[6]).
pub fn get_scroll_bar_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, object: u32, info_va: u32) -> u32 {
    let info = {
        let shared = ctx.shared.borrow();
        shared.gui.window(hwnd).and_then(|w| bar_info(w, window_screen_origin(&shared.gui, hwnd), object))
    };
    let Some(info) = info else { return 0 };
    if info_va == 0 {
        return 0;
    }
    let words = [info.rect.0, info.rect.1, info.rect.2, info.rect.3, info.line_button, info.thumb.0, info.thumb.1, 0];
    for (i, word) in words.iter().enumerate() {
        let _ = memory.write_u32(info_va + 4 + 4 * i as u32, *word as u32);
    }
    for (i, state) in info.states.iter().enumerate() {
        let _ = memory.write_u32(info_va + 36 + 4 * i as u32, *state);
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Windows' numbers (bars 17 thick; run 50324295889).
    #[test]
    fn the_thumb_is_where_windows_puts_it() {
        // A child's horizontal bar 133 long, 0..100, page 10.
        assert_eq!(thumb(133, 17, 0, 100, 0, 10), (17, 27));
        assert_eq!(thumb(133, 17, 0, 100, 45, 10), (61, 71));
        // Its vertical bar 83 long: the thumb the least, 8.
        assert_eq!(thumb(83, 17, 0, 100, 0, 10), (17, 25));
        assert_eq!(thumb(83, 17, 0, 100, 45, 10), (37, 45));
        // No page: as long as the bar is thick.
        assert_eq!(thumb(133, 17, 0, 1000, 500, 0), (58, 75));
        // A page of 600 of 0..1000, at 100; and the bar 150 long.
        assert_eq!(thumb(133, 17, 0, 1000, 100, 600), (27, 86));
        assert_eq!(thumb(150, 17, 0, 1000, 100, 600), (28, 98));
        // A scroll bar control 100 long.
        assert_eq!(thumb(100, 17, 0, 100, 45, 10), (46, 54));
        // Bars too short for a thumb: 40 and 30 long.
        assert_eq!(thumb(40, 17, 0, 100, 45, 10), (16, 24));
        assert_eq!(thumb(30, 17, 0, 100, 45, 10), (11, 19));
    }

    fn window(class: &str, style: u32) -> GuestWindow {
        GuestWindow { hwnd: 0x10, class: class.into(), width: 150, height: 100, style, scroll: [(0, 100, 0, 10); 2], ..Default::default() }
    }

    #[test]
    fn a_windows_bars_are_told_on_the_screen() {
        let w = window("MirrorCtl", super::super::WS_CHILD | WS_HSCROLL | WS_VSCROLL);
        let h = bar_info(&w, (110, 140), OBJID_HSCROLL).unwrap();
        assert_eq!(h.rect, (110, 140 + 100 - SCROLL_SIZE, 110 + 150 - SCROLL_SIZE, 240), "left of the vertical bar, on the screen");
        assert_eq!(h.line_button, SCROLL_SIZE);
        assert_eq!(h.thumb.0, SCROLL_SIZE, "at the start");
        assert_eq!(h.states, [0, 0, STATE_SYSTEM_INVISIBLE, 0, 0, 0], "nothing before the thumb");
        let v = bar_info(&w, (110, 140), OBJID_VSCROLL).unwrap();
        assert_eq!(v.rect, (260 - SCROLL_SIZE, 140, 260, 240 - SCROLL_SIZE));
        let mut moved = w.clone();
        moved.scroll[0].2 = 45;
        assert_eq!(bar_info(&moved, (0, 0), OBJID_HSCROLL).unwrap().states, [0; 6]);
        moved.scroll[0].2 = 91;
        assert_eq!(bar_info(&moved, (0, 0), OBJID_HSCROLL).unwrap().states, [0, 0, 0, 0, STATE_SYSTEM_INVISIBLE, 0]);
    }

    #[test]
    fn a_bar_that_is_not_there_is_invisible_and_a_client_is_no_bar() {
        let w = window("MirrorCtl", super::super::WS_CHILD | WS_HSCROLL);
        let absent = BarInfo { states: [STATE_SYSTEM_INVISIBLE, 0, 0, 0, 0, 0], ..BarInfo::default() };
        assert_eq!(bar_info(&w, (5, 5), OBJID_VSCROLL), Some(absent), "1, all zeros but the state");
        assert_eq!(bar_info(&w, (5, 5), OBJID_CLIENT), None, "GetScrollBarInfo fails");
        assert_eq!(bar_info(&w, (5, 5), 0), None);
    }

    #[test]
    fn a_scroll_bar_control_is_its_client() {
        let mut bar = window("ScrollBar", super::super::WS_CHILD | 1);
        bar.width = SCROLL_SIZE;
        bar.scroll[0].2 = 45;
        let info = bar_info(&bar, (170, 40), OBJID_CLIENT).unwrap();
        assert_eq!(info.rect, (170, 40, 170 + SCROLL_SIZE, 140));
        assert_eq!(info.thumb, thumb(100, SCROLL_SIZE, 0, 100, 45, 10), "along its height: SBS_VERT");
        assert_eq!(bar_info(&bar, (170, 40), OBJID_VSCROLL).unwrap().states[0], STATE_SYSTEM_INVISIBLE, "a control has no standard bar");
        let mut short = window("ScrollBar", super::super::WS_CHILD);
        short.width = 30;
        let info = bar_info(&short, (0, 0), OBJID_CLIENT).unwrap();
        assert_eq!((info.line_button, info.states), (15, [0; 6]), "half of a short bar, and no part of it invisible");
    }
}
