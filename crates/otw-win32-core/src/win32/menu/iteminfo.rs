//! An item's text in and out of the program's memory, and MENUITEMINFO.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Item text in and out ─────────────────────────────────────────────────

/// A string a menu function was given: UTF-16 from a W function, else as
/// `text_from_a` takes it.
pub(super) fn read_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u32, wide: bool) -> Vec<u16> {
    if wide {
        crate::win32::unicode::read_wstr(memory, va)
    } else {
        let bytes = read_cstr(memory, va);
        text_from_a(ctx, memory, &bytes)
    }
}

/// Give an item's text to a buffer of `capacity` characters at `buffer`,
/// as GetMenuString and GetMenuItemInfo do: UTF-16 to a W caller, as
/// `text_to_a` makes it to an A one, cut to the buffer with its NUL. No
/// buffer (or no room): nothing written. Returns the characters written,
/// or the text's length in the caller's characters when nothing was, and
/// whether it was written.
pub(super) fn give_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, units: &[u16], buffer: u32, capacity: u32, wide: bool) -> (u32, bool) {
    if wide {
        if buffer == 0 || capacity == 0 {
            return (units.len() as u32, false);
        }
        let n = units.len().min(capacity as usize - 1);
        crate::win32::unicode::write_wide(memory, buffer, &units[..n], true);
        (n as u32, true)
    } else {
        let bytes = text_to_a(ctx, memory, units);
        if buffer == 0 || capacity == 0 {
            return (bytes.len() as u32, false);
        }
        let n = bytes.len().min(capacity as usize - 1);
        let _ = write_cstr(memory, buffer, &bytes[..n]);
        (n as u32, true)
    }
}

// ── MENUITEMINFO ─────────────────────────────────────────────────────────

const MIIM_STATE: u32 = 0x1;
pub(super) const MIIM_ID: u32 = 0x2;
pub(super) const MIIM_SUBMENU: u32 = 0x4;
const MIIM_CHECKMARKS: u32 = 0x8;
const MIIM_TYPE: u32 = 0x10;
const MIIM_DATA: u32 = 0x20;
pub(super) const MIIM_STRING: u32 = 0x40;
const MIIM_FTYPE: u32 = 0x100;

/// An item's type flags (MFT_*: bitmap, owner-drawn, separator, breaks,
/// radio check, right-justified) and state flags (MFS_*).
const TYPE_FLAGS: u32 = 0x800 | 0x200 | 0x100 | 0x4 | 0x20 | 0x40 | 0x4000;
const STATE_FLAGS: u32 = 0x3 | 0x8 | 0x80 | 0x1000;

/// MENUITEMINFO field `index` in the process's layout: cbSize, fMask,
/// fType, fState, wID, hSubMenu, hbmpChecked, hbmpUnchecked, dwItemData,
/// dwTypeData, cch, hbmpItem.
pub(super) fn mii(memory: &mut dyn GuestMemory, info: u32, index: usize) -> u32 {
    crate::win32::x64::View::new(memory, &crate::win32::x64::MENUITEMINFO, info).get32(memory, index)
}

pub(super) fn set_mii(memory: &mut dyn GuestMemory, info: u32, index: usize, value: u32) {
    crate::win32::x64::View::new(memory, &crate::win32::x64::MENUITEMINFO, info).set(memory, index, value);
}

/// The text a MENUITEMINFO sets: with MIIM_STRING, or MIIM_TYPE of a
/// string item (MFT_STRING).
fn info_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, info: u32, mask: u32, kind: u32, wide: bool) -> Option<Vec<u16>> {
    let string = mask & MIIM_STRING != 0 || (mask & MIIM_TYPE != 0 && kind & (MF_BITMAP | MF_OWNERDRAW | MF_SEPARATOR) == 0);
    let va = mii(memory, info, 9);
    (string && va >= 0x10000).then(|| read_text(ctx, memory, va, wide))
}

/// InsertMenuItem(menu, item, by position, MENUITEMINFO*): an item of the
/// info's type, state, ID or submenu and text, before the item named (at
/// the end when there is none).
pub(super) fn insert_menu_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], wide: bool) -> u32 {
    let info = args[3];
    let mask = mii(memory, info, 1);
    let kind = if mask & (MIIM_TYPE | MIIM_FTYPE) != 0 { mii(memory, info, 2) } else { 0 };
    let state = if mask & MIIM_STATE != 0 { mii(memory, info, 3) } else { 0 };
    let id = if mask & MIIM_ID != 0 { mii(memory, info, 4) } else { 0 };
    let submenu = if mask & MIIM_SUBMENU != 0 { mii(memory, info, 5) } else { 0 };
    let text = info_text(ctx, memory, info, mask, kind, wide);
    let mut flags = (kind & TYPE_FLAGS) | (state & STATE_FLAGS);
    if submenu != 0 {
        flags |= MF_POPUP;
    }
    if text.is_none() && flags & (MF_BITMAP | MF_OWNERDRAW | MF_SEPARATOR) == 0 {
        flags |= MF_SEPARATOR; // nothing to show: a separator
    }
    let item = MenuItem { flags, id, text: text.unwrap_or_default(), submenu };
    let by = if args[2] != 0 { MF_BYPOSITION } else { 0 };
    let location = locate(ctx, args[0], args[1], by);
    let mut shared = ctx.shared.borrow_mut();
    let (target, index) = location.unwrap_or((args[0], usize::MAX));
    let Some(record) = shared.gui.menus.get_mut(&target) else { return 0 };
    let at = index.min(record.items.len());
    record.items.insert(at, item);
    shared.gui.mark_dirty();
    1
}

/// SetMenuItemInfo(menu, item, by position, MENUITEMINFO*): the item
/// named (by command, in submenus too) takes what the mask says.
pub(super) fn set_menu_item_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], wide: bool) -> u32 {
    let info = args[3];
    let mask = mii(memory, info, 1);
    let kind = mii(memory, info, 2);
    let state = mii(memory, info, 3);
    let id = mii(memory, info, 4);
    let submenu = mii(memory, info, 5);
    let text = info_text(ctx, memory, info, mask, kind, wide);
    let by = if args[2] != 0 { MF_BYPOSITION } else { 0 };
    let Some((menu, index)) = locate(ctx, args[0], args[1], by) else { return 0 };
    let mut shared = ctx.shared.borrow_mut();
    let Some(item) = shared.gui.menus.get_mut(&menu).and_then(|m| m.items.get_mut(index)) else { return 0 };
    if mask & (MIIM_TYPE | MIIM_FTYPE) != 0 {
        item.flags = (item.flags & !TYPE_FLAGS) | (kind & TYPE_FLAGS);
    }
    if let Some(text) = text {
        item.text = text;
    }
    if mask & MIIM_STATE != 0 {
        item.flags = (item.flags & !STATE_FLAGS) | (state & STATE_FLAGS);
    }
    if mask & MIIM_ID != 0 {
        item.id = id;
    }
    if mask & MIIM_SUBMENU != 0 {
        item.submenu = submenu;
        if submenu != 0 {
            item.flags |= MF_POPUP;
        } else {
            item.flags &= !MF_POPUP;
        }
    }
    // A menu bar's item changed: its frame is drawn again.
    if let Some(owner) = shared.gui.windows.iter().find(|w| w.menu == menu).map(|w| w.hwnd) {
        if let Some(w) = shared.gui.window_mut(owner) {
            w.nc_dirty = true;
        }
    }
    shared.gui.mark_dirty();
    1
}

/// GetMenuItemInfo(menu, item, by position, MENUITEMINFO*): what the mask
/// asks for. The text (MIIM_STRING, or MIIM_TYPE of a string item) goes
/// to dwTypeData, cut to cch characters with its NUL, whole to a W
/// caller and in the code page to an A one; cch becomes the characters
/// given, or the text's length in the caller's characters when there is
/// no buffer (#771).
pub(super) fn get_menu_item_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], wide: bool) -> u32 {
    let by = if args[2] != 0 { MF_BYPOSITION } else { 0 };
    let item = locate(ctx, args[0], args[1], by).and_then(|(menu, index)| ctx.shared.borrow().gui.menus.get(&menu).and_then(|m| m.items.get(index).cloned()));
    let Some(item) = item else { return 0 };
    let info = args[3];
    let mask = mii(memory, info, 1);
    let kind = item.flags & TYPE_FLAGS;
    let state = item.flags & STATE_FLAGS;
    if mask & (MIIM_TYPE | MIIM_FTYPE) != 0 {
        set_mii(memory, info, 2, kind);
    }
    if mask & MIIM_STATE != 0 {
        set_mii(memory, info, 3, state);
    }
    if mask & MIIM_ID != 0 {
        set_mii(memory, info, 4, item.id);
    }
    if mask & MIIM_SUBMENU != 0 {
        set_mii(memory, info, 5, item.submenu);
    }
    if mask & MIIM_CHECKMARKS != 0 {
        set_mii(memory, info, 6, 0);
        set_mii(memory, info, 7, 0);
    }
    if mask & MIIM_DATA != 0 {
        set_mii(memory, info, 8, 0);
    }
    if mask & (MIIM_TYPE | MIIM_STRING) != 0 {
        if kind & (MF_BITMAP | MF_OWNERDRAW | MF_SEPARATOR) == 0 {
            let (va, capacity) = (mii(memory, info, 9), mii(memory, info, 10));
            let (count, _) = give_text(ctx, memory, &item.text, va, capacity, wide);
            set_mii(memory, info, 10, count);
        } else {
            set_mii(memory, info, 10, 0);
        }
    }
    1
}
