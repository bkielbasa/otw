//! Where the list view's large and small icons go: the view they are
//! laid out in, the places they take as they are added, arranged, held
//! and snapped.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::listview_cells as cells;
use super::*;

/// Note the view the items are laid out in (#977): from large icons to
/// small ones or back the items take new places; leaving large icons
/// measures a list view's column again (#976: Windows' is then the small
/// images, the widest label and 12: 51 for a label of 39, 67 with
/// images of 16, where it was 96).
///
/// When the column is measured (#1205; Windows Server 2025 and 2022,
/// lv1066.c rounds lv1124, lv1125b and lv1205, run 50827234073): the
/// state images, the small images' room, the widest label and 12.
/// Version 5 measures it where the list leaves large icons, and where
/// it comes to small icons or large icons and the icon view it was last
/// in was the other of the two (`small_placed`, small icons for a list
/// made in them and large icons for any other): "Vlist Vsmall" and
/// "Vreport Vsmall" 51 x 16, "Vlist S16 S0 Vsmall" 67 x 17, "Vsmall
/// Vicon" 51 x 16, "Vsmall S16 Vlist Vicon" 67 x 17, "Vicon X32 Vsmall"
/// 83 x 33; not "Vsmall Vlist Vsmall" (96 x 16), "Vlist Vicon" (96 x
/// 16) or "Vlist Vsmall S16 Vlist Vsmall" (112 x 17). Version 6
/// measures it for its list view alone, at each change into it ("Vsmall
/// Vlist" 51 x 16, "Vsmall X16 Vlist" 70 x 17 with the state images and
/// 3, "Vsmall S16 X32 Vlist" 102 x 33); its small icons are counted
/// again instead (`count_column`). Its report view goes on answering
/// the width of the view it came from ("Vsmall Vlist Vreport" 51 x 19,
/// "Vsmall X16 Vreport" 96 x 19), but from large icons the large
/// images, the state images, the widest label and 12 ("Vicon L32
/// Vreport" 83 x 19, "Vicon L32 S16 Vreport" 83 too, "Vicon X16
/// Vreport" 70, "Vicon S16 Vreport" 51), and its large icons the width
/// of the view before ("Vsmall S16 Vlist Vicon" 67 x 16, "Vicon L32
/// Vreport Vicon" 83 x 33).
pub(super) fn note_view(ctx: &ApiContext, hwnd: u32) {
    let view = view_of(ctx, hwnd);
    // (Tiles are another view than the large icons they are laid out
    // as, #2407: into them and out of them the items take new places,
    // "LVM_SETVIEW 0" from tiles 21,2 96,2 ... and back 2,1 152,1 ...)
    let laid = laid_view(ctx, hwnd);
    let Some(was) = with_list(ctx, hwnd, |list| list.shown_view.replace(laid)) else {
        with_list(ctx, hwnd, |list| list.small_placed = view == LVS_SMALLICON);
        return;
    };
    if was == laid {
        return;
    }
    let tiles = (was == LV_VIEW_TILE) != (laid == LV_VIEW_TILE);
    let was = if was == LV_VIEW_TILE { LVS_ICON } else { was };
    let v6 = ctx.shared.borrow().uxtheme.themed;
    let widest = |ctx: &ApiContext| icon_widths(ctx, hwnd, &ListFont::of(ctx, hwnd)).into_iter().max().unwrap_or(0) + LIST_LABEL_PADDING;
    // (The column of the view left, as many to a row as the client area
    // holds now: where version 6's small icons are first put, #1214.)
    let mut column = 0;
    // (Version 6's large icons' spacing is taken again, #1084, from
    // the lists as they are, #1125, which also forgets the room of small
    // images taken away, #1124; then its small icons' rows are measured
    // again, #1087. A list coming to large icons goes on answering the
    // small spacing's width it answered before, #1187.)
    if v6 {
        let before = small_answer(ctx, hwnd, was).0;
        let state = |list: &super::listview::ListView| {
            let live = list.images[2] != 0 || list.ex_style & LVS_EX_CHECKBOXES != 0;
            if live && list.image_rooms[2].0 > 0 { list.image_rooms[2].0 + 3 } else { 0 }
        };
        // (From large icons the large images' room the list kept, the
        // small images it has, the state images, the widest label and
        // 12: "Vicon L32 Vsmall", "Vicon L16 L0 Vsmall", "Vicon S16
        // Vsmall" and "Vicon X16 Vsmall" one to a row, "Vicon S16 S0
        // Vsmall" two. Both images together not measured.)
        if was == LVS_ICON {
            let labels = widest(ctx);
            let small = list_image(ctx, with_list(ctx, hwnd, |list| list.images[1]), -1).0.map_or(0, |size| size.0);
            column = with_list(ctx, hwnd, |list| list.image_rooms[0].0 + small + state(list) + labels);
        } else {
            column = before;
        }
        measure_icon_spacing(ctx, hwnd, true, true);
        match view {
            LVS_ICON if was != LVS_ICON => with_list(ctx, hwnd, |list| list.small_in_icons = Some((before, 0))),
            LVS_REPORT if was == LVS_ICON => {
                let labels = widest(ctx);
                with_list(ctx, hwnd, |list| list.report_width = Some(list.image_rooms[0].0 + state(list) + labels));
            }
            LVS_REPORT => with_list(ctx, hwnd, |list| list.report_width = Some(before)),
            LVS_LIST => {
                count_column(ctx, hwnd);
                let labels = widest(ctx);
                with_list(ctx, hwnd, |list| list.measured_column = Some(list.state_counted + list.image_rooms[1].0 + labels));
                // (From small icons LVM_SETCOLUMNWIDTH's column gives way
                // to the column as made, #1285; lv1299: "Vlist t4 i11
                // Vsmall Vlist" 96, "Vlist S16 i11 Vsmall Vlist" 112;
                // from report view and large icons it stays, 60.)
                if was == LVS_SMALLICON {
                    with_list(ctx, hwnd, |list| {
                        if list.list_column.take().is_some() {
                            list.measured_column = None;
                        }
                    });
                }
            }
            _ => count_column(ctx, hwnd),
        }
    }
    measure_small_rows(ctx, hwnd);
    retake_small_left(ctx, hwnd, Retake::Again);
    let mut carried = None;
    if !v6 {
        carry_order(ctx, hwnd, view);
        carried = places_carried_from(ctx, hwnd, view);
        let placed = with_list(ctx, hwnd, |list| {
            let placed = list.small_placed;
            list.small_placed = match view {
                LVS_ICON => false,
                LVS_SMALLICON => true,
                _ => placed,
            };
            placed
        });
        if was == LVS_ICON || (view == LVS_ICON && placed) || (view == LVS_SMALLICON && !placed) {
            let labels = widest(ctx);
            with_list(ctx, hwnd, |list| list.measured_column = Some(list.image_rooms[2].0 + list.image_rooms[1].0 + labels));
        } else if view == LVS_LIST {
            // (Into a list view from report view or small icons the
            // column only widens to the labels as they are, #1285;
            // lv1299: "Vlist t4 Vreport Vlist" and "Vsmall t4 Vlist" 135,
            // "Vlist i1 i7 Vreport Vlist" stays 205.)
            let labels = with_list(ctx, hwnd, |list| list.image_rooms[2].0 + list.image_rooms[1].0) + widest(ctx);
            let now = list_column_now(ctx, hwnd, false);
            with_list(ctx, hwnd, |list| list.measured_column = Some(now.max(labels)));
        }
    }
    if let Some(from) = carried {
        carry_places(ctx, hwnd, view, from);
    } else if tiles || matches!((was, view), (LVS_ICON, LVS_SMALLICON) | (LVS_SMALLICON, LVS_ICON)) {
        with_list(ctx, hwnd, |list| {
            list.free_slot = 0;
            list.items.kept.iter_mut().for_each(|item| item.place = None);
        });
    }
    // (Version 6's small icons come to their cells past those of the
    // column of the view left, and the list with its origin at 0 is
    // then kept inside its view: `place_small_again`, `sync_list_scroll`,
    // #1214.)
    // (Version 6's origin is 0,0 at any change of view, as LVM_SETVIEW
    // has it in both: "Vlist L32 Vicon Vlist L16 Vsmall Vicon" large
    // icons at 0,0 after small icons at 283.)
    small_from_start(ctx, hwnd);
    if v6 {
        if view == LVS_SMALLICON && list_style(ctx, hwnd) & LVS_AUTOARRANGE != 0 && !with_list(ctx, hwnd, |list| list.items.is_virtual()) {
            place_small_again(ctx, hwnd, Before::Column(column), false);
        }
        let down = if view == LVS_SMALLICON { SMALL_ABOVE } else { 0 };
        with_list(ctx, hwnd, |list| (list.scrolled, list.scrolled_across) = (down, 0));
    }
}

/// Version 5's large and small icons under LVS_AUTOARRANGE coming to
/// `view` from the other of the two (through the list and report views
/// too) are arranged in the order of their places in the view they were
/// placed in: by that view's rows, its cells' height, then across
/// (`icon_order`), not the new view's (#1317, #1272; Windows Server 2025
/// and 2022, `scripts/windows-oracle/lv1066.c` rounds lv1125, lv1205 and
/// lv1308, runs 50810622124, 50827234073 and 50909783438,
/// `testdata/lv1308-windows.txt`): large icons held at 21,2 64,2 107,2
/// 21,45 64,45 under a spacing of 59 are all of one row, so "Vicon L16
/// Vsmall" goes 0, 3, 1, 4, 2 by x, two to a row of 51: 0,0 0,16 0,32
/// 51,0 51,16 (and "Vicon L32 S16 Vreport Vsmall" in rows of 75), where
/// "Vicon Vsmall" in rows of 43 goes 0 to 4; back in large icons "Vicon
/// L16 Vsmall Vicon" goes by the small icons' rows of 16, 0, 3, 1, 4, 2:
/// 21,2 21,61 21,120 80,2 80,61, and "Vsmall o1 Vicon" (item 4 put
/// second) 0, 4, 1, 2, 3. Version 6 lays them out by their indexes
/// (#1308); a list without LVS_AUTOARRANGE takes its cells by the
/// items' indexes, as before (not measured).
fn carry_order(ctx: &ApiContext, hwnd: u32, view: u32) {
    let from = if with_list(ctx, hwnd, |list| list.small_placed) { LVS_SMALLICON } else { LVS_ICON };
    let placed = with_list(ctx, hwnd, |list| !list.items.is_virtual() && list.items.kept.iter().any(|item| item.place.is_some()));
    if !matches!(view, LVS_ICON | LVS_SMALLICON) || view == from || !placed || list_style(ctx, hwnd) & LVS_AUTOARRANGE == 0 {
        return;
    }
    let font = ListFont::of(ctx, hwnd);
    let widths = icon_widths(ctx, hwnd, &font);
    let order = icon_order(&IconLayout::of(ctx, hwnd, from, &font, &widths));
    with_list(ctx, hwnd, |list| list.carried_order = order);
}

/// Version 5's large and small icons without LVS_AUTOARRANGE coming to
/// `view` from the other of the two (through the list and report views
/// too) keep their places, in the new view's measure (#2306; Windows
/// Server 2025 and 2022, `scripts/windows-oracle/lv2306.c` "places", run
/// 51860942233): each place, from where an item goes in its cell, is
/// scaled from the cells of the view it was taken in to the new view's
/// (MulDiv). Small icons at 0,0 112,0 0,17 112,17 0,34 in cells of 112 x
/// 17 are large icons at 21,2 96,2 21,77 96,77 21,152 in cells of 75,
/// and small ones again at 0,0 65,0 0,17 65,17 0,34 in the cells of 65
/// they then have; a large icon moved to 150,100 is a small one at
/// 112,22 and a large one again at 150,99.
///
/// The cells and the lead of the view the places were taken in, when
/// they are to be carried so: taken before the list measures its column
/// for the new view.
fn places_carried_from(ctx: &ApiContext, hwnd: u32, view: u32) -> Option<((i32, i32), (i32, i32))> {
    let from = if with_list(ctx, hwnd, |list| list.small_placed) { LVS_SMALLICON } else { LVS_ICON };
    let placed = with_list(ctx, hwnd, |list| !list.items.is_virtual() && list.items.kept.iter().any(|item| item.place.is_some()));
    if !matches!(view, LVS_ICON | LVS_SMALLICON) || view == from || !placed || list_style(ctx, hwnd) & LVS_AUTOARRANGE != 0 {
        return None;
    }
    let font = ListFont::of(ctx, hwnd);
    let layout = IconLayout::of(ctx, hwnd, from, &font, &icon_widths(ctx, hwnd, &font));
    Some((layout.cell, layout.point_in(crate::win32::gfx::Rect::sized(0, 0, layout.cell.0, layout.cell.1))))
}

/// The places taken in cells of `from.0`, `from.1` into each, scaled to
/// `view`'s cells ([`places_carried_from`]).
fn carry_places(ctx: &ApiContext, hwnd: u32, view: u32, from: ((i32, i32), (i32, i32))) {
    use crate::win32::trackbar::mul_div;
    let font = ListFont::of(ctx, hwnd);
    let layout = IconLayout::of(ctx, hwnd, view, &font, &icon_widths(ctx, hwnd, &font));
    let (cell, lead) = (layout.cell, layout.point_in(crate::win32::gfx::Rect::sized(0, 0, layout.cell.0, layout.cell.1)));
    let ((was_cell, was_lead), scaled) = (from, |at: i32, was: (i32, i32), now: (i32, i32)| mul_div(at - was.0, now.1, was.1.max(1)) + now.0);
    with_list(ctx, hwnd, |list| {
        for item in list.items.kept.iter_mut() {
            if let Some((x, y)) = item.place {
                item.place = Some((scaled(x, (was_lead.0, was_cell.0), (lead.0, cell.0)), scaled(y, (was_lead.1, was_cell.1), (lead.1, cell.1))));
            }
        }
    });
}

/// How far version 6's small icons' bounds are under their points: their
/// LVM_GETORIGIN is `scrolled` less it (#1066).
pub(super) const SMALL_ABOVE: i32 = 2;

/// Large and small icons take their places (#977; Windows, lvicon927.c,
/// run 50481418143, and lv977.c, run 50496805347). Each item keeps a
/// place of its own: an item added takes the first cell no item's bounds
/// overlap from the one after the last an item took (`free_slot`; from
/// the first after LVM_SETITEMPOSITION: two added after items were moved
/// go to the first two free cells), the cells as many to a line as the client area held when it
/// was added (`ListView::room`: 30 icons placed three to a row of 43 in
/// a client area 129 wide, one added after the view was made 300 wide
/// goes to the fourth cell of the sixth row of six, the first free from
/// cell 30; in columns, LVS_ALIGNLEFT, two to a column of 96 until the
/// horizontal bar leaves 79, then one), and the items stay where they
/// are when the view's size or the spacing changes, or another goes.
/// With LVS_AUTOARRANGE they are arranged (`arrange_icons`) each time.
/// A virtual list's items are at their cells by their index.
pub(super) fn place_icons(ctx: &ApiContext, hwnd: u32) {
    let view = view_of(ctx, hwnd);
    if !matches!(view, LVS_ICON | LVS_SMALLICON) || with_list(ctx, hwnd, |list| list.items.is_virtual() || list.items.len() == 0) {
        return;
    }
    if list_style(ctx, hwnd) & LVS_AUTOARRANGE != 0 {
        let held = with_list(ctx, hwnd, |list| (list.arrangement_held == Some(view) || list.scroll_held) && list.items.kept.iter().all(|item| item.place.is_some()));
        if held {
            return;
        }
        return arrange_icons(ctx, hwnd);
    }
    // (Version 6 lays items no program put anywhere out again in other
    // cells without LVS_AUTOARRANGE too, #1308: `arrange_icons`.)
    // (Not tiles, which stay where they are when their size changes,
    // #2407: `set_tile_view_info`.)
    let relaid = ctx.shared.borrow().uxtheme.themed && !tile_on(ctx, hwnd) && with_list(ctx, hwnd, |list| !list.moved && list.arranged_cell.is_some());
    let all_placed = with_list(ctx, hwnd, |list| list.items.kept.iter().all(|item| item.place.is_some()));
    if all_placed && !relaid {
        return;
    }
    let font = ListFont::of(ctx, hwnd);
    let widths = icon_widths(ctx, hwnd, &font);
    let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
    if relaid && with_list(ctx, hwnd, |list| list.arranged_cell != Some(layout.cell)) {
        return arrange_icons(ctx, hwnd);
    }
    if all_placed {
        return;
    }
    let room = with_list(ctx, hwnd, |list| list.room).unwrap_or_else(|| icon_room(ctx, hwnd));
    // (Version 6's rows beside the bar their items will bring, #1312.)
    let room = rows_beside_bar(ctx, hwnd, room, room_without_bars(ctx, hwnd).0, layout.cell, layout.down, layout.places.len());
    let per_line = slots_per_line(room, layout.cell, layout.down);
    // The cells each item's bounds overlap.
    let mut taken = std::collections::HashSet::new();
    let take = |bounds: crate::win32::gfx::Rect, taken: &mut std::collections::HashSet<i64>| {
        if bounds.is_empty() {
            return;
        }
        let (cw, ch) = (layout.cell.0.max(1), layout.cell.1.max(1));
        let (columns, rows) = (bounds.left.div_euclid(cw).max(0)..=(bounds.right - 1).div_euclid(cw), bounds.top.div_euclid(ch).max(0)..=(bounds.bottom - 1).div_euclid(ch));
        for column in columns {
            for row in rows.clone() {
                let (along, across) = if layout.down { (row, column) } else { (column, row) };
                if along < per_line {
                    taken.insert(i64::from(across) * i64::from(per_line) + i64::from(along));
                }
            }
        }
    };
    for (index, place) in layout.places.iter().enumerate() {
        if let Some(point) = place {
            take(layout.place_bounds(index, *point, widths.get(index).copied().unwrap_or(0)), &mut taken);
        }
    }
    let mut next = with_list(ctx, hwnd, |list| list.free_slot);
    let mut placed = Vec::new();
    for (index, place) in layout.places.iter().enumerate() {
        if place.is_some() {
            continue;
        }
        let mut slot = next;
        while taken.contains(&slot) {
            slot += 1;
        }
        let point = layout.point_in(icon_cell(slot.min(i64::from(i32::MAX)) as usize, per_line, layout.down, layout.cell));
        take(layout.place_bounds(index, point, widths.get(index).copied().unwrap_or(0)), &mut taken);
        placed.push((index, point));
        next = slot + 1;
    }
    with_list(ctx, hwnd, |list| {
        list.free_slot = next;
        for (index, point) in placed {
            if let Some(item) = list.items.kept.get_mut(index) {
                item.place = Some(point);
            }
        }
    });
}

/// Version 5's large icons under LVS_AUTOARRANGE stay where they are
/// when images, a state list or check boxes are given, though the
/// spacing they set is another, until something arranges them again: a
/// spacing set, WM_SETTINGCHANGE, another view or style, a size, items
/// added, deleted, moved or sorted or LVM_ARRANGE, from where they were
/// held (not a click: lv1237 "Vicon L32 C1 Bs Bi Bl" stays) (#1253;
/// Windows Server 2025 and 2022, `scripts/windows-oracle/lv1066.c`
/// rounds lv1125 and lv1245, runs 50810622124 and 50863640659: "Vicon
/// L32" stays at 21,2 64,2 107,2 21,45 64,45, the cells of 43, with a
/// spacing of 75, and after C1, X16, I1 and a longer label; "Vicon L32
/// T" and "P" arrange them, "Vicon L32 C1 T" at 40,2 40,152 ...).
/// Version 6 arranges them at once. Called before message `msg` is
/// handled (`after` false), where it holds them, and after, where it lets
/// them go: the message handled with the items where they were held
/// ("Vicon L32 P": the items in the order of their cells of 43, 14,2
/// 74,2 14,42). Held so, large icons keep their bars too (#1317;
/// lv1308, run 50909783438: "Vicon P L32" at 30,2 90,2 with SB_VERT
/// 0..584 as after P, though their labels now reach past the client
/// area's right: `sync_list_scroll`).
///
/// Version 5's small icons are held the same way, and by WM_SETFONT too
/// (#1319; lv1066.c rounds lv1124, lv1125, lv1205, lv1298 and lv1308,
/// runs 50814177245, 50810622124, 50827234073, 50909252860 and
/// 50909783438): items placed in rows of 16 (Segoe UI 9, no images) stay
/// 16 apart after small images of 16 ("Vsmall o1" 0,0 0,16 0,32 with
/// bounds 17 high, so they overlap by a row), of 32, a state list or
/// check boxes ("Vsmall S16 X32", "Vsmall S16 S0 C1" 0,16), and after
/// Arial -20 ("Vsmall o1 Fa" 0,16, bounds 24 high) or Tahoma 8 ("Vsmall
/// Ft" 0,16 in rows of 14); a change to the list or report view and
/// back leaves them ("Vsmall S16 S0 Vlist Vsmall", "Mlist Msmall" 0,16).
/// WM_SETTINGCHANGE, LVM_SETICONSPACING, LVM_SETITEMPOSITION32 and the
/// large icons arrange them in the rows the font and images make ("Vsmall
/// S16 T", "P", "Vsmall S16 o3" 0,17; "Vsmall S16 Vicon S0 Vsmall" 0,0
/// 67,0 0,17).
///
/// Version 6's small icons are held by WM_SETFONT alone (#1279; lv1066.c
/// rounds lv1124, lv1125 and lv1205): "Vsmall Fa" stays at 0,0 0,19 0,38
/// with bounds 27 high and SB_VERT 0..583 (their bounds as they are),
/// "Fa F0" and "Fa S16 F" (at 0,594 0,621 in rows of 19) too. Any change
/// of view lets them go ("Vsmall Fa Vlist Vsmall" and "Mlist Msmall" 0,27);
/// WM_SETTINGCHANGE arranges them ("Vsmall Fa T" 0,27), and small images
/// or a state list given place them again past where they are held
/// (`small_again`: "Vsmall Fa S16" from 0,594).
pub(super) fn hold_arrangement(ctx: &ApiContext, hwnd: u32, msg: u32, after: bool) {
    match msg {
        0x1003 | 0x1036 | 0x0030 if !after => {
            let v5 = !ctx.shared.borrow().uxtheme.themed;
            let view = view_of(ctx, hwnd);
            let held = matches!((msg, view), (0x1003 | 0x1036, LVS_ICON) | (_, LVS_SMALLICON));
            let placed = with_list(ctx, hwnd, |list| list.arrangement_held != Some(view) && !list.items.is_virtual() && list.items.len() > 0);
            if (v5 && held || !v5 && (msg, view) == (0x0030, LVS_SMALLICON)) && placed && list_style(ctx, hwnd) & LVS_AUTOARRANGE != 0 {
                settle_icons(ctx, hwnd);
                let window = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.width, w.height));
                with_list(ctx, hwnd, |list| (list.arrangement_held, list.bars_held, list.held_window) = (Some(view), true, window));
            }
        }
        // (A change of view lets them go when it is to large icons and
        // they were held in small icons, or takes LVS_AUTOARRANGE away;
        // small icons held stay through the list and report views, and
        // the sizes their bars give the client area on the way: a size of
        // the window unmeasured, #1319; large icons held stay back in
        // large icons, `held_through_view`, #1509.)
        0x007D | 0x108E if after => {
            with_list(ctx, hwnd, |list| list.scroll_held = false);
            let held = with_list(ctx, hwnd, |list| list.arrangement_held);
            if !cells::held_through_view(view_of(ctx, hwnd), held) || list_style(ctx, hwnd) & LVS_AUTOARRANGE == 0 || ctx.shared.borrow().uxtheme.themed {
                with_list(ctx, hwnd, |list| list.arrangement_held = None);
            }
        }
        0x0005 if after => {
            let view = view_of(ctx, hwnd);
            let window = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.width, w.height));
            with_list(ctx, hwnd, |list| {
                list.scroll_held = false;
                list.arrangement_held = cells::held_after_size(list.arrangement_held, view, list.held_window, window);
            });
        }
        0x001A | 0x1007 | 0x1008 | 0x1009 | 0x100F | 0x1016 | 0x1030 | 0x1031 | 0x1035 | 0x104D | 0x106B if after => {
            with_list(ctx, hwnd, |list| {
                list.arrangement_held = None;
                list.scroll_held = false;
            });
        }
        _ => {}
    }
}

/// Version 5's large and small icons under LVS_AUTOARRANGE stay where
/// they are when the view scrolls (OTW arranges them each time it lays
/// them out, by the origin: `arrange_icons`), until something else
/// arranges them (`hold_arrangement`: a size too, in both views)
/// (#1207; Windows, lv1066.c rounds lv1300, lv1207 and lv1085, runs
/// 50903915099, 50980062175 and 50818262551: eight small
/// icons in rows of 17 under SB_VERT 0..137 page 66 at 0 stay so for
/// LVM_SCROLL 0,-3; twelve large icons in a column arranged from the
/// origin at 35 keep their left at the client's after 6,6; the window
/// made 400 x 300 lays eight small icons in rows across, bottom 51).
pub(super) fn hold_while_scrolled(ctx: &ApiContext, hwnd: u32) {
    let view = view_of(ctx, hwnd);
    if ctx.shared.borrow().uxtheme.themed || !matches!(view, LVS_ICON | LVS_SMALLICON) || list_style(ctx, hwnd) & LVS_AUTOARRANGE == 0 {
        return;
    }
    settle_icons(ctx, hwnd);
    with_list(ctx, hwnd, |list| {
        if !list.items.is_virtual() && list.items.len() > 0 && list.items.kept.iter().all(|item| item.place.is_some()) {
            list.scroll_held = true;
        }
    });
}

/// The items added take their places now, in the room the view has
/// (what Windows does when it is next asked where its items are:
/// LVM_GETITEMRECT, a hit test, the paint, ...).
pub(super) fn settle_icons(ctx: &ApiContext, hwnd: u32) {
    note_view(ctx, hwnd);
    place_icons(ctx, hwnd);
    with_list(ctx, hwnd, |list| (list.room, list.carried_order) = (None, Vec::new()));
}

/// The order large and small icons are arranged and snapped in (#977,
/// #989): by their points' rows, then x (with LVS_ALIGNLEFT by columns,
/// then y), those with no place yet last in the order of the items. A
/// large icon's row is its y divided by the cells' height, rounded toward
/// 0 (so -1 is in the first row with 0; Windows, lv977.c, run
/// 50496805347: points 21,2, 100,50, 3,4, -20,300, -1,-1, 96,152, 21,77
/// and 21,152 in rows of 75 go 4, 2, 0, 1, 6, 7, 5, 3, and in columns 4,
/// 0, 2, 3, 1, 6, 7, 5; lv989.c, run 50504499585: small icons at 0,0,
/// 96,0, 192,0, 96,2 go 0, 1, 3, 2), those at one point in the order of
/// the items.
fn icon_order(layout: &IconLayout) -> Vec<usize> {
    let mut order: Vec<usize> = (0..layout.places.len()).collect();
    let (cw, ch) = (layout.cell.0.max(1), layout.cell.1.max(1));
    order.sort_by_key(|index| match layout.places[*index] {
        Some((x, y)) if layout.down => (false, x / cw, y),
        Some((x, y)) => (false, y / ch, x),
        None => (true, 0, 0),
    });
    order
}

/// Large and small icons arranged (LVM_ARRANGE, LVS_AUTOARRANGE; #977):
/// in their cells one after another (`icon_order`), as many to a line as
/// the client area without its bars holds (Windows, lvicon927.c, run
/// 50481418143: two of 43 to a row of a client area 79 wide beside a bar
/// of 17). An item skips each cell that overlaps the one placed before
/// it where that one shows, scrolled by the origin (#989; Windows,
/// lv989.c, run 50504499585: with the origin at -28 large icons of 75
/// go to every other cell, 21, 171 and 321 in a row of five, and one
/// to a row of two; at -13 their bounds, 48 wide from 13, end short of
/// the next cell and nothing is skipped; small icons with the origin at
/// -50,-30 go every third row down; a label of 111 at -34, LVS_NOLABELWRAP,
/// sends the next item to the second row). (Under LVS_AUTOARRANGE an
/// item LVM_SETITEMPOSITION moves to 3,4 goes first, one moved to
/// -20,300 last.) Version 5's large icons with a state image skip a
/// cell, as far right of where it is as the state images are wide, that
/// the bounds of the one before with its state image overlap (#1271,
/// `stated_cell`: "Vicon L32 C1 P" at 40,2 100,2 40,82, the next cell
/// across taken, rows every other one).
///
/// Version 6 (#1308; Windows Server 2025 and 2022, `scripts/windows-
/// oracle/lv1066.c` round lv1308, runs 50909408575 and 50909783438,
/// `testdata/lv1308v6-windows.txt`) lays items out again in other cells
/// (new images, a spacing, check boxes) in the order of their indexes,
/// with LVS_AUTOARRANGE or without, unless the program put one somewhere
/// since they were last arranged under LVS_AUTOARRANGE: "Vicon L32" from
/// 21,2 64,2 107,2 21,45 64,45 to 21,2 21,77 21,152 21,227 21,302, and
/// item 4 put at 3,4 and arranged first by LVS_AUTOARRANGE turned on is
/// back last ("Vicon z0 o1 z1 L32", also after LVM_ARRANGE, and after
/// LVS_AUTOARRANGE was taken away again: "z0 o1 z1 z0 L32"). In the same
/// cells (WM_SETTINGCHANGE, a font, the theme, LVM_SETVIEW of the same
/// view) they stay as they are; LVM_ARRANGE, LVS_AUTOARRANGE turned on
/// and items put somewhere ("Vicon z0 o3 L32 z1": by their places in rows
/// of the new cells, 21,2 21,152 21,302 21,77 21,227) go by their places.
pub(super) fn arrange_icons(ctx: &ApiContext, hwnd: u32) {
    let view = view_of(ctx, hwnd);
    if !matches!(view, LVS_ICON | LVS_SMALLICON) || with_list(ctx, hwnd, |list| list.items.is_virtual()) {
        return;
    }
    let font = ListFont::of(ctx, hwnd);
    let widths = icon_widths(ctx, hwnd, &font);
    let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
    let (dx, dy) = (-layout.origin.0, layout.top - layout.origin.1);
    let auto = list_style(ctx, hwnd) & LVS_AUTOARRANGE != 0;
    // (Tiles go by their places, #2407: "LVM_ARRANGE LVA_DEFAULT" after
    // "tiles two lines", items at 2,1 262,1 2,37 262,37 to 2,1 2,50
    // 262,1 262,50.)
    let by_index = layout.themed && layout.tile.is_none() && with_list(ctx, hwnd, |list| !list.moved && list.arranged_cell.is_some_and(|cell| cell != layout.cell));
    // (Version 6's small icons each from the cell it was last placed
    // again in, #1214: past where the others still were.)
    let small = layout.small_v6() && auto;
    if small && with_list(ctx, hwnd, |list| core::mem::take(&mut list.small_again)) {
        place_small_again(ctx, hwnd, Before::Places(&layout.places), by_index);
        cells::wide_small_flush(ctx, hwnd, &layout, &widths);
    }
    let from = if small { with_list(ctx, hwnd, |list| list.small_from.clone()) } else { Vec::new() };
    let mut points = Vec::new();
    let (mut slot, mut before): (usize, Option<crate::win32::gfx::Rect>) = (0, None);
    // (Version 6's large icons go on to the next cell however far down
    // the one before reaches, with a state list or without: #1245, lv1245,
    // "Vicon L32 C1 P" at 14,2 14,42 14,82 with bounds 54 high and cells
    // of 40; #1208, lv1124 "Vicon L32 P" 14,2 74,2 14,42 74,42 14,82,
    // bounds 0 0 60 54.)
    let overlap = !(view == LVS_ICON && layout.themed);
    // (Version 5's items come from the other icon view in the order of
    // their places there, `carry_order`, #1317, until they settle there:
    // the bars' arrangement, `sync_list_scroll`, leaves them unplaced.)
    let carried = with_list(ctx, hwnd, |list| list.carried_order.clone());
    let order = match () {
        _ if by_index => (0..layout.places.len()).collect(),
        _ if carried.len() == layout.places.len() => carried,
        _ => icon_order(&layout),
    };
    // (Version 5's large icons while an item shows a state image: each
    // one where the widest leaves room for it, the one before with its
    // state image against the cell as far right as the state images are
    // wide, #1271, `stated_lead`, `stated_cell`.)
    let (lead, state) = layout.stated_lead(&widths);
    for (nth, index) in order.into_iter().enumerate() {
        let cell = |slot: usize| icon_cell(slot, layout.per_line, layout.down, layout.cell);
        let width = widths.get(index).copied().unwrap_or(0);
        slot = slot.max(from.get(nth).copied().unwrap_or(0));
        while overlap && before.is_some_and(|shown| !cells::stated_cell(cell(slot), state).intersect(&shown).is_empty()) {
            slot += 1;
        }
        let point = layout.arranged_point(index, cell(slot), lead);
        let stated = lead.is_some() && layout.stated.get(index).copied().unwrap_or(false);
        before = Some(if stated { layout.item_at(index, point, width).bounds } else { layout.place_bounds(index, point, width) }.offset(dx, dy));
        points.push((index, point));
        slot += 1;
    }
    with_list(ctx, hwnd, |list| {
        list.free_slot = 0;
        for (index, point) in points {
            if let Some(item) = list.items.kept.get_mut(index) {
                item.place = Some(point);
            }
        }
        if layout.themed {
            list.arranged_cell = Some(layout.cell);
            list.moved &= !auto;
        }
    });
    arranged_from_origin(ctx, hwnd);
}

/// Version 5's LVM_ARRANGE and LVS_AUTOARRANGE with the view scrolled
/// right of its items' left (#1207; Windows Server 2025 and 2022, `scripts/windows-oracle/
/// lv1066.c` round lv1207, run 50980062175, `testdata/lv1207-windows.txt`):
/// the items arranged in their cells go right with the origin, until
/// their left is the client's, in rows and in columns alike; down they
/// stay. Large icons with the origin at 35, their bounds 13 right of
/// their cells: 43,2 75 apart, their left at 35 ("LVS_ALIGNLEFT, after
/// 35,20"); at 100,30, 108,2 with the top 30 above the client ("after
/// 0,30, SB_RIGHT"); at 3, 21,2, left alone ("after 3,0"); small icons
/// at 35,18, 35,0 ("LVS_SMALLICON ... after 35,20"). Version 6 leaves
/// them in their cells (lv1207v6, the same run: 21,2 at 35). Under
/// LVS_AUTOARRANGE alike (an item added: 943,2 for the new one and 43,2
/// from the origin at 35); the view scrolled leaves them
/// (`hold_while_scrolled`).
fn arranged_from_origin(ctx: &ApiContext, hwnd: u32) {
    let view = view_of(ctx, hwnd);
    if ctx.shared.borrow().uxtheme.themed || !matches!(view, LVS_ICON | LVS_SMALLICON) || with_list(ctx, hwnd, |list| list.items.is_virtual()) {
        return;
    }
    let font = ListFont::of(ctx, hwnd);
    let widths = icon_widths(ctx, hwnd, &font);
    let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
    let left = layout.places.iter().enumerate().filter_map(|(index, place)| place.map(|point| layout.place_bounds(index, point, widths.get(index).copied().unwrap_or(0)).left)).min();
    let Some(shift) = left.map(|left| layout.origin.0 - left).filter(|&shift| shift > 0) else { return };
    with_list(ctx, hwnd, |list| {
        for item in &mut list.items.kept {
            if let Some(place) = &mut item.place {
                place.0 += shift;
            }
        }
    });
}

/// Where version 6's small icons were before they are placed again
/// (`place_small_again`): at their places, or for a change of view in
/// the cells of a column this wide, as many to a row as the client area
/// holds, as high as the small icons' rows.
pub(super) enum Before<'a> {
    Places(&'a [Option<(i32, i32)>]),
    Column(i32),
}

/// Version 6's small icons placed again under LVS_AUTOARRANGE (#1214):
/// each in their order goes, from the cell after the one before it, to
/// the first cell no other item's bounds overlap where that item still
/// is (`before`; those placed already where they went), and is arranged
/// from there on (`small_from`). Windows Server 2025 and 2022
/// (`scripts/windows-oracle/lv1066.c` rounds lv1124, lv1125, lv1186,
/// lv1201 and lv1205): 30 items one to a row of 19, given small images
/// of 32 (rows of 33), go from 594, the first cell below item 29's
/// bounds at 551 ("Vsmall S32" at 0,594 0,627), and with the Explorer
/// theme's rows of 20 from 580 ("Vsmall E S16"); a state list given or
/// taken away, or check boxes turned on, do the same ("Vsmall X32",
/// "Vsmall S32 X16" back at 0,0). A change into small icons first puts
/// the items in the cells of the column the list measured for the view
/// it leaves, as many to a row as its client area held (two of 51 in
/// 129 beside the bar, from large icons with no images: 15 rows, so
/// from 285, "Vicon Vsmall" and "Vsmall L16 Vlist Vsmall" at 0,285;
/// one of 70 with state images of 16 or 83 with large images of 32: at
/// 0,0). From 285, small images of 32 put items 0 to 19 at 0 to 627,
/// item 20 at 891 below item 29's bounds and the rest after it ("Vsmall
/// S32 S0 Vlist Vsmall S32": SB_VERT 0..1226). Small images taken away,
/// large images, WM_SETFONT and the theme
/// leave them ("Vicon Vsmall F" and "Vsmall S32 S0" stay); LVM_ARRANGE,
/// WM_SETTINGCHANGE and LVM_SETICONSPACING arrange them from the first
/// cell (`small_from_start`).
pub(super) fn place_small_again(ctx: &ApiContext, hwnd: u32, before: Before, by_index: bool) {
    let font = ListFont::of(ctx, hwnd);
    let widths = icon_widths(ctx, hwnd, &font);
    let mut layout = IconLayout::of(ctx, hwnd, LVS_SMALLICON, &font, &widths);
    layout.places = match before {
        Before::Places(places) => places.to_vec(),
        Before::Column(width) => {
            // (As many to a row as the client area holds, beside the
            // vertical bar where their rows need it.)
            let room = room_without_bars(ctx, hwnd);
            let fit = |room: i32| (room / width.max(1)).max(1) as usize;
            let mut per_row = fit(room.0);
            if widths.len().div_ceil(per_row) as i32 * layout.cell.1 > room.1 {
                per_row = fit(room.0 - user::bar_width(ctx, hwnd));
            }
            (0..widths.len()).map(|index| Some(((index % per_row) as i32 * width, (index / per_row) as i32 * layout.cell.1))).collect()
        }
    };
    // (In the order `arrange_icons` takes them: `by_index`, #1308.)
    let order = if by_index { (0..layout.places.len()).collect() } else { icon_order(&layout) };
    // Each item's bounds where it still is: the ones after it in the
    // order are (those before went to cells before its).
    let taken: Vec<Option<crate::win32::gfx::Rect>> = layout.places.iter().enumerate().map(|(index, place)| place.map(|point| layout.place_bounds(index, point, widths.get(index).copied().unwrap_or(0)))).collect();
    let (mut from, mut slot) = (Vec::with_capacity(order.len()), 0);
    let cell = |slot: usize| icon_cell(slot, layout.per_line, layout.down, layout.cell);
    for nth in 0..order.len() {
        while slot < 1 << 24 && order[nth + 1..].iter().any(|&other| taken[other].is_some_and(|rect| !cell(slot).intersect(&rect).is_empty())) {
            slot += 1;
        }
        from.push(slot);
        slot += 1;
    }
    // (None where they go where an arrangement puts them anyway.)
    if from.iter().enumerate().all(|(nth, &slot)| slot == nth) {
        from.clear();
    }
    with_list(ctx, hwnd, |list| list.small_from = from);
}

/// Version 6's small icons are placed again past where they still are
/// when next arranged (`place_small_again`), called before the change:
/// small images given, a
/// state list given or taken away, check boxes turned on or off
/// (#1214: "Vsmall C1 X32 C0" back at 0,0 from 594).
pub(super) fn small_again(ctx: &ApiContext, hwnd: u32) {
    if ctx.shared.borrow().uxtheme.themed && view_of(ctx, hwnd) == LVS_SMALLICON && list_style(ctx, hwnd) & LVS_AUTOARRANGE != 0 {
        // (Where they are before the change: the items not yet asked
        // for take their places first.)
        // (From where WM_SETFONT held them, #1279.)
        settle_icons(ctx, hwnd);
        with_list(ctx, hwnd, |list| (list.small_again, list.arrangement_held) = (true, None));
    }
}

/// Version 6's small icons are arranged from the first cell again
/// (#1214): LVM_ARRANGE, WM_SETTINGCHANGE, LVM_SETICONSPACING ("Vicon
/// Vsmall A", "Vsmall S32 T", "Vsmall S16 X32 P" at 0,0).
pub(super) fn small_from_start(ctx: &ApiContext, hwnd: u32) {
    with_list(ctx, hwnd, |list| (list.small_from, list.small_again) = (Vec::new(), false));
}

/// LVM_ARRANGE(LVA_SNAPTOGRID): each large or small icon goes to its
/// nearest cell, and one that finds the one before it (`icon_order`) in
/// its row there or further on goes to the cell after that one's
/// (#989; Windows, lv989.c, run 50504499585: cells of 43 from a point's
/// x less 21 and y less 2, half a cell or more rounding away from 0,
/// so 42,22 goes to 21,2 and 43,23 to 64,2, -5,-5 to -22,2; an item put
/// at 30,5 before items at 21,2 ... goes to 64,2, the one there to
/// 107,2 and the one there to 150,2, past the client area; with
/// LVS_ALIGNLEFT the items go by columns and still on across, so two
/// may share a cell). The bars stay as they were (`ListView::snapped`).
pub(super) fn snap_icons(ctx: &ApiContext, hwnd: u32) {
    let view = view_of(ctx, hwnd);
    // (Version 6's large icons take their view again, #2326: lv2325.c
    // "arranged", "view 0 0 310 184 origin -11 0" is "view 0 0 299 206
    // origin 0 0" after LVA_SNAPTOGRID.)
    let again = view == LVS_ICON && ctx.shared.borrow().uxtheme.themed;
    with_list(ctx, hwnd, |list| list.snapped = !again);
    if !matches!(view, LVS_ICON | LVS_SMALLICON) || with_list(ctx, hwnd, |list| list.items.is_virtual()) {
        return;
    }
    let font = ListFont::of(ctx, hwnd);
    let widths = icon_widths(ctx, hwnd, &font);
    let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
    let (cw, ch) = (layout.cell.0.max(1), layout.cell.1.max(1));
    let offset = layout.point_in(crate::win32::gfx::Rect::sized(0, 0, cw, ch));
    let nearest = |at: i32, size: i32| if at >= 0 { (at + size / 2) / size } else { (at - size / 2) / size } * size;
    let mut points: Vec<(usize, (i32, i32))> = Vec::new();
    for index in icon_order(&layout) {
        let (x, y) = layout.point(index);
        let mut point = (nearest(x - offset.0, cw) + offset.0, nearest(y - offset.1, ch) + offset.1);
        if let Some((_, before)) = points.last() {
            if before.1 == point.1 && point.0 <= before.0 {
                point.0 = before.0 + cw;
            }
        }
        points.push((index, point));
    }
    with_list(ctx, hwnd, |list| {
        list.free_slot = 0;
        for (index, point) in points {
            if let Some(item) = list.items.kept.get_mut(index) {
                item.place = Some(point);
            }
        }
    });
}

/// The item of an icon view whose cell (x, y) is in, if any. (A press
/// is on an item where LVM_HITTEST finds its parts, not its cell, #1526:
/// the tests' measure of the cells.)
#[cfg(test)]
pub(super) fn icon_item_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, view: u32, x: i32, y: i32) -> Option<usize> {
    settle_icons(ctx, hwnd);
    let font = ListFont::of(ctx, hwnd);
    let widths: Vec<i32> = icon_items(ctx, memory, hwnd).iter().map(|(label, ..)| font.line_width(label)).collect();
    let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
    (0..widths.len()).find(|&i| layout.cell_of(i).contains(x, y))
}
