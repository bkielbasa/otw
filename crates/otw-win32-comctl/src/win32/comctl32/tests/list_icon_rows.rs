//! Where large and small icons added without LVS_AUTOARRANGE go as the
//! bars they bring come, and where version 6's origin goes the way no
//! bar shows, replayed from Windows (#1312).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_icon_arrange::windows_labels;
use super::list_icons::{lv_position, lv_rect, sized_list};
use super::list_items::font_handle;
use super::list_scroll::list_bar;
use super::list_sort::insert_item;
use super::list_view_rect::{signed, state};
use super::*;

/// lv1066.c's `add1312`: items "Item i" from `from` to `to`, their
/// labels as wide as Windows' Segoe UI 9 has them (33, from "Item 10"
/// 39: the bounds of lv1312's places lines), and placed as the probe's
/// painted list has them.
pub(super) fn add(ctx: &ApiContext, program: &mut Program, list: u32, from: u32, to: u32) {
    for index in from..to {
        insert_item(ctx, program, list, Some(&format!("Item {index}")), index, 0, 0);
    }
    let widths: Vec<i32> = (0..to).map(|index| if index < 10 { 33 } else { 39 }).collect();
    windows_labels(ctx, program, list, &widths);
    settle_icons(ctx, list);
}

/// lv1066.c's `make1312`: a list of the view, `width` x `height`, in
/// Segoe UI 9 with `count` items.
pub(super) fn make(ctx: &ApiContext, program: &mut Program, view: u32, (width, height): (i32, i32), count: u32) -> u32 {
    let list = sized_list(ctx, program, view | 0x40, width, height);
    listview_proc(ctx, program, list, user::WM_SETFONT, font_handle(ctx, "Segoe UI", -12), 1);
    add(ctx, program, list, 0, count);
    list
}

/// Whether OTW's numbers are Windows': all of them, the right edges a
/// label's width moves too, since OTW's Segoe UI 9 measures "Item 0" 33
/// and "Item 10" 39 as Windows' (#1353, #1377).
fn same(ours: &[i32], theirs: &[i32]) -> bool {
    ours == theirs
}

/// A state line of lv1085's against the list: the client area, the bars
/// (min, max, page, pos), LVM_GETORIGIN, LVM_GETVIEWRECT and the items'
/// bounds together (`same`).
pub(super) fn compare_state(ctx: &ApiContext, program: &mut Program, list: u32, line: &str, wrong: &mut Vec<String>) {
    let mut theirs = signed(line.split_once(" client ").unwrap().1.split_once(';').unwrap().0);
    for bar in ["; H ", "; V "] {
        theirs.extend_from_slice(&signed(line.split_once(bar).unwrap().1.split_once(';').unwrap().0)[1..]);
    }
    theirs.extend(signed(line.split_once("; origin ").unwrap().1));
    let client = client_size(ctx, list);
    let mut ours = vec![client.0, client.1];
    for bar in [0, 1] {
        let (min, max, pos, page) = list_bar(ctx, list, bar);
        ours.extend([min, max, page as i32, pos]);
    }
    ours.extend(state(ctx, program, list));
    if !same(&ours, &theirs) {
        wrong.push(format!("{line}\n    OTW: client, bars, origin, view, items {ours:?}"));
    }
}

/// A places line: each item's LVM_GETITEMPOSITION and LVIR_BOUNDS
/// (`same`).
fn compare_places(ctx: &ApiContext, program: &mut Program, list: u32, line: &str, wrong: &mut Vec<String>) {
    let theirs = signed(line.split_once(": places ").unwrap().1);
    let mut ours = Vec::new();
    for index in 0..(theirs.len() / 6) as u32 {
        let (_, (x, y)) = lv_position(ctx, program, list, index);
        let b = lv_rect(ctx, program, list, index, 0);
        ours.extend([x, y, b.0, b.1, b.2, b.3]);
    }
    if !same(&ours, &theirs) {
        wrong.push(format!("{line}\n    OTW: places {ours:?}"));
    }
}

/// #1312: large and small icons added without LVS_AUTOARRANGE, replayed
/// from Windows Server 2025 (Server 2022 the same to the byte;
/// `scripts/windows-oracle/lv1066.c` round lv1312, run 51009484825,
/// `testdata/lv1312-windows.txt` and `lv1312v6-windows.txt`): Segoe UI 9,
/// no images, lists of 3 to 100 items. Version 6 lays them out in rows
/// beside the vertical bar where all of them in rows of the client's
/// width take more rows than its height holds (`rows_beside_bar`: small
/// icons 16 two to a row in 196 x 156, 17 one; large icons 12 four to a
/// row in 176, 13 three), items added later go on from the cell after the
/// last, and none move when the list is made narrower or wider; version 5
/// takes the client as it is. lv1260's large icons have a view from -2
/// to 130 (labels 43 wide and 2 past them), so both bars show
/// (`IconLayout::view_v6`). After item 0 is put elsewhere version 6's
/// origin goes inside its view where the bar shows that way, and else
/// only as far as shows the view (`origin_in_view`).
#[test]
fn icons_added_take_rows_beside_the_bar_they_bring_as_on_windows() {
    let mut wrong = Vec::new();
    let mut lines = 0;
    for (oracle, v6) in [(include_str!("../../testdata/lv1312-windows.txt"), false), (include_str!("../../testdata/lv1312v6-windows.txt"), true)] {
        let (ctx, mut program, first) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
        let (mut list, mut put) = (0, false);
        for line in oracle.lines() {
            if let Some(title) = line.strip_prefix("lv1312 ") {
                if list != 0 {
                    ctx.shared.borrow_mut().gui.window_mut(list).unwrap().visible = false;
                }
                let parts: Vec<&str> = title.split(", ").collect();
                put = title.contains("item 0 at ");
                list = match () {
                    // (lv1300's lists, made as that replay makes them.)
                    _ if put => super::list_scroll_steps::make1300(&ctx, program, title),
                    _ if title.starts_with("lv1260's") => make(&ctx, program, LVS_ICON | if title.ends_with("LVS_AUTOARRANGE") { LVS_AUTOARRANGE } else { 0 }, (150, 120), 40),
                    _ => {
                        let (view, size) = if parts[0] == "LVS_SMALLICON" { (LVS_SMALLICON, (200, 160)) } else { (LVS_ICON, (180, 160)) };
                        make(&ctx, program, view, size, parts[2].split(' ').next().unwrap().parse().unwrap())
                    }
                };
                continue;
            }
            let Some((what, _)) = line.strip_prefix("  ").and_then(|rest| rest.split_once(": ")) else { continue };
            let places = line.contains(": places ");
            if put && what == "made" {
                continue;
            }
            if !places {
                match what {
                    "then 97" => add(&ctx, program, list, 3, 100),
                    "150 wide" | "400 wide" => {
                        user::set_window_pos(&ctx, program, list, 0, 10, 10, if what == "150 wide" { 150 } else { 400 }, 160, 0x14);
                        settle_icons(&ctx, list);
                    }
                    _ => {}
                }
            }
            lines += 1;
            let before = wrong.len();
            match places {
                true => compare_places(&ctx, program, list, line, &mut wrong),
                false => compare_state(&ctx, program, list, line, &mut wrong),
            }
            for added in &mut wrong[before..] {
                *added = format!("version 6 {v6}: {added}");
            }
        }
    }
    assert_eq!(lines, 2 * 84, "lines compared");
    // (#1353: version 5's lists of lv1300 there in their own font, the
    // icon title font, as Windows' are: LVM_GETSTRINGWIDTH 33 for "item 0"
    // in lv1085's version 5 lines; once a bar comes, WM_STYLECHANGED, the
    // labels are measured again in it.)
    // (#1421: version 6's 13 large icons as made, the 13th bringing the
    // bar, have the origin -3: `retaken_view_v6`.)
    assert!(wrong.is_empty(), "{} of {lines} lines not Windows':\n{}", wrong.len(), wrong.join("\n"));
}

/// #1421: version 6's large icons' view, taken at the origin 0 with a
/// label of 43 under the icon 0..42 (at 0 as the client sees it, the view
/// from -2), sends the origin to -2, where that label is a pixel left of
/// its icon: where a bar came with it, the view is taken again there, from
/// -3, and the origin with it (Windows, lv1312v6's 13 items: origin -3,
/// view 0 0 133 196 as the client sees it). An origin that does not move
/// takes nothing again (lv1260's 40 items with the bar across: origin 0,
/// view -2..130).
#[test]
fn a_version_6_large_icons_view_is_taken_again_where_the_origin_moved_across() {
    // "Item 12" (43) under the icon 0..42 of the items, rows to 196 and
    // the right column's labels to 130, as the client `seen` across sees
    // them; a client 159 wide with no bar across.
    let view_of = |seen: i32| {
        let label = v6_label_left(-seen, 42 - seen, 43) + seen;
        Some(((label - 2).min(0), 0, 130, 196))
    };
    let inside = |at: i32, view: (i32, i32, i32, i32)| origin_in_view(at, view.0, view.2, 159, false);
    let first = view_of(0).unwrap();
    assert_eq!(first, (-2, 0, 130, 196));
    assert_eq!(retaken_view_v6(view_of, first, 0, inside(0, first), inside), ((-3, 0, 130, 196), -3, -2));
    // (Where the origin stayed, the view is the one taken.)
    assert_eq!(retaken_view_v6(view_of, first, 0, 0, inside), (first, 0, 0));
    // (Taken at -2 already, the origin to -3: the view there is the same.)
    let at_2 = view_of(-2).unwrap();
    assert_eq!(at_2, (-3, 0, 130, 196));
    assert_eq!(retaken_view_v6(view_of, at_2, -2, inside(-2, at_2), inside), (at_2, -3, -3));
}

/// #1353: version 6 puts a large icon's label in the middle under its
/// icon as the client sees it, the half pixel of an odd difference
/// toward 0 (C's division), Windows' (lv1312v6, run 51009484825; lv1273v6,
/// run 50884900474): "Item 10" (43) under 86..128 at 85 and under 129..171
/// at 128, under 3..45 at 2 (the view's origin -3), under 0..42 at 0; a
/// label of 75 under 2..76 at 1; "Item 0" (37) under 0..42 at 2.
#[test]
fn a_version_6_large_labels_odd_half_pixel_rounds_toward_0_of_the_client() {
    for ((left, right, width), want) in [((86, 128, 43), 85), ((129, 171, 43), 128), ((3, 45, 43), 2), ((0, 42, 43), 0), ((2, 76, 75), 1), ((0, 42, 37), 2), ((-43, -1, 43), -43)] {
        assert_eq!(v6_label_left(left, right, width), want, "{left}..{right} {width}");
    }
    // The items' rectangles as the client sees them: an icon at 0..42 of
    // the items with its label at -1 (the half pixel left, as the view
    // rectangle has it) is at 0 at the origin 0 and at 2 (-1 of the
    // items) at the origin -3; its bounds follow the label.
    use crate::win32::gfx::Rect;
    let (icon, label) = (Rect::new(0, 0, 42, 4), Rect::new(-1, 5, 42, 22));
    let rects = ItemRects { bounds: icon.union(&label), icon, label, select: icon.union(&label), state: None, text: label };
    let at0 = v6_label_seen(rects, 0);
    assert_eq!((at0.label, at0.bounds, at0.select, at0.text), (Rect::new(0, 5, 43, 22), Rect::new(0, 0, 43, 22), Rect::new(0, 0, 43, 22), Rect::new(0, 5, 43, 22)));
    assert_eq!(v6_label_seen(rects, 3), rects);
}
