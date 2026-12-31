//! A popup menu's items the program draws itself (#2814): owner-drawn
//! ones (MFT_OWNERDRAW) and those with HBMMENU_CALLBACK for a bitmap. As
//! Windows Server 2025 and 2022 (`scripts/windows-oracle/heidi2804.c`,
//! part `menu`, run 52566223404, kept in
//! `testdata/heidi2804-menu-windows.txt`):
//!
//! * After WM_INITMENUPOPUP the owner gets a WM_MEASUREITEM for each such
//!   item (ODT_MENU, 0 x 16 to start with), once: opened again, the menu
//!   keeps what was answered. An owner-drawn item is as high as that and
//!   14 wider; the popup's border is 3 pixels, outside the client area.
//! * Then a WM_DRAWITEM for each in turn: hwndItem the menu, rcItem the
//!   whole row in the popup's client area, ODA_DRAWENTIRE, the DC in the
//!   menu's colours and font. The item selected or left gets another,
//!   ODA_SELECT, the row as it was drawn (the one left first, before
//!   WM_MENUSELECT); nothing is filled in for it.
//! * An owner-drawn separator is an owner-drawn item, disabled.
//! * A callback bitmap: rcItem the bitmap's place, 19 pixels in and
//!   centred, the DC's origin at the row's top, always ODA_DRAWENTIRE, the
//!   DC in the highlight's colours while the item is selected. The rest of
//!   the row is the menu's.
//!
//! Such a menu is the classic one, light whatever the look
//! (`menu2654.c`, #2654): the program draws on that ground.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::gfx::rgb_to_colorref;
use crate::win32::gdi::sys_color;
use crate::win32::x64::{View, DRAWITEMSTRUCT, MEASUREITEMSTRUCT};

const WM_DRAWITEM: u32 = 0x002B;
const WM_MEASUREITEM: u32 = 0x002C;
const ODT_MENU: u32 = 1;
const ODA_DRAWENTIRE: u32 = 1;
const ODA_SELECT: u32 = 2;
const ODS_SELECTED: u32 = 0x1;
const ODS_GRAYED: u32 = 0x2;
const ODS_DISABLED: u32 = 0x4;
const ODS_CHECKED: u32 = 0x8;
const ODS_DEFAULT: u32 = 0x20;
const ODS_NOACCEL: u32 = 0x100;
const MFS_DEFAULT: u32 = 0x1000;
/// The height an item is said to have before it is measured.
const UNMEASURED: i32 = 16;
/// What an owner-drawn item's row is wider than the item: the check
/// mark's 15 pixels but one.
const CHECK_ROOM: i32 = 14;
/// Where a callback bitmap starts in its row, and the rows' pixels round
/// it above and below.
const BITMAP_LEFT: i32 = 19;
const BITMAP_FRAME: i32 = 2;
/// A popup's border, round its client area.
pub(super) const BORDER: i32 = 3;

/// COLOR_MENU, COLOR_MENUTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT.
pub(super) const GROUND: u32 = 4;
pub(super) const TEXT: u32 = 7;
pub(super) const HOT: u32 = 13;
pub(super) const HOT_TEXT: u32 = 14;

fn owner_drawn(item: &MenuItem) -> bool {
    item.flags & MF_OWNERDRAW != 0
}

/// Whether the item's bitmap is HBMMENU_CALLBACK (-1, as a 32-bit or a
/// 64-bit program has it).
fn callback(item: &MenuItem) -> bool {
    !owner_drawn(item) && matches!(item.bitmap, 0xFFFF_FFFF | u64::MAX)
}

/// Whether the program draws all of the item.
pub(super) fn is_programs(item: &MenuItem) -> bool {
    owner_drawn(item)
}

/// Whether the program draws any of the menu, which is then the classic
/// one.
pub(super) fn is_classic(menu: &GuestMenu) -> bool {
    menu.items.iter().any(|item| owner_drawn(item) || callback(item))
}

/// An owner-drawn item's row: its width and height.
pub(super) fn row_size(item: &MenuItem) -> Option<(i32, i32)> {
    let (width, height) = item.measured.unwrap_or((0, UNMEASURED));
    owner_drawn(item).then_some((width + CHECK_ROOM, height))
}

/// What a callback bitmap makes a row of the menu's own wider, and how
/// high the row is for it at least.
pub(super) fn bitmap_room(item: &MenuItem) -> Option<(i32, i32)> {
    let (width, height) = item.measured.unwrap_or((0, UNMEASURED));
    callback(item).then_some((width + BITMAP_FRAME, height + BITMAP_FRAME))
}

/// Ask `owner` how large the items of `menu` it draws are, those it was
/// not asked of yet. (Its answers count whatever it returns: an item left
/// alone is 0 x 16.)
pub(super) fn measure(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32, menu: u32) {
    let count = ctx.shared.borrow().gui.menus.get(&menu).map_or(0, |m| m.items.len());
    for index in 0..count {
        let item = ctx.shared.borrow().gui.menus.get(&menu).and_then(|m| m.items.get(index).cloned());
        let Some(item) = item.filter(|item| item.measured.is_none() && (owner_drawn(item) || callback(item))) else { continue };
        let at = user::scratch(ctx, 32);
        if at == 0 {
            return;
        }
        let view = View::new(memory, &MEASUREITEMSTRUCT, at);
        for (field, value) in [ODT_MENU, 0, item_id(&item), 0, UNMEASURED as u32].into_iter().enumerate() {
            view.set(memory, field, value);
        }
        view.set_wide(memory, 5, item.data);
        send(ctx, memory, owner, WM_MEASUREITEM, 0, at);
        let size = (view.get32(memory, 3) as i32, view.get32(memory, 4) as i32);
        user::free_scratch(ctx, at);
        // (Held to the screen's sizes: a row of any height could be asked.)
        let size = (size.0.clamp(0, 0x4000), size.1.clamp(0, 0x4000));
        // (The menu may have been changed or destroyed meanwhile.)
        if let Some(item) = ctx.shared.borrow_mut().gui.menus.get_mut(&menu).and_then(|m| m.items.get_mut(index)) {
            item.measured = Some(size);
        }
    }
}

/// itemID: the item's command, a submenu's without one its menu.
fn item_id(item: &MenuItem) -> u32 {
    if item.id == 0 {
        item.submenu
    } else {
        item.id
    }
}

/// itemState: `hot`, the item selected.
fn state(item: &MenuItem, hot: bool) -> u32 {
    let mut state = ODS_NOACCEL;
    for (on, bits) in [
        (hot, ODS_SELECTED),
        (item.flags & (MF_GRAYED | MF_DISABLED | MF_SEPARATOR) != 0, ODS_GRAYED | ODS_DISABLED),
        (item.flags & MF_CHECKED != 0, ODS_CHECKED),
        (item.flags & MFS_DEFAULT != 0, ODS_DEFAULT),
    ] {
        if on {
            state |= bits;
        }
    }
    state
}

/// Have `owner` draw its part of the rows of the popup `hwnd` of `menu`
/// (its items' `rows` in the window): all of them, or with `changed` those
/// of these items, whose selection changed, in this order.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32, menu: u32, hwnd: u32, rows: &[Rect], hot: i32, changed: Option<[i32; 2]>) {
    let order: Vec<usize> = match changed {
        Some(changed) => changed.into_iter().filter_map(|index| usize::try_from(index).ok()).collect(),
        None => (0..rows.len()).collect(),
    };
    for index in order {
        let Some(row) = rows.get(index) else { continue };
        let item = ctx.shared.borrow().gui.menus.get(&menu).and_then(|m| m.items.get(index).cloned());
        let Some(item) = item.filter(|item| owner_drawn(item) || callback(item)) else { continue };
        if !user::is_window(ctx, hwnd) {
            return;
        }
        draw_one(ctx, memory, owner, menu, hwnd, &item, row.offset(-BORDER, -BORDER), index as i32 == hot, changed.is_some());
        // (Windows draws a submenu's arrow itself.)
        if owner_drawn(&item) && item.submenu != 0 && user::is_window(ctx, hwnd) {
            let mut shared = ctx.shared.borrow_mut();
            let (mirrored, width) = shared.gui.window(hwnd).map_or((false, 0), |w| (user::rtl::mirrored(w), w.width));
            user::with_painter(&mut shared, hwnd, false, |p| {
                p.mirror = mirrored.then_some(width);
                draw_arrow(p, *row, sys_color(TEXT));
            });
        }
    }
}

/// One item's WM_DRAWITEM, `row` its row in the client area.
#[allow(clippy::too_many_arguments)]
fn draw_one(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32, menu: u32, hwnd: u32, item: &MenuItem, row: Rect, hot: bool, changed: bool) {
    let call = |memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]| -> u32 {
        crate::win32::dispatch_with_memory(ctx, memory, dll, &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
    };
    let hdc = call(memory, "USER32.dll", "GetDC", &[hwnd]);
    let at = user::scratch(ctx, 80);
    if hdc == 0 || at == 0 {
        return;
    }
    let whole = owner_drawn(item);
    let (rect, action, colours) = if whole {
        (row, if changed { ODA_SELECT } else { ODA_DRAWENTIRE }, (TEXT, GROUND))
    } else {
        call(memory, "GDI32.dll", "SetViewportOrgEx", &[hdc, 0, row.top as u32, 0]);
        let (width, height) = item.measured.unwrap_or((0, UNMEASURED));
        let top = (row.height() - height) / 2;
        (Rect::new(BITMAP_LEFT, top, BITMAP_LEFT + width, top + height), ODA_DRAWENTIRE, if hot { (HOT_TEXT, HOT) } else { (TEXT, GROUND) })
    };
    // (Segoe UI 9, the menu font as Windows has it.)
    let font = crate::win32::controls::command_link_fonts(ctx).1;
    if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
        dc.attrs.font = font;
        dc.attrs.bk_mode = 2;
        dc.attrs.text_color = rgb_to_colorref(sys_color(colours.0));
        dc.attrs.bk_color = rgb_to_colorref(sys_color(colours.1));
    }
    let _ = memory.write_bytes(at, &[0u8; 80]);
    let view = View::new(memory, &DRAWITEMSTRUCT, at);
    for (field, value) in [ODT_MENU, 0, item_id(item), action, state(item, hot), menu, hdc].into_iter().enumerate() {
        view.set(memory, field, value);
    }
    let _ = crate::win32::gdi::write_rect(memory, view.at(7), rect);
    view.set_wide(memory, 8, item.data);
    send(ctx, memory, owner, WM_DRAWITEM, 0, at);
    user::free_scratch(ctx, at);
    call(memory, "USER32.dll", "ReleaseDC", &[hwnd, hdc]);
}

#[cfg(test)]
#[path = "owner_draw_tests.rs"]
mod tests;
