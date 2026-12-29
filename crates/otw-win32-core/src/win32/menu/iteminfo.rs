//! An item's text in and out of the program's memory, and MENUITEMINFO.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Item text in and out ─────────────────────────────────────────────────

/// A string a menu function was given: UTF-16 from a W function, else as
/// `text_from_a` takes it.
/// `va` whole: a 64-bit program's may be above 4 GiB (#2028).
pub(super) fn read_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Vec<u16> {
    if wide {
        crate::win32::unicode::read_wstr_at(memory, va)
    } else {
        let bytes = crate::win32::read_cstr_at(memory, va);
        text_from_a(ctx, memory, &bytes)
    }
}

/// Give an item's text to a buffer of `capacity` characters at `buffer`,
/// as GetMenuString and GetMenuItemInfo do: UTF-16 to a W caller, as
/// `text_to_a` makes it to an A one, cut to the buffer with its NUL. No
/// buffer (or no room): nothing written. Returns the characters written,
/// or the text's length in the caller's characters when nothing was, and
/// whether it was written. `buffer` whole (#2028).
pub(super) fn give_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, units: &[u16], buffer: u64, capacity: u32, wide: bool) -> (u32, bool) {
    if wide {
        if buffer == 0 || capacity == 0 {
            return (units.len() as u32, false);
        }
        let n = units.len().min(capacity as usize - 1);
        crate::win32::unicode::write_wide_at(memory, buffer, &units[..n], true);
        (n as u32, true)
    } else {
        let bytes = text_to_a(ctx, memory, units);
        if buffer == 0 || capacity == 0 {
            return (bytes.len() as u32, false);
        }
        let n = bytes.len().min(capacity as usize - 1);
        let _ = crate::win32::write_cstr_at(memory, buffer, &bytes[..n]);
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
const MIIM_BITMAP: u32 = 0x80;
const MIIM_FTYPE: u32 = 0x100;

/// An item's type flags (MFT_*: bitmap, owner-drawn, separator, breaks,
/// radio check, right-justified) and state flags (MFS_*).
const TYPE_FLAGS: u32 = 0x800 | 0x200 | 0x100 | 0x4 | 0x20 | 0x40 | 0x4000;
const STATE_FLAGS: u32 = 0x3 | 0x8 | 0x80 | 0x1000;

/// MENUITEMINFO field `index` in the process's layout: cbSize, fMask,
/// fType, fState, wID, hSubMenu, hbmpChecked, hbmpUnchecked, dwItemData,
/// dwTypeData, cch, hbmpItem.
/// (The MENUITEMINFO at its whole address: a 64-bit program's may be
/// above 4 GiB, #2028.)
pub(super) fn mii(memory: &mut dyn GuestMemory, info: impl Into<u64>, index: usize) -> u32 {
    crate::win32::x64::View::new_at(memory, &crate::win32::x64::MENUITEMINFO, info.into()).get32(memory, index)
}

pub(super) fn set_mii(memory: &mut dyn GuestMemory, info: impl Into<u64>, index: usize, value: u32) {
    crate::win32::x64::View::new_at(memory, &crate::win32::x64::MENUITEMINFO, info.into()).set(memory, index, value);
}

/// A pointer-sized MENUITEMINFO field whole (dwItemData, hbmpItem, a
/// bitmap in dwTypeData).
fn mii_wide(memory: &mut dyn GuestMemory, info: u64, index: usize) -> u64 {
    crate::win32::x64::View::new_at(memory, &crate::win32::x64::MENUITEMINFO, info).get(memory, index)
}

fn set_mii_wide(memory: &mut dyn GuestMemory, info: u64, index: usize, value: u64) {
    crate::win32::x64::View::new_at(memory, &crate::win32::x64::MENUITEMINFO, info).set_wide(memory, index, value);
}

/// The mask a MENUITEMINFO of its cbSize can say: the old one (44 bytes,
/// 72 in a 64-bit process) has no hbmpItem, and MIIM_BITMAP is left
/// out (the field after it is not written, mdi1557 round m).
fn usable_mask(memory: &mut dyn GuestMemory, info: u64) -> u32 {
    let mask = mii(memory, info, 1);
    let full = crate::win32::x64::MENUITEMINFO.size(memory.ptr_size() == 8);
    if mii(memory, info, 0) < full {
        mask & !MIIM_BITMAP
    } else {
        mask
    }
}

/// hbmpItem values below this are HBMMENU_* (HBMMENU_CALLBACK -1 too).
fn magic_bitmap(bitmap: u64) -> bool {
    (bitmap as i64) >= -1 && bitmap != 0 && bitmap < 12
}

/// Whether MIIM_TYPE shows an item as a bitmap one (MFT_BITMAP added, its
/// hbmpItem in dwTypeData, its text not given): one made a bitmap item,
/// or one with a bitmap other than HBMMENU_POPUP_CLOSE .. _MINIMIZE (8 to
/// 11), text or not (mdi1557 rounds m and x: a maximized child's items in
/// the frame's bar say MFT_BITMAP there, not to MIIM_FTYPE).
fn type_shows_bitmap(item: &MenuItem) -> bool {
    item.flags & MF_BITMAP != 0 || (item.bitmap != 0 && !(8..=11).contains(&item.bitmap))
}

/// GetMenuState's flags of an item: its type and state, MF_BITMAP when it
/// was made a bitmap item or has a bitmap and no text, 0x20000000 when its
/// bitmap is an HBMMENU_* value (mdi1557 rounds m and x). (A submenu's
/// item: the low byte of these.)
pub(super) fn menu_state(item: &MenuItem) -> u32 {
    let mut flags = item.flags & 0xFFFF;
    if item.flags & MF_BITMAP != 0 || (item.bitmap != 0 && item.text.is_empty()) {
        flags |= MF_BITMAP;
    }
    if magic_bitmap(item.bitmap) {
        flags |= 0x2000_0000;
    }
    flags
}

/// What a MENUITEMINFO sets of an item's text and bitmap: the text with
/// MIIM_STRING, or MIIM_TYPE of a string item (MFT_STRING, which takes
/// the bitmap away); the bitmap with MIIM_BITMAP, or MIIM_TYPE with
/// MFT_BITMAP (from dwTypeData). None: left as it was.
fn info_text_and_bitmap(ctx: &ApiContext, memory: &mut dyn GuestMemory, info: u64, mask: u32, kind: u32, wide: bool) -> (Option<Vec<u16>>, Option<u64>) {
    let typed_string = mask & MIIM_TYPE != 0 && kind & (MF_BITMAP | MF_OWNERDRAW | MF_SEPARATOR) == 0;
    let string = mask & MIIM_STRING != 0 || typed_string;
    // (dwTypeData whole: a 64-bit program's text may be above 4 GiB.)
    let va = mii_wide(memory, info, 9);
    let text = (string && va >= 0x10000).then(|| read_text(ctx, memory, va, wide));
    let bitmap = if mask & MIIM_TYPE != 0 && kind & MF_BITMAP != 0 {
        Some(mii_wide(memory, info, 9))
    } else if mask & MIIM_BITMAP != 0 {
        Some(mii_wide(memory, info, 11))
    } else if typed_string {
        Some(0)
    } else {
        None
    };
    (text, bitmap)
}

/// InsertMenuItem(menu, item, by position, MENUITEMINFO*): an item of the
/// info's type, state, ID or submenu, text, bitmap and data, before the
/// item named (at the end when there is none).
pub(super) fn insert_menu_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], wide: bool) -> u32 {
    let info = crate::win32::x64::whole_arg(ctx, args, 3);
    let mask = usable_mask(memory, info);
    let kind = if mask & (MIIM_TYPE | MIIM_FTYPE) != 0 { mii(memory, info, 2) } else { 0 };
    let state = if mask & MIIM_STATE != 0 { mii(memory, info, 3) } else { 0 };
    let id = if mask & MIIM_ID != 0 { mii(memory, info, 4) } else { 0 };
    let submenu = if mask & MIIM_SUBMENU != 0 { mii(memory, info, 5) } else { 0 };
    if !super::popup_id::submenu_taken(ctx, submenu) {
        return 0;
    }
    let data = if mask & MIIM_DATA != 0 { mii_wide(memory, info, 8) } else { 0 };
    let (text, bitmap) = info_text_and_bitmap(ctx, memory, info, mask, kind, wide);
    let bitmap = bitmap.unwrap_or(0);
    let mut flags = (kind & TYPE_FLAGS) | (state & STATE_FLAGS);
    if submenu != 0 {
        flags |= MF_POPUP;
    }
    if text.is_none() && bitmap == 0 && flags & (MF_BITMAP | MF_OWNERDRAW | MF_SEPARATOR) == 0 {
        flags |= MF_SEPARATOR; // nothing to show: a separator
    }
    if flags & MF_SEPARATOR != 0 {
        flags |= MF_GRAYED | MF_DISABLED; // (`rev2806.c menus`, #2726)
    }
    let mut item = MenuItem { flags, id, text: text.unwrap_or_default(), submenu, bitmap, data, measured: None };
    let by = if args[2] != 0 { MF_BYPOSITION } else { 0 };
    let location = locate(ctx, args[0], args[1], by);
    let mut shared = ctx.shared.borrow_mut();
    let (target, index) = location.unwrap_or((args[0], usize::MAX));
    if !shared.gui.menus.contains_key(&target) {
        return 0;
    }
    item.submenu = super::popup_id::submenu_for(&mut shared.gui, target, item.submenu);
    let record = shared.gui.menus.get_mut(&target).unwrap();
    // (At the end: before the buttons a menu bar ends in, #2261.)
    let at = if location.is_none() { super::bar_end::end_place(record, &item) } else { index.min(record.items.len()) };
    record.items.insert(at, item);
    shared.gui.mark_dirty();
    1
}

/// SetMenuItemInfo(menu, item, by position, MENUITEMINFO*): the item
/// named (by command, in submenus too) takes what the mask says.
pub(super) fn set_menu_item_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], wide: bool) -> u32 {
    let info = crate::win32::x64::whole_arg(ctx, args, 3);
    let mask = usable_mask(memory, info);
    let kind = mii(memory, info, 2);
    let state = mii(memory, info, 3);
    let id = mii(memory, info, 4);
    let submenu = mii(memory, info, 5);
    let data = mii_wide(memory, info, 8);
    let (text, bitmap) = info_text_and_bitmap(ctx, memory, info, mask, kind, wide);
    let by = if args[2] != 0 { MF_BYPOSITION } else { 0 };
    let Some((menu, index)) = locate(ctx, args[0], args[1], by) else { return 0 };
    if mask & MIIM_SUBMENU != 0 && !super::popup_id::submenu_taken(ctx, submenu) {
        return 0;
    }
    let mut shared = ctx.shared.borrow_mut();
    if !shared.gui.menus.get(&menu).is_some_and(|m| index < m.items.len()) {
        return 0;
    }
    let submenu = if mask & MIIM_SUBMENU != 0 {
        super::popup_id::submenu_for(&mut shared.gui, menu, submenu)
    } else {
        0
    };
    let item = &mut shared.gui.menus.get_mut(&menu).unwrap().items[index];
    let separator = item.flags & MF_SEPARATOR != 0;
    let textless = text.is_none() && item.text.is_empty();
    if mask & (MIIM_TYPE | MIIM_FTYPE) != 0 {
        item.flags = (item.flags & !TYPE_FLAGS) | (kind & TYPE_FLAGS);
    }
    // (Another look: its owner is asked its size again.)
    if mask & (MIIM_TYPE | MIIM_FTYPE | MIIM_STRING | MIIM_BITMAP) != 0 {
        item.measured = None;
    }
    if let Some(text) = text {
        item.text = text;
    }
    if let Some(bitmap) = bitmap {
        item.bitmap = bitmap;
    }
    // A separator stays one until it has something to show, and is
    // disabled, also as a string later (`rev2806.c separators`, #2726).
    if separator && textless && item.bitmap == 0 && item.flags & (MF_BITMAP | MF_OWNERDRAW) == 0 {
        item.flags |= MF_SEPARATOR;
    }
    if item.flags & MF_SEPARATOR != 0 {
        item.flags |= MF_GRAYED | MF_DISABLED;
    }
    if mask & MIIM_DATA != 0 {
        item.data = data;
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
    let info = crate::win32::x64::whole_arg(ctx, args, 3);
    let mask = usable_mask(memory, info);
    let kind = item.flags & TYPE_FLAGS;
    let state = item.flags & STATE_FLAGS;
    // (MIIM_TYPE alone: a bitmap shown is MFT_BITMAP, round m.)
    let typed_bitmap = mask & MIIM_TYPE != 0 && mask & MIIM_FTYPE == 0 && type_shows_bitmap(&item);
    if mask & (MIIM_TYPE | MIIM_FTYPE) != 0 {
        set_mii(memory, info, 2, if typed_bitmap { kind | MF_BITMAP } else { kind });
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
        set_mii_wide(memory, info, 8, item.data);
    }
    // (MIIM_TYPE gives hbmpItem too, in a structure that has it: round m.)
    let has_bitmap_field = mii(memory, info, 0) >= crate::win32::x64::MENUITEMINFO.size(memory.ptr_size() == 8);
    if mask & MIIM_BITMAP != 0 || (mask & MIIM_TYPE != 0 && has_bitmap_field) {
        set_mii_wide(memory, info, 11, item.bitmap);
    }
    // The text: MIIM_STRING's whatever the item's type; MIIM_TYPE's of a
    // string item, or for a bitmap or owner-drawn one its bitmap in
    // dwTypeData and the text's length in cch (round m).
    let typed_other = mask & MIIM_TYPE != 0 && mask & MIIM_STRING == 0 && (typed_bitmap || kind & (MF_BITMAP | MF_OWNERDRAW) != 0);
    if typed_other {
        set_mii_wide(memory, info, 9, item.bitmap);
        let length = text_length(ctx, memory, &item.text, wide);
        set_mii(memory, info, 10, length);
    } else if mask & MIIM_STRING != 0 || (mask & MIIM_TYPE != 0 && kind & MF_SEPARATOR == 0) {
        let (va, capacity) = (mii_wide(memory, info, 9), mii(memory, info, 10));
        let (count, _) = give_text(ctx, memory, &item.text, va, capacity, wide);
        set_mii(memory, info, 10, count);
    } else if mask & MIIM_TYPE != 0 {
        set_mii(memory, info, 10, 0);
    }
    1
}

/// An item's text's length in the caller's characters.
fn text_length(ctx: &ApiContext, memory: &mut dyn GuestMemory, units: &[u16], wide: bool) -> u32 {
    give_text(ctx, memory, units, 0, 0, wide).0
}
