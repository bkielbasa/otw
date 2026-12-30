//! The list view's window procedure.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
#[allow(unused_imports)]
use crate::win32::GuestMemoryAt;

/// The SysListView32 window procedure (report view).
pub fn listview_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    // WM_NOTIFYFORMAT, CCM_SETUNICODEFORMAT, CCM_GETUNICODEFORMAT (#2240).
    if let Some(answer) = crate::win32::controls::format_message(ctx, memory, hwnd, msg, wparam, lparam) {
        return answer;
    }
    let listed = |ctx: &ApiContext| user::is_window(ctx, hwnd) && ctx.shared.borrow().gui.ext.find::<Controls>().is_some_and(|c| c.list_views.contains_key(&hwnd));
    if listed(ctx) {
        hold_arrangement(ctx, hwnd, msg, false);
    }
    // (Where the view is before a message that may scroll it:
    // `tell_scrolled`, #2411.)
    let scrolls = matches!(msg, 0x0114 | 0x0115 | 0x020A | 0x020E | 0x1014 | 0x0100) && listed(ctx) && ctx.shared.borrow().uxtheme.themed;
    let before = scrolls.then(|| scrolled_to(ctx, hwnd));
    let result = listview_proc_inner(ctx, memory, hwnd, msg, wparam, lparam);
    if listed(ctx) {
        hold_arrangement(ctx, hwnd, msg, true);
    }
    // What may change the rows, the columns, the room or the place
    // scrolled to: the scroll bars follow at once (#881), as a tree
    // view's do (#759). Not WM_DESTROY and after, nor the paint.
    let changes = matches!(msg, 0x0001 | 0x0005 | 0x0030 | 0x007D | 0x0114 | 0x0115 | 0x020A | 0x020E | 0x0100 | 0x004E | 0x000B | 0x0113 | 0x0201 | 0x0203)
        || (0x1000..0x1100).contains(&msg) && !matches!(msg, 0x1004 | 0x1005 | 0x100E | 0x1027 | 0x1028 | 0x1029 | 0x1032 | 0x102C | 0x104B | 0x1073 | 0x1038 | 0x1039);
    if changes && user::is_window(ctx, hwnd) && ctx.shared.borrow().gui.ext.find::<Controls>().is_some_and(|c| c.list_views.contains_key(&hwnd)) {
        // (New images or a font: a version 6 list view's view rectangle
        // is taken again, #1085.)
        if matches!(msg, 0x0030 | 0x1003) {
            with_list(ctx, hwnd, |list| list.list_view = None);
        }
        widths_after(ctx, hwnd, msg, result);
        forget_blocks(ctx, hwnd, msg);
        sync_list_scroll(ctx, memory, hwnd);
        if let Some(before) = before {
            tell_scrolled(ctx, memory, hwnd, (msg, wparam, result), before);
        }
    }
    result
}

/// LVM_GETVIEWRECT's rectangle, in the client area's coordinates (#1085;
/// Windows Server 2025 and 2022, `scripts/windows-oracle/lv989.c`, run
/// 50504499585, and `lv1066.c`'s round lv1085, run 50818262551, kept as
/// testdata/lv989-windows.txt, lv1085-windows.txt and
/// lv1085v6-windows.txt).
///
/// * Version 5's large and small icons: the items' bounds, to 2 past
///   the right and bottom, as they were when the bars' view rectangle
///   was last taken (`ListView::view_extent`: LVA_SNAPTOGRID leaves
///   it), where the view is scrolled to, and the client area (six large icons, bounds 13 0 136
///   205, in a client area 169 x 146: 0 0 169 207; scrolled by 47,47:
///   -34 -47 169 160). Its list and report views: 2147483647 0 0 0, and
///   TRUE.
/// * Version 6's large and small icons: the items alone
///   (`IconLayout::view_v6`), scrolled, with LVS_NOSCROLL the client
///   area too; nothing where the origin is with no items. Its report
///   view: the small icons' spacing wide and its rows high, whatever
///   the columns, scrolled by the rows above the top one and by the
///   pixels its columns are (four rows of 19, a spacing of 112 x 19: 0 0
///   112 76; a row down and 30 across: -30 -19 82 57). Its list view: its columns, as
///   high as the rows of one, as they were when the items were last
///   counted (30 items in six columns of 112, five rows of 17: 0 0 672
///   85, the same after the window changed size).
fn view_rect_answer(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> (i32, i32, i32, i32) {
    let view = view_of(ctx, hwnd);
    let v6 = ctx.shared.borrow().uxtheme.themed;
    let union = |a: (i32, i32, i32, i32), b: (i32, i32, i32, i32)| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3));
    match view {
        // (Version 5's list view after an icon view still answers the
        // icons' bounds as they were last taken, #2306; lv2222.c "list",
        // five small icons then LVS_LIST: "view rect 1 0 0 154 87" in a
        // client area 316 x 196. A list made in the list view, and the
        // report view: lv2306.c "listview" and "reportview".)
        LVS_LIST if !v6 => with_list(ctx, hwnd, |list| list.view_extent).unwrap_or((i32::MAX, 0, 0, 0)),
        LVS_REPORT if !v6 => (i32::MAX, 0, 0, 0),
        LVS_REPORT => {
            let width = (listview_proc_inner(ctx, memory, hwnd, 0x1033, 1, 0) & 0xFFFF) as i32;
            let row = row_height(ctx, hwnd);
            let (count, left, top) = with_list(ctx, hwnd, |list| (list.items.len() as i32, list.left, list.top as i32));
            (-left, -top * row, width - left, (count - top) * row)
        }
        LVS_LIST => with_list(ctx, hwnd, |list| list.list_view).map_or((0, 0, 0, 0), |((width, height), _)| (0, 0, width, height)),
        _ => {
            let (mut width, height) = client_size(ctx, hwnd);
            // (An LVS_NOSCROLL list whose window has not changed size
            // since it was made answers the window's width for its
            // client area's, in both versions, #1207: Windows, lv1066.c
            // round lv1085, run 50818262551, 130 x 70 with a client area
            // of 126 x 66: 0 0 130 582 until 400 x 300, then 396.)
            let window = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.width, w.height));
            let as_made = with_list(ctx, hwnd, |list| {
                list.resized |= list.made_size.is_none() || list.made_size != window;
                !list.resized
            });
            if as_made && list_style(ctx, hwnd) & LVS_NOSCROLL != 0 {
                width = window.map_or(width, |w| w.0);
            }
            let origin = with_list(ctx, hwnd, |list| (list.scrolled_across, list.scrolled));
            let scrolled = |r: (i32, i32, i32, i32)| (r.0 - origin.0, r.1 - origin.1, r.2 - origin.0, r.3 - origin.1);
            if !v6 {
                let extent = with_list(ctx, hwnd, |list| list.view_extent);
                return extent.map_or((0, 0, width, height), |extent| union(scrolled(extent), (0, 0, width, height)));
            }
            // (The items added since are counted where they would go, as
            // the bars count them, and take their places when asked for
            // them: `sync_list_scroll`.)
            let (unplaced, free_slot) = with_list(ctx, hwnd, |list| (list.items.kept.iter().enumerate().filter(|(_, item)| item.place.is_none()).map(|(index, _)| index).collect::<Vec<_>>(), list.free_slot));
            place_icons(ctx, hwnd);
            let font = ListFont::of(ctx, hwnd);
            let widths = icon_widths(ctx, hwnd, &font);
            let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
            with_list(ctx, hwnd, |list| {
                list.free_slot = free_slot;
                for index in unplaced {
                    if let Some(item) = list.items.kept.get_mut(index) {
                        item.place = None;
                    }
                }
            });
            // (None where the origin is: 0 2 0 2 at 0,-2, 2 0 2 0 at -2,0.)
            let answer = origin_answer(ctx, hwnd);
            // (Large icons' as the bars took it, #1332: `kept_view_v6`.)
            let rect = kept_view_v6(ctx, hwnd, view, layout.extent(&widths)).map_or_else(|| layout.view_v6(&widths), |seen| layout.view_v6_seen(&widths, seen)).map_or((-answer.0, -answer.1, -answer.0, -answer.1), scrolled);
            if list_style(ctx, hwnd) & LVS_NOSCROLL != 0 { union(rect, (0, 0, width, height)) } else { rect }
        }
    }
}

/// Where large or small icons' items are, in the client area's
/// coordinates, for LVM_SCROLL that way with no bar (`no_bar_scroll`):
/// version 5's items' bounds and 2 past them, as the bars last took
/// them, version 6's view rectangle (its items alone). None for no items.
fn icon_items_rect(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> Option<(i32, i32, i32, i32)> {
    if with_list(ctx, hwnd, |list| list.items.len()) == 0 {
        return None;
    }
    if ctx.shared.borrow().uxtheme.themed {
        return Some(view_rect_answer(ctx, memory, hwnd));
    }
    let (extent, origin) = with_list(ctx, hwnd, |list| (list.view_extent, (list.scrolled_across, list.scrolled)));
    extent.map(|e| (e.0 - origin.0, e.1 - origin.1, e.2 - origin.0, e.3 - origin.1))
}

fn listview_proc_inner(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    // A structure, text or buffer lParam whole, as the program's
    // SendMessage gives it: a 64-bit program's may be above 4 GiB, its
    // low half anything (#2076). OTW's own are below.
    let at = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
    let count = || with_list(ctx, hwnd, |list| list.items.len());
    // A virtual list (LVS_OWNERDATA) keeps no items, from the start.
    let owner_data = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.style & LVS_OWNERDATA != 0);
    if owner_data && msg != 0x0002 {
        with_list(ctx, hwnd, |list| {
            if !list.items.is_virtual() {
                list.items.set_virtual_count(0);
            }
        });
    }
    match msg {
        // LVM_GETITEMCOUNT
        0x1004 => count() as u32,
        // LVM_INSERTITEMA/W
        0x1007 | 0x104D => {
            let wide = msg == 0x104D;
            let mask = lvi_at(memory, at, 0);
            let index = lvi_at(memory, at, 1) as usize;
            let label = if mask & 1 != 0 { item_text_or_callback(memory, at, wide) } else { Some(Vec::new()) };
            // The state whole: an insert reads no stateMask (lvins2004.c,
            // run 51740175759: LVIS_SELECTED | LVIS_CUT kept with a mask
            // of 0, LVIS_CUT or garbage alike; 7-Zip File Manager leaves
            // its LVITEMW's stateMask as its stack had it, #2004).
            let state = if mask & 8 != 0 { lvi_at(memory, at, 3) } else { 0 };
            // Selected and focused as LVM_SETITEMSTATE makes them, below.
            let chosen = state & (LVIS_SELECTED | LVIS_FOCUSED);
            let state = state & !chosen;
            // (The lParam whole, #2082.)
            let item_lparam = if mask & 4 != 0 { lvi_param_at(memory, at) } else { 0 };
            // (Without LVIF_IMAGE: image 0, drawn so, lvimg1920.c.)
            let image = if mask & LVIF_IMAGE != 0 { lvi_at(memory, at, 7) as i32 } else { 0 };
            // A sorted list: no label the parent gives; the item goes
            // where its label sorts (#712).
            if mask & LVIF_TEXT != 0 && label.is_none() && refuses_callback_label(ctx, hwnd) {
                return u32::MAX;
            }
            let order = label_order(ctx, hwnd);
            if !insert_index_valid(owner_data, order.is_some(), lparam, index as i32, lvi_at(memory, at, 2)) {
                return u32::MAX;
            }
            // Large and small icons added take their places in the room
            // there is before the bars they bring (#977).
            if matches!(view_of(ctx, hwnd), LVS_ICON | LVS_SMALLICON) {
                let room = icon_room(ctx, hwnd);
                with_list(ctx, hwnd, |list| {
                    list.room.get_or_insert(room);
                });
            }
            // (A list view's column widens to the label inserted, #1285.)
            let width = label.as_ref().filter(|_| view_of(ctx, hwnd) == LVS_LIST).map(|label| ListFont::of(ctx, hwnd).line_width(label));
            let at = with_list(ctx, hwnd, |list| {
                let index = match (order, &label) {
                    (Some(descending), Some(label)) if !list.items.is_virtual() => crate::win32::listsort::sorted_place(list.items.labels(), label, descending),
                    _ => index,
                };
                let mut state = state;
                if list.ex_style & LVS_EX_CHECKBOXES != 0 && state & LVIS_STATEIMAGEMASK == 0 {
                    state |= 1 << 12; // unchecked
                }
                let mut item = ListItem { state, lparam: item_lparam, image, ..ListItem::default() };
                item.set_text(0, label);
                let at = list.items.insert(index, item);
                // The selection mark stays on its item.
                if list.mark.is_some_and(|m| m >= at) && !list.items.is_virtual() {
                    list.mark = list.mark.map(|m| m + 1);
                }
                at
            });
            if let Some(width) = width {
                grow_list_column(ctx, hwnd, width);
            }
            // (Version 6's small icons take where they start across again,
            // #1213.)
            retake_small_left(ctx, hwnd, Retake::Added);
            invalidate_control(ctx, hwnd);
            // An item inserted selected or focused is made so as
            // LVM_SETITEMSTATE makes it, before LVN_INSERTITEM: asked and
            // told (LVN_ITEMCHANGING, LVN_ITEMCHANGED of those bits alone),
            // the focus taken from the item that had it in between
            // (lvins2004.c, run 51740175759).
            if chosen != 0 {
                set_state(ctx, memory, hwnd, at, chosen, LVIS_SELECTED | LVIS_FOCUSED);
            }
            told_inserted(ctx, memory, hwnd, at);
            at as u32
        }
        // LVM_SETITEMA/W, LVM_GETITEMA/W
        0x1006 | 0x104C | 0x1005 | 0x104B => {
            let wide = msg == 0x104C || msg == 0x104B;
            let mask = lvi_at(memory, at, 0);
            let index = lvi_at(memory, at, 1) as usize;
            let sub = lvi_at(memory, at, 2) as usize;
            if index >= count() {
                return 0;
            }
            if msg == 0x1006 || msg == 0x104C {
                // A virtual list keeps only its rows' states (LVIF_STATE):
                // the rest is the owner's, as on Windows.
                if mask & !8 != 0 && with_list(ctx, hwnd, |list| list.items.is_virtual()) {
                    return 0;
                }
                // A subitem's text is a column's: past them it fails (its
                // texts were made up to the program's iSubItem, #350).
                if mask & 1 != 0 && !with_list(ctx, hwnd, |list| list.is_subitem(sub)) {
                    return 0;
                }
                let value = (mask & 1 != 0).then(|| item_text_or_callback(memory, at, wide));
                // A sorted list's label is never the parent's (#712).
                if sub == 0 && value.as_ref().is_some_and(Option::is_none) && refuses_callback_label(ctx, hwnd) {
                    return 0;
                }
                let relabelled = sub == 0 && value.is_some();
                if let Some(value) = value {
                    with_list(ctx, hwnd, |list| list.items.kept_mut(index).map(|item| item.set_text(sub, value)));
                }
                if mask & 4 != 0 {
                    let value = lvi_param_at(memory, at);
                    with_list(ctx, hwnd, |list| list.items.kept_mut(index).map(|item| item.lparam = value));
                }
                if mask & LVIF_IMAGE != 0 && sub == 0 {
                    let value = lvi_at(memory, at, 7) as i32;
                    with_list(ctx, hwnd, |list| list.items.kept_mut(index).map(|item| item.image = value));
                }
                if mask & 8 != 0 {
                    let (state, state_mask) = (lvi_at(memory, at, 3), lvi_at(memory, at, 4));
                    set_state(ctx, memory, hwnd, index, state, state_mask);
                }
                if relabelled {
                    resort_label(ctx, hwnd, index);
                }
                set_item_columns(ctx, memory, hwnd, at, index);
                invalidate_control(ctx, hwnd);
            } else {
                let Some(item) = with_list(ctx, hwnd, |list| list.items.get(index)) else { return 0 };
                // A list that asks its parent for its items asks for an
                // item's text and image at once, and version 6 for its
                // state with them, with the program's cchTextMax (#2306;
                // lv2222.c "ownerdata", "get item 5 sub 0": "mask 3 max
                // 64", version 6's "mask b max 64"; a kept item's text
                // the parent keeps, "item 2 sub 0 mask 1 max 64").
                let virtual_list = with_list(ctx, hwnd, |list| list.items.is_virtual());
                let together = sub == 0 && mask & 3 == 3 && virtual_list;
                // The state's bits the parent keeps (`asked_state`): a
                // list that asks for its items asks them with the text
                // (#2356; lv2356.c "virtual", a callback mask of ff00:
                // LVM_GETITEM with a mask of 9 is "mask 9 max 64
                // statemask ff00"), another list alone ("mask 8 max -1
                // statemask ff00" of an item whose text it keeps).
                let wanted = if mask & LVIF_STATE != 0 { lvi_at(memory, at, 4) } else { 0 };
                let themed = ctx.shared.borrow().uxtheme.themed;
                let state_mask = with_list(ctx, hwnd, |list| asked_state(list.callback_mask, themed && virtual_list, wanted)).filter(|_| sub == 0);
                let mut given = None;
                if virtual_list && sub == 0 && (mask & 1 != 0 || together) {
                    let (va, capacity) = (lvi_text_at(memory, at), lvi_at(memory, at, 6));
                    // (The indent with them where the program wants it:
                    // lv2325.c "asks", mask 1f: "mask 13 max 64", version
                    // 6's "mask 1b max 64 statemask f00".)
                    let asked = mask & 3 | if together { mask & LVIF_INDENT } else { 0 } | if state_mask.is_some() { LVIF_STATE } else { 0 };
                    let answer = ask_row(ctx, memory, hwnd, index, 0, asked, state_mask.unwrap_or(0), capacity);
                    put_text_at(memory, va, capacity, &answer.text, wide);
                    if together {
                        set_lvi_at(memory, at, 7, answer.image as u32);
                    }
                    given = state_mask.map(|state_mask| (answer.state, state_mask));
                } else if mask & 1 != 0 {
                    let (va, capacity) = (lvi_text_at(memory, at), lvi_at(memory, at, 6));
                    let value = display_text_of(ctx, memory, hwnd, index, sub, capacity);
                    put_text_at(memory, va, capacity, &value, wide);
                }
                if let (None, Some(state_mask)) = (given, state_mask) {
                    given = Some((ask_row(ctx, memory, hwnd, index, 0, LVIF_STATE, state_mask, DRAWN_TEXT).state, state_mask));
                }
                if mask & 4 != 0 {
                    set_lvi_param_at(memory, at, item.lparam);
                }
                // A subitem's iImage is left as the program had it, in
                // both versions (#2234; lv2222.c, run 51851142525: 77
                // given for subitems 1 and 2 comes back, "-> 1 text
                // "cb2.1" image 77", of a list that asks its parent for
                // its items too).
                if mask & LVIF_IMAGE != 0 && sub == 0 && !together {
                    // (I_IMAGECALLBACK asked of the parent, #1920.)
                    let image = display_image(ctx, memory, hwnd, index);
                    set_lvi_at(memory, at, 7, image as u32);
                }
                if mask & 8 != 0 {
                    // (The parent's bits from its answer, no others.)
                    let state = given.map_or(item.state, |(state, state_mask)| merged(item.state, state, state_mask));
                    set_lvi_at(memory, at, 3, state & wanted);
                }
                get_item_columns(ctx, memory, hwnd, at, index);
            }
            1
        }
        // LVM_DELETEITEM, LVM_DELETEALLITEMS
        0x1008 => {
            forget_click(ctx, memory, hwnd);
            if with_list(ctx, hwnd, |list| list.edit.is_some_and(|e| e.item == wparam as usize)) {
                end_label_edit(ctx, memory, hwnd, false);
            }
            // (Its notifications: `delete_item`, #1524.)
            let removed = delete_item(ctx, memory, hwnd, wparam as usize);
            invalidate_control(ctx, hwnd);
            u32::from(removed)
        }
        0x1009 => {
            end_label_edit(ctx, memory, hwnd, false);
            delete_all_told(ctx, memory, hwnd, false);
            if !user::is_window(ctx, hwnd) {
                return 1;
            }
            with_list(ctx, hwnd, |list| {
                list.items.clear();
                list.top = 0;
                list.mark = None;
                list.free_slot = 0;
                list.room = None;
                list.list_view = None;
            });
            forget_list_labels(ctx, hwnd);
            // (Version 6's icons' origin past 0 goes back to it, #1305.)
            if ctx.shared.borrow().uxtheme.themed && matches!(view_of(ctx, hwnd), LVS_ICON | LVS_SMALLICON) {
                let offset = origin_offset(ctx, hwnd);
                with_list(ctx, hwnd, |list| {
                    if let Some(origin) = v6_origin((list.scrolled_across, list.scrolled), offset, true, true, true) {
                        (list.scrolled_across, list.scrolled) = origin;
                    }
                });
            }
            invalidate_control(ctx, hwnd);
            1
        }
        // LVM_GETNEXTITEM(start, flags): LVNI_ALL 0, LVNI_FOCUSED 1, LVNI_SELECTED 2
        // LVNI_ABOVE, LVNI_BELOW, LVNI_TOLEFT, LVNI_TORIGHT: the item
        // next to it that way in the view's layout (#764).
        0x100C => {
            use crate::win32::listselect::{LVNI_ABOVE, LVNI_BELOW, LVNI_TOLEFT, LVNI_TORIGHT};
            let direction = lparam & (LVNI_ABOVE | LVNI_BELOW | LVNI_TOLEFT | LVNI_TORIGHT);
            if direction != 0 && lparam & 1 == 0 {
                let total = count();
                if wparam as i32 >= 0 && wparam as usize >= total {
                    return u32::MAX;
                }
                let grid = grid_of(ctx, memory, hwnd);
                let direction = [LVNI_ABOVE, LVNI_BELOW, LVNI_TOLEFT, LVNI_TORIGHT].into_iter().find(|d| direction & d != 0).unwrap_or(0);
                let mut from = (wparam as i32 >= 0).then_some(wparam as usize);
                // The next that way with the state bits asked for.
                loop {
                    let Some(next) = grid.next(from, direction) else { return u32::MAX };
                    if with_list(ctx, hwnd, |list| list.items.state(next).unwrap_or(0) & lparam & 3 == lparam & 3) {
                        return next as u32;
                    }
                    from = Some(next);
                }
            }
            with_list(ctx, hwnd, |list| {
                let start = if wparam as i32 == -1 { 0 } else { wparam as usize + 1 };
                list.items.next(start, lparam & 3).map_or(u32::MAX, |i| i as u32)
            })
        }
        // LVM_ENSUREVISIBLE
        0x1013 => {
            // (An item there is not: FALSE, lv2356.c "outside",
            // "LVM_ENSUREVISIBLE 200 0 -> 0" of 100 items.)
            if wparam as usize >= count() {
                return 0;
            }
            ensure_visible(ctx, hwnd, wparam as usize);
            // Version 6's report that asks its parent for its items asks
            // the item's indent, shown already or not (#2357; lv2356.c
            // "outside": "item 50 sub 0 mask 10 max -1", and of items 2
            // and 0; version 5 asks nothing).
            if ctx.shared.borrow().uxtheme.themed && view_of(ctx, hwnd) == LVS_REPORT {
                ask_indent(ctx, memory, hwnd, wparam as usize);
            }
            invalidate_control(ctx, hwnd);
            1
        }
        // LVM_INSERTCOLUMNA/W
        0x101B | 0x1061 => {
            let wide = msg == 0x1061;
            let mask = lvc_at(memory, at, 0);
            let width = if mask & 2 != 0 { lvc_at(memory, at, 2) as i32 } else { 80 };
            let title_va = lvc_text_at(memory, at);
            let title = if mask & 4 != 0 { text_at(memory, title_va, wide) } else { Vec::new() };
            let fmt = if mask & 1 != 0 { lvc_at(memory, at, 1) } else { 0 };
            let order = (mask & LVCF_ORDER != 0).then(|| lvc_at(memory, at, 7) as i32);
            // The header (#534), made for the first column if need be.
            let header = ensure_header(ctx, memory, hwnd);
            let at = with_list(ctx, hwnd, |list| {
                let at = (wparam as usize).min(list.columns.len());
                list.columns.insert(at, (title.clone(), width));
                at
            });
            if header != 0 {
                use crate::win32::header::{Change, HDF_STRING, HDI_FORMAT, HDI_ORDER, HDI_TEXT, HDI_WIDTH, HDM_INSERTITEMW};
                // The first column is always left-aligned.
                let fmt = ((if at == 0 { fmt & !3 } else { fmt }) & !(HDF_STRING | 0x600)) | HDF_STRING;
                let mut change = Change { mask: HDI_WIDTH | HDI_TEXT | HDI_FORMAT, text: Some(title), width, fmt, image: -1, ..Change::default() };
                // LVCF_ORDER: its place left to right (#605).
                if let Some(order) = order.filter(|&o| o >= 0) {
                    change.mask |= HDI_ORDER;
                    change.order = order;
                }
                let x64 = memory.ptr_size() == 8;
                let block = user::scratch(ctx, change.room(x64));
                if block != 0 {
                    change.write(memory, block, true);
                    send_header(ctx, memory, header, HDM_INSERTITEMW, at as u32, block);
                    user::free_scratch(ctx, block);
                }
                sync_columns(ctx, hwnd);
            }
            invalidate_control(ctx, hwnd);
            at as u32
        }
        // LVM_GETCOLUMNA/W: what the mask asks of column wparam.
        0x1019 | 0x105F => {
            // The header's, as Windows asks it (it has them first).
            sync_columns(ctx, hwnd);
            let Some((title, width)) = with_list(ctx, hwnd, |list| list.columns.get(wparam as usize).cloned()) else {
                return 0;
            };
            let mask = lvc_at(memory, at, 0);
            let view = crate::win32::x64::View::new_at(memory, &crate::win32::x64::LVCOLUMN, at);
            if mask & 0x1 != 0 {
                // LVCF_FMT: the header's (the alignment, an image), else
                // LVCFMT_LEFT.
                let header = header_of(ctx, hwnd);
                let fmt = if header == 0 { 0 } else { crate::win32::header::with_header(ctx, header, |h| h.items.get(wparam as usize).map_or(0, |i| i.fmt)) };
                view.set(memory, 1, fmt & !(crate::win32::header::HDF_STRING | 0x600));
            }
            if mask & 0x2 != 0 {
                view.set(memory, 2, width as u32); // LVCF_WIDTH
            }
            if mask & 0x4 != 0 {
                let (va, capacity) = (lvc_text_at(memory, at), lvc_at(memory, at, 4));
                put_text_at(memory, va, capacity, &title, msg == 0x105F); // LVCF_TEXT
            }
            if mask & 0x8 != 0 {
                view.set(memory, 5, wparam); // LVCF_SUBITEM
            }
            if mask & LVCF_ORDER != 0 {
                // Its place left to right (#605).
                let header = header_of(ctx, hwnd);
                let order = if header == 0 { wparam } else { crate::win32::header::with_header(ctx, header, |h| h.order_of(wparam as usize).map_or(wparam, |o| o as u32)) };
                view.set(memory, 7, order);
            }
            1
        }
        // LVM_SETCOLUMNA/W: the title and width.
        0x101A | 0x1060 => {
            let mask = lvc_at(memory, at, 0);
            let title_va = lvc_text_at(memory, at);
            let title = (mask & 0x4 != 0).then(|| text_at(memory, title_va, msg == 0x1060));
            let width = (mask & 0x2 != 0).then(|| lvc_at(memory, at, 2) as i32);
            let header = header_of(ctx, hwnd);
            if header != 0 {
                // Through the header (HDM_SETITEM): the parent hears of it
                // (HDN_ITEMCHANGING, HDN_ITEMCHANGED), as on Windows.
                use crate::win32::header::{Change, HDF_STRING, HDI_FORMAT, HDI_TEXT, HDI_WIDTH};
                if with_list(ctx, hwnd, |list| wparam as usize >= list.columns.len()) {
                    return 0;
                }
                let mut change = Change { width: width.unwrap_or(0), ..Change::default() };
                if width.is_some() {
                    change.mask |= HDI_WIDTH;
                }
                if let Some(title) = title {
                    change.mask |= HDI_TEXT;
                    change.text = Some(title);
                }
                if mask & 0x1 != 0 {
                    change.mask |= HDI_FORMAT;
                    let fmt = lvc_at(memory, at, 1);
                    change.fmt = ((if wparam == 0 { fmt & !3 } else { fmt }) & !(HDF_STRING | 0x600)) | HDF_STRING;
                }
                if mask & LVCF_ORDER != 0 {
                    change.mask |= crate::win32::header::HDI_ORDER;
                    change.order = lvc_at(memory, at, 7) as i32;
                }
                return u32::from(change_column(ctx, memory, hwnd, header, wparam as usize, &change));
            }
            let found = with_list(ctx, hwnd, |list| {
                let Some(column) = list.columns.get_mut(wparam as usize) else { return false };
                if let Some(title) = title {
                    column.0 = title;
                }
                if let Some(width) = width {
                    column.1 = width;
                }
                true
            });
            invalidate_control(ctx, hwnd);
            u32::from(found)
        }
        // LVM_GETCOLUMNORDERARRAY(count, int[]), LVM_SETCOLUMNORDERARRAY:
        // the header's order (HDM_GETORDERARRAY, HDM_SETORDERARRAY), as
        // Windows asks it (#605); the columns are drawn and hit in it.
        0x103B | 0x103A => {
            let header = header_of(ctx, hwnd);
            if header == 0 {
                let columns = with_list(ctx, hwnd, |list| list.columns.len());
                if msg == 0x103A || at == 0 {
                    return 0;
                }
                // (The array whole, #2082.)
                for index in 0..(wparam as usize).min(columns) {
                    let _ = memory.write_u32_at(at + 4 * index as u64, index as u32);
                }
                return u32::from(wparam as usize >= columns);
            }
            let hdm = if msg == 0x103B { crate::win32::header::HDM_GETORDERARRAY } else { crate::win32::header::HDM_SETORDERARRAY };
            // (Handed on with the array whole, #2082.)
            let done = crate::win32::x64::with_whole(ctx, &[u64::from(hdm), u64::from(wparam), at], || send_header(ctx, memory, header, hdm, wparam, lparam));
            if msg == 0x103A && done != 0 {
                invalidate_control(ctx, hwnd);
            }
            done
        }
        // LVM_DELETECOLUMN
        0x101C => {
            let removed = with_list(ctx, hwnd, |list| (wparam as usize) < list.columns.len() && {
                list.columns.remove(wparam as usize);
                true
            });
            let header = header_of(ctx, hwnd);
            if removed && header != 0 {
                send_header(ctx, memory, header, crate::win32::header::HDM_DELETEITEM, wparam, 0);
                sync_columns(ctx, hwnd);
            }
            invalidate_control(ctx, hwnd);
            u32::from(removed)
        }
        // LVM_GETCOLUMNWIDTH, LVM_SETCOLUMNWIDTH (LVSCW_AUTOSIZE and
        // LVSCW_AUTOSIZE_USEHEADER measure the texts in the list's font;
        // another width under 0 fills the client)
        // A list view (LVS_LIST) has one width for all its columns
        // (#918; Windows, lvicon927.c, run 50481418143: 96 with no image
        // list and narrow labels; LVM_SETCOLUMNWIDTH 0, 70 answers 1 and
        // the items are 70 apart, whatever their labels; a width of 0,
        // LVSCW_AUTOSIZE and another column answer 0 and change
        // nothing). Large and small icons have none (0).
        0x101D if matches!(view_of(ctx, hwnd), LVS_ICON | LVS_SMALLICON) => 0,
        0x101D if view_of(ctx, hwnd) == LVS_LIST => {
            let font = ListFont::of(ctx, hwnd);
            IconLayout::of(ctx, hwnd, LVS_LIST, &font, &[icon_widest(ctx, hwnd, LVS_LIST, &font)]).cell.0 as u32
        }
        0x101E if matches!(view_of(ctx, hwnd), LVS_ICON | LVS_SMALLICON) => 0,
        0x101E if view_of(ctx, hwnd) == LVS_LIST => {
            let requested = lparam as u16 as i16 as i32;
            if wparam != 0 || requested <= 0 {
                return 0;
            }
            with_list(ctx, hwnd, |list| list.list_column = Some(requested));
            invalidate_control(ctx, hwnd);
            1
        }
        0x101D => {
            sync_columns(ctx, hwnd);
            with_list(ctx, hwnd, |list| list.columns.get(wparam as usize).map(|c| c.1 as u32).unwrap_or(0))
        }
        0x101E => {
            // The width is a short in the low word: WinForms sends
            // MAKELPARAM(LVSCW_AUTOSIZE, 0), 0xFFFF.
            let requested = lparam as u16 as i16 as i32;
            u32::from(set_column_width(ctx, memory, hwnd, wparam as usize, requested))
        }
        // LVM_ARRANGE: large and small icons take their places for the
        // view's size as it is now (#927), in the order of their places
        // (#977).
        0x1016 => {
            // (FALSE in a list and in report view: Windows, lv977.c.)
            if !matches!(view_of(ctx, hwnd), LVS_ICON | LVS_SMALLICON) {
                return 0;
            }
            settle_icons(ctx, hwnd);
            // (LVA_SNAPTOGRID: each to its nearest cell, #989.)
            if wparam == LVA_SNAPTOGRID {
                snap_icons(ctx, hwnd);
                place_icons(ctx, hwnd);
            } else {
                retake_small_left(ctx, hwnd, Retake::Again);
                small_from_start(ctx, hwnd);
                arrange_icons(ctx, hwnd);
            }
            with_list(ctx, hwnd, |list| list.arranged_now = true);
            tiles_arranged(ctx, hwnd);
            invalidate_control(ctx, hwnd);
            1
        }
        // LVM_GETITEMSPACING(small): the large icons' spacing (65535 a
        // way LVM_SETICONSPACING set to -1), or a small icon's cell
        // (Windows: 43 x 43 and 96 x 16 with no image lists),
        // MAKELONG(cx, cy).
        0x1033 => {
            note_view(ctx, hwnd);
            // (A version 6 list answers a small spacing of its own in
            // large icons, #1187, and in list and report views, #1205.)
            if wparam != 0 {
                let cell = small_answer(ctx, hwnd, view_of(ctx, hwnd));
                return icon_spacing_answer(ctx, hwnd, LVS_SMALLICON, cell);
            }
            let font = ListFont::of(ctx, hwnd);
            let cell = IconLayout::of_large(ctx, hwnd, &font).spacing();
            icon_spacing_answer(ctx, hwnd, LVS_ICON, cell)
        }
        // LVM_SETICONSPACING(0, MAKELONG(cx, cy)): the large icons'
        // spacing, -1 for the image list's again; answers the spacing
        // before (#918; Windows, the same run: 60 x 40 answers 43 x 43
        // with no image list and 75 x 75 with images of 32; four items
        // "It N" in a client area 186 wide are then at 20, 80, 140 and
        // under the first, 40 lower; 0 x 0 changes nothing).
        // The items stay where they are (#977: Windows' rectangles of
        // items at 43 apart are the same after 60 x 40; their icon
        // rectangles narrow to the spacing).
        0x1035 => {
            let font = ListFont::of(ctx, hwnd);
            let was = icon_spacing_answer(ctx, hwnd, LVS_ICON, IconLayout::of_large(ctx, hwnd, &font).spacing());
            settle_icons(ctx, hwnd);
            // The lParam -1 asks for the images' spacing again: in a
            // 32-bit program 0xFFFFFFFF, in a 64-bit one -1 whole in
            // version 5 and its low 32 bits in version 6 (#1187; Windows
            // Server 2025 and 2022, `scripts/windows-oracle/lv1066.c`
            // round lv1187, run 50840327198, `testdata/lv1187*-windows.txt`:
            // a 64-bit version 5 list given MAKELPARAM(-1, -1) answers
            // 65535 x 65535, given (LPARAM)-1 43 x 43; version 6 and
            // 32-bit lists 43 x 43 for both).
            let v6 = ctx.shared.borrow().uxtheme.themed;
            let whole = crate::win32::x64::message_params(ctx, hwnd, msg, wparam, lparam).1;
            let again = lparam == u32::MAX && (v6 || memory.ptr_size() == 4 || whole == u64::MAX);
            let (cx, cy) = (lparam as u16 as i16 as i32, (lparam >> 16) as u16 as i16 as i32);
            let again = with_list(ctx, hwnd, |list| {
                // (-1 with no spacing set changes nothing: Windows'
                // "R: small large 43 x 43" and, with the large images
                // taken away, "R: small large 91 x 91"; after one, a
                // half of -1 included, the images' again: "Vicon P K R"
                // 43 x 43.)
                if again {
                    let set = list.icon_spacing != (None, None);
                    list.icon_spacing = (None, None);
                    return set;
                }
                // (Else each half: more than 0 is kept, -1 is kept and
                // answered as 65535 whatever the images, 0 keeps what
                // there was: "Vicon K" 60 x 65535, "Vicon P N" 65535 x
                // 40, "Vicon L32 P K" 60 x 65535.)
                for (kept, asked) in [(&mut list.icon_spacing.0, cx), (&mut list.icon_spacing.1, cy)] {
                    if asked > 0 || asked == -1 {
                        *kept = Some(asked);
                    }
                }
                false
            });
            // (-1 after a spacing was set: the images' again, #1084.)
            if again {
                measure_icon_spacing(ctx, hwnd, false, true);
            }
            retake_small_left(ctx, hwnd, Retake::Again);
            small_from_start(ctx, hwnd);
            invalidate_control(ctx, hwnd);
            was
        }
        // LVM_FINDITEMA/W(start, LVFINDINFO): the first item after
        // `start` (-1: from the first) with that lParam or text; -1 for
        // none. WinForms finds an item's index so (LVFI_PARAM, its ID).
        0x100D | 0x1053 => {
            // (LVFINDINFO: flags, psz and lParam pointer-sized after it;
            // the structure and its text whole, #2076.)
            use crate::win32::GuestMemoryAt;
            let ptr = u64::from(memory.ptr_size());
            let read_ptr = |memory: &mut dyn GuestMemory, va: u64| if ptr == 8 { memory.read_u64_at(va).unwrap_or(0) } else { u64::from(memory.read_u32_at(va).unwrap_or(0)) };
            let flags = memory.read_u32_at(at).unwrap_or(0);
            let wanted_text = (flags & (LVFI_STRING | LVFI_PARTIAL) != 0).then(|| {
                let va = read_ptr(memory, at + ptr);
                text_at(memory, va, msg == 0x1053)
            });
            // (LVFI_PARAM's lParam whole, #2082.)
            let wanted_param = read_ptr(memory, at + 2 * ptr);
            let total = count();
            let start = if wparam as i32 == -1 { 0 } else { wparam as usize + 1 };
            let order: Vec<usize> = if flags & LVFI_WRAP != 0 { (start..total).chain(0..start.min(total)).collect() } else { (start..total).collect() };
            // (A list that asks its parent for its items: the parent
            // finds it, LVN_ODFINDITEM, #2357.)
            if with_list(ctx, hwnd, |list| list.items.is_virtual()) {
                return find_by_parent(ctx, memory, hwnd, start as u32, at, msg == 0x1053);
            }
            for index in order {
                let Some(item) = with_list(ctx, hwnd, |list| list.items.get(index)) else { continue };
                let found = match &wanted_text {
                    Some(wanted) => {
                        // (Case ignored, past ASCII too.)
                        let label = String::from_utf16_lossy(&display_text(ctx, memory, hwnd, index, 0)).to_lowercase();
                        let wanted = String::from_utf16_lossy(wanted).to_lowercase();
                        if flags & LVFI_PARTIAL != 0 { label.starts_with(&wanted) } else { label == wanted }
                    }
                    None => flags & LVFI_PARAM != 0 && item.lparam == wanted_param,
                };
                if found {
                    return index as u32;
                }
            }
            u32::MAX
        }
        // LVM_GETSTRINGWIDTHA/W: a text's width in the list's font.
        0x1011 | 0x1057 => {
            if at == 0 {
                return 0;
            }
            let value = text_at(memory, at, msg == 0x1057);
            ListFont::of(ctx, hwnd).extent_width(&value) as u32
        }
        // LVM_GETITEMRECT(item, RECT whose left names the part).
        // (The RECT, POINT and LVHITTESTINFO lParams of these whole: a
        // 64-bit program's may be above 4 GiB, #2082.)
        0x100E => {
            let code = memory.read_u32_at(at).unwrap_or(0);
            let Some(rect) = item_part(ctx, memory, hwnd, wparam as usize, code, true).and_then(|rects| rects.part(code)) else { return 0 };
            let _ = crate::win32::gdi::write_rect_at(memory, at, rect);
            1
        }
        // LVM_GETSUBITEMRECT(item, RECT: top the subitem, left the part),
        // report view only. Subitem 0 is the item (its bounds the row's).
        0x1038 => {
            let (sub, code) = (memory.read_u32_at(at + 4).unwrap_or(0) as usize, memory.read_u32_at(at).unwrap_or(0));
            if view_of(ctx, hwnd) != LVS_REPORT || code > LVIR_SELECTBOUNDS {
                return 0;
            }
            let Some(rects) = item_part(ctx, memory, hwnd, wparam as usize, if sub == 0 { code } else { LVIR_BOUNDS }, sub == 0) else { return 0 };
            let rect = if sub == 0 {
                rects.part(code)
            } else {
                let (columns, top) = with_list(ctx, hwnd, |list| (list.columns.clone(), list.top));
                let row = wparam as i32 - top as i32;
                // A subitem's LVIR_ICON is empty in version 6; version
                // 5's is as wide as the small images (#2234; lv2222.c,
                // run 51851142525, small images of 16: "item 0 sub 1
                // bounds 1 100 19 160 36 icon 1 100 19 116 36", version
                // 6 "icon 1 100 24 100 43").
                let small = with_list(ctx, hwnd, |list| list.images[1]);
                let icon = if small != 0 && !crate::win32::uxtheme::themed(ctx) { ctx.shared.borrow().ext.get::<crate::win32::commctrl::ImageLists>().get(&small).map_or(0, |l| l.width) } else { 0 };
                report_layout(ctx, hwnd, &columns).cell(row, sub).map(|cell| if code == LVIR_ICON { crate::win32::gfx::Rect::new(cell.left, cell.top, cell.left + icon, cell.bottom) } else { cell })
            };
            let Some(rect) = rect else { return 0 };
            let _ = crate::win32::gdi::write_rect_at(memory, at, rect);
            1
        }
        // LVM_HITTEST, LVM_SUBITEMHITTEST(LVHITTESTINFO: pt 0, flags 8,
        // iItem 12, iSubItem 16): the item at its point, or -1.
        0x1012 | 0x1039 => {
            let (x, y) = (memory.read_u32_at(at).unwrap_or(0) as i32, memory.read_u32_at(at + 4).unwrap_or(0) as i32);
            let (item, sub, flags) = hit_test(ctx, memory, hwnd, x, y, msg == 0x1039);
            let _ = memory.write_u32_at(at + 8, flags);
            let _ = memory.write_u32_at(at + 12, item as u32);
            if msg == 0x1039 {
                let _ = memory.write_u32_at(at + 16, sub as u32);
            }
            item as u32
        }
        // LVM_SETITEMSTATE (index -1: all), LVM_GETITEMSTATE
        0x102B => {
            let (state, mask) = (lvi_at(memory, at, 3), lvi_at(memory, at, 4));
            if wparam as i32 == -1 && with_list(ctx, hwnd, |list| list.items.is_virtual()) {
                return set_virtual_states(ctx, memory, hwnd, state, mask);
            }
            if wparam as i32 == -1 {
                // Every item: never the focus, nor a selection in an
                // LVS_SINGLESEL list (#744).
                if state & mask & LVIS_FOCUSED != 0 || (state & mask & LVIS_SELECTED != 0 && single_selection(ctx, hwnd)) {
                    return 0;
                }
                set_all_states(ctx, memory, hwnd, state, mask);
                return 1;
            }
            u32::from(set_state(ctx, memory, hwnd, wparam as usize, state, mask))
        }
        // LVM_GETSELECTIONMARK, LVM_SETSELECTIONMARK(0, index): the
        // mark a Shift click's range starts from; the old one (#743).
        0x1042 => with_list(ctx, hwnd, |list| list.mark.map_or(u32::MAX, |m| m as u32)),
        0x1043 => with_list(ctx, hwnd, |list| {
            let old = list.mark.map_or(u32::MAX, |m| m as u32);
            if (-1..list.items.len() as i64).contains(&(lparam as i32 as i64)) {
                list.mark = (lparam as i32 >= 0).then_some(lparam as usize);
            }
            old
        }),
        // (The bits its parent keeps asked of it: `item_state`.)
        0x102C => item_state(ctx, memory, hwnd, wparam as usize, lparam),
        // LVM_GETCALLBACKMASK, LVM_SETCALLBACKMASK(mask): the bits of an
        // item's state the parent keeps (#2356; lv2356.c: TRUE, and the
        // mask comes back whole, 0xFFFFFFFF and 0x10000 too).
        0x100A => with_list(ctx, hwnd, |list| list.callback_mask),
        0x100B => {
            with_list(ctx, hwnd, |list| list.callback_mask = wparam);
            invalidate_control(ctx, hwnd);
            1
        }
        // LVM_GETITEMTEXTA/W, LVM_SETITEMTEXTA/W
        0x102D | 0x1073 => {
            let sub = lvi_at(memory, at, 2) as usize;
            let (va, capacity) = (lvi_text_at(memory, at), lvi_at(memory, at, 6));
            let value = display_text_of(ctx, memory, hwnd, wparam as usize, sub, capacity);
            put_text_at(memory, va, capacity, &value, msg == 0x1073)
        }
        0x102E | 0x1074 => {
            let sub = lvi_at(memory, at, 2) as usize;
            let value = item_text_or_callback(memory, at, msg == 0x1074);
            if sub == 0 && value.is_none() && refuses_callback_label(ctx, hwnd) {
                return 0;
            }
            let set = with_list(ctx, hwnd, |list| {
                let column = list.is_subitem(sub);
                match list.items.kept_mut(wparam as usize) {
                    Some(item) if column => {
                        item.set_text(sub, value);
                        true
                    }
                    _ => false,
                }
            });
            if set && sub == 0 {
                resort_label(ctx, hwnd, wparam as usize);
            }
            invalidate_control(ctx, hwnd);
            u32::from(set)
        }
        // LVM_SETEXTENDEDLISTVIEWSTYLE(mask, style), LVM_GETEXTENDEDLISTVIEWSTYLE
        0x1036 => {
            // (Check boxes turned on or off place version 6's small icons
            // again past where they are, #1214.)
            let mask = if wparam == 0 { u32::MAX } else { wparam };
            if with_list(ctx, hwnd, |list| ((list.ex_style & !mask) | (lparam & mask)) ^ list.ex_style) & LVS_EX_CHECKBOXES != 0 {
                small_again(ctx, hwnd);
            }
            let old = with_list(ctx, hwnd, |list| {
                let old = list.ex_style;
                list.ex_style_sent = true;
                let mask = if wparam == 0 { u32::MAX } else { wparam };
                list.ex_style = (list.ex_style & !mask) | (lparam & mask);
                if list.ex_style & LVS_EX_CHECKBOXES != 0 {
                    for item in &mut list.items.kept {
                        if item.state & LVIS_STATEIMAGEMASK == 0 {
                            item.state |= 1 << 12;
                        }
                    }
                }
                old
            });
            // Check boxes turned on measure version 6's small icons' rows
            // again (#1087), as their state list does.
            // (And their state images' size is kept for the large icons'
            // spacing, #1125.)
            let boxes = with_list(ctx, hwnd, |list| list.ex_style & LVS_EX_CHECKBOXES != 0);
            if old & LVS_EX_CHECKBOXES == 0 && boxes {
                note_check_boxes(ctx, memory, hwnd);
                measure_small_rows(ctx, hwnd);
            } else if old & LVS_EX_CHECKBOXES != 0 && !boxes {
                note_no_check_boxes(ctx, hwnd);
            }
            // LVS_EX_HEADERDRAGDROP is the header's HDS_DRAGDROP (#605).
            let header = header_of(ctx, hwnd);
            let drag = with_list(ctx, hwnd, |list| list.ex_style & LVS_EX_HEADERDRAGDROP != 0);
            if header != 0 {
                if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(header) {
                    let bit = crate::win32::header::HDS_DRAGDROP;
                    window.style = if drag { window.style | bit } else { window.style & !bit };
                }
            }
            // LVS_EX_HEADERINALLVIEWS, LVS_EX_COLUMNOVERFLOW (#627).
            layout_header(ctx, memory, hwnd);
            invalidate_control(ctx, hwnd);
            old
        }
        0x1037 => with_list(ctx, hwnd, |list| list.ex_style),
        // LVM_GETSELECTEDCOUNT, LVM_GETTOPINDEX, LVM_GETCOUNTPERPAGE
        0x1032 => with_list(ctx, hwnd, |list| list.items.selected_count() as u32),
        0x1027 => match view_of(ctx, hwnd) {
            LVS_REPORT => with_list(ctx, hwnd, |list| list.top as u32),
            // (A list view's: the first item of its first column on show.)
            LVS_LIST => {
                let font = ListFont::of(ctx, hwnd);
                let layout = IconLayout::of(ctx, hwnd, LVS_LIST, &font, &[icon_widest(ctx, hwnd, LVS_LIST, &font)]);
                (with_list(ctx, hwnd, |list| list.scrolled) * layout.per_line) as u32
            }
            _ => 0,
        },
        // (The icon and small icon views answer the number of items, in
        // both versions: #2234; lv2222.c, run 51851142525, "count 5 per
        // page 5" where the report and the list view have 10.)
        0x1028 => match view_of(ctx, hwnd) {
            LVS_ICON | LVS_SMALLICON => with_list(ctx, hwnd, |list| list.items.len() as u32),
            // The list view: the rows of a column, above where its
            // horizontal bar goes, times the whole columns across, in
            // both versions (#2306; lv2306.c "listview", a client area
            // 316 x 196: "per page 10" with rows of 17 in a column of
            // 160, 40 in columns of 70, 22 and 44 with rows of 16 in
            // columns of 144 and 70; 106 high, 10 and 20; 56 high, 4
            // and 8).
            LVS_LIST => {
                let font = ListFont::of(ctx, hwnd);
                let layout = IconLayout::of(ctx, hwnd, LVS_LIST, &font, &icon_widths(ctx, hwnd, &font));
                (layout.per_line.max(1) * (layout.size.0 / layout.cell.0.max(1)).max(1)) as u32
            }
            _ => visible_rows(ctx, hwnd) as u32,
        },
        // LVM_SETITEMCOUNT: a list that asks its parent for its items
        // (LVS_OWNERDATA) has that many; others only make room.
        0x102F => {
            let style = ctx.shared.borrow().gui.window(hwnd).map(|w| w.style).unwrap_or(0);
            if style & LVS_OWNERDATA != 0 {
                // Only the count is kept (#356); an int's, so a
                // negative one is FALSE.
                let Ok(count) = usize::try_from(wparam as i32) else { return 0 };
                with_list(ctx, hwnd, |list| {
                    list.items.set_virtual_count(count);
                    list.top = list.top.min(count.saturating_sub(1));
                });
                invalidate_control(ctx, hwnd);
                return 1;
            }
            1
        }
        // LVM_SETIMAGELIST(which, list): the old one. LVM_GETIMAGELIST.
        // Small images of another height than the last, or another state
        // list, measure version 6's small icons' rows again (#1087).
        // Large images given set the large icons' spacing: always in
        // version 5, in version 6 only in the large icon view (#1084).
        0x1003 => {
            note_view(ctx, hwnd);
            images_given(ctx, hwnd, wparam);
            // (Small images given and a state list given or taken away
            // place version 6's small icons again past where they are,
            // #1214.)
            if (wparam == 1 && lparam != 0) || wparam == 2 {
                small_again(ctx, hwnd);
            }
            let old = with_list(ctx, hwnd, |list| list.images.get_mut(wparam as usize).map(|slot| core::mem::replace(slot, lparam)));
            // (The list keeps the size of a list given: the small
            // images' is their room, which a list taken away leaves,
            // #1124; version 6 takes the large spacing from the three
            // later, #1125, large images given set it without the state
            // images.)
            // (The rows are as high as the state images, which version
            // 5 looks at as they are; small images given count what the
            // small icons and a list view are wide by again and take the
            // place of a measured column, and small images taken away
            // undo version 5's, #1205.)
            let v6 = ctx.shared.borrow().uxtheme.themed;
            let was = with_list(ctx, hwnd, |list| list.image_rooms[1].1);
            if wparam < 3 {
                note_images(ctx, hwnd, wparam as usize, wparam == 2 && !v6);
            }
            let measure = match wparam {
                1 => with_list(ctx, hwnd, |list| list.image_rooms[1].1) != was,
                2 => old.is_some_and(|old| old != lparam),
                _ => false,
            };
            if wparam == 1 {
                if lparam != 0 {
                    let height = with_list(ctx, hwnd, |list| list.image_rooms[1].1);
                    listview_ownerdraw::images_raise_rows(ctx, hwnd, height);
                }
                if measure {
                    state_as_it_is(ctx, hwnd);
                }
                if lparam != 0 {
                    count_column(ctx, hwnd);
                }
                if lparam != 0 || !v6 {
                    with_list(ctx, hwnd, |list| (list.measured_column, list.report_width) = (None, None));
                }
                // (Small images given undo LVM_SETCOLUMNWIDTH's column,
                // in version 6 a list of others only; version 6 measures
                // its list view's labels as they are then, #1285; lv1299:
                // "Vlist i11 S16" 112 in both, "Vlist S16 i11 S16" 112 and
                // 60, "S32" 128; "Vlist t4 S16" 112 and 151, "Vlist i1 i7
                // S16" 112 in both.)
                if lparam != 0 && (!v6 || old != Some(lparam)) {
                    with_list(ctx, hwnd, |list| list.list_column = None);
                }
                if lparam != 0 && v6 {
                    let font = ListFont::of(ctx, hwnd);
                    grow_list_column(ctx, hwnd, icon_widest(ctx, hwnd, LVS_LIST, &font));
                }
            }
            match (measure, wparam) {
                (true, 1) => measure_small_rows_alone(ctx, hwnd),
                (true, _) => measure_small_rows(ctx, hwnd),
                _ => {}
            }
            // (A state list taken away, #1213: "Vsmall X16 Vlist Vsmall X0"
            // 2 right of the points again.)
            if wparam == 2 && lparam == 0 {
                retake_small_left(ctx, hwnd, Retake::Back);
            }
            if wparam == 0 && lparam != 0 && (view_of(ctx, hwnd) == LVS_ICON || !ctx.shared.borrow().uxtheme.themed) {
                measure_icon_spacing(ctx, hwnd, false, false);
            }
            invalidate_control(ctx, hwnd);
            old.unwrap_or(0)
        }
        0x1002 => with_list(ctx, hwnd, |list| list.images.get(wparam as usize).copied().unwrap_or(0)),
        // LVM_SETVIEW (LV_VIEW_ICON..LV_VIEW_TILE), LVM_GETVIEW: version
        // 6's alone (`listview_tile`, #2407, #2433).
        0x108E => set_view(ctx, memory, hwnd, wparam),
        0x108F => get_view(ctx, hwnd),
        // LVM_SETTILEVIEWINFO, LVM_GETTILEVIEWINFO, LVM_SETTILEINFO,
        // LVM_GETTILEINFO (#2407).
        0x10A2 if ctx.shared.borrow().uxtheme.themed => set_tile_view_info(ctx, memory, hwnd, at),
        0x10A3 => get_tile_view_info(ctx, memory, hwnd, at),
        0x10A4 => set_tile_info(ctx, memory, hwnd, at),
        0x10A5 => get_tile_info(ctx, memory, hwnd, at),
        // LVM_SETBKCOLOR, LVM_SETTEXTCOLOR, LVM_SETTEXTBKCOLOR: kept,
        // drawn in (#609); LVM_GETBKCOLOR and the others: the colour,
        // else the system's (the text's and its background's
        // CLR_DEFAULT).
        0x1001 | 0x1024 | 0x1026 => {
            with_list(ctx, hwnd, |list| {
                *match msg {
                    0x1001 => &mut list.bk_colour,
                    0x1024 => &mut list.text_colour,
                    _ => &mut list.text_bk_colour,
                } = Some(lparam)
            });
            invalidate_control(ctx, hwnd);
            1
        }
        0x1000 => with_list(ctx, hwnd, |list| list.bk_colour).unwrap_or_else(|| crate::win32::gfx::rgb_to_colorref(crate::win32::gdi::sys_color(5))),
        // LVM_GETVIEWRECT(RECT): FALSE for no rectangle (#1085).
        0x1022 => {
            if at == 0 {
                return 0;
            }
            let rect = view_rect_answer(ctx, memory, hwnd);
            for (index, value) in [rect.0, rect.1, rect.2, rect.3].into_iter().enumerate() {
                let _ = memory.write_u32_at(at + 4 * index as u64, value as u32);
            }
            1
        }
        0x1023 => with_list(ctx, hwnd, |list| list.text_colour).unwrap_or(CLR_DEFAULT),
        0x1025 => with_list(ctx, hwnd, |list| list.text_bk_colour).unwrap_or(CLR_DEFAULT),
        // LVM_REDRAWITEMS, LVM_UPDATE: accepted.
        0x1015 | 0x102A => {
            invalidate_control(ctx, hwnd);
            1
        }
        // LVM_SORTITEMS(lParamSort, compare), LVM_SORTITEMSEX (#712).
        // (lParamSort and the function whole, #2082.)
        0x1030 | 0x1051 => {
            let (sort, compare) = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam);
            sort_items(ctx, memory, hwnd, compare, sort, msg == 0x1051)
        }
        // LVM_GETHEADER: the column header, made in report view (#534).
        0x101F => {
            if view_of(ctx, hwnd) == LVS_REPORT {
                ensure_header(ctx, memory, hwnd)
            } else {
                header_of(ctx, hwnd)
            }
        }
        // LVM_EDITLABELA/W(item): edit its label (-1: end the edit, as
        // losing the focus does); the edit, or 0 (#532).
        0x1017 | 0x1076 => {
            if wparam as i32 == -1 {
                end_label_edit(ctx, memory, hwnd, true);
                return 0;
            }
            begin_label_edit(ctx, memory, hwnd, wparam as usize)
        }
        // LVM_GETEDITCONTROL: the edit while a label is edited.
        0x1018 => with_list(ctx, hwnd, |list| list.edit.map_or(0, |e| e.hwnd)),
        // LVM_CANCELEDITLABEL: the edit ends, its text not taken.
        0x10B3 => {
            end_label_edit(ctx, memory, hwnd, false);
            0
        }
        // LVM_GETCOLUMNDROPDOWNRECT(column, RECT*): its drop-down part's
        // rectangle, as the header gives it (HDM_GETITEMDROPDOWNRECT);
        // FALSE without one (#627). (0x10A2 is LVM_SETTILEVIEWINFO in
        // Windows' headers, and version 6's is that, above; version 5
        // answers it 0, lv2407.c "views", as this does for a column
        // with no drop-down part.)
        0x10A2 => {
            let header = header_of(ctx, hwnd);
            if header == 0 || at == 0 {
                return 0;
            }
            // (The RECT whole for the header too, Round 20 of #2028.)
            let hdm = crate::win32::header::HDM_GETITEMDROPDOWNRECT;
            crate::win32::x64::with_whole(ctx, &[u64::from(hdm), u64::from(wparam), at], || send_header(ctx, memory, header, hdm, wparam, lparam))
        }
        // LVM_GETFOCUSEDCOLUMN: the header's focused item while the
        // header has the keyboard focus, else -1 (#627).
        0x10BA => {
            let header = header_of(ctx, hwnd);
            if header == 0 || ctx.shared.borrow().gui.focus_hwnd != header {
                return u32::MAX;
            }
            send_header(ctx, memory, header, crate::win32::header::HDM_GETFOCUSEDITEM, 0, 0)
        }
        // LVM_CREATEDRAGIMAGE(item, &upper left): an image list of the
        // item's icon and label as the list draws them (#723).
        LVM_CREATEDRAGIMAGE => create_drag_image(ctx, memory, hwnd, wparam as usize, at),
        // LVM_SCROLL(dx, dy), pixels (#898): a report view goes down by
        // `scroll_rows` and across by the pixels, a list view across by
        // `scroll_columns` and not at all, FALSE, when dy is not 0; the
        // icons by the pixels, where no bar shows that way as far as
        // `no_bar_scroll` lets them (#1300). TRUE otherwise.
        0x1014 => {
            let (dx, dy) = (wparam as i32, lparam as i32);
            match view_of(ctx, hwnd) {
                LVS_REPORT => {
                    move_list(ctx, hwnd, true, scroll_rows(dy, row_height(ctx, hwnd)));
                    move_list(ctx, hwnd, false, dx);
                }
                LVS_LIST => {
                    if dy != 0 {
                        return 0;
                    }
                    let font = ListFont::of(ctx, hwnd);
                    let widest = [icon_widest(ctx, hwnd, LVS_LIST, &font)];
                    let column = IconLayout::of(ctx, hwnd, LVS_LIST, &font, &widest).cell.0;
                    let v6 = ctx.shared.borrow().uxtheme.themed;
                    move_list(ctx, hwnd, false, scroll_columns(dx, column, v6));
                }
                // (Large and small icons go by their bar's position back,
                // and on no further than the bar's last position: Windows,
                // lvicon927.c, run 50481418143: from 29 above the items,
                // the bar at 21, 0,-500 goes to 50 above them, the bar at
                // 0; then 0,5000 to 333, the bar's last, not 283, #978.)
                _ => {
                    let (style, v6) = (list_style(ctx, hwnd), ctx.shared.borrow().uxtheme.themed);
                    // (LVS_NOSCROLL: FALSE, and nothing moves, in both
                    // versions; Windows, lv1300, 288 steps of each.)
                    if style & LVS_NOSCROLL != 0 {
                        return 0;
                    }
                    // (Version 5's bars are its items' where they are now,
                    // placed since the bars were last taken or not:
                    // Windows, lv1300, small icons under LVS_AUTOARRANGE
                    // with SB_VERT 0..137 page 66 at 0 do not go up for
                    // 0,-3, #1207.)
                    if !v6 {
                        sync_list_scroll(ctx, memory, hwnd);
                        hold_while_scrolled(ctx, hwnd);
                    }
                    let (style, client) = (list_style(ctx, hwnd), client_size(ctx, hwnd));
                    for (vertical, by) in [(true, dy), (false, dx)] {
                        let shown = style & if vertical { user::WS_VSCROLL } else { user::WS_HSCROLL } != 0;
                        if !shown {
                            let (_, max, pos, page) = ctx.shared.borrow().gui.window(hwnd).map_or((0, 0, 0, 0), |w| w.scroll[vertical as usize]);
                            // (Version 5 with no bar at all, neither shown
                            // nor given a range, does not move either:
                            // lv989.c, run 50504499585, small icons with
                            // the origin at -50,-30, LVM_SCROLL 5,5.)
                            let barless = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.scroll.iter().all(|bar| bar.1 == 0 && bar.3 == 0));
                            let none_shown = style & (user::WS_VSCROLL | user::WS_HSCROLL) == 0;
                            let how = match () {
                                _ if none_shown && (v6 || barless) => NoBar::Still,
                                _ if !v6 && page > 0 => NoBar::Bar { pos, last: user::scroll_position(0, max, page, i32::MAX) },
                                _ => NoBar::Items,
                            };
                            let items = if how == NoBar::Items { icon_items_rect(ctx, memory, hwnd) } else { None };
                            let moves = no_bar_scroll(by, items, client, vertical, how);
                            // (Version 5 held back on gives the hidden bar
                            // the items' range, whole in its page, where
                            // the other bar is shown or has a range:
                            // Windows, lv1300, eight large icons from 3
                            // to 85, 10,0 moves 3 and sets SB_HORZ 0..81
                            // page 82; with neither, it stays 0..0.)
                            let other = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.scroll[!vertical as usize].3);
                            let other_shown = style & if vertical { user::WS_HSCROLL } else { user::WS_VSCROLL } != 0;
                            if let (false, NoBar::Items, Some(items), true, true) = (v6, how, items, by > moves, other_shown || other > 0) {
                                let extent = if vertical { items.3 - items.1 } else { items.2 - items.0 }.max(0);
                                with_list(ctx, hwnd, |list| list.bars_set[vertical as usize] = Some(((extent - 1).max(0), extent as u32)));
                                if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                                    w.ensure_scroll_info();
                                    w.scroll[vertical as usize] = (0, (extent - 1).max(0), 0, extent as u32);
                                }
                            }
                            let to = with_list(ctx, hwnd, |list| {
                                let at = if vertical { list.scrolled } else { list.scrolled_across };
                                let to = at.saturating_add(moves);
                                let (at, synced) = if vertical { (&mut list.scrolled, &mut list.synced.0) } else { (&mut list.scrolled_across, &mut list.synced.1) };
                                let moved = to != *at;
                                *at = to;
                                *synced = to;
                                moved
                            });
                            if to {
                                invalidate_control(ctx, hwnd);
                            }
                            continue;
                        }
                        let (_, max, pos, page) = ctx.shared.borrow().gui.window(hwnd).map_or((0, 0, 0, 0), |w| w.scroll[vertical as usize]);
                        let last = user::scroll_position(0, max, page, i32::MAX);
                        // (The bar counts from the view rectangle's left
                        // or top, #989.)
                        let (origin, start) = with_list(ctx, hwnd, |list| {
                            let rect = list.view_rect.map_or((0, 0, 0, 0), |kept| kept.0);
                            if vertical { (list.scrolled, rect.1) } else { (list.scrolled_across, rect.0) }
                        });
                        let last = last.saturating_add(start);
                        if by <= 0 || origin.saturating_add(by) <= last {
                            move_list(ctx, hwnd, vertical, by);
                            continue;
                        }
                        let to = last.max(origin);
                        with_list(ctx, hwnd, |list| {
                            let (at, synced) = if vertical { (&mut list.scrolled, &mut list.synced.0) } else { (&mut list.scrolled_across, &mut list.synced.1) };
                            *at = to;
                            *synced = to;
                        });
                        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                            w.scroll[vertical as usize].2 = (last - start).max(pos);
                        }
                        invalidate_control(ctx, hwnd);
                    }
                    // (Version 5 takes its view rectangle again, with the
                    // origin where it went, and its bars from it, #1207:
                    // Windows, lv1066.c round lv1085, run 50818262551,
                    // LVS_ALIGNLEFT large icons with SB_HORZ 0..887 page
                    // 186 go to 10,0 for 10,0 and the bar to 0..877 pos 0,
                    // so that SB_LEFT then goes back to 10, not 0; six
                    // large icons at 100 x 60, SB_HORZ 0..148 pos 0, 0..141
                    // after 7,9. Its bars' arrows and thumbs leave it: SB_
                    // LINERIGHT keeps 0..877.) It goes as far as its bars
                    // let it first: with SB_VERT at 0, 0,-3 leaves it.
                    if !v6 {
                        sync_list_scroll(ctx, memory, hwnd);
                        with_list(ctx, hwnd, |list| list.view_rect = None);
                    }
                }
            }
            1
        }
        // LVM_GETITEMPOSITION(index, POINT*): where the item is (#977;
        // Windows, lv977.c, run 50496805347): a large or small icon's
        // point (`ListItem::place`, a large icon's image's corner: 21,2
        // in a cell of 43 at 0,0), a list-mode item's image's (its cell's
        // corner without state images), a report row's image's (2 and
        // the row's top).
        0x1010 => {
            let total = count();
            if wparam as usize >= total || at == 0 {
                return 0;
            }
            let index = wparam as usize;
            let view = view_of(ctx, hwnd);
            let point = if matches!(view, LVS_ICON | LVS_SMALLICON) {
                settle_icons(ctx, hwnd);
                let font = ListFont::of(ctx, hwnd);
                let widths = icon_widths(ctx, hwnd, &font);
                IconLayout::of(ctx, hwnd, view, &font, &widths).point(index)
            } else {
                // (A list view's item's image's, after the state images:
                // "Vlist X16" 16,0 in version 5 and 19,0 in version 6,
                // #1219.)
                let Some(rects) = item_rects(ctx, memory, hwnd, index) else { return 0 };
                (rects.icon.left, rects.bounds.top)
            };
            let _ = memory.write_u32_at(at, point.0 as u32);
            let _ = memory.write_u32_at(at + 4, point.1 as u32);
            1
        }
        // LVM_SETITEMPOSITION(index, MAKELPARAM(x, y)) and
        // LVM_SETITEMPOSITION32(index, POINT*): a large or small icon's
        // point, as given (-1,-1 too); the others added then go to the
        // first cells free (`free_slot`), and LVS_AUTOARRANGE arranges
        // the items by their points. TRUE in large and small icons and
        // in report view (where it changes nothing), FALSE in a list
        // and for no such item (Windows, the same run).
        0x100F | 0x1031 => {
            let view = view_of(ctx, hwnd);
            if view == LVS_LIST || wparam as usize >= count() || (msg == 0x1031 && at == 0) {
                return 0;
            }
            let point = if msg == 0x1031 {
                // (The POINT whole, #2082.)
                let mut word = |va: u64| memory.read_u32_at(va).unwrap_or(0) as i32;
                (word(at), word(at + 4))
            } else {
                (i32::from(lparam as u16 as i16), i32::from((lparam >> 16) as u16 as i16))
            };
            // (The items added and not yet placed take theirs after it:
            // Windows' three items, the first moved to 100,50 before the
            // view shows, are then at 100,50, 21,2 and 64,2.)
            // (Version 6's items under LVS_AUTOARRANGE stay where they are,
            // #1308: lv1066.c round lv1308, "Vicon o1", "Vsmall S16 o3",
            // "Vicon z0 o1 z1 o3"; one put somewhere without it keeps the
            // items where they are in other cells, `arrange_icons`.)
            let v6 = ctx.shared.borrow().uxtheme.themed;
            if v6 && matches!(view, LVS_ICON | LVS_SMALLICON) && list_style(ctx, hwnd) & LVS_AUTOARRANGE != 0 {
                return 1;
            }
            if matches!(view, LVS_ICON | LVS_SMALLICON) && !with_list(ctx, hwnd, |list| list.items.is_virtual()) {
                // (Version 5 under LVS_AUTOARRANGE takes its bars with the
                // item where it was put before it arranges them again, and
                // a bar so set keeps that range, #1207: Windows, lv1066.c
                // round lv1300, run 50903915099, eight large icons from 13
                // with item 0 put at -20,2 keep SB_HORZ 0..90 page 91, at
                // 2,-30 0..68 page 69, at 400,2 0..0 page 1, and LVM_SCROLL
                // 10,0 then moves none. The origin stays where it was:
                // lv977.c, run 50496805347, item 3 put at -20,300 leaves
                // them two to a row when arranged.)
                if !v6 && list_style(ctx, hwnd) & LVS_AUTOARRANGE != 0 {
                    settle_icons(ctx, hwnd);
                    let kept = with_list(ctx, hwnd, |list| {
                        (list.arrangement_held, list.bars_held) = (Some(view), false);
                        if let Some(item) = list.items.kept.get_mut(wparam as usize) {
                            item.place = Some(point);
                        }
                        (list.scrolled, list.scrolled_across, list.synced, list.asked)
                    });
                    sync_list_scroll(ctx, memory, hwnd);
                    with_list(ctx, hwnd, |list| {
                        list.arrangement_held = None;
                        (list.scrolled, list.scrolled_across, list.synced, list.asked) = kept;
                    });
                }
                with_list(ctx, hwnd, |list| {
                    list.moved |= v6;
                    list.free_slot = 0;
                    if let Some(item) = list.items.kept.get_mut(wparam as usize) {
                        item.place = Some(point);
                    }
                });
                settle_icons(ctx, hwnd);
                invalidate_control(ctx, hwnd);
            }
            1
        }
        // LVM_GETORIGIN(POINT): how far large and small icons are
        // scrolled; a report and a list view have none in version 5
        // (FALSE, the point left as it was), and in version 6 how far
        // their rows and columns are, in pixels (#1275; Windows, lv1066.c
        // round lv1275, run 50893481373: a report 30 across and 3 rows of
        // 19 down "origin 1 30,57", a list 1 column of 96 across "origin
        // 1 96,0").
        0x1029 => {
            let view = view_of(ctx, hwnd);
            if matches!(view, LVS_REPORT | LVS_LIST) || at == 0 {
                if at == 0 || !ctx.shared.borrow().uxtheme.themed {
                    return 0;
                }
                let (x, y) = if view == LVS_REPORT {
                    let (left, top) = with_list(ctx, hwnd, |list| (list.left, list.top));
                    (left, (top as i32).saturating_mul(row_height(ctx, hwnd)))
                } else {
                    let font = ListFont::of(ctx, hwnd);
                    let widest = [icon_widest(ctx, hwnd, LVS_LIST, &font)];
                    let column = IconLayout::of(ctx, hwnd, LVS_LIST, &font, &widest).cell.0;
                    (with_list(ctx, hwnd, |list| list.scrolled).saturating_mul(column), 0)
                };
                let _ = memory.write_u32_at(at, x as u32);
                let _ = memory.write_u32_at(at + 4, y as u32);
                return 1;
            }
            let (x, y) = origin_answer(ctx, hwnd);
            let _ = memory.write_u32_at(at, x as u32);
            let _ = memory.write_u32_at(at + 4, y as u32);
            1
        }
        // LVM_GETIMAGELIST and the rest: none.
        0x1000..=0x10FF => 0,
        // DI_GETDRAGIMAGE ("ShellGetDragImage", from the source helper's
        // InitializeFromWindow): comctl32 v6 fills the SHDRAGIMAGE with
        // the image of its selected items (#723).
        m if m >= 0xC000 && m == crate::win32::xmsg::format_number(&mut ctx.shared.borrow_mut().gui.atoms, DI_GETDRAGIMAGE) => shell_drag_image(ctx, memory, hwnd, at),
        // (WM_PAINT with a DC in wParam: into that DC, the window left
        // as it was, by user::paint_into before this, #1908, #1925.)
        0x000F => {
            paint_list(ctx, memory, hwnd);
            0
        }
        0x0014 => 1, // WM_ERASEBKGND
        // WM_LBUTTONDOWN / WM_LBUTTONDBLCLK: select (Ctrl and Shift
        // select several, #743); the checkbox toggles. A press on an item
        // that moves past the drag rectangle is LVN_BEGINDRAG (#741); one on
        // no item, a marquee (#764).
        0x0201 | 0x0203 => {
            let (x, y) = ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32);
            // A second click on a selected item's label, in a list that
            // had the focus, edits it unless a double click follows
            // (LVS_EDITLABELS, #532); a double click edits nothing. The
            // wait starts here: Windows' list takes the button's release
            // in a loop of its own inside WM_LBUTTONDOWN, and WinForms
            // never passes WM_LBUTTONUP on to it.
            let had_focus = ctx.shared.borrow().gui.focus_hwnd == hwnd;
            // Windows' list follows the button in a loop of its own and
            // says first that it let the mouse go (NM_RELEASEDCAPTURE),
            // before the selection, NM_SETFOCUS and NM_CLICK (#1243;
            // lv1237: every click and double click).
            notify_hdr(ctx, memory, hwnd, crate::win32::header::NM_RELEASEDCAPTURE);
            if !is_window(ctx, hwnd) {
                return 0;
            }
            edit_timer(ctx, memory, hwnd, false);
            let editable = msg == 0x0201 && had_focus && ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.style & LVS_EDITLABELS != 0);
            let again = if editable {
                let (hit, _, flags) = hit_test(ctx, memory, hwnd, x, y, false);
                let selected = hit >= 0 && with_list(ctx, hwnd, |list| list.items.state(hit as usize).unwrap_or(0) & LVIS_SELECTED != 0);
                (selected && flags & LVHT_ONITEMLABEL != 0).then_some((hit as usize, true))
            } else {
                None
            };
            with_list(ctx, hwnd, |list| list.slow_click = again);
            if again.is_some() {
                edit_timer(ctx, memory, hwnd, true);
            }
            // On an item's state image (where LVM_HITTEST finds it, in
            // every view; #1237): NM_CLICK (NM_DBLCLK) and, with check
            // boxes, the box toggled after it; the selection, the focus
            // and the drag stay out, and a double click opens nothing,
            // as in both versions of Windows' list.
            let (hit, _, flags) = hit_test(ctx, memory, hwnd, x, y, false);
            let index = match pressed_item(ctx, memory, hwnd, x, y) {
                Pressed::Scrolled => {
                    user::set_focus(ctx, memory, hwnd);
                    return 0;
                }
                Pressed::Item(index) => Some(index),
                Pressed::Nothing => None,
            };
            // (The focus taken after a click's selection: "Bl" asks and
            // tells of it, then NM_SETFOCUS, then NM_CLICK, lv1237.)
            if index.is_none() || flags == LVHT_ONITEMSTATEICON || msg == 0x0203 {
                user::set_focus(ctx, memory, hwnd);
            }
            if hit >= 0 && flags == LVHT_ONITEMSTATEICON {
                with_list(ctx, hwnd, |list| list.slow_click = None);
                edit_timer(ctx, memory, hwnd, false);
                notify_at(ctx, memory, hwnd, if msg == 0x0203 { NM_DBLCLK } else { NM_CLICK }, hit, (x, y));
                if is_window(ctx, hwnd) && with_list(ctx, hwnd, |list| list.ex_style & LVS_EX_CHECKBOXES != 0) {
                    // Version 6's code -189 after the click's NM_CLICK
                    // (a double click's second click tells NM_DBLCLK and
                    // no more), before the toggle (#1525).
                    if msg == 0x0201 {
                        notify_189(ctx, memory, hwnd, 1);
                    }
                    if is_window(ctx, hwnd) {
                        toggle_check(ctx, memory, hwnd, hit as usize);
                    }
                }
                return 0;
            }
            let (ctrl, shift) = (wparam & MK_CONTROL != 0, wparam & MK_SHIFT != 0);
            let Some(index) = index else {
                // No item, the list given the focus by the click without
                // Ctrl or Shift: nothing more, no NM_CLICK, the selection
                // kept (lv1243, both versions: "r A e" NM_RELEASEDCAPTURE
                // and NM_SETFOCUS alone; with Ctrl NM_CLICK too).
                // (A drag from there is a marquee all the same.)
                let quiet = !had_focus && !(ctrl || shift) && msg == 0x0201;
                let told = told_item(ctx, memory, hwnd, x, y);
                // Dragged past the drag rectangle: a marquee (#764,
                // `drag_from_nothing`).
                if msg == 0x0201 && drag_detected(ctx, memory, hwnd, (x, y)) {
                    drag_from_nothing(ctx, memory, hwnd, (x, y), told, wparam, quiet);
                    return 0;
                }
                // No item: the selection goes (but with Ctrl or Shift).
                if !(ctrl || shift) && !quiet {
                    deselect_for_press(ctx, memory, hwnd);
                }
                if !quiet {
                    notify_at(ctx, memory, hwnd, if msg == 0x0203 { NM_DBLCLK } else { NM_CLICK }, told, (x, y));
                }
                return 0;
            };
            if msg == 0x0203 {
                // The first click selected already; a double click on one
                // of several selected items opens them all.
                if with_list(ctx, hwnd, |list| list.items.state(index).unwrap_or(0) & LVIS_SELECTED == 0) && !(ctrl || shift) {
                    set_selection(ctx, memory, hwnd, index);
                }
                notify_at(ctx, memory, hwnd, NM_DBLCLK, index as i32, (x, y));
                notify_at(ctx, memory, hwnd, LVN_ITEMACTIVATE, index as i32, (x, y));
                return 0;
            }
            let (before, others) = with_list(ctx, hwnd, |list| (list.items.state(index).unwrap_or(0), list.items.selected_count() > 1));
            let (mark, rows_marquee) = (with_list(ctx, hwnd, |list| list.mark), marquee_from_row(ctx, memory, hwnd, (x, y), flags));
            // (With Ctrl alone, or a marquee's keys, the selection waits
            // for the button: a drag selects otherwise, `drag_from_item`.)
            let waits = !single_selection(ctx, hwnd) && ((ctrl && !shift) || (rows_marquee && (ctrl || shift)));
            let keep = !waits && click_selection(ctx, memory, hwnd, index, wparam);
            if !is_window(ctx, hwnd) {
                return 0;
            }
            if !waits {
                user::set_focus(ctx, memory, hwnd);
            }
            // As Windows' list: the button followed until it is let go
            // (a click) or the pointer leaves the drag rectangle (a drag
            // of the selected items, or a marquee).
            if drag_detected(ctx, memory, hwnd, (x, y)) {
                drag_from_item(ctx, memory, hwnd, index, (x, y), wparam, if rows_marquee { Some(mark) } else { None });
                return 0;
            }
            if waits {
                // Ctrl alone on an item's image or label: version 6's code
                // -189 with kind 2 as the button is let go, before the
                // selection (#1525).
                if ctrl && !shift {
                    notify_189(ctx, memory, hwnd, 2);
                    if !is_window(ctx, hwnd) {
                        return 0;
                    }
                }
                click_selection(ctx, memory, hwnd, index, wparam);
                if !is_window(ctx, hwnd) {
                    return 0;
                }
                user::set_focus(ctx, memory, hwnd);
            }
            if keep {
                keep_pressed(ctx, memory, hwnd, index);
            }
            notify_at(ctx, memory, hwnd, NM_CLICK, index as i32, (x, y));
            // A second click on a selected item's label selects it again
            // (lv1237, lv1243) when the wait for a double click is over
            // (`reselect`, #2398): the timer that edits the label of a
            // list with LVS_EDITLABELS.
            let version_6 = ctx.shared.borrow().uxtheme.themed;
            if keep && is_window(ctx, hwnd) && again.is_none() && reselects(had_focus, flags & LVHT_ONITEMLABEL != 0, before, version_6, others) {
                with_list(ctx, hwnd, |list| list.slow_click = Some((index, true)));
                edit_timer(ctx, memory, hwnd, true);
            }
            0
        }
        // WM_RBUTTONDOWN: the item pressed takes the focus (and the
        // selection, unless selected or with Ctrl or Shift); a drag is
        // LVN_BEGINRDRAG (#741), else NM_RCLICK and, unless the parent
        // answers it, WM_CONTEXTMENU, as Windows' list does in its own
        // loop: WM_RBUTTONUP never comes after it.
        0x0204 => {
            let (x, y) = ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32);
            forget_click(ctx, memory, hwnd);
            user::set_focus(ctx, memory, hwnd);
            let index = match pressed_item(ctx, memory, hwnd, x, y) {
                Pressed::Scrolled => return 0,
                Pressed::Item(index) => Some(index),
                Pressed::Nothing => None,
            };
            // As a left click (#1526; lv1066.c round lv1526, run
            // 51253222556, both versions): NM_RELEASEDCAPTURE first; an
            // item not selected is selected as a click selects it ("3
            // 0/2", "3 0/1", "1 3/0", NM_RCLICK); on its state image
            // nothing of the selection, NM_RCLICK, then the check box
            // toggled.
            notify_hdr(ctx, memory, hwnd, crate::win32::header::NM_RELEASEDCAPTURE);
            if !is_window(ctx, hwnd) {
                return 0;
            }
            let (hit, _, flags) = hit_test(ctx, memory, hwnd, x, y, false);
            let on_box = hit >= 0 && flags == LVHT_ONITEMSTATEICON;
            match index {
                _ if on_box => {}
                Some(index) => {
                    let selected = with_list(ctx, hwnd, |list| list.items.state(index).unwrap_or(0) & LVIS_SELECTED != 0);
                    if wparam & (MK_CONTROL | MK_SHIFT) == 0 && !selected {
                        click_selection(ctx, memory, hwnd, index, 0);
                    } else {
                        set_state(ctx, memory, hwnd, index, LVIS_FOCUSED, LVIS_FOCUSED);
                    }
                }
                None => deselect_for_press(ctx, memory, hwnd),
            }
            let screen = {
                let shared = ctx.shared.borrow();
                let (cx, cy) = user::client_screen_origin(&shared.gui, hwnd);
                (cx + x, cy + y)
            };
            if user::drag_detect_handing(ctx, memory, screen, 1, MSGF_COMMCTRL_BEGINDRAG) {
                if let Some(index) = index {
                    notify_at(ctx, memory, hwnd, LVN_BEGINRDRAG, index as i32, (x, y));
                }
                return 0;
            }
            let told = index.map_or_else(|| told_item(ctx, memory, hwnd, x, y), |i| i as i32);
            let answer = notify_at(ctx, memory, hwnd, crate::win32::header::NM_RCLICK, told, (x, y));
            if on_box && is_window(ctx, hwnd) && with_list(ctx, hwnd, |list| list.ex_style & LVS_EX_CHECKBOXES != 0) {
                // Version 6's code -189, kind 1, after NM_RCLICK as after
                // NM_CLICK (#1525).
                notify_189(ctx, memory, hwnd, 1);
                if is_window(ctx, hwnd) {
                    toggle_check(ctx, memory, hwnd, hit as usize);
                }
            }
            if answer == 0 && is_window(ctx, hwnd) {
                let (sx, sy) = ctx.shared.borrow().gui.cursor;
                user::send(ctx, memory, hwnd, user::WM_CONTEXTMENU, hwnd, (sx as u32 & 0xFFFF) | (sy as u32) << 16);
            }
            0
        }
        // WM_RBUTTONUP: taken by WM_RBUTTONDOWN's loop (sent by a program
        // after it, it is no second context menu).
        0x0205 => 0,
        // WM_MOUSEWHEEL: three rows a notch in report view; a column in
        // list view; in large and small icons three lines, or as many as
        // leave a line of the page in sight (#898: 63 of a page of 96,
        // 42 of one of 79; run 50468784227).
        //
        // WM_MOUSEHWHEEL (#2411; lv2410.c "scroll"): version 6 alone
        // takes it. A report goes three lines of 6 pixels across a
        // notch, right for a positive turn ("WM_MOUSEHWHEEL 120":
        // "origin 18 0"); the other views go as for the wheel turned
        // the other way (large icons 63 down, a list view right).
        // Both answer 1 when taken.
        0x020A | 0x020E => {
            let across = msg == 0x020E;
            if across && !ctx.shared.borrow().uxtheme.themed {
                return user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            }
            let turn = (wparam >> 16) as i16 as i32;
            let delta = wheel_notches(ctx, hwnd, if across { -turn } else { turn });
            match view_of(ctx, hwnd) {
                LVS_REPORT if across => {
                    let step = user::wheel_lines(ctx, hwnd, delta, i32::MAX);
                    let (_, max, pos, page) = ctx.shared.borrow().gui.window(hwnd).map_or((0, 0, 0, 0), |w| w.scroll[0]);
                    let last = user::scroll_position(0, max, page, i32::MAX);
                    move_list(ctx, hwnd, false, (pos - step * 6).clamp(0, last) - pos);
                }
                LVS_REPORT => {
                    let rows = visible_rows(ctx, hwnd);
                    let step = user::wheel_lines(ctx, hwnd, delta, rows as i32);
                    with_list(ctx, hwnd, |list| {
                        let max = list.items.len().saturating_sub(rows) as i32;
                        list.top = (list.top as i32 - step).clamp(0, max) as usize;
                    });
                }
                LVS_LIST => {
                    // The setting's lines of a column a notch, no more
                    // than the columns that fit whole: a column where
                    // one fits (#898), two to the end where three do
                    // (#2411: lv2410.c "scroll", five columns, "h 0..4
                    // page 3", "WM_MOUSEWHEEL -120": "dx 2 dy 0"); none
                    // when the setting is 0.
                    let (_, max, pos, page) = ctx.shared.borrow().gui.window(hwnd).map_or((0, 0, 0, 0), |w| w.scroll[0]);
                    let step = user::wheel_lines(ctx, hwnd, delta, (page as i32).max(1));
                    let last = user::scroll_position(0, max, page, i32::MAX);
                    move_list(ctx, hwnd, false, (pos - step).clamp(0, last) - pos);
                }
                _ => {
                    let page = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.scroll[1].3 as i32);
                    let line = icon_line(ctx, hwnd).1;
                    // Lines a notch, as many as the setting says, but a line of
                    // the page stays in sight.
                    let page_lines = (page / line.max(1) - 1).max(1);
                    let step = user::wheel_lines(ctx, hwnd, delta, page_lines);
                    move_list(ctx, hwnd, true, -step * line);
                }
            }
            invalidate_control(ctx, hwnd);
            1
        }
        // WM_VSCROLL, WM_HSCROLL: the window's own bars.
        0x0115 | 0x0114 => {
            if msg == 0x0115 {
                forget_click(ctx, memory, hwnd);
            }
            scroll_list(ctx, hwnd, msg == 0x0115, wparam & 0xFFFF);
            0
        }
        // WM_KEYDOWN: the parent hears of every key (LVN_KEYDOWN: 7-Zip
        // goes up a folder on Backspace); arrows move, Space toggles the
        // checkbox, Enter opens.
        0x0100 => {
            // (A key that moves ends the string typed, #2377: Home, Up
            // and Down measured; a letter's key, Shift, Space and F5 do
            // not.)
            if (0x21..=0x28).contains(&wparam) {
                forget_typed(ctx, hwnd);
            }
            list_key_down(ctx, memory, hwnd, wparam);
            let total = count();
            if total == 0 {
                return 0;
            }
            // F2 edits the focused item's label (LVS_EDITLABELS, #532).
            if wparam == VK_F2 {
                let editable = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.style & LVS_EDITLABELS != 0);
                let focused = with_list(ctx, hwnd, |list| list.items.next(0, LVIS_FOCUSED).or_else(|| list.items.next(0, LVIS_SELECTED)));
                if let (true, Some(index)) = (editable, focused) {
                    begin_label_edit(ctx, memory, hwnd, index);
                }
                return 0;
            }
            let current = with_list(ctx, hwnd, |list| list.items.next(0, LVIS_SELECTED));
            // Enter opens the selected item.
            if wparam == 0x0D {
                list_notify(ctx, memory, hwnd, NM_RETURN, current.map_or(-1, |c| c as i32), 0, 0);
                if let Some(index) = current {
                    list_notify(ctx, memory, hwnd, LVN_ITEMACTIVATE, index as i32, 0, 0);
                }
                return 0;
            }
            // The keys move from the focused item (#743), through the
            // view's layout (#764): a grid's rows and columns, a page.
            let focused = with_list(ctx, hwnd, |list| list.items.next(0, LVIS_FOCUSED));
            let next = match wparam {
                0x21..=0x28 => {
                    // (A mirrored list's Left and Right the other way
                    // round, #845.)
                    let mirrored = ctx.shared.borrow().gui.window(hwnd).is_some_and(user::rtl::mirrored);
                    let vk = crate::win32::listselect::turned(wparam, mirrored);
                    // (A report's Left and Right scroll it a line
                    // across, 6 pixels, in both versions, and leave the
                    // focus: lv2410.c "scroll", "key 39": "h 0..399 page
                    // 299 pos 6", #2411.)
                    if view_of(ctx, hwnd) == LVS_REPORT && matches!(vk, 0x25 | 0x27) {
                        scroll_list(ctx, hwnd, false, if vk == 0x27 { 1 } else { 0 });
                        return 0;
                    }
                    let Some(next) = icon_key(ctx, hwnd, vk, focused).unwrap_or_else(|| grid_of(ctx, memory, hwnd).key(vk, focused)) else { return 0 };
                    next
                }
                // Space: the focused item's check box toggles, then it is
                // selected; Ctrl+Space: its selection toggles, then its
                // check box (#1237: both versions, measured).
                0x20 => {
                    let Some(index) = focused else { return 0 };
                    let boxes = with_list(ctx, hwnd, |list| list.ex_style & LVS_EX_CHECKBOXES != 0);
                    let ctrl = ctx.shared.borrow().gui.keys[0x11] & 0x80 != 0;
                    if ctrl {
                        key_selection(ctx, memory, hwnd, index, true);
                    }
                    if boxes && is_window(ctx, hwnd) {
                        toggle_check(ctx, memory, hwnd, index);
                    }
                    if ctrl {
                        return 0;
                    }
                    // (Space on a focused item that is selected leaves the
                    // others selected: "A1 W" keeps item 1, #1237.)
                    let shift = ctx.shared.borrow().gui.keys[0x10] & 0x80 != 0;
                    let kept = with_list(ctx, hwnd, |list| list.items.state(index).is_some_and(|s| s & (LVIS_FOCUSED | LVIS_SELECTED) == LVIS_FOCUSED | LVIS_SELECTED));
                    if !shift && kept {
                        space_on_selected(ctx, memory, hwnd, index);
                        return 0;
                    }
                    index
                }
                _ => return user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
            };
            if Some(next) != focused || wparam == 0x20 {
                key_selection(ctx, memory, hwnd, next, wparam == 0x20);
            }
            0
        }
        // WM_GETDLGCODE: the arrow keys and the characters belong to the
        // list (`eraseflag3004.c`, run 52709329470).
        0x0087 => 0x1 | 0x80,
        // WM_CHAR: the type-ahead (#2377), by the message's time.
        0x0102 => {
            let now = ctx.shared.borrow().gui.message_time;
            typed(ctx, memory, hwnd, wparam, now);
            0
        }
        0x0007 | 0x0008 => {
            // (The string typed ends with the focus, #2377.)
            if msg == 0x0008 {
                forget_typed(ctx, hwnd);
            }
            invalidate_control(ctx, hwnd);
            let answer = user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            // A report that asks its parent for its items, before it
            // tells of the focus (#2357; lv2356.c "outside"): as it
            // loses it, the focused item's indent asked and then
            // LVN_ODCACHEHINT of the rows shown, in both versions
            // ("item 3 sub 0 mask 10 max -1", "LVN_ODCACHEHINT from 0 to
            // 10", "NM_KILLFOCUS"); as it takes it, version 5's
            // LVN_ODCACHEHINT alone.
            if user::is_window(ctx, hwnd) && shown_rows(ctx, memory, hwnd).is_some() {
                let themed = ctx.shared.borrow().uxtheme.themed;
                if msg == 0x0008 {
                    if let Some(focused) = with_list(ctx, hwnd, |list| list.items.next(0, LVIS_FOCUSED)) {
                        ask_indent(ctx, memory, hwnd, focused);
                    }
                }
                if msg == 0x0008 || !themed {
                    hint_shown_rows(ctx, memory, hwnd);
                }
            }
            // The parent told: NM_SETFOCUS, NM_KILLFOCUS (both versions,
            // lv2222.c, run 51827440447: "focus list", "destroy list").
            super::listview_focus::tell_focus(ctx, memory, hwnd, msg == 0x0007);
            answer
        }
        // WM_UPDATEUISTATE: UIS_SET (1) or UIS_CLEAR (2) of
        // UISF_HIDEFOCUS hides or shows the focus rectangle; WM_QUERYUISTATE
        // answers it (#1263; lv1066.c round lv1263, run 50880877267: "u1"
        // uistate 1 and no rectangle, "u0" uistate 0 and the rectangle).
        0x0128 => {
            if (wparam >> 16) & 1 != 0 && matches!(wparam & 0xFFFF, 1 | 2) {
                with_list(ctx, hwnd, |list| list.hide_focus = wparam & 0xFFFF == 1);
                invalidate_control(ctx, hwnd);
            }
            user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        0x0129 => u32::from(with_list(ctx, hwnd, |list| list.hide_focus)),
        0x0002 => {
            edit_timer(ctx, memory, hwnd, false);
            // (Its items told gone first, even with the parent being
            // destroyed: `delete_all_told`, #1524.)
            delete_all_told(ctx, memory, hwnd, true);
            drop_own_font(ctx, hwnd);
            drop_check_boxes(ctx, hwnd);
            ctx.shared.borrow_mut().gui.ext.get_mut::<Controls>().list_views.remove(&hwnd);
            0
        }
        // WM_CREATE: the parent says which notifications it wants
        // (#2240); a report view makes its header (#534).
        0x0001 => {
            crate::win32::controls::ask_format(ctx, memory, hwnd);
            // (The list's own font, before the header takes it; #1123.
            // And what the system's icon spacing is then, #1201.)
            own_font(ctx, hwnd);
            // (Sixteen of that font's characters, which a list made while
            // the system's icon title font is Arial -20 keeps after it goes
            // back: #1225, lv1066.c round lv1201, run 50833985995, "G2
            // Vsmall" 176 x 24 in version 5 ('0' 11 wide), 144 x 27 in
            // version 6 (average 9), "G2 Vsmall G0 T" 176 x 16, 144 x 19.)
            count_column(ctx, hwnd);
            take_icon_gap(ctx, hwnd);
            let made = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.width, w.height));
            with_list(ctx, hwnd, |list| list.made_size = made);
            if view_of(ctx, hwnd) == LVS_REPORT {
                ensure_header(ctx, memory, hwnd);
                listview_ownerdraw::measure_rows(ctx, memory, hwnd);
            }
            0
        }
        // WM_SIZE, WM_STYLECHANGED: the header follows. The rows the
        // parent draws are measured again (#2845).
        0x0005 | 0x007D => {
            let report = style_changed(ctx, memory, hwnd, msg, wparam, at);
            let window = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.width, w.height));
            with_list(ctx, hwnd, |list| list.resized |= msg == 0x0005 && list.made_size != window);
            // (Not at the WM_SIZE of its making: one question then.)
            if report || msg == 0x0005 && with_list(ctx, hwnd, |list| list.resized) {
                listview_ownerdraw::measure_rows(ctx, memory, hwnd);
            }
            layout_header(ctx, memory, hwnd);
            invalidate_control(ctx, hwnd);
            user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        // WM_THEMECHANGED (SetWindowTheme sends it) measures version 6's
        // small icons' rows again while the list has check boxes, whose
        // state list follows the theme; WM_SETTINGCHANGE of the icon
        // title font, the non-client or icon metrics, or of nothing
        // named, while the list has its own font (none set; #1087,
        // lv1087b and lv1087c; #1205). WM_SETTINGCHANGE
        // of the fonts and metrics takes version 6's large icons'
        // spacing again, with the state images (#1125: 43 x 56 in a list
        // with check boxes and no images). Both versions then take what
        // the system's icon spacing is (#1201: 58 x 68 once it is 90 x
        // 100), and the icon title font if the list's font is its own.
        0x031A | 0x001A => {
            if msg == 0x001A && settings_measure_spacing(wparam, lparam) {
                let gap = with_list(ctx, hwnd, |list| list.icon_gap);
                take_icon_gap(ctx, hwnd);
                if ctx.shared.borrow().uxtheme.themed {
                    measure_icon_spacing(ctx, hwnd, false, true);
                }
                settings_spacing_again(ctx, memory, hwnd, gap);
                if own_font_follows(ctx, hwnd) {
                    font_keeps_view(ctx, hwnd);
                    listview_proc(ctx, memory, hwnd, user::WM_SETFONT, 0, 0);
                }
                invalidate_control(ctx, hwnd);
            }
            // (The non-client and icon metrics measure the rows too,
            // #1205: "Vsmall E Tn" and "Vsmall E Tx" 96 x 20 as "Vsmall
            // E Ti"; "Vsmall E Tw", "Vsmall E Th" and, with a font set,
            // "Vsmall F E Tn" stay 96 x 19. lv1066.c round lv1205.)
            let measure = match msg {
                0x031A => with_list(ctx, hwnd, |list| list.ex_style & LVS_EX_CHECKBOXES != 0),
                _ => settings_measure_spacing(wparam, lparam) && with_list(ctx, hwnd, |list| list.own_font != 0),
            };
            // (Version 6's small icons measured so are placed again past
            // where they are, and else keep the view rectangle, #1279:
            // `theme_keeps_view`.)
            if msg == 0x031A && measure {
                small_again(ctx, hwnd);
            }
            if measure {
                measure_small_rows(ctx, hwnd);
            } else if msg == 0x031A {
                theme_keeps_view(ctx, memory, hwnd);
            }
            // (Any setting: version 6's small icons take where they start
            // across again, #1213; "Vsmall S16 Tw" 0.)
            if msg == 0x001A {
                retake_small_left(ctx, hwnd, Retake::Again);
                small_from_start(ctx, hwnd);
            }
            user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        // WM_SETFONT: the header and an open edit take it too; version
        // 6's small icons' rows are measured again (#1087).
        // The list deletes its own font as it takes another, and makes
        // it again for none (#1123): the handle WM_GETFONT gave for the
        // list's own font names no font once it is set.
        0x0030 => {
            drop_own_font(ctx, hwnd);
            let result = user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            let wparam = if wparam == 0 { own_font(ctx, hwnd) } else { wparam };
            measure_small_rows(ctx, hwnd);
            let header = header_of(ctx, hwnd);
            let edit = with_list(ctx, hwnd, |list| list.edit.map_or(0, |e| e.hwnd));
            for child in [header, edit] {
                if child != 0 {
                    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(child) {
                        window.font = wparam;
                    }
                    invalidate_control(ctx, child);
                }
            }
            layout_header(ctx, memory, hwnd);
            invalidate_control(ctx, hwnd);
            result
        }
        // WM_NOTIFY from the header (#534).
        0x004E => {
            let header = header_of(ctx, hwnd);
            // (Whole, Round 20 of #2028.)
            let from = if at == 0 { 0 } else { crate::win32::x64::View::new_at(memory, &crate::win32::x64::NMHDR, at).get32(memory, 0) };
            if header != 0 && from == header {
                return header_notification(ctx, memory, hwnd, at);
            }
            user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        // WM_COMMAND from the label's edit: losing the focus ends the
        // edit (its text kept); the rest goes to the parent.
        0x0111 => {
            let edit = with_list(ctx, hwnd, |list| list.edit.map_or(0, |e| e.hwnd));
            if edit == 0 || lparam != edit {
                return user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            }
            if wparam >> 16 == EN_KILLFOCUS {
                end_label_edit(ctx, memory, hwnd, true);
                return 0;
            }
            let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
            if parent != 0 { user::send(ctx, memory, parent, msg, wparam, lparam) } else { 0 }
        }
        // WM_TIMER: a slow second click on a label edits it.
        0x0113 if wparam == EDIT_TIMER => {
            edit_timer(ctx, memory, hwnd, false);
            if let Some((index, true)) = with_list(ctx, hwnd, |list| list.slow_click.take()) {
                if ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.style & LVS_EDITLABELS != 0) {
                    begin_label_edit(ctx, memory, hwnd, index);
                } else {
                    reselect(ctx, memory, hwnd, index);
                }
            }
            0
        }
        // WM_LBUTTONUP (when a program passes it on): let go off the
        // label clicked again, it is not edited.
        0x0202 => {
            if let Some((index, true)) = with_list(ctx, hwnd, |list| list.slow_click) {
                let (x, y) = ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32);
                let (hit, _, flags) = hit_test(ctx, memory, hwnd, x, y, false);
                // (A list without LVS_EDITLABELS selects the item again
                // all the same: lv2398.c "up-off", #2398.)
                let editable = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.style & LVS_EDITLABELS != 0);
                if editable && (hit != index as i32 || flags & LVHT_ONITEMLABEL == 0) {
                    with_list(ctx, hwnd, |list| list.slow_click = None);
                    edit_timer(ctx, memory, hwnd, false);
                }
            }
            user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        // WM_SETREDRAW is the list view's own: its WS_VISIBLE stays, where
        // DefWindowProc's takes it (#2303, vis2303.c `controls`).
        user::WM_SETREDRAW => 0,
        _ => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}
