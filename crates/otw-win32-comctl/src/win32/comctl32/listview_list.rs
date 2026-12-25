//! The list view's list view (LVS_LIST): its column, as it is counted,
//! measured and widened by its labels, and where its labels are hit.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Where LVM_HITTEST and LVM_SUBITEMHITTEST find a list view's
/// (LVS_LIST) label, its text `text_width` wide starting at `text`'s
/// left in a cell ending at `cell_right`: the text and 4 (an empty
/// text taken as `EMPTY_LABEL_WIDTH`, as in the report view), to the
/// cell's end at most; version 6 with the Explorer theme (`explorer`)
/// to the cell's end. Windows (#1277; lv1066.c round lv1277, run
/// 50896363663, Server 2025 and 2022 the same, both versions, every
/// pixel across six items in Segoe UI 9 with and without small and
/// state images, columns of 60 and as made): "Item 12", 39 wide, from
/// 0 to 42 and LVHT_NOWHERE from 43; "" 0..42; "i", 3 wide, 0..6; after
/// images of 16 16..58 of "Item 12"; a text wider than its column of
/// 60 to 59; Explorer 0..204 of a column of 205 for every text.
pub(super) fn list_label_hit(text: crate::win32::gfx::Rect, cell_right: i32, text_width: i32, explorer: bool) -> crate::win32::gfx::Rect {
    let width = if text_width == 0 { EMPTY_LABEL_WIDTH } else { text_width } + 4;
    let right = if explorer { cell_right } else { (text.left + width).min(cell_right) };
    crate::win32::gfx::Rect::new(text.left, text.top, right.max(text.left), text.bottom)
}

/// Count what version 6's small icons and list view are wide by
/// (#1205): sixteen of the font's average characters (`column_base`)
/// and the state images' width and 3 while the list has a state list or
/// check boxes (`state_counted`). Windows counts at a change of view
/// into small icons or list view and when small images are given, not
/// when a state list is given or taken away, check boxes are turned on
/// or off, the font changes or the small images are taken away (rounds
/// lv1125b and lv1205): "Vsmall X16" stays 96 x 19 and is 115 x 19
/// after "Vlist Vsmall", "Vsmall X16 S16" 131 x 19 (and still after
/// S0), "Vsmall C1 Vlist Vsmall" 112 x 19 (check boxes of 13), "Vicon
/// X32 Vsmall" 131 x 33, "Vsmall X16 X0 S16" 112 x 19, "Vsmall X16
/// Vlist Vsmall X0" stays 115 and S16 then makes 112. The font: "Vsmall
/// Fa Vlist Vsmall" (Arial -20, average 9) 144 x 27, "Vsmall Fa S16"
/// 160 x 27, staying after WM_SETFONT of Segoe UI 9 until S32 makes 128
/// x 33; that was #1124's "Vsmall S16 Vicon Fa Vsmall" 160 x 27.
pub(super) fn count_column(ctx: &ApiContext, hwnd: u32) {
    let v6 = ctx.shared.borrow().uxtheme.themed;
    let base = ListFont::of(ctx, hwnd).column_base(v6);
    with_list(ctx, hwnd, |list| {
        list.column_base = base;
        let live = list.images[2] != 0 || list.ex_style & LVS_EX_CHECKBOXES != 0;
        list.state_counted = if v6 && live && list.image_rooms[2].0 > 0 { list.image_rooms[2].0 + 3 } else { 0 };
    });
}

/// A list view's (LVS_LIST) column as it is now, without the labels
/// shown since it was measured: LVM_SETCOLUMNWIDTH's (`set`), else the
/// one measured last, else the small images' room, sixteen of the font's
/// characters and the state images counted (#1285).
pub(super) fn list_column_now(ctx: &ApiContext, hwnd: u32, set: bool) -> i32 {
    let kept = with_list(ctx, hwnd, |list| if set { list.list_column } else { list.list_column.take() });
    let font = ListFont::of(ctx, hwnd);
    let column = IconLayout::of(ctx, hwnd, LVS_LIST, &font, &[]).cell.0;
    with_list(ctx, hwnd, |list| list.list_column = kept);
    column
}

/// The room a list view's (LVS_LIST) label `text` wide needs in its
/// column: the state images (version 5 their width, version 6 theirs
/// and 3, while the list has a state list or check boxes), the small
/// images' room, the text and 12 (#1285; Windows, lv1066.c round lv1299
/// b, run 50994033655: "Vlist S16 i1" 221 and "Vlist S32 i1" 237 for a
/// text of 193, "Vlist X16 i1" 221 and 224, "Vlist C1 i1" 221 in both).
pub(super) fn list_label_room(ctx: &ApiContext, hwnd: u32, text: i32) -> i32 {
    let v6 = ctx.shared.borrow().uxtheme.themed;
    let small = small_room(ctx, hwnd).map_or(0, |size| size.0);
    with_list(ctx, hwnd, |list| {
        let live = list.images[2] != 0 || list.ex_style & LVS_EX_CHECKBOXES != 0;
        let state = match (live, v6) {
            (false, _) => 0,
            (true, false) => list.image_rooms[2].0,
            (true, true) => list.image_rooms[2].0 + 3,
        };
        state + small + text + LIST_LABEL_PADDING
    })
}

/// A list view (LVS_LIST) widens its column to an item's label as it is
/// inserted (`text` wide, its label room `list_label_room`), and to
/// none set by LVM_SETITEMTEXT or LVM_SETITEM; WM_SETFONT, the theme,
/// settings, redraws and resizes measure nothing again; LVM_DELETEITEM
/// leaves it, LVM_DELETEALLITEMS undoes it (`forget_list_labels`);
/// LVM_SETCOLUMNWIDTH's column stays over it (#1285; Windows Server
/// 2025, lv1066.c round lv1299, run 50993638563, both versions: a list of
/// "Item N" in a column of 96, "Vlist t4" a label of 123 set and still
/// 96, then "i0" a short one inserted 96, "i1" one of 193 205; "Vlist
/// i1 i7" 205 after that label is set short, "i1 i4" after it is
/// deleted, "i1 i7 F" after WM_SETFONT; "Vlist Fa i1" 319 in Arial;
/// "Vlist i1 i5 i0" 96; "Vlist i11 i1" stays 60).
pub(super) fn grow_list_column(ctx: &ApiContext, hwnd: u32, text: i32) {
    if view_of(ctx, hwnd) != LVS_LIST {
        return;
    }
    let need = list_label_room(ctx, hwnd, text);
    if need > list_column_now(ctx, hwnd, false) {
        with_list(ctx, hwnd, |list| list.measured_column = Some(need));
    }
}

/// LVM_DELETEALLITEMS: a list view's (LVS_LIST) column is as made again,
/// the small images' room, sixteen of the font's characters and the
/// state images counted, after labels inserted or a change of view had
/// measured it; LVM_SETCOLUMNWIDTH's stays (#1285; lv1299: "Vlist i1 i5
/// i0" and "Vlist t4 Vsmall Vlist i5 i0" 96 in both versions, "Vlist
/// i11 i5 i0" 60).
pub(super) fn forget_list_labels(ctx: &ApiContext, hwnd: u32) {
    if view_of(ctx, hwnd) == LVS_LIST {
        with_list(ctx, hwnd, |list| list.measured_column = None);
    }
}

/// Version 6's LVM_SUBITEMHITTEST in the list view (#1265; lv1260, run
/// 50876277559, columns of 96 and rows of 16): the item whose column
/// and row the point is in, those of a point less than a column left
/// of the first or a row above it the first's ("list, no bars": "y -1:
/// 0:-1/1 0,0.0/4"), past the client too ("list, bars", a client 146
/// wide: "146:-1/1 6,6.0/1"); its part across at x, LVHT_NOWHERE past
/// its label and LVHT_ONITEMSTATEICON left of it ("-20:-1/1 0,0.0/8").
pub(super) fn list_subitem_hit(layout: &IconLayout, widths: &[i32], x: i32, y: i32) -> Option<(i32, i32, u32)> {
    let first = layout.hit_item(0, *widths.first()?).bounds;
    let (across, down) = layout.cell;
    let x_in = if x < first.left && x > first.left - across { first.left } else { x };
    let y_in = if y < first.top && y > first.top - down { first.top } else { y };
    widths.iter().enumerate().find_map(|(i, &w)| {
        let rects = layout.hit_item(i, w);
        rects.bounds.contains(x_in, y_in).then(|| (i as i32, 0, if x < rects.bounds.left { LVHT_ONITEMSTATEICON } else { rects.hit(x, y_in).unwrap_or(LVHT_NOWHERE) }))
    })
}
