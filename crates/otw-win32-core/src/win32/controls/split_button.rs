//! Split buttons (BS_SPLITBUTTON, BS_DEFSPLITBUTTON; common controls 6):
//! the drop-down part, its separator and arrow, BCM_SETSPLITINFO and
//! BCM_GETSPLITINFO, BCM_SETDROPDOWNSTATE and BCN_DROPDOWN (#1867:
//! WinSCP's Login dialog's Login, Save and Advanced... buttons were not
//! drawn at all).
//!
//! As Windows draws and answers them (`split1867.c`, run 51523662635,
//! Server 2025 and 2022 alike, Segoe UI 9):
//!
//! - every button answers BCM_GETSPLITINFO, before any BCM_SETSPLITINFO
//!   BCSS_STRETCH and a part 15 wide;
//! - themed, the separator is two lines, 0xA0A0A0 at `width - size - 1`
//!   (at `size - 1` with BCSS_ALIGNLEFT) and 0x696969 right of it, from
//!   row 4 to row `height - 5`; disabled, the first alone. BCSS_NOSPLIT
//!   draws no separator but everything else where it was;
//! - classic, the separator is a shadow line (COLOR_BTNSHADOW) at
//!   `face.right - size - 2` and a light one (COLOR_BTNHIGHLIGHT) right
//!   of it, from `face.top + 1` to `face.bottom - 3`, the face being the
//!   button less the default button's black frame;
//! - the arrow is a triangle pointing down, 9 pixels wide and 5 rows for
//!   the 15-pixel part (13 and 7 for 30), its point in the middle of the
//!   part: `(separator + width - 2) / 2` themed, `(shadow + face.right -
//!   1) / 2` classic, its top row `(height - rows + 1) / 2`; black, or
//!   0xA0A0A0 disabled;
//! - the label (and image) is centred in the rest;
//! - a press from the separator on sends the parent WM_NOTIFY
//!   BCN_DROPDOWN, its NMBCDROPDOWN's rectangle the whole client area,
//!   with the button holding the mouse and BST_DROPDOWNPUSHED set; the
//!   release ends both and makes no BN_CLICKED. VK_DOWN sends BCN_DROPDOWN
//!   too; with BCSS_NOSPLIT a press there is an ordinary click.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::{GuestMemoryAt, GuestWindow, SplitInfo};

pub(super) const BCM_SETDROPDOWNSTATE: u32 = 0x1606;
pub(super) const BCM_SETSPLITINFO: u32 = 0x1607;
pub(super) const BCM_GETSPLITINFO: u32 = 0x1608;
/// BCN_DROPDOWN (BCN_FIRST - 1250 + 2).
pub(super) const BCN_DROPDOWN: u32 = -1248i32 as u32;
pub(super) const BST_DROPDOWNPUSHED: u32 = 0x400;
const BCSIF_GLYPH: u32 = 1;
const BCSIF_IMAGE: u32 = 2;
const BCSIF_STYLE: u32 = 4;
const BCSIF_SIZE: u32 = 8;
const BCSS_NOSPLIT: u32 = 1;
const BCSS_ALIGNLEFT: u32 = 4;
const WM_NOTIFY: u32 = 0x004E;
const VK_DOWN: u32 = 0x28;
/// The themed separator's two lines.
pub(super) const SEPARATOR_DARK: u32 = 0xA0A0A0;
pub(super) const SEPARATOR_DARKER: u32 = 0x696969;

/// Whether `window` is a split button.
pub(super) fn is_split(window: &GuestWindow) -> bool {
    matches!(window.style & 0xF, 0xC | 0xD)
}

fn info(window: &GuestWindow) -> SplitInfo {
    window.control.button.split.unwrap_or_default()
}

/// Where a split button's parts are, in its client area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Layout {
    /// The separator's first line (themed: 0xA0A0A0; classic: the shadow).
    pub separator: i32,
    /// Whether the separator is drawn (not BCSS_NOSPLIT).
    pub split: bool,
    /// The arrow's point's column, its top row, its rows.
    pub arrow: (i32, i32, i32),
    /// Where the label and image go.
    pub content: Rect,
    /// The drop-down part (from the separator on).
    pub part: Rect,
}

/// The layout of a split button `cw` x `ch` whose face (classic) is
/// `face`.
pub(super) fn layout(window: &GuestWindow, themed: bool, face: Rect) -> Layout {
    let (cw, ch) = client_size(window);
    let info = info(window);
    let size = info.size.0.max(0);
    let left = info.style & BCSS_ALIGNLEFT != 0;
    let rows = (5 + (size - 15).max(0) / 7).max(1);
    let arrow_top = (ch - rows + 1) / 2;
    let (separator, point, content, part) = match (themed, left) {
        (true, false) => {
            let x = cw - size - 1;
            // (The label's part takes the separator's first column: a
            // centred image's place says so, round 2.)
            (x, (x + cw - 2) / 2, Rect::new(0, 0, x + 1, ch), Rect::new(x, 0, cw, ch))
        }
        (true, true) => {
            let x = size - 1;
            (x, x / 2, Rect::new(x + 2, 0, cw, ch), Rect::new(0, 0, x + 2, ch))
        }
        (false, false) => {
            let x = face.right - size - 2;
            (x, (x + face.right - 1) / 2, Rect::new(face.left, face.top, x, face.bottom), Rect::new(x, 0, cw, ch))
        }
        (false, true) => {
            let x = face.left + size + 1;
            ((x), (face.left + x) / 2, Rect::new(x + 2, face.top, face.right, face.bottom), Rect::new(0, 0, x + 2, ch))
        }
    };
    Layout { separator, split: info.style & BCSS_NOSPLIT == 0, arrow: (point, arrow_top, rows), content, part }
}

/// Draw the separator and the arrow of a split button over its face.
pub(super) fn paint_parts(p: &mut Painter<'_>, layout: &Layout, themed: bool, face: Rect, ch: i32, disabled: bool) {
    let x = layout.separator;
    if layout.split {
        if themed {
            p.vline(x, 4, ch - 4, SEPARATOR_DARK);
            if !disabled {
                p.vline(x + 1, 4, ch - 4, SEPARATOR_DARKER);
            }
        } else {
            p.vline(x, face.top + 1, face.bottom - 2, sys_color(16));
            p.vline(x + 1, face.top + 1, face.bottom - 2, sys_color(20));
        }
    }
    let color = if disabled { if themed { SEPARATOR_DARK } else { sys_color(16) } } else { 0 };
    let (point, top, rows) = layout.arrow;
    for row in 0..rows {
        let half = rows - 1 - row;
        p.hline(point - half, point + half + 1, top + row, color);
    }
}

/// BCM_SETSPLITINFO, BCM_GETSPLITINFO and BCM_SETDROPDOWNSTATE: their
/// answer, None for other messages.
pub(super) fn message(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> Option<u32> {
    let x64 = memory.ptr_size() == 8;
    // BUTTON_SPLITINFO: mask, himlGlyph (a pointer), uSplitStyle, size.
    let (glyph_at, style_at, size_at): (u64, u64, u64) = if x64 { (8, 16, 20) } else { (4, 8, 12) };
    // (The BUTTON_SPLITINFO whole: a 64-bit program's may be above
    // 4 GiB, #2082.)
    let lparam = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
    match msg {
        BCM_SETSPLITINFO => {
            if lparam == 0 {
                return Some(0);
            }
            let mask = memory.read_u32_at(lparam).unwrap_or(0);
            let mut info = ctx.shared.borrow().gui.window(hwnd).map(info)?;
            if mask & (BCSIF_GLYPH | BCSIF_IMAGE) != 0 {
                info.glyph = memory.read_u32_at(lparam + glyph_at).unwrap_or(0);
            }
            if mask & BCSIF_STYLE != 0 {
                info.style = memory.read_u32_at(lparam + style_at).unwrap_or(0);
            }
            if mask & BCSIF_SIZE != 0 {
                info.size = (memory.read_u32_at(lparam + size_at).unwrap_or(0) as i32, memory.read_u32_at(lparam + size_at + 4).unwrap_or(0) as i32);
            }
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.button.split = Some(info);
            }
            redraw(ctx, hwnd);
            Some(1)
        }
        BCM_GETSPLITINFO => {
            if lparam == 0 {
                return Some(0);
            }
            let mask = memory.read_u32_at(lparam).unwrap_or(0);
            let info = ctx.shared.borrow().gui.window(hwnd).map(info)?;
            if mask & (BCSIF_GLYPH | BCSIF_IMAGE) != 0 {
                let _ = memory.write_ptr_at(lparam + glyph_at, u64::from(info.glyph));
            }
            if mask & BCSIF_STYLE != 0 {
                let _ = memory.write_u32_at(lparam + style_at, info.style);
            }
            if mask & BCSIF_SIZE != 0 {
                let _ = memory.write_u32_at(lparam + size_at, info.size.0 as u32);
                let _ = memory.write_u32_at(lparam + size_at + 4, info.size.1 as u32);
            }
            Some(1)
        }
        BCM_SETDROPDOWNSTATE => {
            let split = ctx.shared.borrow().gui.window(hwnd).is_some_and(is_split);
            if !split {
                return Some(0);
            }
            set_dropdown(ctx, hwnd, wparam != 0);
            Some(1)
        }
        _ => None,
    }
}

fn set_dropdown(ctx: &ApiContext, hwnd: u32, on: bool) {
    let changed = ctx.shared.borrow_mut().gui.window_mut(hwnd).is_some_and(|w| core::mem::replace(&mut w.control.button.dropdown, on) != on);
    if changed {
        redraw(ctx, hwnd);
    }
}

/// A classic push button's face: inside the black frame of the default
/// (or focused) one.
pub(super) fn classic_face(cw: i32, ch: i32, framed: bool) -> Rect {
    let rect = Rect::new(0, 0, cw, ch);
    if framed { rect.inflate(-1, -1) } else { rect }
}

/// Whether a press at (x, y) of the client area is on the drop-down part.
pub(super) fn on_part(ctx: &ApiContext, hwnd: u32, x: i32) -> bool {
    let shared = ctx.shared.borrow();
    let Some(window) = shared.gui.window(hwnd) else { return false };
    if !is_split(window) || info(window).style & BCSS_NOSPLIT != 0 {
        return false;
    }
    let themed = shared.uxtheme.window_themed(hwnd);
    let (cw, ch) = client_size(window);
    let framed = window.style & 0xF == 0xD || shared.gui.focus_hwnd == hwnd;
    let layout = layout(window, themed, classic_face(cw, ch, framed));
    x >= layout.part.left && x < layout.part.right
}

/// A press on the drop-down part: the button holds the mouse, shows the
/// part pushed and tells its parent (BCN_DROPDOWN).
pub(super) fn press_part(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, capture: bool) {
    if capture {
        ctx.shared.borrow_mut().gui.capture = hwnd;
    }
    set_dropdown(ctx, hwnd, true);
    notify_dropdown(ctx, memory, hwnd);
}

/// The release after [`press_part`]: no BN_CLICKED.
pub(super) fn release_part(ctx: &ApiContext, hwnd: u32) {
    set_dropdown(ctx, hwnd, false);
}

/// Whether a key sends BCN_DROPDOWN (VK_DOWN, on a split button).
pub(super) fn drops_down(ctx: &ApiContext, hwnd: u32, vk: u32) -> bool {
    vk == VK_DOWN && ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| is_split(w) && info(w).style & BCSS_NOSPLIT == 0)
}

/// WM_NOTIFY BCN_DROPDOWN to the parent: an NMBCDROPDOWN (NMHDR, then
/// the button's client rectangle).
fn notify_dropdown(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let Some((parent, id, (cw, ch))) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.parent, w.id, client_size(w))) else { return };
    if parent == 0 {
        return;
    }
    let ptr = memory.ptr_size();
    let (size, rect_at) = if ptr == 8 { (40, 24) } else { (28, 12) };
    let block = user::scratch(ctx, size);
    if block == 0 {
        return;
    }
    let _ = memory.write_bytes(block, &vec![0; size as usize]);
    let _ = memory.write_ptr(block, u64::from(hwnd));
    let _ = memory.write_ptr(block + ptr, u64::from(id));
    let _ = memory.write_u32(block + 2 * ptr, BCN_DROPDOWN);
    for (i, value) in [0, 0, cw, ch].into_iter().enumerate() {
        let _ = memory.write_u32(block + rect_at + 4 * i as u32, value as u32);
    }
    send(ctx, memory, parent, WM_NOTIFY, id, block);
    user::free_scratch(ctx, block);
}

#[cfg(test)]
#[path = "split_button_tests.rs"]
mod tests;
