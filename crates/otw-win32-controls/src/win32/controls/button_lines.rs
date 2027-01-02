//! A check box's, radio button's or push button's label of one or several
//! lines, and where BS_TOP, BS_VCENTER, BS_BOTTOM, BS_LEFT, BS_CENTER and
//! BS_RIGHT put it (#2555, #2560).
//!
//! What Windows does (measured: `scripts/windows-oracle/npp2554.c`, run
//! 52387855603, Windows Server 2022 and 2025; L is the font's line height,
//! "0" the width of that digit):
//!
//! - a check box's or radio button's label starts at `13 + width("0") / 2`,
//!   and 2 pixels further in with comctl32 version 5 (2 from the right edge
//!   then too); a push button's label lies in the button inset by 3 pixels
//!   on each side in version 6 (`cw - 6` by `ch - 6`) and by `(4, 3, 4, 4)`
//!   in version 5 (`cw - 8` by `ch - 7`);
//! - BS_MULTILINE breaks the label at its line feeds and at its blanks
//!   (`wrapped_lines`) into that room; without BS_MULTILINE it stays one
//!   line;
//! - the lines stand one L apart, all of them in the middle, or with
//!   BS_TOP and BS_BOTTOM at that edge (a check box in version 5: 1 pixel
//!   from the top, 2 from the bottom);
//! - BS_LEFT, BS_CENTER and BS_RIGHT place each line in the room (a check
//!   box left by default, a push button centred);
//! - a check box's or radio button's box stays in the middle, or with
//!   BS_TOP and BS_BOTTOM beside the first or last line (`box_gaps`), and
//!   its focus rectangle is 1 pixel round all the lines (`left,0..cw,ch`
//!   when empty in version 6, none in version 5);
//! - a push button's label too large for its room is placed the same and
//!   cut 2 pixels inside the button in version 5; in version 6 a label of
//!   one line is cut at the room, one with BS_MULTILINE only at the
//!   button's edges (`bars2012.c`, run 52549077183: buttons of 20x13 and
//!   24x16).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Where a check box's or radio button's lines, box and focus rectangle go.
pub(super) struct Lines {
    /// Each line as in the label (its `&`s too), and where it starts.
    lines: Vec<(Vec<u16>, i32)>,
    /// The first line's top, and a line's height.
    top: i32,
    height: i32,
    /// The box's top.
    pub(super) box_y: i32,
    pub(super) focus: Option<Rect>,
}

/// How far a box beside a line of `height` is from the control's top
/// (BS_TOP) and bottom (BS_BOTTOM): what fits Windows' for seven fonts
/// with lines of 13, 15, 16, 19, 20, 28 and 39 (1, 2, 3, 5, 6, 11, 17
/// and 2, 3, 4, 5, 6, 11, 18).
pub(super) fn box_gaps(height: i32) -> (i32, i32) {
    ((5 * height - 52).div_euclid(8), (5 * height - 48).div_euclid(8))
}

/// The lines, box position and focus rectangle of the label `units` of a
/// check box or radio button. `hdc` has its font.
pub(super) fn lines_of(ctx: &ApiContext, hdc: u32, window: &crate::win32::GuestWindow, units: &[u16]) -> Lines {
    let (cw, ch) = client_size(window);
    let version6 = ctx.shared.borrow().uxtheme.window_themed(window.hwnd);
    let edge = if version6 { 0 } else { 2 };
    let (zero, height) = label_extent(ctx, hdc, &[u16::from(b'0')]);
    let left = 13 + zero / 2 + edge;
    let right = cw - edge;
    let box_y = match window.style & 0xC00 {
        BS_TOP => box_gaps(height).0,
        BS_BOTTOM => ch - 13 - box_gaps(height).1,
        _ => (ch - 13) / 2,
    };
    let shown = without_mnemonic(units);
    if shown.is_empty() {
        let focus = version6.then(|| Rect::new(left.min(cw), 0, cw, ch));
        return Lines { lines: Vec::new(), top: 0, height, box_y, focus };
    }
    let align = window.style & 0x300;
    let overhang = gdi::dc_overhang(ctx, hdc);
    let width = |piece: &[u16]| if piece.is_empty() { 0 } else { gdi::draw_text_line_width(ctx, hdc, piece) + overhang };
    let broken = if window.style & BS_MULTILINE != 0 {
        wrapped_lines(&width, &shown, right - left, align != BS_CENTER)
    } else {
        vec![(0..shown.len(), width(&shown))]
    };
    let widest = broken.iter().map(|(_, w)| *w).max().unwrap_or(0);
    let place = |w: i32| match align {
        BS_CENTER => left + (right - left - w) / 2,
        BS_RIGHT => right - w,
        _ => left,
    };
    let all = height * broken.len() as i32;
    let top = match window.style & 0xC00 {
        BS_TOP => edge / 2,
        BS_BOTTOM => ch - all - edge,
        _ => (ch - all - edge / 2) / 2,
    };
    let marked = marked_units(units);
    let lines = broken
        .into_iter()
        .map(|(line, _)| {
            let x = place(width(&shown[line.clone()]));
            (marked[line].concat(), x)
        })
        .collect();
    let block = place(widest);
    let focus = Rect::new(block - 1, top - 1, block + widest + 1, top + all + 1 + edge / 2);
    let focus = Rect::new(focus.left.max(0), focus.top.max(0), focus.right.min(cw), focus.bottom.min(ch));
    Lines { lines, top, height, box_y, focus: Some(focus) }
}

/// Draw the label `units` of a push or split button inside `area` (already
/// inset by the button's margins, 3 on each side when `themed` and
/// `(4, 3, 4, 4)` when not, and shifted when pressed), cut where Windows
/// cuts it. `hdc` has the button's font and text colour.
pub(super) fn paint_push_label(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, window: &crate::win32::GuestWindow, area: Rect, units: &[u16], themed: bool) {
    let shown = without_mnemonic(units);
    let clip = match (themed, window.style & BS_MULTILINE != 0) {
        (false, _) => Rect::new(area.left - 2, area.top - 1, area.right + 2, area.bottom + 2),
        (true, true) => area.inflate(3, 3),
        (true, false) => area,
    };
    if shown.is_empty() || clip.left >= clip.right || clip.top >= clip.bottom {
        return;
    }
    let (_, height) = label_extent(ctx, hdc, &[u16::from(b'0')]);
    let overhang = gdi::dc_overhang(ctx, hdc);
    let width = |piece: &[u16]| if piece.is_empty() { 0 } else { gdi::draw_text_line_width(ctx, hdc, piece) + overhang };
    let align = window.style & 0x300;
    let broken = if window.style & BS_MULTILINE != 0 {
        wrapped_lines(&width, &shown, area.width(), !matches!(align, 0 | BS_CENTER))
    } else {
        vec![(0..shown.len(), width(&shown))]
    };
    let place = |w: i32| match align {
        BS_LEFT => area.left,
        BS_RIGHT => area.right - w,
        // (Half a pixel goes to the left, for a label wider than its room
        // too: "..." 15 wide in 12 starts 2 left of it, `bars2012.c`.)
        _ => area.left + (area.width() - w).div_euclid(2),
    };
    let all = height * broken.len() as i32;
    let top = match window.style & 0xC00 {
        BS_TOP => area.top,
        BS_BOTTOM => area.bottom - all,
        _ => area.top + (area.height() - all) / 2,
    };
    let saved = ctx.shared.borrow().gdi.dcs.get(&hdc).and_then(|dc| dc.attrs.clip.clone());
    let _ = gdi::dispatch(ctx, memory, &crate::kernel::pe::ImportName::ByName("IntersectClipRect".into()), &[hdc, clip.left as u32, clip.top as u32, clip.right as u32, clip.bottom as u32]);
    let marked = marked_units(units);
    for (at, (line, _)) in broken.into_iter().enumerate() {
        let y = top + at as i32 * height;
        if y + height > clip.top && y < clip.bottom {
            let x = place(width(&shown[line.clone()]));
            let line = marked[line].concat();
            control_text(ctx, memory, hdc, Rect::new(x, y, x + 0x4000, y + height), &line, 0x20 | 0x100);
        }
    }
    if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
        dc.attrs.clip = saved;
    }
}

/// The units of a label as shown (`without_mnemonic`), each with the `&`
/// before it: a line's put together again is a label of its own, with
/// the mnemonic if it is on that line.
fn marked_units(text: &[u16]) -> Vec<Vec<u16>> {
    let mut out = Vec::with_capacity(text.len());
    let mut units = text.iter();
    while let Some(&unit) = units.next() {
        if unit != u16::from(b'&') {
            out.push(vec![unit]);
        } else if let Some(&next) = units.next() {
            out.push(vec![unit, next]);
        }
    }
    out
}

impl Lines {
    /// The lines drawn, and the focus rectangle.
    pub(super) fn paint(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32, focused: bool, disabled: bool) {
        for (at, (line, x)) in self.lines.iter().enumerate() {
            let top = self.top + at as i32 * self.height;
            let rect = Rect::new(*x, top, x + 0x4000, top + self.height);
            // DT_SINGLELINE | DT_NOCLIP
            truetype_label(ctx, memory, hdc, rect, line, 0x20 | 0x100, disabled);
        }
        if let Some(focus) = self.focus.filter(|_| focused) {
            with_client(ctx, hwnd, |p| focus_rect(p, focus));
        }
    }
}
