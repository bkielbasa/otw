//! Forwarding a child's or tooltip's `WM_NOTIFY` through a container
//! control (`ReBarWindow32`, `SysPager`, `SysTabControl32`,
//! `ToolbarWindow32`, `msctls_statusbar32`; #2569).
//!
//! Each container answers a child's `WM_NOTIFYFORMAT(NF_QUERY)` with
//! `NFR_UNICODE`, so the child sends `W` notifications to the container
//! (and a subclass on the container sees `W`). When the container's own
//! format is ANSI, handing the notification on to its parent turns a `W`
//! notification into its `A` twin and brings any text or out-fields the
//! parent wrote back into the caller's `W` structure.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{
    datetime::{NMDATETIMEFORMAT, NMDATETIMEFORMATQUERY, NMDATETIMESTRING, NMDATETIMEWMKEYDOWN},
    header::{NMHDDISPINFO, NMHEADER},
    tooltips::TTN_GETDISPINFOW,
    unicode, user,
    x64::{Layout, View, F, LVITEM, NMHDR, NMTOOLBAR, TVITEM},
    ApiContext, GuestMemory, GuestMemoryAt,
};

const WM_NOTIFY: u32 = 0x004E;

/// Pre-Vista LVITEM (up to `iIndent`): what NMLVDISPINFO is guaranteed to
/// carry.
const LVITEM_V1: Layout = Layout::new(&[F::D, F::D, F::D, F::D, F::D, F::P, F::D, F::D, F::P, F::D]);
/// COMBOBOXEXITEM: mask, iItem, pszText, cchTextMax, iImage,
/// iSelectedImage, iOverlay, iIndent, lParam.
const COMBOBOXEXITEM: Layout = Layout::new(&[F::D, F::P, F::P, F::D, F::D, F::D, F::D, F::D, F::P]);
/// NMTBGETINFOTIP: NMHDR, pszText, cchTextMax, iItem, lParam.
const GETINFOTIP: Layout = Layout::new(&[F::P, F::P, F::D, F::P, F::D, F::D, F::P]);
/// NMTBDISPINFO: NMHDR, dwMask, idCommand, lParam, iImage, pszText, cchText.
const NMTBDISPINFO: Layout = Layout::new(&[F::P, F::P, F::D, F::D, F::D, F::P, F::D, F::P, F::D]);
/// NMLVGETINFOTIP: NMHDR, dwFlags, pszText, cchTextMax, iItem, iSubItem, lParam.
const NMLVGETINFOTIP: Layout = Layout::new(&[F::P, F::P, F::D, F::D, F::P, F::D, F::D, F::D, F::P]);
/// NMTVGETINFOTIP: NMHDR, pszText, cchTextMax, hItem, lParam.
const NMTVGETINFOTIP: Layout = Layout::new(&[F::P, F::P, F::D, F::P, F::D, F::P, F::P]);
/// HDITEM (V1, up to lParam): mask, cxy, pszText, hbm, cchTextMax, fmt, lParam.
const HDITEM_V1: Layout = Layout::new(&[F::D, F::D, F::P, F::P, F::D, F::D, F::P]);
/// NMDATETIMEFORMATA: NMHDR, pszFormat, st, pszDisplay, szDisplay[64] (64 bytes).
const NMDATETIMEFORMAT_A: Layout = Layout::new(&[F::P, F::P, F::D, F::AlignP, F::P, F::Bytes(16), F::P, F::Bytes(64)]);

/// Pass `WM_NOTIFY` received by container `hwnd` on to `target` (the
/// container's parent or `RB_SETPARENT`/`TB_SETPARENT` window), turning a
/// `W` notification into its `A` form when `!sends_wide(ctx, hwnd)`.
pub fn forward_notify(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, target: u32, wparam: u32, lparam: u32) -> u32 {
    if target == 0 || !user::is_window(ctx, target) {
        return 0;
    }
    let (w_whole, whole) = crate::win32::x64::relayed_params(ctx, WM_NOTIFY, wparam, lparam);
    if whole == 0 {
        return user::send(ctx, memory, target, WM_NOTIFY, wparam, lparam);
    }
    if crate::win32::controls::sends_wide(ctx, hwnd) {
        return send_unchanged(ctx, memory, target, wparam, lparam, w_whole, whole);
    }
    let hdr = View::new_at(memory, &NMHDR, whole);
    let (id, code) = (hdr.get(memory, 1), hdr.get32(memory, 2) as i32);
    match code {
        // Tooltip: TTN_GETDISPINFOW (-530) -> TTN_GETDISPINFOA (-520).
        c if c as u32 == TTN_GETDISPINFOW => crate::win32::tooltips::forward_dispinfo_at(ctx, memory, hwnd, target, whole),
        // Toolbar: TBN_GETINFOTIPW (-719) -> -718, TBN_GETDISPINFOW (-717) -> -716,
        // TBN_GETBUTTONINFOW (-720) -> -700.
        -719 => convert_text_buf(ctx, memory, target, id, whole, &GETINFOTIP, 3, 4, -718i32 as u32, &[]),
        -717 => convert_text_buf(ctx, memory, target, id, whole, &NMTBDISPINFO, 7, 8, -716i32 as u32, &[3, 4, 6]),
        -720 => convert_text_buf(ctx, memory, target, id, whole, &NMTOOLBAR, 13, 12, -700i32 as u32, &[6, 7, 8, 9, 10, 11]),
        // ListView NMLVDISPINFOW: LVN_GETDISPINFOW (-177) -> -150,
        // LVN_SETDISPINFOW (-178) -> -151, LVN_BEGINLABELEDITW (-175) -> -105,
        // LVN_ENDLABELEDITW (-176) -> -106.
        -177 | -178 | -175 | -176 => {
            let ansi_code = match code {
                -177 => -150i32,
                -178 => -151,
                -175 => -105,
                _ => -106,
            } as u32;
            convert_lv_dispinfo(ctx, memory, target, id, whole, ansi_code)
        }
        // ListView NMLVFINDITEMW: LVN_ODFINDITEMW (-179) -> -152,
        // LVN_INCREMENTALSEARCHW (-163) -> -162.
        -179 | -163 => {
            let ansi_code = if code == -179 { -152i32 } else { -162i32 } as u32;
            convert_lv_find(ctx, memory, target, id, whole, ansi_code)
        }
        // ListView LVN_GETINFOTIPW (-158) -> -157.
        -158 => convert_text_buf(ctx, memory, target, id, whole, &NMLVGETINFOTIP, 4, 5, -157i32 as u32, &[3]),
        // Header HDN_GETDISPINFOW (-329) -> -309.
        -329 => convert_text_buf(ctx, memory, target, id, whole, &NMHDDISPINFO, 6, 7, -309i32 as u32, &[5, 8, 9]),
        // Header NMHEADERW (-328..=-320) -> -308..=-300.
        -328..=-320 => convert_nmheader(ctx, memory, target, id, whole, (code + 20) as u32),
        // TreeView NMTVDISPINFOW: TVN_GETDISPINFOW (-452) -> -403,
        // TVN_SETDISPINFOW (-453) -> -404, TVN_BEGINLABELEDITW (-459) -> -410,
        // TVN_ENDLABELEDITW (-460) -> -411.
        -452 | -453 | -459 | -460 => convert_tv_dispinfo(ctx, memory, target, id, whole, (code + 49) as u32),
        // TreeView NMTREEVIEWW (-458..=-454, -451, -450) -> +49.
        // (TVN_ITEMCHANGINGW -417 and TVN_ITEMCHANGEDW -419 stay W on Windows.)
        -458..=-454 | -451 | -450 => convert_nmtreeview(ctx, memory, target, id, whole, (code + 49) as u32),
        // TreeView TVN_GETINFOTIPW (-414) -> -413.
        -414 => convert_text_buf(ctx, memory, target, id, whole, &NMTVGETINFOTIP, 3, 4, -413i32 as u32, &[]),
        // ComboBoxEx: CBEN_GETDISPINFOW (-807) -> -800,
        // CBEN_ENDEDITW (-806) -> -805, CBEN_DRAGBEGINW (-809) -> -808.
        -807 => convert_cbe_dispinfo(ctx, memory, target, id, whole),
        -806 => convert_cbe_endedit(ctx, memory, target, id, whole),
        -809 => convert_cbe_dragbegin(ctx, memory, target, id, whole),
        // DateTimePicker: DTN_FORMATQUERYW (-742) -> -755, DTN_FORMATW (-743) -> -756,
        // DTN_WMKEYDOWNW (-744) -> -757, DTN_USERSTRINGW (-745) -> -758.
        -742 => convert_dt_formatquery(ctx, memory, target, id, whole),
        -743 => convert_dt_format(ctx, memory, target, id, whole),
        -744 => convert_dt_wmkeydown(ctx, memory, target, id, whole),
        -745 => convert_dt_userstring(ctx, memory, target, id, whole),
        _ => send_unchanged(ctx, memory, target, wparam, lparam, w_whole, whole),
    }
}

fn send_unchanged(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u32, wparam: u32, lparam: u32, w_whole: u64, whole: u64) -> u32 {
    crate::win32::x64::with_whole(ctx, &[u64::from(WM_NOTIFY), w_whole, whole], || {
        user::send(ctx, memory, target, WM_NOTIFY, wparam, lparam)
    })
}

fn send_scratch(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u32, id: u64, block: u32) -> u32 {
    crate::win32::x64::with_whole(ctx, &[u64::from(WM_NOTIFY), id, u64::from(block)], || {
        user::send(ctx, memory, target, WM_NOTIFY, id as u32, block)
    })
}

fn is_valid_text_ptr(va: u64, x64: bool) -> bool {
    let cb = if x64 { u64::MAX } else { u64::from(u32::MAX) };
    va >= 0x10000 && va != cb && va as u32 != u32::MAX
}

fn ansi_bytes_of_wide(memory: &mut dyn GuestMemory, va: u64) -> Vec<u8> {
    let mut ansi = unicode::wide_to_ansi(&unicode::read_wstr_at(memory, va));
    ansi.push(0);
    ansi
}

fn keep_wide_block(ctx: &ApiContext, memory: &mut dyn GuestMemory, units: &[u16]) -> u32 {
    let long = user::scratch(ctx, (units.len() as u32 + 1) * 2);
    if long != 0 {
        unicode::write_wide(memory, long, units, true);
        let mut shared = ctx.shared.borrow_mut();
        let old = core::mem::replace(&mut shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().tip_text_block, long);
        drop(shared);
        user::free_scratch(ctx, old);
    }
    long
}

fn write_back_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, w_buf: u64, cch: u32, a_buf: u32, a_text_va: u64, x64: bool) -> Option<u64> {
    let cb = if x64 { u64::MAX } else { u64::from(u32::MAX) };
    if a_text_va == 0 || a_text_va == cb || a_text_va as u32 == u32::MAX {
        return (a_text_va != u64::from(a_buf)).then_some(a_text_va);
    }
    if a_text_va < 0x10000 {
        return Some(a_text_va);
    }
    let mut units = unicode::ansi_to_wide(&crate::win32::read_cstr_at(memory, a_text_va));
    if is_valid_text_ptr(w_buf, x64) && cch > 0 {
        units.truncate(cch as usize - 1);
        unicode::write_wide_at(memory, w_buf, &units, true);
        None
    } else if !units.is_empty() {
        let kept = keep_wide_block(ctx, memory, &units);
        (kept != 0).then_some(u64::from(kept))
    } else {
        None
    }
}

/// Convert a flat notification `layout` with a `(pszText, cchTextMax)` pair
/// at `(text_idx, cch_idx)`, copying `out_fields` back afterwards.
#[allow(clippy::too_many_arguments)]
fn convert_text_buf(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    target: u32,
    id: u64,
    whole: u64,
    layout: &Layout,
    text_idx: usize,
    cch_idx: usize,
    ansi_code: u32,
    out_fields: &[usize],
) -> u32 {
    let x64 = memory.ptr_size() == 8;
    let size = layout.size(x64);
    let Some(bytes) = memory.read_bytes_at(whole, size as usize) else { return 0 };
    let wv = View::new_at(memory, layout, whole);
    let (w_buf, cch) = (wv.get(memory, text_idx), wv.get32(memory, cch_idx));
    let initial = if is_valid_text_ptr(w_buf, x64) { ansi_bytes_of_wide(memory, w_buf) } else { Vec::new() };
    let room = if is_valid_text_ptr(w_buf, x64) { cch.max(initial.len() as u32).clamp(1, 0x8000) } else { 0 };
    let a = user::scratch(ctx, size + room);
    if a == 0 {
        return 0;
    }
    let _ = memory.write_bytes(a, &bytes);
    let av = View::new(memory, layout, a);
    av.set(memory, 2, ansi_code);
    let a_buf = a + size;
    if room != 0 {
        let _ = memory.write_bytes(a_buf, &vec![0u8; room as usize]);
        let mut init = initial;
        if init.len() > room as usize {
            init.truncate(room as usize - 1);
            init.push(0);
        }
        let _ = memory.write_bytes(a_buf, &init);
        av.set(memory, text_idx, a_buf);
    }
    let result = send_scratch(ctx, memory, target, id, a);
    for &field in out_fields {
        let val = av.get(memory, field);
        wv.set_wide(memory, field, val);
    }
    let a_text = av.get(memory, text_idx);
    if let Some(new_ptr) = write_back_text(ctx, memory, w_buf, cch, if room != 0 { a_buf } else { 0 }, a_text, x64) {
        wv.set_wide(memory, text_idx, new_ptr);
    }
    user::free_scratch(ctx, a);
    result
}

fn convert_lv_dispinfo(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u32, id: u64, whole: u64, ansi_code: u32) -> u32 {
    let x64 = memory.ptr_size() == 8;
    let header = NMHDR.size(x64);
    let (full, v1) = (header + LVITEM.size(x64), header + LVITEM_V1.size(x64));
    let Some(bytes) = memory.read_bytes_at(whole, full as usize).or_else(|| memory.read_bytes_at(whole, v1 as usize)) else { return 0 };
    let size = bytes.len() as u32;
    let w_lv = View::new_at(memory, &LVITEM_V1, whole + u64::from(header));
    let (w_buf, cch) = (w_lv.get(memory, 5), w_lv.get32(memory, 6));
    let initial = if is_valid_text_ptr(w_buf, x64) { ansi_bytes_of_wide(memory, w_buf) } else { Vec::new() };
    let room = if is_valid_text_ptr(w_buf, x64) { cch.max(initial.len() as u32).clamp(1, 0x8000) } else { 0 };
    let a = user::scratch(ctx, size + room);
    if a == 0 {
        return 0;
    }
    let _ = memory.write_bytes(a, &bytes);
    View::new(memory, &NMHDR, a).set(memory, 2, ansi_code);
    let a_lv = View::new(memory, &LVITEM_V1, a + header);
    let a_buf = a + size;
    if room != 0 {
        let _ = memory.write_bytes(a_buf, &vec![0u8; room as usize]);
        let mut init = initial;
        if init.len() > room as usize {
            init.truncate(room as usize - 1);
            init.push(0);
        }
        let _ = memory.write_bytes(a_buf, &init);
        a_lv.set(memory, 5, a_buf);
    }
    let result = send_scratch(ctx, memory, target, id, a);
    for field in [0, 3, 4, 7, 8, 9] {
        let val = a_lv.get(memory, field);
        w_lv.set_wide(memory, field, val);
    }
    let a_text = a_lv.get(memory, 5);
    if let Some(new_ptr) = write_back_text(ctx, memory, w_buf, cch, if room != 0 { a_buf } else { 0 }, a_text, x64) {
        w_lv.set_wide(memory, 5, new_ptr);
    }
    user::free_scratch(ctx, a);
    result
}

fn convert_lv_find(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u32, id: u64, whole: u64, ansi_code: u32) -> u32 {
    let ptr = memory.ptr_size();
    let header = NMHDR.size(ptr == 8);
    let find = (header + 4).next_multiple_of(ptr);
    let size = find + 3 * ptr + 12;
    let Some(bytes) = memory.read_bytes_at(whole, size as usize) else { return 0 };
    let psz = memory.read_ptr_at(whole + u64::from(find + ptr)).unwrap_or(0);
    let text = if is_valid_text_ptr(psz, ptr == 8) { ansi_bytes_of_wide(memory, psz) } else { Vec::new() };
    let a = user::scratch(ctx, size + text.len() as u32);
    if a == 0 {
        return 0;
    }
    let _ = memory.write_bytes(a, &bytes);
    View::new(memory, &NMHDR, a).set(memory, 2, ansi_code);
    if !text.is_empty() {
        let _ = memory.write_bytes(a + size, &text);
        let _ = memory.write_ptr_at(u64::from(a + find + ptr), u64::from(a + size));
    }
    let result = send_scratch(ctx, memory, target, id, a);
    if let Some(param) = memory.read_bytes(a + find + 2 * ptr, ptr as usize) {
        let _ = memory.write_bytes_at(whole + u64::from(find + 2 * ptr), &param);
    }
    user::free_scratch(ctx, a);
    result
}

fn convert_nmheader(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u32, id: u64, whole: u64, ansi_code: u32) -> u32 {
    let x64 = memory.ptr_size() == 8;
    let size = NMHEADER.size(x64);
    let Some(bytes) = memory.read_bytes_at(whole, size as usize) else { return 0 };
    let wv = View::new_at(memory, &NMHEADER, whole);
    let pitem = wv.get(memory, 6);
    let item_size = HDITEM_V1.size(x64);
    let item_bytes = if is_valid_text_ptr(pitem, x64) { memory.read_bytes_at(pitem, item_size as usize) } else { None };
    let text = item_bytes.as_ref().and_then(|_| {
        let iv = View::new_at(memory, &HDITEM_V1, pitem);
        let (mask, psz) = (iv.get32(memory, 0), iv.get(memory, 2));
        (mask & 2 != 0 && is_valid_text_ptr(psz, x64)).then(|| ansi_bytes_of_wide(memory, psz))
    });
    let extra = item_bytes.as_ref().map_or(0, |b| b.len() as u32) + text.as_ref().map_or(0, |t| t.len() as u32);
    let a = user::scratch(ctx, size + extra);
    if a == 0 {
        return 0;
    }
    let _ = memory.write_bytes(a, &bytes);
    let av = View::new(memory, &NMHEADER, a);
    av.set(memory, 2, ansi_code);
    if let Some(ib) = item_bytes {
        let a_item = a + size;
        let _ = memory.write_bytes(a_item, &ib);
        if let Some(t) = text {
            let a_text = a_item + item_size;
            let _ = memory.write_bytes(a_text, &t);
            View::new(memory, &HDITEM_V1, a_item).set(memory, 2, a_text);
        }
        av.set(memory, 6, a_item);
    }
    let result = send_scratch(ctx, memory, target, id, a);
    user::free_scratch(ctx, a);
    result
}

fn convert_tv_dispinfo(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u32, id: u64, whole: u64, ansi_code: u32) -> u32 {
    let x64 = memory.ptr_size() == 8;
    let header = NMHDR.size(x64);
    let size = header + TVITEM.size(x64);
    let Some(bytes) = memory.read_bytes_at(whole, size as usize) else { return 0 };
    let w_tv = View::new_at(memory, &TVITEM, whole + u64::from(header));
    let (w_buf, cch) = (w_tv.get(memory, 4), w_tv.get32(memory, 5));
    let initial = if is_valid_text_ptr(w_buf, x64) { ansi_bytes_of_wide(memory, w_buf) } else { Vec::new() };
    let room = if is_valid_text_ptr(w_buf, x64) { cch.max(initial.len() as u32).clamp(1, 0x8000) } else { 0 };
    let a = user::scratch(ctx, size + room);
    if a == 0 {
        return 0;
    }
    let _ = memory.write_bytes(a, &bytes);
    let a_hdr = View::new(memory, &NMHDR, a);
    a_hdr.set(memory, 2, ansi_code);
    let a_tv = View::new(memory, &TVITEM, a + header);
    let a_buf = a + size;
    if room != 0 {
        let _ = memory.write_bytes(a_buf, &vec![0u8; room as usize]);
        let mut init = initial;
        if init.len() > room as usize {
            init.truncate(room as usize - 1);
            init.push(0);
        }
        let _ = memory.write_bytes(a_buf, &init);
        a_tv.set(memory, 4, a_buf);
    }
    let result = send_scratch(ctx, memory, target, id, a);
    for field in [0, 2, 3, 6, 7, 8, 9] {
        let val = a_tv.get(memory, field);
        w_tv.set_wide(memory, field, val);
    }
    let at = a_tv.get(memory, 4);
    if a_hdr.get32(memory, 2) == -452i32 as u32 && is_valid_text_ptr(at, x64) && is_valid_text_ptr(w_buf, x64) && cch > 0 {
        let mut units = unicode::read_wstr_at(memory, at);
        units.truncate(cch as usize - 1);
        unicode::write_wide_at(memory, w_buf, &units, true);
    } else if let Some(new_ptr) = write_back_text(ctx, memory, w_buf, cch, if room != 0 { a_buf } else { 0 }, at, x64) {
        w_tv.set_wide(memory, 4, new_ptr);
    }
    user::free_scratch(ctx, a);
    result
}

fn convert_nmtreeview(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u32, id: u64, whole: u64, ansi_code: u32) -> u32 {
    let ptr = memory.ptr_size();
    let x64 = ptr == 8;
    let header = NMHDR.size(x64);
    let old_at = (header + 4).next_multiple_of(ptr);
    let new_at = old_at + TVITEM.size(x64);
    let size = new_at + TVITEM.size(x64) + 8;
    let Some(bytes) = memory.read_bytes_at(whole, size as usize) else { return 0 };
    let texts: [Option<Vec<u8>>; 2] = [old_at, new_at].map(|off| {
        let tv = View::new_at(memory, &TVITEM, whole + u64::from(off));
        let (mask, psz) = (tv.get32(memory, 0), tv.get(memory, 4));
        (mask & 1 != 0 && is_valid_text_ptr(psz, x64)).then(|| ansi_bytes_of_wide(memory, psz))
    });
    let extra: u32 = texts.iter().map(|t| t.as_ref().map_or(0, |b| b.len() as u32)).sum();
    let a = user::scratch(ctx, size + extra);
    if a == 0 {
        return 0;
    }
    let _ = memory.write_bytes(a, &bytes);
    View::new(memory, &NMHDR, a).set(memory, 2, ansi_code);
    let mut cursor = a + size;
    for (off, text) in [(old_at, &texts[0]), (new_at, &texts[1])] {
        if let Some(t) = text {
            let _ = memory.write_bytes(cursor, t);
            View::new(memory, &TVITEM, a + off).set(memory, 4, cursor);
            cursor += t.len() as u32;
        }
    }
    let result = send_scratch(ctx, memory, target, id, a);
    user::free_scratch(ctx, a);
    result
}

fn convert_cbe_dispinfo(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u32, id: u64, whole: u64) -> u32 {
    let x64 = memory.ptr_size() == 8;
    let header = NMHDR.size(x64);
    let size = header + COMBOBOXEXITEM.size(x64);
    let Some(bytes) = memory.read_bytes_at(whole, size as usize) else { return 0 };
    let w_cbe = View::new_at(memory, &COMBOBOXEXITEM, whole + u64::from(header));
    let (w_buf, cch) = (w_cbe.get(memory, 2), w_cbe.get32(memory, 3));
    let initial = if is_valid_text_ptr(w_buf, x64) { ansi_bytes_of_wide(memory, w_buf) } else { Vec::new() };
    let room = if is_valid_text_ptr(w_buf, x64) { cch.max(initial.len() as u32).clamp(1, 0x8000) } else { 0 };
    let a = user::scratch(ctx, size + room);
    if a == 0 {
        return 0;
    }
    let _ = memory.write_bytes(a, &bytes);
    View::new(memory, &NMHDR, a).set(memory, 2, -800i32 as u32);
    let a_cbe = View::new(memory, &COMBOBOXEXITEM, a + header);
    let a_buf = a + size;
    if room != 0 {
        let _ = memory.write_bytes(a_buf, &vec![0u8; room as usize]);
        let mut init = initial;
        if init.len() > room as usize {
            init.truncate(room as usize - 1);
            init.push(0);
        }
        let _ = memory.write_bytes(a_buf, &init);
        a_cbe.set(memory, 2, a_buf);
    }
    let result = send_scratch(ctx, memory, target, id, a);
    for field in [0, 4, 5, 6, 7, 8] {
        let val = a_cbe.get(memory, field);
        w_cbe.set_wide(memory, field, val);
    }
    let a_text = a_cbe.get(memory, 2);
    if let Some(new_ptr) = write_back_text(ctx, memory, w_buf, cch, if room != 0 { a_buf } else { 0 }, a_text, x64) {
        w_cbe.set_wide(memory, 2, new_ptr);
    }
    user::free_scratch(ctx, a);
    result
}

/// NMCBEENDEDITW (szText WCHAR[260] = 520 bytes before iWhy) ->
/// NMCBEENDEDITA (szText char[260] = 260 bytes before iWhy).
fn convert_cbe_endedit(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u32, id: u64, whole: u64) -> u32 {
    let x64 = memory.ptr_size() == 8;
    let header = NMHDR.size(x64);
    let Some(head) = memory.read_bytes_at(whole, header as usize + 8) else { return 0 };
    let units = unicode::read_wstr_at(memory, whole + u64::from(header + 8));
    let why = memory.read_u32_at(whole + u64::from(header + 8 + 520)).unwrap_or(0);
    let size = header + 8 + 260 + 4;
    let a = user::scratch(ctx, size);
    if a == 0 {
        return 0;
    }
    let _ = memory.write_bytes(a, &vec![0u8; size as usize]);
    let _ = memory.write_bytes(a, &head);
    View::new(memory, &NMHDR, a).set(memory, 2, -805i32 as u32);
    let mut ansi = unicode::wide_to_ansi(&units);
    ansi.truncate(259);
    ansi.push(0);
    let _ = memory.write_bytes(a + header + 8, &ansi);
    let _ = memory.write_u32(a + header + 8 + 260, why);
    let result = send_scratch(ctx, memory, target, id, a);
    user::free_scratch(ctx, a);
    result
}

/// NMCBEDRAGBEGINW (iItemid, WCHAR[260]) -> NMCBEDRAGBEGINA (iItemid, char[260]).
fn convert_cbe_dragbegin(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u32, id: u64, whole: u64) -> u32 {
    let x64 = memory.ptr_size() == 8;
    let header = NMHDR.size(x64);
    let Some(head) = memory.read_bytes_at(whole, header as usize + 4) else { return 0 };
    let units = unicode::read_wstr_at(memory, whole + u64::from(header + 4));
    let size = header + 4 + 260;
    let a = user::scratch(ctx, size);
    if a == 0 {
        return 0;
    }
    let _ = memory.write_bytes(a, &vec![0u8; size as usize]);
    let _ = memory.write_bytes(a, &head);
    View::new(memory, &NMHDR, a).set(memory, 2, -808i32 as u32);
    let mut ansi = unicode::wide_to_ansi(&units);
    ansi.truncate(259);
    ansi.push(0);
    let _ = memory.write_bytes(a + header + 4, &ansi);
    let result = send_scratch(ctx, memory, target, id, a);
    user::free_scratch(ctx, a);
    result
}

fn convert_dt_formatquery(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u32, id: u64, whole: u64) -> u32 {
    let x64 = memory.ptr_size() == 8;
    let size = NMDATETIMEFORMATQUERY.size(x64);
    let Some(bytes) = memory.read_bytes_at(whole, size as usize) else { return 0 };
    let wv = View::new_at(memory, &NMDATETIMEFORMATQUERY, whole);
    let fmt_va = wv.get(memory, 4);
    let fmt = if is_valid_text_ptr(fmt_va, x64) { ansi_bytes_of_wide(memory, fmt_va) } else { Vec::new() };
    let a = user::scratch(ctx, size + fmt.len() as u32);
    if a == 0 {
        return 0;
    }
    let _ = memory.write_bytes(a, &bytes);
    let av = View::new(memory, &NMDATETIMEFORMATQUERY, a);
    av.set(memory, 2, -755i32 as u32);
    if !fmt.is_empty() {
        let _ = memory.write_bytes(a + size, &fmt);
        av.set(memory, 4, a + size);
    }
    let result = send_scratch(ctx, memory, target, id, a);
    if let Some(sz_max) = memory.read_bytes(av.at(5), 8) {
        let _ = memory.write_bytes_at(wv.at_whole(5), &sz_max);
    }
    user::free_scratch(ctx, a);
    result
}

fn convert_dt_format(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u32, id: u64, whole: u64) -> u32 {
    let x64 = memory.ptr_size() == 8;
    let w_size = NMDATETIMEFORMAT.size(x64);
    let a_size = NMDATETIMEFORMAT_A.size(x64);
    let Some(bytes) = memory.read_bytes_at(whole, w_size as usize) else { return 0 };
    let wv = View::new_at(memory, &NMDATETIMEFORMAT, whole);
    let fmt_va = wv.get(memory, 4);
    let fmt = if is_valid_text_ptr(fmt_va, x64) { ansi_bytes_of_wide(memory, fmt_va) } else { Vec::new() };
    let disp_va = wv.get(memory, 6);
    let init_disp = if is_valid_text_ptr(disp_va, x64) { ansi_bytes_of_wide(memory, disp_va) } else { Vec::new() };
    let a = user::scratch(ctx, a_size + fmt.len() as u32);
    if a == 0 {
        return 0;
    }
    let _ = memory.write_bytes(a, &vec![0u8; a_size as usize]);
    let av = View::new(memory, &NMDATETIMEFORMAT_A, a);
    let _ = memory.write_bytes(a, &bytes[..NMHDR.size(x64) as usize]);
    av.set(memory, 2, -756i32 as u32);
    if !fmt.is_empty() {
        let _ = memory.write_bytes(a + a_size, &fmt);
        av.set(memory, 4, a + a_size);
    }
    if let Some(st) = memory.read_bytes_at(wv.at_whole(5), 16) {
        let _ = memory.write_bytes(av.at(5), &st);
    }
    let a_sz = av.at(7);
    if !init_disp.is_empty() {
        let mut init = init_disp;
        init.truncate(63);
        init.push(0);
        let _ = memory.write_bytes(a_sz, &init);
    }
    av.set(memory, 6, a_sz);
    let result = send_scratch(ctx, memory, target, id, a);
    let at = av.get(memory, 6);
    if at == 0 {
        wv.set_wide(memory, 6, 0);
    } else if is_valid_text_ptr(at, x64) {
        let units = unicode::ansi_to_wide(&crate::win32::read_cstr_at(memory, at));
        if units.len() < 64 {
            let w_sz = wv.at_whole(7);
            unicode::write_wide_at(memory, w_sz, &units, true);
            wv.set_wide(memory, 6, w_sz);
        } else {
            let kept = keep_wide_block(ctx, memory, &units);
            if kept != 0 {
                wv.set_wide(memory, 6, u64::from(kept));
            }
        }
    }
    user::free_scratch(ctx, a);
    result
}

fn convert_dt_wmkeydown(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u32, id: u64, whole: u64) -> u32 {
    let x64 = memory.ptr_size() == 8;
    let size = NMDATETIMEWMKEYDOWN.size(x64);
    let Some(bytes) = memory.read_bytes_at(whole, size as usize) else { return 0 };
    let wv = View::new_at(memory, &NMDATETIMEWMKEYDOWN, whole);
    let fmt_va = wv.get(memory, 5);
    let fmt = if is_valid_text_ptr(fmt_va, x64) { ansi_bytes_of_wide(memory, fmt_va) } else { Vec::new() };
    let a = user::scratch(ctx, size + fmt.len() as u32);
    if a == 0 {
        return 0;
    }
    let _ = memory.write_bytes(a, &bytes);
    let av = View::new(memory, &NMDATETIMEWMKEYDOWN, a);
    av.set(memory, 2, -757i32 as u32);
    if !fmt.is_empty() {
        let _ = memory.write_bytes(a + size, &fmt);
        av.set(memory, 5, a + size);
    }
    let result = send_scratch(ctx, memory, target, id, a);
    if let Some(st) = memory.read_bytes(av.at(6), 16) {
        let _ = memory.write_bytes_at(wv.at_whole(6), &st);
    }
    user::free_scratch(ctx, a);
    result
}

fn convert_dt_userstring(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u32, id: u64, whole: u64) -> u32 {
    let x64 = memory.ptr_size() == 8;
    let size = NMDATETIMESTRING.size(x64);
    let Some(bytes) = memory.read_bytes_at(whole, size as usize) else { return 0 };
    let wv = View::new_at(memory, &NMDATETIMESTRING, whole);
    let str_va = wv.get(memory, 4);
    let text = if is_valid_text_ptr(str_va, x64) { ansi_bytes_of_wide(memory, str_va) } else { Vec::new() };
    let a = user::scratch(ctx, size + text.len() as u32);
    if a == 0 {
        return 0;
    }
    let _ = memory.write_bytes(a, &bytes);
    let av = View::new(memory, &NMDATETIMESTRING, a);
    av.set(memory, 2, -758i32 as u32);
    if !text.is_empty() {
        let _ = memory.write_bytes(a + size, &text);
        av.set(memory, 4, a + size);
    }
    let result = send_scratch(ctx, memory, target, id, a);
    if let Some(st) = memory.read_bytes(av.at(5), 16) {
        let _ = memory.write_bytes_at(wv.at_whole(5), &st);
    }
    let flags = av.get32(memory, 6);
    wv.set(memory, 6, flags);
    user::free_scratch(ctx, a);
    result
}
