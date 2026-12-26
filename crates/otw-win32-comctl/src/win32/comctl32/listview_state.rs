//! The bits of a list view item's state its parent keeps
//! (LVM_SETCALLBACKMASK, #2356), and what a list that asks its parent
//! for its items (LVS_OWNERDATA) asks and tells it outside a paint
//! (#2357). Windows measured with `scripts/windows-oracle/lv2356.c` (run
//! 51921981555, Windows Server 2025 and 2022, x64 and x86, comctl32
//! versions 5 and 6: `testdata/lv2356-windows.txt` and
//! `lv2356v6-windows.txt`, replayed by `tests::list_2356`).
//!
//! The list keeps every bit it is given, callback mask or not:
//! LVM_SETITEMSTATE and LVM_INSERTITEM set them and LVN_ITEMCHANGING and
//! LVN_ITEMCHANGED say the kept ones ("state 3000 mask f000" under a
//! mask of ff00: "new 3000 old 1000"), LVM_GETNEXTITEM and
//! LVM_GETSELECTEDCOUNT go by them, and they are there again once the
//! mask is taken away. What reads an item's state to answer the program
//! or to draw asks the parent for the mask's bits (LVN_GETDISPINFO,
//! LVIF_STATE, the stateMask those bits) and takes those of its answer,
//! no others.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// LVIS_DROPHILITED: the item a drag is over.
pub(super) const LVIS_DROPHILITED: u32 = 0x8;

/// The stateMask the parent is asked an item's state with when the bits
/// `wanted` of it are read, None when it is not asked: the bits of
/// `wanted` in the callback mask, when there are any (a mask of ff00:
/// LVM_GETITEMSTATE with ffff asks "statemask ff00", with f000
/// "statemask f000", with 3 nothing). Version 6's list of LVS_OWNERDATA
/// (`owner_v6`) asks for the overlay image's bits without a callback
/// mask ("statemask f00"), and with one whenever those bits are wanted
/// too, for the mask's bits alone, none included (a mask of 3:
/// LVM_GETITEMSTATE with f00 asks "statemask 0" and answers 0).
pub(super) fn asked_state(callback: u32, owner_v6: bool, wanted: u32) -> Option<u32> {
    let own = if owner_v6 { ASKED_STATE } else { 0 };
    (wanted & (callback | own) != 0).then_some(wanted & if callback != 0 { callback } else { own })
}

/// The state kept with the bits `mask` the parent gave.
pub(super) fn merged(kept: u32, given: u32, mask: u32) -> u32 {
    kept & !mask | given & mask
}

fn callback_mask(ctx: &ApiContext, hwnd: u32) -> u32 {
    with_list(ctx, hwnd, |list| list.callback_mask)
}

/// [`asked_state`] of this list; `own`: where version 6's list of
/// LVS_OWNERDATA asks of its own accord (the messages and the report
/// view's paint).
fn state_mask_of(ctx: &ApiContext, hwnd: u32, wanted: u32, own: bool) -> Option<u32> {
    let themed = ctx.shared.borrow().uxtheme.themed;
    with_list(ctx, hwnd, |list| asked_state(list.callback_mask, own && themed && list.items.is_virtual(), wanted))
}

/// The bits `wanted` of item `index`'s state as the program gets them
/// (LVM_GETITEMSTATE, LVM_GETITEM): the kept ones, the parent asked for
/// its own ("mask 8 max -1 statemask ff00").
pub(super) fn item_state(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, wanted: u32) -> u32 {
    let Some(kept) = with_list(ctx, hwnd, |list| list.items.state(index)) else { return 0 };
    match state_mask_of(ctx, hwnd, wanted, true) {
        Some(mask) => merged(kept, ask_row(ctx, memory, hwnd, index, 0, LVIF_STATE, mask, DRAWN_TEXT).state, mask) & wanted,
        None => kept & wanted,
    }
}

/// An item's state before a paint tells the parent of it (NM_CUSTOMDRAW's
/// item stage, whose uItemState it makes): the parent is asked first for
/// the selection and the focus while the list has the focus ("statemask
/// 3" before "stage 10001", in both versions; none without the focus),
/// and by version 6 for LVIS_DROPHILITED ("statemask 8", "state 1201").
/// (The two together, a focused list of version 6 with all of them in
/// its mask, were not measured: asked at once here.)
pub(super) fn stage_state(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, kept: u32, focused: bool) -> u32 {
    let themed = ctx.shared.borrow().uxtheme.themed;
    let early = callback_mask(ctx, hwnd) & (if focused { LVIS_SELECTED | LVIS_FOCUSED } else { 0 } | if themed { LVIS_DROPHILITED } else { 0 });
    if early == 0 {
        return kept;
    }
    merged(kept, ask_row(ctx, memory, hwnd, index, 0, LVIF_STATE, early, DRAWN_TEXT).state, early)
}

/// Item `index` as a paint draws it, asked of the parent in one
/// LVN_GETDISPINFO after its stage: the label and the image it keeps
/// (`display_label_of`) and the state's bits it keeps, with the callback
/// mask as the stateMask ("mask 8 max -1 statemask ff00" for an item the
/// list keeps whole, "mask b max 260" for a text and an image the parent
/// keeps, "mask a max -1" for an image). A row of a `report` that asks
/// its parent for its items: its indent too ("mask 13 max 260"; "mask 1b
/// max 260 statemask f00" of version 6, "statemask ff00" of both under
/// that mask). The label, the image and the state.
pub(super) fn drawn_row(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, report: bool) -> (Vec<u16>, i32, u32) {
    let Some(item) = with_list(ctx, hwnd, |list| list.items.get(index)) else {
        return (Vec::new(), 0, 0);
    };
    let virtual_list = with_list(ctx, hwnd, |list| list.items.is_virtual());
    let state_mask = state_mask_of(ctx, hwnd, u32::MAX, report);
    let kept = if item.is_callback(0) { LVIF_TEXT } else { 0 } | if item.image == I_IMAGECALLBACK { LVIF_IMAGE } else { 0 };
    let mask = kept | if virtual_list && report && kept != 0 { LVIF_INDENT } else { 0 } | if state_mask.is_some() { LVIF_STATE } else { 0 };
    let own_text = || item.texts.first().cloned().unwrap_or_default();
    if mask == 0 {
        return (own_text(), item.image, item.state);
    }
    let asked = ask_row(ctx, memory, hwnd, index, 0, mask, state_mask.unwrap_or(0), DRAWN_TEXT);
    let text = if mask & LVIF_TEXT != 0 { asked.text } else { own_text() };
    (text, if mask & LVIF_IMAGE != 0 { asked.image } else { item.image }, merged(item.state, asked.state, state_mask.unwrap_or(0)))
}

/// A report row's subitem `sub` as a paint draws it: its text asked when
/// the parent keeps it (`callback`), and under a callback mask the
/// state with it, of every subitem ("sub 1 mask 9 max 260 statemask
/// ff00"; "sub 1 mask 8 max -1 statemask ff00" of a text the list
/// keeps). The text given, None for the list's own; and, when the mask
/// has LVIS_DROPHILITED, that bit of the answer: the subitem is drawn a
/// drop target by its own answer (`subitem_lit`, #2396).
pub(super) fn drawn_subitem(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, sub: usize, callback: bool) -> (Option<Vec<u16>>, Option<u32>) {
    let state_mask = callback_mask(ctx, hwnd);
    let mask = if callback { LVIF_TEXT } else { 0 } | if state_mask != 0 { LVIF_STATE } else { 0 };
    if mask == 0 {
        return (None, None);
    }
    let asked = ask_row(ctx, memory, hwnd, index, sub, mask, state_mask, DRAWN_TEXT);
    (callback.then_some(asked.text), (state_mask & LVIS_DROPHILITED != 0).then_some(asked.state & LVIS_DROPHILITED))
}

/// The rows a report shows, as LVN_ODCACHEHINT names them: the top one
/// to the one after the whole rows, of the rows there are (`paint_list`:
/// "from 0 to 10" of ten whole rows, version 6's "from 0 to 9").
pub(super) fn shown_rows(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> Option<(usize, usize)> {
    if view_of(ctx, hwnd) != LVS_REPORT || !with_list(ctx, hwnd, |list| list.items.is_virtual()) {
        return None;
    }
    // (Under the header, which a list that has not painted yet makes
    // now.)
    ensure_header(ctx, memory, hwnd);
    layout_header(ctx, memory, hwnd);
    let rows = visible_rows(ctx, hwnd);
    let v6 = ctx.shared.borrow().uxtheme.themed;
    let (header, row) = (rows_top(ctx, hwnd), row_height(ctx, hwnd));
    with_list(ctx, hwnd, |list| (list.items.is_virtual() && list.items.len() > 0).then(|| hinted_rows(v6, list.top, rows, header, row, list.items.len())))
}

/// The rows LVN_ODCACHEHINT names in a report at top index `top` that
/// shows `whole` whole rows `row` high under a header `header` high, of
/// `count` (not 0) rows (#2394; Windows Server 2025,
/// `scripts/windows-oracle/lv2398.c` "hint", run 51933430720: the same
/// for a paint, before a deselection of all and for a key).
///
/// * To the row after the whole ones, of the rows there are: "top 0
///   page 11" is "from 0 to 11", the end "from 36 to 44".
/// * Version 6 from the top index. Version 5 from the row that would
///   be at the client area's top edge, under the header: with rows of
///   16 under a header of 19 two above the top index ("top 2: from 0 to
///   13", "top 3: from 1 to 14", "top 34: from 32 to 44"), with rows of
///   30 under one of 33 two above too ("top 3: from 1 to 8"), with rows
///   of 41 or 71 one above ("top 2: from 1 to 6"), and with no header
///   (LVS_NOCOLUMNHEADER) the top index ("top 1: from 1 to 13"). Not
///   under row 0.
pub(super) fn hinted_rows(v6: bool, top: usize, whole: usize, header: i32, row: i32, count: usize) -> (usize, usize) {
    let row = row.max(1);
    let above = if v6 { 0 } else { ((header.max(0) + row - 1) / row) as usize };
    (top.saturating_sub(above), (top + whole).min(count.saturating_sub(1)))
}

/// LVN_ODCACHEHINT of the rows shown, outside a paint: a report that
/// asks its parent for its items sends it before it tells of a
/// deselection of every item ("LVN_ODCACHEHINT from 0 to 10" before
/// "LVN_ITEMCHANGED item -1 ... new 0 old 2", both versions), as it
/// loses the focus, and version 5 as it takes it.
pub(super) fn hint_shown_rows(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    if let Some(rows) = shown_rows(ctx, memory, hwnd) {
        notify_cache_hint(ctx, memory, hwnd, rows);
    }
}

/// After LVN_ITEMCHANGED of item `index` of a report that asks its
/// parent for its items: the item's indent is asked (#2357; lv2356.c
/// "outside", both versions: "LVN_ITEMCHANGED item 2 ... new 2 old 0"
/// and then "item 2 sub 0 mask 10 max -1").
pub(super) fn indent_after_change(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) {
    if user::is_window(ctx, hwnd) && view_of(ctx, hwnd) == LVS_REPORT {
        ask_indent(ctx, memory, hwnd, index);
    }
}

/// LVN_ODFINDITEMA, LVN_ODFINDITEMW.
const LVN_ODFINDITEM: (u32, u32) = (-152i32 as u32, -179i32 as u32);
const LVFI_NEARESTXY: u32 = 0x40;

/// LVM_FINDITEM of a list that asks its parent for its items: the
/// parent finds it (LVN_ODFINDITEM with an NMLVFINDITEM: iStart the item
/// after wParam, 0 for -1, and the program's LVFINDINFO: "LVM_FINDITEMA
/// string cb7 from 5": "LVN_ODFINDITEMA start 6 flags 2"), and what it
/// answers is the message's answer as it is, an index past the items
/// too ("-> 500"). LVFI_NEARESTXY is not asked: -1. `info` is the
/// program's LVFINDINFO, `wide` its character set.
pub(super) fn find_by_parent(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, start: u32, info: u64, wide: bool) -> u32 {
    use crate::win32::GuestMemoryAt;
    let ptr = u64::from(memory.ptr_size());
    let read_ptr = |memory: &mut dyn GuestMemory, va: u64| if ptr == 8 { memory.read_u64_at(va).unwrap_or(0) } else { u64::from(memory.read_u32_at(va).unwrap_or(0)) };
    let flags = memory.read_u32_at(info).unwrap_or(0);
    if flags & LVFI_NEARESTXY != 0 {
        return u32::MAX;
    }
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(window) if window.parent != 0 => (window.parent, window.id),
        _ => return u32::MAX,
    };
    let parent_wide = crate::win32::controls::notifies_wide(ctx, parent);
    let text = (flags & (LVFI_STRING | LVFI_PARTIAL) != 0).then(|| {
        let va = read_ptr(memory, info + ptr);
        text_at(memory, va, wide)
    });
    let param = read_ptr(memory, info + 2 * ptr);
    let rest: Vec<u32> = (0..3).map(|i| memory.read_u32_at(info + 3 * ptr + 4 * i).unwrap_or(0)).collect();
    // NMLVFINDITEM: NMHDR, iStart, then the LVFINDINFO where a pointer
    // goes (flags, psz, lParam, pt, vkDirection); the text after it.
    let header = crate::win32::x64::NMHDR.size(ptr == 8);
    let find = (header + 4).next_multiple_of(ptr as u32);
    let size = find + 3 * ptr as u32 + 12;
    let room = text.as_ref().map_or(0, |t| (t.len() as u32 + 1) * 2);
    let block = ctx.shared.borrow_mut().heap.alloc(size + room).unwrap_or(0);
    if block == 0 {
        return u32::MAX;
    }
    let _ = memory.write_bytes(block, &vec![0u8; (size + room) as usize]);
    let nmhdr = crate::win32::x64::View::new(memory, &crate::win32::x64::NMHDR, block);
    for (field, value) in [hwnd, id, if parent_wide { LVN_ODFINDITEM.1 } else { LVN_ODFINDITEM.0 }].into_iter().enumerate() {
        nmhdr.set(memory, field, value);
    }
    let put_ptr =|memory: &mut dyn GuestMemory, va: u32, value: u64| {
        let _ = memory.write_u32(va, value as u32);
        if ptr == 8 {
            let _ = memory.write_u32(va + 4, (value >> 32) as u32);
        }
    };
    let _ = memory.write_u32(block + header, start);
    let _ = memory.write_u32(block + find, flags);
    if let Some(text) = &text {
        put_text_at(memory, u64::from(block + size), room, text, parent_wide);
        put_ptr(memory, block + find + ptr as u32, u64::from(block + size));
    }
    put_ptr(memory, block + find + 2 * ptr as u32, param);
    for (i, value) in rest.into_iter().enumerate() {
        let _ = memory.write_u32(block + find + 3 * ptr as u32 + 4 * i as u32, value);
    }
    let found = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    ctx.shared.borrow_mut().heap.free(block);
    found
}
