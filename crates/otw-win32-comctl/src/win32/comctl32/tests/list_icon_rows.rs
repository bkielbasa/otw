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
fn add(ctx: &ApiContext, program: &mut Program, list: u32, from: u32, to: u32) {
    for index in from..to {
        insert_item(ctx, program, list, Some(&format!("Item {index}")), index, 0, 0);
    }
    let widths: Vec<i32> = (0..to).map(|index| if index < 10 { 33 } else { 39 }).collect();
    windows_labels(ctx, program, list, &widths);
    settle_icons(ctx, list);
}

/// lv1066.c's `make1312`: a list of the view, `width` x `height`, in
/// Segoe UI 9 with `count` items.
fn make(ctx: &ApiContext, program: &mut Program, view: u32, (width, height): (i32, i32), count: u32) -> u32 {
    let list = sized_list(ctx, program, view | 0x40, width, height);
    listview_proc(ctx, program, list, user::WM_SETFONT, font_handle(ctx, "Segoe UI", -12), 1);
    add(ctx, program, list, 0, count);
    list
}

/// Whether OTW's numbers are Windows', those at `loose` within a pixel:
/// what a label's width or where a label of 43 sits in a cell of 43
/// moves (OTW's "Item 0" in Segoe UI 9 is 1 narrower in the bounds than
/// Windows' 33 and 4, and a label as wide as the cell starts a pixel
/// right of Windows' in the third column; #1353).
fn same(ours: &[i32], theirs: &[i32], loose: impl Fn(usize) -> bool) -> bool {
    ours.len() == theirs.len() && ours.iter().zip(theirs).enumerate().all(|(at, (o, t))| o == t || loose(at) && (o - t).abs() <= 1)
}

/// A state line of lv1085's against the list: the client area, the bars
/// (min, max, page, pos), LVM_GETORIGIN, LVM_GETVIEWRECT and the items'
/// bounds together. Within a pixel across: SB_HORZ's last and position,
/// the origin's x, the view's and the items' left and right.
fn compare_state(ctx: &ApiContext, program: &mut Program, list: u32, line: &str, wrong: &mut Vec<String>) {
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
    if !same(&ours, &theirs, |at| [3, 5, 11, 14, 16, 19, 21].contains(&at)) {
        wrong.push(format!("{line}\n    OTW: client, bars, origin, view, items {ours:?}"));
    }
}

/// A places line: each item's LVM_GETITEMPOSITION and LVIR_BOUNDS (their
/// left and right within a pixel).
fn compare_places(ctx: &ApiContext, program: &mut Program, list: u32, line: &str, wrong: &mut Vec<String>) {
    let theirs = signed(line.split_once(": places ").unwrap().1);
    let mut ours = Vec::new();
    for index in 0..(theirs.len() / 6) as u32 {
        let (_, (x, y)) = lv_position(ctx, program, list, index);
        let b = lv_rect(ctx, program, list, index, 0);
        ours.extend([x, y, b.0, b.1, b.2, b.3]);
    }
    if !same(&ours, &theirs, |at| at % 6 == 2 || at % 6 == 4) {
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
                    _ if put => super::list_scroll_steps::make1300(&ctx, program, title, v6),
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
    // (Elsewhere: version 5's small icons in lv1300's lists, 16 lines,
    // only by their bounds' right: `make1300` gives "item N" the widths of
    // Windows' Segoe UI labels (33, 39), and version 5's lists there are in
    // the system font, whose labels Windows' bounds make 5 wider (0 17 53
    // 34; OTW 0 17 48 34). The bars, the origin and the view are
    // Windows'. A label's width, not the layout's, #1353.)
    let v5_small = wrong.iter().filter(|line| line.starts_with("version 6 false:   put: ")).count();
    assert_eq!((wrong.len(), v5_small), (16, 16), "{} of {lines} lines not Windows':\n{}", wrong.len(), wrong.join("\n"));
}
