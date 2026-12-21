//! LVM_HITTEST and LVM_SUBITEMHITTEST at points outside the client,
//! replayed from Windows (#1260).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_icons::{image_list_of, lv_rect, sized_list};
use super::list_report_labels::{text_width, WINDOWS_ITEM_0};
use super::list_items::font_handle;
use super::list_sort::{insert_item, set_item_text};
use super::*;

/// LVM_HITTEST (0x1012) or LVM_SUBITEMHITTEST (0x1039) at (x, y), iItem
/// and iSubItem preset to 85 as lv1066.c does: what it answered, the
/// subitem and the flags.
fn ask(ctx: &ApiContext, program: &mut Program, lv: u32, msg: u32, x: i32, y: i32) -> (i32, i32, u32) {
    for (offset, value) in [(0, x as u32), (4, y as u32), (8, 0), (12, 85), (16, 85)] {
        program.write_u32(0x7_1000 + offset, value).unwrap();
    }
    let item = listview_proc(ctx, program, lv, msg, 0, 0x7_1000) as i32;
    (item, program.read_u32(0x7_1010).unwrap() as i32, program.read_u32(0x7_1008).unwrap())
}

/// lv1066.c's `make1260` and `lv1260`'s case `case` of `view`: Segoe UI
/// 9, 3 items in 300 x 200 or 40 in 150 x 120, the report view's two
/// columns of 100 (200 with the bars) and "12 KB" in the second; the
/// list scrolled 60 down (60 across in the list view, and 30 across in
/// the report view) for the scrolled cases. A report goes down as far
/// as Windows' did, its item 0's top to `top`: LVM_SCROLL's step there
/// is not OTW's (#1275).
fn make(ctx: &ApiContext, program: &mut Program, view: &str, case: &str, top: i32) -> u32 {
    let view = match view {
        "icon" => LVS_ICON | LVS_AUTOARRANGE,
        "small" => LVS_SMALLICON | LVS_AUTOARRANGE,
        "list" => LVS_LIST,
        _ => LVS_REPORT,
    };
    let many = case.contains("bars") && case != "no bars";
    let style = view | 0x40 | if case == "no header" { LVS_NOCOLUMNHEADER } else { 0 };
    let lv = if many { sized_list(ctx, program, style, 150, 120) } else { sized_list(ctx, program, style, 300, 200) };
    listview_proc(ctx, program, lv, user::WM_SETFONT, font_handle(ctx, "Segoe UI", -12), 1);
    if view == LVS_REPORT {
        let width = if many { 200 } else { 100 };
        fill(ctx, program, lv, &[("Name", width), ("Size", width)], &[]);
    }
    for index in 0..if many { 40 } else { 3 } {
        insert_item(ctx, program, lv, Some(&format!("Item {index}")), index, 0, 0);
        set_item_text(ctx, program, lv, index, 1, Some("12 KB"));
    }
    if case.starts_with("full row") {
        listview_proc(ctx, program, lv, 0x1036, LVS_EX_FULLROWSELECT, LVS_EX_FULLROWSELECT);
    }
    if case.contains("scrolled") {
        let (dx, dy) = match view {
            LVS_LIST => (60, 0),
            LVS_REPORT => (30, (lv_rect(ctx, program, lv, 0, 0).1 - top) as u32),
            _ => (0, 60),
        };
        listview_proc(ctx, program, lv, 0x1014, dx, dy);
    }
    lv
}

/// #1260: what LVM_HITTEST and LVM_SUBITEMHITTEST find left of, right
/// of, above and below the client and in its corners, replayed from
/// Windows Server 2025 (Server 2022 the same;
/// `scripts/windows-oracle/lv1066.c` round lv1260, run 50876277559,
/// `testdata/lv1260-windows.txt` and `lv1260v6-windows.txt`): in each
/// view, with no bars, with the bars and scrolled, in the report view
/// also with no header and with full-row selection. Each point outside
/// Windows' client is asked at the same distance from OTW's. Version 5
/// answers LVHT_TOLEFT, LVHT_TORIGHT, LVHT_ABOVE, LVHT_BELOW and their
/// corners, version 6 LVHT_NOWHERE; LVM_SUBITEMHITTEST the same, its
/// subitem the column at x (-1 past them, and nothing found there in
/// version 5 either) or 0 outside the report view. But
/// LVM_SUBITEMHITTEST finds items there by their places in version 6,
/// and in version 5 in a report's columns after the first, -2 and
/// further up too (#1265). And a report list scrolled down finds the
/// row its header hides.
#[test]
fn hits_outside_the_client_as_on_windows() {
    let mut wrong = Vec::new();
    let (mut checked, mut aside, mut rows_aside) = (0, 0, 0);
    for (oracle, v6) in [(include_str!("../../testdata/lv1260-windows.txt"), false), (include_str!("../../testdata/lv1260v6-windows.txt"), true)] {
        let (ctx, mut program, first) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
        let (mut lv, mut name, mut theirs, mut ours, mut tops) = (0, "", (0, 0), (0, 0), None);
        for line in oracle.lines() {
            if let Some(rest) = line.strip_prefix("lv1260 ") {
                let (what, client) = rest.split_once(": client ").unwrap();
                let (view, case) = what.split_once(", ").unwrap();
                let size: Vec<i32> = client.split(' ').take(3).filter(|n| *n != "x").map(|n| n.parse().unwrap()).collect();
                let top: i32 = client.split(' ').nth(6).unwrap().parse().unwrap();
                if lv != 0 {
                    ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = false;
                }
                lv = make(&ctx, program, view, case, top);
                (name, theirs, ours) = (what, (size[0], size[1]), client_size(&ctx, lv));
                // Item 0's top on Windows and in OTW, and the rows'
                // height, in the report view: version 5's rows start 2
                // lower than OTW's after LVS_EX_FULLROWSELECT (#1276).
                let (first, second) = (lv_rect(&ctx, program, lv, 0, 0).1, lv_rect(&ctx, program, lv, 1, 0).1);
                tops = (view == "report").then_some((top, first, second - first));
                // A list scrolled down finds the row under its header:
                // Windows' there, or OTW's own where its rows are not
                // Windows'.
                if view == "report" && case.contains("scrolled") {
                    let rows = oracle.lines().skip_while(|l| !l.ends_with(rest)).find(|l| l.starts_with("  y 0:")).unwrap();
                    let want = rows.split_once(": ").unwrap().1.split(' ').find(|p| p.starts_with("0:")).unwrap();
                    let (item, flags) = want[2..].split_once('/').unwrap();
                    assert!(item.parse::<i32>().unwrap() > 0 && flags == "4", "{want}");
                    let row = if first == top { item.parse().unwrap() } else { (0 - first).div_euclid(second - first) };
                    let got = ask(&ctx, program, lv, 0x1012, 0, 0);
                    if (got.0, got.2) != (row, LVHT_ONITEMLABEL) {
                        wrong.push(format!("version 6 {v6}, {name}: under the header found {got:?} for row {row} ({want}; item 0's top {first} for {top})"));
                    }
                    checked += 1;
                }
                continue;
            }
            let Some(row) = line.strip_prefix("  y ") else { continue };
            let (y, points) = row.split_once(": ").unwrap();
            let y: i32 = y.parse().unwrap();
            let points: Vec<&str> = points.split(' ').collect();
            for pair in points.chunks(2) {
                let (x, hit) = pair[0].split_once(':').unwrap();
                let x: i32 = x.parse().unwrap();
                if (0..theirs.0).contains(&x) && (0..theirs.1).contains(&y) {
                    continue;
                }
                let (item, flags) = hit.split_once('/').unwrap();
                let want = (item.parse::<i32>().unwrap(), u32::from_str_radix(flags, 16).unwrap());
                let (sub_item, rest) = pair[1].split_once(',').unwrap();
                let (_, rest) = rest.split_once('.').unwrap();
                let (sub, sub_flags) = rest.split_once('/').unwrap();
                let want_sub = (sub_item.parse::<i32>().unwrap(), sub.parse::<i32>().unwrap(), u32::from_str_radix(sub_flags, 16).unwrap());
                // The same distance outside OTW's client.
                let at = |p: i32, theirs: i32, ours: i32| if p >= theirs { p - theirs + ours } else { p };
                let (ox, oy) = (at(x, theirs.0, ours.0), at(y, theirs.1, ours.1));
                // (Aside: a row that is another where Windows' rows are
                // not OTW's, #1276.)
                if let Some((top, first, height)) = tops.filter(|t| t.0 != t.1) {
                    if (y - top) / height != (oy - first) / height || (y - top).div_euclid(height) != (oy - first).div_euclid(height) {
                        rows_aside += 1;
                        continue;
                    }
                }
                let got = ask(&ctx, program, lv, 0x1012, ox, oy);
                if (got.0, got.2) != want {
                    wrong.push(format!("version 6 {v6}, {name} ({ours:?} for {theirs:?}): LVM_HITTEST at {x},{y} found {got:?} for {want:?}"));
                }
                checked += 1;
                let got = ask(&ctx, program, lv, 0x1039, ox, oy);
                // (Aside: a list-view label OTW hits further right than
                // Windows, "Item 12" 49 into its item, #1277.)
                if name.starts_with("list") && want_sub.2 == LVHT_NOWHERE && got == (want_sub.0, 0, LVHT_ONITEMLABEL) {
                    aside += 1;
                    continue;
                }
                if got != want_sub {
                    wrong.push(format!("version 6 {v6}, {name}: LVM_SUBITEMHITTEST at {x},{y} found {got:?} for {want_sub:?}"));
                }
                checked += 1;
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {checked} wrong:\n{}", wrong.len(), wrong.join("\n"));
    assert!(checked >= 3897 && rows_aside <= 9 && aside <= 9, "{checked} checked, {rows_aside} rows and {aside} labels aside");
}

/// #1265: LVM_SUBITEMHITTEST in lv1260's report list of 3 items (no
/// bars, columns of 100), replayed from Windows Server 2025 (Server
/// 2022 the same; `scripts/windows-oracle/lv1066.c` round lv1265, run
/// 50881119493, `testdata/lv1265-windows.txt` and
/// `lv1265v6-windows.txt`). "far": every y from -130 to 0 at x 150 (the
/// second column), 20 (the first) and 250 (past them): version 5 finds
/// the rows above the first as negative items, all but -1, version 6
/// nothing. Then LVM_HITTEST and LVM_SUBITEMHITTEST across the rows,
/// inside the client and outside it, with small images of 16, a state
/// list of 16, both, check boxes, LVS_EX_SUBITEMIMAGES with small images
/// and large images only: a subitem's LVHT_ONITEMICON is its cell's
/// left and as far as the small images are wide (in version 6 only with
/// LVS_EX_SUBITEMIMAGES).
#[test]
fn subitem_hits_far_above_and_with_images_as_on_windows() {
    let mut wrong = Vec::new();
    let (mut checked, mut aside) = (0, 0);
    for (oracle, v6) in [(include_str!("../../testdata/lv1265-windows.txt"), false), (include_str!("../../testdata/lv1265v6-windows.txt"), true)] {
        let (ctx, mut program, first) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
        let mut lv = 0;
        let fresh = |ctx: &ApiContext, program: &mut Program, lv: &mut u32| {
            if *lv != 0 {
                ctx.shared.borrow_mut().gui.window_mut(*lv).unwrap().visible = false;
            }
            *lv = make(ctx, program, "report", "no bars", 0);
        };
        let (mut name, mut lower, mut ends) = ("", 0, (0, 0));
        for line in oracle.lines() {
            if let Some(rest) = line.strip_prefix("lv1265 far, x ") {
                fresh(&ctx, program, &mut lv);
                let (x, points) = rest.split_once(": ").unwrap();
                let x: i32 = x.parse().unwrap();
                for point in points.split(' ') {
                    let (y, hit) = point.split_once(':').unwrap();
                    let (item, rest) = hit.split_once('.').unwrap();
                    let (sub, flags) = rest.split_once('/').unwrap();
                    let want = (item.parse::<i32>().unwrap(), sub.parse::<i32>().unwrap(), u32::from_str_radix(flags, 16).unwrap());
                    let y: i32 = y.parse().unwrap();
                    let got = ask(&ctx, program, lv, 0x1039, x, y);
                    if got != want {
                        wrong.push(format!("version 6 {v6}, far: LVM_SUBITEMHITTEST at {x},{y} found {got:?} for {want:?}"));
                    }
                    checked += 1;
                }
                continue;
            }
            if let Some(rest) = line.strip_prefix("lv1265 ") {
                fresh(&ctx, program, &mut lv);
                name = rest.split_once(':').unwrap().0;
                let images = |size| image_list_of(&ctx, 0x00AB_0000 + size as u32, size);
                let mut send = |msg: u32, wparam: u32, lparam: u32| listview_proc(&ctx, program, lv, msg, wparam, lparam);
                match name {
                    "small images" => send(0x1003, 1, images(16)),
                    "state images" => send(0x1003, 2, images(16)),
                    "small and state images" => send(0x1003, 1, images(16)) + send(0x1003, 2, images(16)),
                    "check boxes" => send(0x1036, LVS_EX_CHECKBOXES, LVS_EX_CHECKBOXES),
                    "subitem images" => send(0x1003, 1, images(16)) + send(0x1036, 2, 2),
                    _ => send(0x1003, 0, images(32)),
                };
                // (The probe's images: item i's i, subitem 1's 1.)
                with_list(&ctx, lv, |list| list.items.kept.iter_mut().enumerate().for_each(|(i, item)| item.image = i as i32));
                let theirs: Vec<i32> = rest.split(" item 0 ").nth(1).unwrap().split(' ').take(4).map(|n| n.parse().unwrap()).collect();
                let ours = lv_rect(&ctx, program, lv, 0, 0);
                assert_eq!((ours.0, ours.2, ours.3 - ours.1), (theirs[0], theirs[2], theirs[3] - theirs[1]), "version 6 {v6}, {name}: item 0's bounds");
                // (Windows' rows start lower than OTW's in version 5 by 2
                // after an extended style is set (#1276): the points asked
                // as far from OTW's rows. Version 6's start where Windows'
                // do, under a header of 24, #1278.)
                lower = ours.1 - theirs[1];
                // Where the first column's label stops being hit, Windows'
                // and OTW's ("Item 0" 33 wide in Segoe UI 9, narrower in
                // OTW's Selawik, #1249).
                let label: i32 = rest.split(" label ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
                ends = (label + WINDOWS_ITEM_0 + 8, lv_rect(&ctx, program, lv, 0, 2).0 + text_width(&ctx, lv, "Item 0") + 8);
                let set = matches!(name, "check boxes" | "subitem images");
                assert_eq!(lower, if set && !v6 { -2 } else { 0 }, "version 6 {v6}, {name}");
                continue;
            }
            let Some(row) = line.strip_prefix("  y ") else { continue };
            let (y, points) = row.split_once(": ").unwrap();
            let y: i32 = y.parse().unwrap();
            let points: Vec<&str> = points.split(' ').collect();
            for pair in points.chunks(2) {
                let (x, hit) = pair[0].split_once(':').unwrap();
                let x: i32 = x.parse().unwrap();
                let shown = y;
                let y = y + lower;
                // (Aside: between OTW's text's end and Windows'.)
                if (ends.0.min(ends.1)..ends.0.max(ends.1)).contains(&x) {
                    aside += 2;
                    continue;
                }
                let (item, flags) = hit.split_once('/').unwrap();
                let want = (item.parse::<i32>().unwrap(), u32::from_str_radix(flags, 16).unwrap());
                let (sub_item, rest) = pair[1].split_once(',').unwrap();
                let (_, rest) = rest.split_once('.').unwrap();
                let (sub, sub_flags) = rest.split_once('/').unwrap();
                let want_sub = (sub_item.parse::<i32>().unwrap(), sub.parse::<i32>().unwrap(), u32::from_str_radix(sub_flags, 16).unwrap());
                let got = ask(&ctx, program, lv, 0x1012, x, y);
                if (got.0, got.2) != want {
                    wrong.push(format!("version 6 {v6}, {name}: LVM_HITTEST at {x},{shown} found {got:?} for {want:?}"));
                }
                let got = ask(&ctx, program, lv, 0x1039, x, y);
                if got != want_sub {
                    wrong.push(format!("version 6 {v6}, {name}: LVM_SUBITEMHITTEST at {x},{shown} found {got:?} for {want_sub:?}"));
                }
                checked += 2;
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {checked} wrong:\n{}", wrong.len(), wrong.join("\n"));
    assert!(checked >= 4638 && aside <= 36, "{checked} checked, {aside} aside");
}
