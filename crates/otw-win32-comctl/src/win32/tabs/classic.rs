//! The unthemed picture of a tab control (#2304), as comctl32 version 5
//! draws it (`scripts/windows-oracle/tab2304.c`, its "picture ..."
//! sections, run 51865895353, Windows Server 2022 and 2025, x86 and x64
//! alike; kept as `testdata/tab2304-windows.txt`). The letters are the
//! probe's: W COLOR_3DHILIGHT, L COLOR_3DLIGHT, S COLOR_3DSHADOW, D
//! COLOR_3DDKSHADOW, F COLOR_3DFACE.
//!
//! * The display area's frame is a raised soft edge round the control
//!   less its rows of tabs: W then L at its left and top, D then S at its
//!   right and bottom ("the bottom left corner": "WLFF", "WSSS", "DDDD").
//!   A control of buttons has none.
//! * A tab is that edge without the side at the display area, its two
//!   outer corners cut: along the top W from 2 in to 3 from the end and L
//!   under it, a W pixel one in and down at the left and a D pixel at the
//!   right; down the sides W and L, S and D, from 2 down ("FFWWWW",
//!   "FWLLLL", "WLFFFF" and "WWWFFFF", "LLLDFFF", "FFFSDWL").
//! * The selected tab is 2 wider either side, 2 higher and one row
//!   nearer the display area, whose frame it opens over its width; what
//!   is in it stands 2 higher than in the others, no further left.
//! * A button is a raised soft edge, the selected one a sunken soft edge
//!   (D then S at its left and top, W then L at its right and bottom)
//!   over a dither of W and F; a TCS_FLATBUTTONS button has no edge, the
//!   selected one a sunken edge (S then D, W then L) over the dither, and
//!   between two of them a line S then W, 4 past the left one.
//! * The focus rectangle is one in from the tab's rectangle, 2 in from a
//!   button's: every other pixel, those whose x + y is odd, XORed with F.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::gdi::sys_color;
use crate::win32::gfx::Rect;
use crate::win32::user;

const FACE: u32 = 15;
const SHADOW: u32 = 16;
const HILIGHT: u32 = 20;
const DKSHADOW: u32 = 21;
const LIGHT: u32 = 22;

/// The frame of the display area `body`.
pub(super) fn body(p: &mut user::Painter<'_>, body: Rect) {
    p.edge(body, sys_color(HILIGHT), sys_color(LIGHT), sys_color(DKSHADOW), sys_color(SHADOW));
}

/// The rectangle a tab is drawn in: its own, and the selected one's
/// grown (see the module).
pub(super) fn grown(rect: &Rect, selected: bool, bottom: bool) -> Rect {
    match (selected, bottom) {
        (false, _) => *rect,
        (true, false) => Rect::new(rect.left - 2, rect.top - 2, rect.right + 2, rect.bottom + 1),
        (true, true) => Rect::new(rect.left - 2, rect.top - 1, rect.right + 2, rect.bottom + 2),
    }
}

/// A tab in `r` (`grown`), along the top or (`bottom`) the bottom; the
/// selected one opens the display area's frame, within the control
/// `width` wide.
pub(super) fn tab(p: &mut user::Painter<'_>, r: Rect, selected: bool, bottom: bool, width: i32) {
    let (face, hilight, light, shadow, dark) = (sys_color(FACE), sys_color(HILIGHT), sys_color(LIGHT), sys_color(SHADOW), sys_color(DKSHADOW));
    if bottom {
        p.fill(Rect::new(r.left + 2, r.top, r.right - 2, r.bottom - 2), face);
        p.vline(r.left, r.top, r.bottom - 2, hilight);
        p.vline(r.left + 1, r.top, r.bottom - 2, light);
        p.vline(r.right - 2, r.top, r.bottom - 2, shadow);
        p.vline(r.right - 1, r.top, r.bottom - 2, dark);
        p.hline(r.left + 2, r.right - 2, r.bottom - 2, shadow);
        p.hline(r.left + 2, r.right - 2, r.bottom - 1, dark);
        p.pixel(r.left + 1, r.bottom - 2, hilight);
        p.pixel(r.right - 2, r.bottom - 2, dark);
        if selected {
            p.hline(r.left.max(2), r.right.min(width - 2), r.top - 1, face);
            // (At the control's left the frame's side runs on into the
            // tab's: "picture bottom", row 125, "WLFF".)
            if r.left < 2 {
                p.pixel(1, r.top - 1, light);
            }
        }
    } else {
        p.fill(Rect::new(r.left + 2, r.top + 2, r.right - 2, r.bottom), face);
        p.hline(r.left + 2, r.right - 2, r.top, hilight);
        p.hline(r.left + 2, r.right - 2, r.top + 1, light);
        p.pixel(r.left + 1, r.top + 1, hilight);
        p.pixel(r.right - 2, r.top + 1, dark);
        p.vline(r.left, r.top + 2, r.bottom, hilight);
        p.vline(r.left + 1, r.top + 2, r.bottom, light);
        p.vline(r.right - 2, r.top + 2, r.bottom, shadow);
        p.vline(r.right - 1, r.top + 2, r.bottom, dark);
        if selected {
            p.hline(r.left.max(2), r.right.min(width - 2), r.bottom, face);
        }
    }
}

/// A button in `rect`.
pub(super) fn button(p: &mut user::Painter<'_>, rect: Rect, selected: bool, flat: bool) {
    let (face, hilight, light, shadow, dark) = (sys_color(FACE), sys_color(HILIGHT), sys_color(LIGHT), sys_color(SHADOW), sys_color(DKSHADOW));
    p.fill(rect, face);
    match (selected, flat) {
        (false, true) => {}
        (false, false) => p.edge(rect, hilight, light, dark, shadow),
        (true, flat) => {
            let (outer, inner) = if flat { (shadow, dark) } else { (dark, shadow) };
            p.edge(rect, outer, inner, hilight, light);
            for y in rect.top + 2..rect.bottom - 2 {
                for x in rect.left + 2..rect.right - 2 {
                    if (x + y) & 1 != 0 {
                        p.pixel(x, y, hilight);
                    }
                }
            }
        }
    }
}

/// The line between two TCS_FLATBUTTONS buttons, after the one in `rect`.
pub(super) fn separator(p: &mut user::Painter<'_>, rect: Rect) {
    p.vline(rect.right + 4, rect.top, rect.bottom, sys_color(SHADOW));
    p.vline(rect.right + 5, rect.top, rect.bottom, sys_color(HILIGHT));
}

/// The focus rectangle of the tab or button in `rect` (its own
/// rectangle, not the grown one).
pub(super) fn focus(p: &mut user::Painter<'_>, rect: Rect, button: bool) {
    let by = if button { 2 } else { 1 };
    let r = Rect::new(rect.left + by, rect.top + by, rect.right - by, rect.bottom - by);
    if r.right - r.left < 2 || r.bottom - r.top < 2 {
        return;
    }
    let face = sys_color(FACE);
    let mut dot = |x: i32, y: i32| {
        if (x + y) & 1 != 0 {
            let under = p.under(x, y);
            p.pixel(x, y, under ^ face);
        }
    };
    for x in r.left..r.right {
        dot(x, r.top);
        dot(x, r.bottom - 1);
    }
    for y in r.top + 1..r.bottom - 1 {
        dot(r.left, y);
        dot(r.right - 1, y);
    }
}

/// Where a tab's image goes down its rectangle: one under the middle of
/// a tab, 2 nearer the edge in the selected one; in a button, in the
/// middle of the button less its bottom edge (tab2304: images of 16 in
/// tabs 2..23 down at 5..21, the selected one's at 3..19; at the bottom,
/// tabs 127..148, the selected one's at 131..147; in buttons 0..24 at
/// 3..19).
pub(super) fn image_top(rect: &Rect, image_height: i32, selected: bool, bottom: bool, button: bool) -> i32 {
    let height = rect.bottom - rect.top;
    if button {
        return rect.top + (height - 2 - image_height) / 2;
    }
    let off = (height - image_height) / 2 + 1;
    match (bottom, selected) {
        (false, false) => rect.top + off,
        (false, true) => rect.top + off - 2,
        (true, false) => rect.bottom - off - image_height,
        (true, true) => rect.bottom - off - image_height + 2,
    }
}

/// The rectangle a TCS_OWNERDRAWFIXED tab's WM_DRAWITEM names (rcItem):
/// the tab's own less 2 at its sides and at the edge next to the display
/// area, the selected one's 2 more all round; a button's 2 in all round,
/// selected or not (tab2304, "owner draw": tabs 2,2,65,23 and 65,2,196,23
/// give "item 1 ... rc 67 2 194 21" and "item 0 ... rc 0 0 67 25"; "owner
/// draw buttons": 2,0,65,24 gives "rc 4 2 63 22"; tab2353, "owner draw
/// at the bottom", TCS_BOTTOM: 65,127,196,148 gives "rc 67 129 194 148",
/// the selected 2,127,65,148 "rc 0 125 67 150"; #2353).
pub(super) fn owner_rect(rect: &Rect, selected: bool, button: bool, bottom: bool) -> Rect {
    if button {
        Rect::new(rect.left + 2, rect.top + 2, rect.right - 2, rect.bottom - 2)
    } else if selected {
        Rect::new(rect.left - 2, rect.top - 2, rect.right + 2, rect.bottom + 2)
    } else if bottom {
        Rect::new(rect.left + 2, rect.top + 2, rect.right - 2, rect.bottom)
    } else {
        Rect::new(rect.left + 2, rect.top, rect.right - 2, rect.bottom - 2)
    }
}

/// Where the line of a tab's label, `line` high (the font's height),
/// goes down its rectangle: one under the middle of a tab, 2 nearer the
/// edge in the selected one, mirrored in a TCS_BOTTOM tab; in a button,
/// in the middle of the button less its bottom edge, and one further
/// down (and right, `pushed`) in the selected one and in one held down.
///
/// Windows (#2353; `scripts/windows-oracle/tab2353.c`, "labels ...",
/// run 51931498941, where the label's ink is and where the same text's
/// is when drawn at 0,0; comctl32 version 5 and the themed version 6
/// alike): Tahoma 8 (13 high) in tabs 2..20 at 5 and the selected one's
/// at 3, with images in tabs 2..21 at 6; Segoe UI 9 (15) in tabs 2..22
/// at 5; at the bottom, Segoe UI in tabs 128..148 at 130 and the
/// selected one's at 132, Tahoma in tabs 130..148 at 132; in buttons,
/// System (16) in 0..24 at 3, Tahoma in 0..21 at 3 and with images in
/// 0..22 at 4, Segoe UI in 0..23 at 3, the selected one's each 1 more.
pub(super) fn label_top(rect: &Rect, line: i32, selected: bool, bottom: bool, button: bool) -> i32 {
    let height = rect.bottom - rect.top;
    if button {
        return rect.top + (height - line - 1) / 2 + pushed(selected);
    }
    let off = (height - line) / 2 + 1;
    match (bottom, selected) {
        (false, false) => rect.top + off,
        (false, true) => rect.top + off - 2,
        (true, false) => rect.bottom - off - line,
        (true, true) => rect.bottom - off - line + 2,
    }
}

/// How far right and down a button's image and label stand when it is
/// selected or held down (tab2353, "labels tahoma 8 buttons with
/// images": the selected button's image at 9,3 where the others' are 6
/// and 2 in, its label 1 right and 1 down; "button 2 held": the same in
/// a button the mouse went down on, before it is selected).
pub(super) fn pushed(down: bool) -> i32 {
    i32::from(down)
}

/// Where what a tab wider than it needs shows (its image, a padding and
/// its label, `content` wide) starts in a tab from `left` to `right`, a
/// TCS_FIXEDWIDTH one or one a row of a TCS_MULTILINE control was
/// stretched to: in the middle, and no nearer its left than 2. TCM_HITTEST
/// has an image and a label from one past their start (tab2304, "picture
/// fixed width": tabs 96 wide, an image of 16, a padding of 6 and a label
/// of 51 in a tab from 2, "0:-1,1 2:0,6 14:0,2 29:0,6 36:0,4"; a label
/// of 119 in a tab from 98, "98:1,6 101:1,4"; "picture multiline", a tab
/// 2..127, "29:0,2", and one 127..298 with a label of 119, "154:1,4").
pub(super) fn content_start(left: i32, right: i32, content: i32) -> i32 {
    left + ((right - left - content) / 2).max(2)
}

/// Where a TCS_FORCEICONLEFT tab's label starts, its image at the
/// padding: in the middle of what the image and a padding either side
/// of it leave (`taken`: 0 without an image), not kept within the tab
/// (tab2304, "picture icon left": tabs 96 wide, "2:0,6 9:0,2 24:0,6
/// 39:0,4 89:0,6", and a label of 119 without an image all of its tab,
/// "98:1,4 194:2,6").
pub(super) fn label_after_icon(left: i32, right: i32, taken: i32, label: i32) -> i32 {
    let from = left + taken;
    from + (right - from - label) / 2
}
