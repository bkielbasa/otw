//! ComboBoxEx32: the extended combo box.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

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
pub(super) use super::combo_ex_images::CBEIF_TEXT;
const CBEIF_LPARAM: u32 = 0x20;

const CBENF_KILLFOCUS: u32 = 1;
const CBENF_RETURN: u32 = 2;
const CBENF_ESCAPE: u32 = 3;
const CBENF_DROPDOWN: u32 = 4;

/// The item whose text the control's Edit holds (-1: none): whatever the
/// letters' case, unless CBES_EX_CASESENSITIVE.
fn typed_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> i32 {
    let exact = super::combo_ex_images::flags(ctx, hwnd, |f| f.style) & super::combo_ex_inner::CBES_EX_CASESENSITIVE != 0;
    let Some(text) = ctx.shared.borrow().gui.window(edit_of(ctx, hwnd)).map(edit_units) else { return -1 };
    item_with_text(ctx, memory, hwnd, &text, exact, 0)
}

/// The first item from `first` on whose text is `text` (-1: none),
/// whatever the letters' case unless `exact`; a callback's text is the
/// parent's (CBEN_GETDISPINFO, mask CBEIF_TEXT: cbex2423.c).
fn item_with_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, text: &[u16], exact: bool, first: usize) -> i32 {
    let fold = |units: &[u16]| if exact { units.to_vec() } else { String::from_utf16_lossy(units).to_lowercase().encode_utf16().collect() };
    let wanted = fold(text);
    let count = super::combo_ex_images::count(ctx, hwnd);
    (0..count).map(|n| (first + n) % count).find(|&at| super::combo_ex_images::text_of(ctx, memory, hwnd, at).is_some_and(|units| fold(&units) == wanted)).map_or(-1, |at| at as i32)
}

/// CB_GETLBTEXT and CB_GETLBTEXTLEN of the control (and of its ComboBox,
/// which answers as the control does): the item's text, which the
/// control keeps, and its length; CB_ERR for no such item.
/// `text`: CB_GETLBTEXT, into the buffer at `buffer`.
pub(super) fn item_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, text: bool, index: u32, buffer: u64) -> u32 {
    let Some(units) = super::combo_ex_images::text_of(ctx, memory, hwnd, index as usize) else { return u32::MAX };
    let ansi = crate::win32::unicode::ansi_per_unit(&units);
    if text {
        let _ = crate::win32::write_cstr_at(memory, buffer, &ansi);
        // (The UTF-16 text for a W caller, #677.)
        crate::win32::unicode::wide_reply(ctx, &ansi, &units);
    }
    ansi.len() as u32
}

/// The Edit's text ends being typed (#2362, cbex2362.c): the parent hears
/// CBEN_ENDEDIT with whether it changed since CBEN_BEGINEDIT and the item
/// that has that text, and the next focus in the Edit begins anew (not
/// after the list dropped with an item selected).
fn end_edit(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, why: u32, changed: bool) -> i32 {
    let selection = if why == CBENF_ESCAPE { -1 } else { typed_item(ctx, memory, hwnd) };
    super::combo_ex_images::flags(ctx, hwnd, |f| {
        f.changed = false;
        f.editing = why == CBENF_DROPDOWN && selection >= 0 && f.editing;
    });
    combo_ex_end_edit(ctx, memory, hwnd, why, changed, selection);
    selection
}

/// What the control's Edit told its ComboBox (WM_COMMAND `code`), taken
/// by the control as Windows' takes it there (#2362, cbex2362.c):
/// EN_CHANGE is CBN_EDITCHANGE from the control to its parent (also when
/// the control set the text itself), and CBEM_HASEDITCHANGED from then
/// on; EN_SETFOCUS selects the text whole and is CBEN_BEGINEDIT; with
/// EN_KILLFOCUS (the focus gone elsewhere than its ComboBox) the parent
/// hears CBEN_ENDEDIT (CBENF_KILLFOCUS), a selection whose text it is not
/// goes, and the ComboBox is told the focus left.
pub(super) fn edit_says(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32) {
    let (inner, edit) = (super::combo_ex_inner::inner_of(ctx, hwnd), edit_of(ctx, hwnd));
    match code {
        EN_CHANGE => {
            super::combo_ex_images::flags(ctx, hwnd, |f| f.changed = true);
            notify_parent(ctx, memory, hwnd, CBN_EDITCHANGE);
        }
        EN_SETFOCUS => {
            send(ctx, memory, edit, 0x00B1, 0, 0);
            send(ctx, memory, edit, 0x00B1, 0, u32::MAX);
            // (The ComboBox's themed border shows the focus, #2465.)
            redraw(ctx, inner);
            // (A typing begun has not changed the text yet.)
            if !super::combo_ex_images::flags(ctx, hwnd, |f| {
                f.focus = true;
                f.changed &= f.editing;
                core::mem::replace(&mut f.editing, true)
            }) {
                notify_code(ctx, memory, hwnd, -804);
            }
        }
        EN_KILLFOCUS => {
            let now = ctx.shared.borrow().gui.focus_hwnd;
            if now == inner {
                return;
            }
            let changed = super::combo_ex_images::flags(ctx, hwnd, |f| f.changed);
            let typed = end_edit(ctx, memory, hwnd, CBENF_KILLFOCUS, changed);
            let selected = send(ctx, memory, inner, 0x0147, 0, 0) as i32;
            if selected >= 0 && selected != typed {
                send(ctx, memory, inner, 0x014E, u32::MAX, 0);
            }
            send(ctx, memory, inner, WM_KILLFOCUS, now, 0);
        }
        _ => {}
    }
}

/// WM_NOTIFY `code` with a plain NMHDR from the control to its parent.
fn notify_code(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: i32) {
    let Some((parent, id)) = ctx.shared.borrow().gui.window(hwnd).filter(|w| w.parent != 0).map(|w| (w.parent, w.id)) else { return };
    let size = crate::win32::x64::NMHDR.size(memory.ptr_size() == 8);
    let block = user::scratch(ctx, size);
    if block == 0 {
        return;
    }
    let nmhdr = crate::win32::x64::View::new(memory, &crate::win32::x64::NMHDR, block);
    for (field, value) in [hwnd, id, code as u32].into_iter().enumerate() {
        nmhdr.set(memory, field, value);
    }
    send(ctx, memory, parent, 0x004E, id, block);
    user::free_scratch(ctx, block);
}

fn set_edit_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, edit: u32, units: &[u16]) {
    let ansi = crate::win32::unicode::ansi_per_unit(units);
    let buffer = user::scratch(ctx, ansi.len() as u32 + 1);
    if buffer != 0 {
        let _ = write_cstr(memory, buffer, &ansi);
        crate::win32::unicode::with_text(ctx, &ansi, units, || send(ctx, memory, edit, WM_SETTEXT, 0, buffer));
        user::free_scratch(ctx, buffer);
    }
}

/// The control's Edit shows the selected item's text, selected whole, as
/// Windows' control sets it (WM_SETTEXT, EM_SETSEL 0 0, EM_SETSEL 0 -1;
/// the parent hears CBN_EDITCHANGE of it, CBEM_HASEDITCHANGED does not).
fn show_selected(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let (list, edit) = (list_of(ctx, hwnd), edit_of(ctx, hwnd));
    if edit == 0 {
        return;
    }
    let selected = ctx.shared.borrow().gui.window(list).map_or(-1, |w| w.control.selected);
    let units = usize::try_from(selected).ok().and_then(|at| super::combo_ex_images::text_of(ctx, memory, hwnd, at)).unwrap_or_default();
    set_edit_text(ctx, memory, edit, &units);
    send(ctx, memory, edit, 0x00B1, 0, 0);
    send(ctx, memory, edit, 0x00B1, 0, u32::MAX);
    super::combo_ex_images::flags(ctx, hwnd, |f| f.changed = false);
}

/// What the control's ComboBox told it (WM_COMMAND CBN_`code`): the
/// control's parent hears each from the control, with its id (#2362,
/// cbex2362.c). The focus the ComboBox got goes on to the Edit
/// (CBN_SETFOCUS, CBN_CLOSEUP); as the list drops the typing ends
/// (CBEN_ENDEDIT, CBENF_DROPDOWN, fChanged 0) and the ComboBox has the
/// focus; an item chosen is the Edit's text before the parent hears
/// CBN_SELCHANGE; with CBN_KILLFOCUS a second CBEN_ENDEDIT (fChanged 0).
fn combo_says(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, inner: u32, code: u32) {
    let edit = edit_of(ctx, hwnd);
    if code == CBN_SELCHANGE {
        show_selected(ctx, memory, hwnd);
    }
    notify_parent(ctx, memory, hwnd, code);
    if edit == 0 || !user::is_window(ctx, edit) {
        return;
    }
    match code {
        super::combo::CBN_SETFOCUS | CBN_CLOSEUP => {
            set_focus(ctx, memory, edit);
        }
        CBN_DROPDOWN => {
            // (With no item of the Edit's text the ComboBox tells of the
            // focus it gets, CBN_SETFOCUS, which gives it back to the
            // Edit and begins anew; with one it keeps the focus quietly:
            // fitted to cbex2362.c's two drops, not to a rule known.)
            if end_edit(ctx, memory, hwnd, CBENF_DROPDOWN, false) < 0 {
                super::combo_ex_inner::has_focus(ctx, inner, false);
            }
            set_focus(ctx, memory, inner);
        }
        super::combo::CBN_KILLFOCUS => {
            end_edit(ctx, memory, hwnd, CBENF_KILLFOCUS, false);
        }
        _ => {}
    }
}

/// Send CBEN_ENDEDITA/W (NMCBEENDEDIT: NMHDR, fChanged, iNewSelection,
/// szText[260], iWhy) to the parent, in its character set.
fn combo_ex_end_edit(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, why: u32, changed: bool, selection: i32) {
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(w) if w.parent != 0 => (w.parent, w.id),
        _ => return,
    };
    let text = combo_text(ctx, hwnd);
    // (The W form: the Edit's text whole.)
    let units = ctx.shared.borrow().gui.window(edit_of(ctx, hwnd)).map(edit_units);
    let wide = sends_wide(ctx, hwnd);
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
    // fChanged (all ones for TRUE, as Windows' says it), iNewSelection.
    let _ = memory.write_u32(block + header, if changed { u32::MAX } else { 0 });
    let _ = memory.write_u32(block + header + 4, selection as u32);
    let mut text = text;
    text.truncate(chars as usize - 1);
    let at = block + header + 8;
    if wide {
        let mut units = units.unwrap_or_else(|| crate::win32::unicode::ansi_to_wide(&text));
        units.truncate(chars as usize - 1);
        crate::win32::unicode::write_wide(memory, at, &units, true);
    } else {
        let _ = write_cstr(memory, at, &text);
    }
    let _ = memory.write_u32(at + chars * if wide { 2 } else { 1 }, why);
    send(ctx, memory, parent, 0x004E, id, block);
    user::free_scratch(ctx, block);
}

/// The extended combo box (`ComboBoxEx32`): the window round a ComboBox
/// that is the combo box (`combo_ex_inner`, #2362), taking
/// COMBOBOXEXITEMs, with an Edit of its own in that ComboBox when it is
/// a CBS_DROPDOWN one (CBEM_GETEDITCONTROL). Its items' images:
/// `combo_ex_images` (#2214).
pub fn combo_ex_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    // WM_NOTIFYFORMAT, CCM_SETUNICODEFORMAT, CCM_GETUNICODEFORMAT (#2243).
    if let Some(answer) = format_message(ctx, memory, hwnd, msg, wparam, lparam) {
        return answer;
    }
    super::combo_ex_inner::ensure(ctx, memory, hwnd, msg);
    let inner = super::combo_ex_inner::inner_of(ctx, hwnd);
    let edit = edit_of(ctx, hwnd);
    // (A message passed on to the ComboBox, sent, its parameters whole.)
    let pass = |memory: &mut dyn GuestMemory, to: u32, msg_out: u32| {
        let (whole_wparam, whole_lparam) = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam);
        let whole = [u64::from(msg_out), whole_wparam, whole_lparam];
        crate::win32::x64::with_whole(ctx, &whole, || send(ctx, memory, to, msg_out, wparam, lparam))
    };
    // (The COMBOBOXEXITEM whole, its pointer-sized fields whole: a 64-bit
    // program's above 4 GiB, its lParam all of it, #2082. x64 offsets:
    // mask 0, iItem 8, pszText 16, cchTextMax 24, lParam 48; 56 bytes.)
    let at = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
    let whole = |memory: &mut dyn GuestMemory, index: usize| crate::win32::x64::View::new_at(memory, &COMBOBOXEXITEM, at).get(memory, index);
    let field = |memory: &mut dyn GuestMemory, index: usize| whole(memory, index) as u32;
    match msg {
        // CBEM_GETCOMBOCONTROL: the ComboBox it holds (#2343);
        // CBEM_GETEDITCONTROL: its Edit (a CBS_DROPDOWN one's; none else).
        0x0406 => inner,
        0x0407 => edit,
        // CBEM_INSERTITEMA/W: the text, at iItem (-1: the end).
        0x0401 | 0x040B => {
            let wide = msg == 0x040B;
            // (CBEM_INSERTITEMW's text whole, #677.)
            let text = if field(memory, 0) & CBEIF_TEXT != 0 {
                let va = whole(memory, 2);
                // (LPSTR_TEXTCALLBACK: -1 whole, or its low half.)
                if va == u64::MAX || va == u64::from(u32::MAX) {
                    None
                } else if va < 0x10000 {
                    Some(Vec::new())
                } else if wide {
                    Some(crate::win32::unicode::read_wstr_at(memory, va))
                } else {
                    Some(crate::win32::unicode::ansi_to_wide(&crate::win32::read_cstr_at(memory, va)))
                }
            } else {
                Some(Vec::new())
            };
            let index = field(memory, 1) as i32;
            let data = if field(memory, 0) & CBEIF_LPARAM != 0 { whole(memory, 8) } else { 0 };
            let mask = field(memory, 0);
            let images = super::combo_ex_images::ExItem::default().merged(mask, [4, 5, 6, 7].map(|i| field(memory, i) as i32));
            // (The control keeps the item; its ComboBox gets the record
            // as the data of an item without a text: CB_INSERTSTRING, as
            // Windows' control sends it, #2423.)
            let record = super::combo_ex_images::keep(ctx, memory, hwnd, super::combo_ex_images::Record { item: images, text, data });
            let at = crate::win32::x64::with_whole(ctx, &[0x014A, index as i64 as u64, record], || send(ctx, memory, inner, 0x014A, index as u32, record as u32));
            if super::combo_ex_images::token_at(ctx, hwnd, at as usize) != Some(record) {
                super::combo_ex_images::release(ctx, hwnd, record);
                return u32::MAX;
            }
            let at = at as usize;
            // (CBEN_INSERTITEM: the item as given, iItem where it went,
            // #2214.)
            // (iItem as it was given, -1 for the end: cbex2362.c.)
            super::combo_ex_images::notify_inserted(ctx, memory, hwnd, mask, if index < 0 { index } else { at as i32 }, images, data);
            redraw(ctx, inner);
            at as u32
        }
        // CBEM_GETITEMA/W: the text, images and lParam of iItem (-1: the
        // field's own, #2855).
        0x0404 | 0x040D => {
            let wide = msg == 0x040D;
            let index = field(memory, 1) as i32;
            // (No such item: 0 and nothing written, heidi2804.c's `items`.
            // The VCL's `TComboBoxEx` puts an item in when that is the
            // answer, and else sets it, #2798.)
            if index != -1 && (index < 0 || super::combo_ex_images::record(ctx, hwnd, index as usize).is_none()) {
                return 0;
            }
            let mask = field(memory, 0);
            let (own_item, own_data) = if index == -1 {
                super::combo_ex_images::field_stored(ctx, hwnd)
            } else {
                (super::combo_ex_images::ExItem::default(), 0)
            };
            // (CBEIF_LPARAM: the item's lParam, whole, #2082.)
            if mask & CBEIF_LPARAM != 0 {
                if index == -1 {
                    crate::win32::x64::View::new_at(memory, &COMBOBOXEXITEM, at).set_wide(memory, 8, own_data);
                } else if let Some(record) = super::combo_ex_images::record(ctx, hwnd, index as usize) {
                    crate::win32::x64::View::new_at(memory, &COMBOBOXEXITEM, at).set_wide(memory, 8, record.data);
                }
            }
            // (Its text, images and indent, a callback's asked of the
            // parent, #2214.)
            let wanted = mask & (CBEIF_TEXT | super::combo_ex_images::CBEIF_IMAGE | super::combo_ex_images::CBEIF_SELECTEDIMAGE | super::combo_ex_images::CBEIF_OVERLAY | super::combo_ex_images::CBEIF_INDENT);
            // (A callback's text: a buffer of the caller's cchTextMax.)
            let room = Some(field(memory, 3)).filter(|&room| room != 0 && room < 0x8000).unwrap_or(260);
            let shown = if wanted != 0 && index >= 0 { super::combo_ex_images::shown_in(ctx, memory, hwnd, index as usize, wanted, room) } else { None };
            if let Some(item) = if index == -1 { Some(own_item) } else { shown.as_ref().map(|(item, _)| *item) } {
                let view = crate::win32::x64::View::new_at(memory, &COMBOBOXEXITEM, at);
                for (flag, field, value) in [(0x2, 4, item.image), (0x4, 5, item.selected), (0x8, 6, item.overlay), (0x10, 7, item.indent)] {
                    if wanted & flag != 0 {
                        view.set(memory, field, value as u32);
                    }
                }
            }
            if mask & CBEIF_TEXT == 0 {
                return 1;
            }
            // (Without an Edit, CBEM_GETITEMW of item -1 leaves the buffer
            // as it was and CBEM_GETITEMA writes "", heidi2804.c, #2855.)
            if index < 0 && edit == 0 {
                let (va, capacity) = (whole(memory, 2), field(memory, 3));
                if !wide && va != 0 && capacity > 0 {
                    let _ = crate::win32::write_cstr_at(memory, va, &[]);
                }
                return 1;
            }
            // (UTF-16 whole for CBEM_GETITEMW, #677.)
            let units = if index < 0 { combo_field_text(ctx, memory, hwnd).1 } else { shown.map(|(_, text)| text).unwrap_or_default() };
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
            if index < -1 {
                return 0;
            }
            let data = (mask & CBEIF_LPARAM != 0).then(|| whole(memory, 8));
            let va = whole(memory, 2);
            let units = (mask & CBEIF_TEXT != 0 && va >= 0x10000 && va != u64::MAX && va != u64::from(u32::MAX)).then(|| {
                if msg == 0x040C {
                    crate::win32::unicode::read_wstr_at(memory, va)
                } else {
                    crate::win32::unicode::ansi_to_wide(&crate::win32::read_cstr_at(memory, va))
                }
            });
            // (Its images, -1 the field's own item's, #2214, #2855.)
            let fields = [4, 5, 6, 7].map(|i| field(memory, i) as i32);
            if index == -1 {
                super::combo_ex_images::set_field(ctx, hwnd, mask, fields, data);
                if edit != 0 {
                    if let Some(units) = units {
                        set_edit_text(ctx, memory, edit, &units);
                    }
                }
                redraw(ctx, inner);
                return if edit != 0 { 1 } else { u32::MAX };
            }
            // (The record stays the one it was: cbex2423.c.)
            let kept = super::combo_ex_images::change(ctx, hwnd, index as usize, |record| {
                record.item = record.item.merged(mask, fields);
                if let Some(units) = units {
                    record.text = Some(units);
                }
                if let Some(data) = data {
                    record.data = data;
                }
            });
            if kept {
                redraw(ctx, inner);
            }
            u32::from(kept)
        }
        // CBEM_SETIMAGELIST: the images its items draw (the one before
        // answered); CBEM_GETIMAGELIST (#2214).
        0x0402 => super::combo_ex_images::set_image_list(ctx, memory, hwnd, lparam),
        0x0403 => super::combo_ex_images::image_list(ctx, hwnd),
        user::WM_NCDESTROY => {
            super::combo_ex_images::forget(ctx, hwnd);
            def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        // CBEM_SETEXSTYLE/SETEXTENDEDSTYLE: the bits of the mask (wParam;
        // 0: all of them) as lParam has them, the style before answered;
        // the Edit takes its place again. CBEM_GETEXTENDEDSTYLE.
        0x0408 | 0x040E => {
            let before = super::combo_ex_images::flags(ctx, hwnd, |f| {
                let before = f.style;
                f.style = if wparam == 0 { lparam } else { before & !wparam | lparam & wparam };
                before
            });
            super::combo_ex_inner::place_edit(ctx, memory, hwnd);
            redraw(ctx, inner);
            before
        }
        0x0409 => super::combo_ex_images::flags(ctx, hwnd, |f| f.style),
        // CBEM_HASEDITCHANGED: all ones once the Edit's text changed.
        0x040A => {
            if super::combo_ex_images::flags(ctx, hwnd, |f| f.changed) {
                u32::MAX
            } else {
                0
            }
        }
        // The parent says which notifications it wants (#2243).
        WM_CREATE => {
            ask_format(ctx, memory, hwnd);
            def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        // CCM_SETWINDOWTHEME: accepted.
        0x200B => 0,
        // Its Edit's keys (the Edit hands them over: `edit_proc`).
        // Return ends the typing: CBEN_ENDEDIT (CBENF_RETURN) tells the
        // parent the text (7-Zip goes to the path typed), and an item
        // with that text is selected (CB_SETCURSEL to the control).
        // Escape: CBEN_ENDEDIT (CBENF_ESCAPE, fChanged 0, no item) and
        // the selection goes. The others are the ComboBox's.
        WM_KEYDOWN if wparam == 0x0D && edit != 0 => {
            let changed = super::combo_ex_images::flags(ctx, hwnd, |f| f.changed);
            let typed = end_edit(ctx, memory, hwnd, CBENF_RETURN, changed);
            if typed >= 0 && user::is_window(ctx, hwnd) {
                send(ctx, memory, hwnd, 0x014E, typed as u32, 0);
            }
            1
        }
        WM_KEYDOWN if wparam == 0x1B && edit != 0 => {
            end_edit(ctx, memory, hwnd, CBENF_ESCAPE, false);
            if user::is_window(ctx, inner) && send(ctx, memory, inner, 0x0147, 0, 0) != u32::MAX {
                send(ctx, memory, inner, 0x014E, u32::MAX, 0);
            }
            1
        }
        WM_KEYDOWN | WM_CHAR => send(ctx, memory, inner, msg, wparam, lparam),
        // What its ComboBox tells it.
        WM_COMMAND if lparam == inner && inner != 0 => {
            combo_says(ctx, memory, hwnd, inner, wparam >> 16);
            0
        }
        // CB_ADDSTRING, CB_INSERTSTRING, CB_FINDSTRING: not the
        // control's (0, nothing added).
        0x0143 | 0x014A | 0x014C => 0,
        // The items' texts and data are the control's: CB_GETLBTEXT,
        // CB_GETLBTEXTLEN, CB_FINDSTRINGEXACT, CB_GETITEMDATA,
        // CB_SETITEMDATA.
        0x0148 | 0x0149 => item_text(ctx, memory, hwnd, msg == 0x0148, wparam, at),
        // (From the item after wParam on, round to it; any case.)
        0x0158 => {
            let text = crate::win32::unicode::text_units(ctx, &crate::win32::read_cstr_at(memory, at));
            item_with_text(ctx, memory, hwnd, &text, false, (wparam as i32 + 1).max(0) as usize) as u32
        }
        // (The item's lParam, whole, #2082.)
        0x0150 => match super::combo_ex_images::record(ctx, hwnd, wparam as usize) {
            Some(record) if memory.ptr_size() == 8 => crate::win32::x64::give_back_exact(ctx, record.data),
            Some(record) => record.data as u32,
            None => u32::MAX,
        },
        // (CB_SETITEMDATA of an item there is: 0.)
        0x0151 => {
            let data = at;
            if super::combo_ex_images::token_at(ctx, hwnd, wparam as usize).is_none() {
                return u32::MAX;
            }
            super::combo_ex_images::change(ctx, hwnd, wparam as usize, |record| record.data = data);
            0
        }
        // What its ComboBox asks and tells it of its items: the control
        // measures, draws and lets go of them (`combo_ex_draw`, #2423).
        super::combo::WM_MEASUREITEM => super::combo_ex_draw::measure_item(ctx, memory, hwnd, at),
        super::combo_ex_draw::WM_DRAWITEM => super::combo_ex_draw::draw_item(ctx, memory, hwnd, at),
        super::combo_ex_draw::WM_DELETEITEM => super::combo_ex_draw::delete_item(ctx, memory, hwnd, at),
        // (Destroyed: CB_RESETCONTENT to its ComboBox, whose items go
        // with CBEN_DELETEITEM of each, the last first.)
        user::WM_DESTROY => {
            if inner != 0 && user::is_window(ctx, inner) {
                send(ctx, memory, inner, 0x014B, 0, 0);
            }
            def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        // CB_RESETCONTENT: its ComboBox's; 1 (cbex2423.c).
        0x014B => {
            send(ctx, memory, inner, msg, 0, 0);
            1
        }
        // CB_SETCURSEL: its ComboBox's, and the Edit shows the item.
        0x014E => {
            let result = send(ctx, memory, inner, msg, wparam, lparam);
            show_selected(ctx, memory, hwnd);
            result
        }
        // CB_SETITEMHEIGHT: its ComboBox's; the control is as high as
        // the field, the Edit in its place.
        0x0153 => {
            let result = send(ctx, memory, inner, msg, wparam, lparam);
            super::combo_ex_inner::follow(ctx, memory, hwnd);
            super::combo_ex_inner::place_edit(ctx, memory, hwnd);
            result
        }
        // The text is its Edit's (CB_GETEDITSEL, CB_LIMITTEXT and
        // CB_SETEDITSEL as EM_GETSEL, EM_LIMITTEXT and EM_SETSEL); a
        // CBS_DROPDOWNLIST and a CBS_SIMPLE control have none (WM_SETTEXT
        // is CB_ERR).
        WM_SETTEXT | WM_GETTEXT | WM_GETTEXTLENGTH if edit != 0 => pass(memory, edit, msg),
        WM_SETTEXT => u32::MAX,
        WM_GETTEXT => {
            if wparam != 0 {
                let _ = crate::win32::write_cstr_at(memory, crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1, &[]);
                crate::win32::unicode::wide_reply(ctx, &[], &[]);
            }
            0
        }
        WM_GETTEXTLENGTH => 0,
        0x0140 if edit != 0 => pass(memory, edit, 0x00B0),
        0x0141 => {
            if edit != 0 {
                send(ctx, memory, edit, 0x00C5, wparam, 0);
            }
            0
        }
        0x0142 if edit != 0 => {
            let end = |value: u32| if value == 0xFFFF { u32::MAX } else { value };
            send(ctx, memory, edit, 0x00B1, end(lparam & 0xFFFF), end(lparam >> 16));
            1
        }
        // The other messages of a combo box, and the font it answers,
        // are its ComboBox's.
        0x0140..=0x0163 | 0x1701 | 0x1702 | 0x0031 => pass(memory, inner, msg),
        WM_SETFONT => {
            def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            send(ctx, memory, inner, msg, wparam, lparam);
            if edit != 0 {
                send(ctx, memory, edit, msg, wparam, lparam);
            }
            super::combo_ex_inner::layout(ctx, memory, hwnd);
            0
        }
        user::WM_SIZE => {
            super::combo_ex_inner::sized(ctx, hwnd);
            super::combo_ex_inner::follow(ctx, memory, hwnd);
            super::combo_ex_inner::place_edit(ctx, memory, hwnd);
            def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        // Its ComboBox and Edit are enabled and disabled with it.
        WM_ENABLE => {
            for part in [inner, edit] {
                if part != 0 {
                    user::enable_window(ctx, memory, part, wparam != 0);
                }
            }
            0
        }
        // The focus is its ComboBox's (which hands it to the Edit).
        WM_SETFOCUS => {
            set_focus(ctx, memory, inner);
            0
        }
        WM_ERASEBKGND => 1,
        WM_GETDLGCODE => 0x1 | 0x80,
        // (Its WS_VISIBLE stays, #2303, vis2303.c `controls`.)
        crate::win32::user::WM_SETREDRAW => 0,
        _ => def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
#[path = "combo_ex_messages_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "combo_ex_format_tests.rs"]
mod format_tests;
#[cfg(test)]
#[path = "combo_ex_items_tests.rs"]
mod items_tests;
