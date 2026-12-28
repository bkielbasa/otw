//! A check box's or radio button's label of several lines (BS_MULTILINE).
//!
//! What Windows does (#2555, measured: `scripts/windows-oracle/npp2554.c`,
//! run 52387855603, Windows Server 2022 and 2025; L is the font's line
//! height, "0" the width of that digit):
//!
//! - BS_MULTILINE breaks the label at its line feeds and, at the blanks
//!   as `wrapped_extent` does, into the room beside the box: the width
//!   less 13 and half a "0", with comctl32 version 5 less 4 more (fonts
//!   with lines of 13 to 39);
//! - the lines stand one L apart, all of them in the middle, or with
//!   BS_TOP and BS_BOTTOM at that edge (version 5 a pixel from the top,
//!   two from the bottom), cut at the control's edges when too many;
//! - BS_CENTER and BS_RIGHT place each line in the room, a blank it was
//!   broken at left out;
//! - the box stays in the middle whatever the lines; with BS_TOP and
//!   BS_BOTTOM it is beside the first and the last line;
//! - the focus rectangle is one pixel round all the lines.
//!
//! A label of one line is `paint_button`'s, BS_MULTILINE or not: that one
//! starts at 17 in every font (Windows' starts 13 and half a "0" in, 2
//! more in version 5), and so do the lines here, to stand under others'.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Where a label's lines go in the client area.
pub(super) struct Lines {
    /// Each line as in the label (its `&`s too), and where it starts.
    lines: Vec<(Vec<u16>, i32)>,
    /// The first line's top, and a line's height.
    top: i32,
    height: i32,
    /// The box's top.
    pub(super) box_y: i32,
    pub(super) focus: Rect,
}

/// How far a box beside a line of `height` is from the control's top
/// (BS_TOP) and bottom (BS_BOTTOM): what fits Windows' for seven fonts
/// with lines of 13, 15, 16, 19, 20, 28 and 39 (1, 2, 3, 5, 6, 11, 17
/// and 2, 3, 4, 5, 6, 11, 18).
pub(super) fn box_gaps(height: i32) -> (i32, i32) {
    ((5 * height - 52).div_euclid(8), (5 * height - 48).div_euclid(8))
}

/// The lines of the label `units` of a check box or radio button with
/// BS_MULTILINE; None when it is one line. `hdc` has its font.
pub(super) fn lines_of(ctx: &ApiContext, hdc: u32, window: &crate::win32::GuestWindow, units: &[u16]) -> Option<Lines> {
    if window.style & BS_MULTILINE == 0 {
        return None;
    }
    let (cw, ch) = client_size(window);
    let version6 = ctx.shared.borrow().uxtheme.window_themed(window.hwnd);
    let edge = if version6 { 0 } else { 2 };
    let left = 13 + label_extent(ctx, hdc, &[u16::from(b'0')]).0 / 2 + edge;
    let right = cw - edge;
    let align = window.style & 0x300;
    let shown = without_mnemonic(units);
    let width = |piece: &[u16]| label_extent(ctx, hdc, piece).0;
    let broken = wrapped_lines(&width, &shown, right - left, align != BS_CENTER);
    if broken.len() < 2 {
        return None;
    }
    let widest = broken.iter().map(|(_, width)| *width).max().unwrap_or(0);
    let place = |width: i32| match align {
        BS_CENTER => left + (right - left - width) / 2,
        BS_RIGHT => right - width,
        _ => 17,
    };
    let height = label_extent(ctx, hdc, &shown).1;
    let all = height * broken.len() as i32;
    let (top, box_y) = match window.style & 0xC00 {
        BS_TOP => (edge / 2, box_gaps(height).0),
        BS_BOTTOM => (ch - all - edge, ch - 13 - box_gaps(height).1),
        _ => ((ch - all - edge / 2) / 2, (ch - 13) / 2),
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
    let around = if align == BS_CENTER || align == BS_RIGHT { 1 } else { 2 };
    let focus = Rect::new(block - around, top - 1, block + widest + around, top + all + 1 + edge / 2);
    let focus = Rect::new(focus.left.max(0), focus.top.max(0), focus.right.min(cw), focus.bottom.min(ch));
    Some(Lines { lines, top, height, box_y, focus })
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
        if focused {
            with_client(ctx, hwnd, |p| focus_rect(p, self.focus));
        }
    }
}
