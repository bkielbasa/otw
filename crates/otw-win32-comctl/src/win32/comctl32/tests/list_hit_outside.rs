//! LVM_HITTEST and LVM_SUBITEMHITTEST at points outside the client,
//! replayed from Windows (#1260).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_icons::{lv_rect, sized_list};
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
/// the report view) for the scrolled cases.
fn make(ctx: &ApiContext, program: &mut Program, view: &str, case: &str) -> u32 {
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
            LVS_REPORT => (30, 60),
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
/// version 5 either) or 0 outside the report view. (Not where
/// LVM_SUBITEMHITTEST finds an item outside the client, nor version
/// 5's report subitems outside it: #1265.) And a report list scrolled
/// down finds the row its header hides.
#[test]
fn hits_outside_the_client_as_on_windows() {
    let mut wrong = Vec::new();
    let mut checked = 0;
    for (oracle, v6) in [(include_str!("../../testdata/lv1260-windows.txt"), false), (include_str!("../../testdata/lv1260v6-windows.txt"), true)] {
        let (ctx, mut program, first) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
        let (mut lv, mut name, mut theirs, mut ours, mut report) = (0, "", (0, 0), (0, 0), false);
        for line in oracle.lines() {
            if let Some(rest) = line.strip_prefix("lv1260 ") {
                let (what, client) = rest.split_once(": client ").unwrap();
                let (view, case) = what.split_once(", ").unwrap();
                let size: Vec<i32> = client.split(' ').take(3).filter(|n| *n != "x").map(|n| n.parse().unwrap()).collect();
                if lv != 0 {
                    ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = false;
                }
                lv = make(&ctx, program, view, case);
                (name, theirs, ours, report) = (what, (size[0], size[1]), client_size(&ctx, lv), view == "report");
                // A list scrolled down finds the row under its header:
                // Windows' label there, OTW's row at y 0 (which row it
                // is follows how far LVM_SCROLL went).
                if report && case.contains("scrolled") {
                    let rows = oracle.lines().skip_while(|l| !l.ends_with(rest)).find(|l| l.starts_with("  y 0:")).unwrap();
                    let want = rows.split_once(": ").unwrap().1.split(' ').find(|p| p.starts_with("0:")).unwrap();
                    let (item, flags) = want[2..].split_once('/').unwrap();
                    assert!(item.parse::<i32>().unwrap() > 0 && flags == "4", "{want}");
                    let row = (0..40).find(|&i| (lv_rect(&ctx, program, lv, i, 0).1..lv_rect(&ctx, program, lv, i, 0).3).contains(&0)).unwrap();
                    let got = ask(&ctx, program, lv, 0x1012, 0, 0);
                    if (got.0, got.2) != (row as i32, LVHT_ONITEMLABEL) {
                        wrong.push(format!("version 6 {v6}, {name}: under the header found {got:?} for row {row} ({want})"));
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
                let got = ask(&ctx, program, lv, 0x1012, ox, oy);
                if (got.0, got.2) != want {
                    wrong.push(format!("version 6 {v6}, {name} ({ours:?} for {theirs:?}): LVM_HITTEST at {x},{y} found {got:?} for {want:?}"));
                }
                checked += 1;
                if want_sub.0 != -1 || !v6 && report && want_sub.1 > 0 {
                    continue;
                }
                let got = ask(&ctx, program, lv, 0x1039, ox, oy);
                if got != want_sub {
                    wrong.push(format!("version 6 {v6}, {name}: LVM_SUBITEMHITTEST at {x},{y} found {got:?} for {want_sub:?}"));
                }
                checked += 1;
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {checked} wrong:\n{}", wrong.len(), wrong.join("\n"));
    assert!(checked > 2000, "{checked} checked");
}
