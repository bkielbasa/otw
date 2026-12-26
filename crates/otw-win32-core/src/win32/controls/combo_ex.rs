//! ComboBoxEx32: the extended combo box.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Whether windows of class `name` are combo boxes (ComboBoxEx32 is one,
/// with the extended messages on top).
pub fn is_combo_class(name: &str) -> bool {
    name.eq_ignore_ascii_case("ComboBox") || name.eq_ignore_ascii_case("ComboBoxEx32")
}

/// COMBOBOXEXITEM: mask, iItem, pszText, cchTextMax, iImage,
/// iSelectedImage, iOverlay, iIndent, lParam.
pub(super) const COMBOBOXEXITEM: crate::win32::x64::Layout = crate::win32::x64::Layout::new(&[
    crate::win32::x64::F::D,
    crate::win32::x64::F::P,
    crate::win32::x64::F::P,
    crate::win32::x64::F::D,
    crate::win32::x64::F::D,
    crate::win32::x64::F::D,
    crate::win32::x64::F::D,
    crate::win32::x64::F::D,
    crate::win32::x64::F::P,
]);
pub(super) const CBEIF_TEXT: u32 = 0x1;
const CBEIF_LPARAM: u32 = 0x20;

/// Whether notifications sent to `parent` should be the UTF-16 kind: as
/// the program's window that gets them in the end wants (controls of the
/// system's own, a rebar say, pass them on to their parents).
pub fn notifies_wide(ctx: &ApiContext, parent: u32) -> bool {
    let mut hwnd = parent;
    for _ in 0..16 {
        let Some((proc_va, up)) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.wndproc, w.parent)) else {
            return false;
        };
        if !ctx.procs.contains_key(&proc_va) {
            return crate::win32::unicode::is_unicode_proc(ctx, proc_va);
        }
        hwnd = up;
    }
    false
}

/// Send CBEN_ENDEDITA/W (NMCBEENDEDIT: NMHDR, fChanged, iNewSelection,
/// szText[260], iWhy) to the parent, in its character set.
fn combo_ex_end_edit(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, why: u32) {
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(w) if w.parent != 0 => (w.parent, w.id),
        _ => return,
    };
    let text = combo_text(ctx, hwnd);
    let wide = notifies_wide(ctx, parent);
    let x64 = memory.ptr_size() == 8;
    let header = crate::win32::x64::NMHDR.size(x64);
    let chars = 260u32;
    let size = header + 8 + chars * if wide { 2 } else { 1 } + 4;
    let block = user::scratch(ctx, size);
    if block == 0 {
        return;
    }
    let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
    let nmhdr = crate::win32::x64::View::new(memory, &crate::win32::x64::NMHDR, block);
    let code = if wide { -806i32 } else { -805i32 } as u32;
    for (field, value) in [hwnd, id, code].into_iter().enumerate() {
        nmhdr.set(memory, field, value);
    }
    let _ = memory.write_u32(block + header, 1); // fChanged
    let _ = memory.write_u32(block + header + 4, u32::MAX); // iNewSelection: typed
    let mut text = text;
    text.truncate(chars as usize - 1);
    let at = block + header + 8;
    if wide {
        crate::win32::unicode::write_wide(memory, at, &crate::win32::unicode::ansi_to_wide(&text), true);
    } else {
        let _ = write_cstr(memory, at, &text);
    }
    let _ = memory.write_u32(at + chars * if wide { 2 } else { 1 }, why);
    send(ctx, memory, parent, 0x004E, id, block);
    user::free_scratch(ctx, block);
}

/// The extended combo box (`ComboBoxEx32`): a combo box (its own edit
/// field, which CBEM_GETEDITCONTROL hands out) taking COMBOBOXEXITEMs.
/// Its items' images: `combo_ex_images` (#2214).
pub fn combo_ex_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    ensure_combo_parts(ctx, memory, hwnd, msg);
    // (Its items are its list window's, #861.)
    let list = list_of(ctx, hwnd);
    // (The COMBOBOXEXITEM whole, its pointer-sized fields whole: a 64-bit
    // program's above 4 GiB, its lParam all of it, #2082. x64 offsets:
    // mask 0, iItem 8, pszText 16, cchTextMax 24, lParam 48; 56 bytes.)
    let at = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
    let whole = |memory: &mut dyn GuestMemory, index: usize| crate::win32::x64::View::new_at(memory, &COMBOBOXEXITEM, at).get(memory, index);
    let field = |memory: &mut dyn GuestMemory, index: usize| whole(memory, index) as u32;
    match msg {
        // CBEM_GETCOMBOCONTROL: the ComboBox it holds (#2343; a
        // CBS_SIMPLE one's the control itself); CBEM_GETEDITCONTROL: its
        // edit (#861).
        0x0406 => match super::combo_ex_inner::inner_of(ctx, hwnd) {
            0 => hwnd,
            inner => inner,
        },
        0x0407 => edit_of(ctx, hwnd),
        // CBEM_INSERTITEMA/W: the text, at iItem (-1: the end).
        0x0401 | 0x040B => {
            let wide = msg == 0x040B;
            // (CBEM_INSERTITEMW's text whole, #677.)
            let units = if field(memory, 0) & CBEIF_TEXT != 0 {
                let va = whole(memory, 2);
                // (LPSTR_TEXTCALLBACK: -1 whole, or its low half.)
                if va < 0x10000 || va == u64::MAX || va == u64::from(u32::MAX) {
                    Vec::new()
                } else if wide {
                    crate::win32::unicode::read_wstr_at(memory, va)
                } else {
                    crate::win32::unicode::ansi_to_wide(&crate::win32::read_cstr_at(memory, va))
                }
            } else {
                Vec::new()
            };
            let index = field(memory, 1) as i32;
            let data = if field(memory, 0) & CBEIF_LPARAM != 0 { whole(memory, 8) } else { 0 };
            let (text, data, wide_text) = list_item(units, data);
            let mask = field(memory, 0);
            let images = super::combo_ex_images::ExItem::default().merged(mask, [4, 5, 6, 7].map(|i| field(memory, i) as i32));
            let at = {
                let mut shared = ctx.shared.borrow_mut();
                let Some(w) = shared.gui.window_mut(list) else { return u32::MAX };
                let at = if index < 0 { w.control.items.len() } else { (index as usize).min(w.control.items.len()) };
                w.control.items.insert(at, (text, data, wide_text));
                lb_insert_row(w, at, 0);
                at
            };
            // (Its images, and CBEN_INSERTITEM: the item as given, iItem
            // where it went, #2214.)
            super::combo_ex_images::insert(ctx, hwnd, at, images);
            super::combo_ex_images::notify_inserted(ctx, memory, hwnd, mask, at as i32, images, data);
            redraw(ctx, hwnd);
            at as u32
        }
        // CBEM_GETITEMA/W: the text of iItem (-1: the edit field's).
        0x0404 | 0x040D => {
            let wide = msg == 0x040D;
            let index = field(memory, 1) as i32;
            // (CBEIF_LPARAM: the item's lParam, whole, #2082.)
            if field(memory, 0) & CBEIF_LPARAM != 0 && index >= 0 {
                let data = ctx.shared.borrow().gui.window(list).and_then(|w| w.control.items.get(index as usize).map(|item| item.1));
                if let Some(data) = data {
                    crate::win32::x64::View::new_at(memory, &COMBOBOXEXITEM, at).set_wide(memory, 8, data);
                }
            }
            // (Its images and indent, a callback's asked of the parent,
            // #2214.)
            let mask = field(memory, 0);
            let wanted = mask & (super::combo_ex_images::CBEIF_IMAGE | super::combo_ex_images::CBEIF_SELECTEDIMAGE | super::combo_ex_images::CBEIF_OVERLAY | super::combo_ex_images::CBEIF_INDENT);
            if wanted != 0 && index >= 0 {
                if let Some(item) = super::combo_ex_images::resolved(ctx, memory, hwnd, index as usize, wanted) {
                    let view = crate::win32::x64::View::new_at(memory, &COMBOBOXEXITEM, at);
                    for (flag, field, value) in [(0x2, 4, item.image), (0x4, 5, item.selected), (0x8, 6, item.overlay), (0x10, 7, item.indent)] {
                        if wanted & flag != 0 {
                            view.set(memory, field, value as u32);
                        }
                    }
                }
            }
            if field(memory, 0) & CBEIF_TEXT == 0 {
                return 1;
            }
            // (UTF-16 whole for CBEM_GETITEMW, #677.)
            let units = if index < 0 {
                combo_field_text(ctx, memory, hwnd).1
            } else {
                ctx.shared
                    .borrow()
                    .gui
                    .window(list)
                    .and_then(|w| w.control.items.get(index as usize).map(item_units))
                    .unwrap_or_default()
            };
            let (va, capacity) = (whole(memory, 2), field(memory, 3));
            if va != 0 && capacity > 0 {
                let mut units = units;
                units.truncate(capacity as usize - 1);
                if wide {
                    crate::win32::unicode::write_wide_at(memory, va, &units, true);
                } else {
                    let _ = crate::win32::write_cstr_at(memory, va, &crate::win32::unicode::ansi_per_unit(&units));
                }
            }
            1
        }
        // CBEM_SETITEMA/W: the item's lParam (CBEIF_LPARAM, whole,
        // #2082) and its text (CBEIF_TEXT, not LPSTR_TEXTCALLBACK).
        0x0405 | 0x040C => {
            let (mask, index) = (field(memory, 0), field(memory, 1) as i32);
            let data = (mask & CBEIF_LPARAM != 0).then(|| whole(memory, 8));
            let va = whole(memory, 2);
            let units = (mask & CBEIF_TEXT != 0 && va >= 0x10000 && va != u64::MAX && va != u64::from(u32::MAX)).then(|| {
                if msg == 0x040C {
                    crate::win32::unicode::read_wstr_at(memory, va)
                } else {
                    crate::win32::unicode::ansi_to_wide(&crate::win32::read_cstr_at(memory, va))
                }
            });
            // (Its images, -1 the field's own item's, #2214.)
            let fields = [4, 5, 6, 7].map(|i| field(memory, i) as i32);
            super::combo_ex_images::set(ctx, hwnd, index, mask, fields);
            if index < 0 {
                redraw(ctx, hwnd);
            }
            let mut shared = ctx.shared.borrow_mut();
            let Some(item) = shared.gui.window_mut(list).and_then(|w| w.control.items.get_mut(usize::try_from(index).ok()?)) else { return 0 };
            if let Some(units) = units {
                *item = list_item(units, item.1);
            }
            if let Some(data) = data {
                item.1 = data;
            }
            drop(shared);
            redraw(ctx, hwnd);
            1
        }
        // CBEM_SETIMAGELIST: the images its items draw (the one before
        // answered); CBEM_GETIMAGELIST (#2214).
        0x0402 => super::combo_ex_images::set_image_list(ctx, memory, hwnd, lparam),
        0x0403 => super::combo_ex_images::image_list(ctx, hwnd),
        // CBEM_DELETEITEM (CB_DELETESTRING): CBEN_DELETEITEM with the
        // item's lParam, then its images go with it.
        0x0144 => {
            let data = ctx.shared.borrow().gui.window(list).and_then(|w| w.control.items.get(wparam as usize).map(|i| i.1));
            let result = combo_proc(ctx, memory, hwnd, msg, wparam, lparam);
            if let Some(data) = data {
                super::combo_ex_images::remove(ctx, hwnd, wparam as usize);
                super::combo_ex_images::notify_deleted(ctx, memory, hwnd, wparam as i32, data);
            }
            result
        }
        // CB_RESETCONTENT
        0x014B => {
            super::combo_ex_images::clear(ctx, hwnd);
            combo_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        user::WM_NCDESTROY => {
            super::combo_ex_images::forget(ctx, hwnd);
            combo_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        // CBEM_SETEXSTYLE/SETEXTENDEDSTYLE, CBEM_GETEXSTYLE,
        // CBEM_HASEDITCHANGED, CCM_SETUNICODEFORMAT, CCM_SETWINDOWTHEME:
        // accepted (nothing before).
        0x0408 | 0x040E | 0x0409 | 0x040A | 0x2005 | 0x200B => 0,
        // CCM_GETUNICODEFORMAT
        0x2006 => 1,
        // Enter in the edit field ends editing: CBEN_ENDEDIT tells the
        // parent the text (7-Zip goes to the path typed).
        WM_KEYDOWN if wparam == 0x0D => {
            combo_ex_end_edit(ctx, memory, hwnd, 2); // CBENF_RETURN
            0
        }
        _ => combo_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

pub fn is_combo_window(w: &crate::win32::GuestWindow) -> bool {
    w.combo || is_combo_class(&w.class)
}
