//! A report list view whose parent draws its rows (LVS_OWNERDRAWFIXED,
//! #2845; WinDirStat's lists). Windows measured with
//! `scripts/windows-oracle/lvod2845.c` (run 52583334740, Windows Server
//! 2025 and 2022, x64 and x86, comctl32 versions 5 and 6, alike):
//!
//! * The parent is asked for the rows' height (WM_MEASUREITEM) when the
//!   list is made, when its style makes it a report again and at each
//!   WM_SIZE; the itemHeight it is handed is that of the font's rows
//!   without images, and what it leaves there is the rows' height, lower
//!   than the text too. WM_SETFONT changes nothing then; small images
//!   given make the rows as high as themselves and 1, if that is more,
//!   until the next question. The style given to a list that is made
//!   asks nothing at once.
//! * Each row is one WM_DRAWITEM of its bounds, after the custom draw
//!   stage and the questions (LVN_GETDISPINFO) that announce it and
//!   before its CDDS_ITEMPOSTPAINT; CDRF_SKIPDEFAULT leaves it out, and
//!   there are no stages for its subitems. The list draws nothing of the
//!   row itself: no text, image, check box, selection or focus. Its
//!   grid lines it does draw.
//! * The state tells of the item's own selection and focus, whether the
//!   list has the focus or not. The DC has the list's font, black text
//!   on white, transparent, whatever the list's colours are.
//! * The other views ask and send nothing and draw as ever.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const WM_DRAWITEM: u32 = 0x2B;
const WM_MEASUREITEM: u32 = 0x2C;
const ODT_LISTVIEW: u32 = 102;
const ODA_DRAWENTIRE: u32 = 1;
const ODS_SELECTED: u32 = 0x1;
const ODS_FOCUS: u32 = 0x10;

/// Whether the parent draws the list's rows.
pub(super) fn owner_drawn(ctx: &ApiContext, hwnd: u32) -> bool {
    view_of(ctx, hwnd) == LVS_REPORT && ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.style & LVS_OWNERDRAWFIXED != 0)
}

/// The rows' height as the parent gave it; None for a list that is not
/// drawn by its parent or was not asked for yet.
pub(super) fn given_height(ctx: &ApiContext, hwnd: u32) -> Option<i32> {
    with_list(ctx, hwnd, |list| list.owner_height).filter(|_| owner_drawn(ctx, hwnd))
}

/// Ask the parent for the rows' height.
pub(super) fn measure_rows(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    if !owner_drawn(ctx, hwnd) {
        return;
    }
    let own = font_row_height(ctx, hwnd, None);
    let Some((parent, id)) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.parent, w.id)).filter(|w| w.0 != 0) else { return };
    let block = user::scratch(ctx, 32);
    if block == 0 {
        return;
    }
    let _ = memory.write_bytes(block, &[0u8; 32]);
    let view = crate::win32::x64::View::new(memory, &crate::win32::x64::MEASUREITEMSTRUCT, block);
    for (field, value) in [(0, ODT_LISTVIEW), (1, id), (4, own as u32)] {
        view.set(memory, field, value);
    }
    user::send(ctx, memory, parent, WM_MEASUREITEM, id, block);
    let height = view.get32(memory, 4) as i32;
    user::free_scratch(ctx, block);
    // (The parent may have destroyed the list; a height of 0 or less was
    // not measured: a pixel, so that rows can be counted.)
    if user::is_window(ctx, hwnd) {
        with_list(ctx, hwnd, |list| list.owner_height = Some(height.max(1)));
    }
}

/// Small images `height` high were given.
pub(super) fn images_raise_rows(ctx: &ApiContext, hwnd: u32, height: i32) {
    with_list(ctx, hwnd, |list| list.owner_height = list.owner_height.map(|rows| rows.max(height + 1)));
}

/// Have the parent draw row `index`: its bounds, LVIS_* state and lParam.
pub(super) fn draw_row(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32, font: u32, (index, state, data): (u32, u32, u64), bounds: crate::win32::gfx::Rect) {
    let Some((parent, id)) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.parent, w.id)).filter(|w| w.0 != 0) else { return };
    if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
        dc.attrs.font = font;
        (dc.attrs.text_color, dc.attrs.bk_color, dc.attrs.bk_mode) = (0, 0xFF_FFFF, 1);
    }
    let block = user::scratch(ctx, 80);
    if block == 0 {
        return;
    }
    let _ = memory.write_bytes(block, &[0u8; 80]);
    let view = crate::win32::x64::View::new(memory, &crate::win32::x64::DRAWITEMSTRUCT, block);
    let state = if state & LVIS_SELECTED != 0 { ODS_SELECTED } else { 0 } | if state & LVIS_FOCUSED != 0 { ODS_FOCUS } else { 0 };
    for (field, value) in [(0, ODT_LISTVIEW), (1, id), (2, index), (3, ODA_DRAWENTIRE), (4, state), (5, hwnd), (6, hdc)] {
        view.set(memory, field, value);
    }
    view.set_wide(memory, 8, data);
    let _ = crate::win32::gdi::write_rect(memory, view.at(7), bounds);
    user::send(ctx, memory, parent, WM_DRAWITEM, id, block);
    user::free_scratch(ctx, block);
}
