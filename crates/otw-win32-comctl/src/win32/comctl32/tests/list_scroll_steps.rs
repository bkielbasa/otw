//! How far LVM_SCROLL moves a list in each view, replayed from Windows
//! (#1275).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_icons::{image_list_of, sized_list};
use super::list_items::font_handle;
use super::list_scroll::list_bar;
use super::list_sort::insert_item;
use super::*;

/// lv1066.c's `make1275`: 200 x 160 with WS_EX_CLIENTEDGE, the font,
/// small images of `images` (none for 0), in report view columns of 200
/// and 200, 100 items "Item i".
fn make(ctx: &ApiContext, program: &mut Program, view: u32, font: &str, images: i32) -> u32 {
    let lv = sized_list(ctx, program, view | 0x40, 200, 160);
    let (face, height) = match font {
        "Segoe UI 9" => ("Segoe UI", -12),
        "Tahoma 8" => ("Tahoma", -11),
        _ => ("Arial", -27),
    };
    listview_proc(ctx, program, lv, user::WM_SETFONT, font_handle(ctx, face, height), 1);
    if images != 0 {
        listview_proc(ctx, program, lv, 0x1003, 1, image_list_of(ctx, 0x00AC_0000 + images as u32, images));
    }
    if view == LVS_REPORT {
        fill(ctx, program, lv, &[("Name", 200), ("Size", 200)], &[]);
    }
    for index in 0..100 {
        insert_item(ctx, program, lv, Some(&format!("Item {index}")), index, 0, 0);
    }
    lv
}

fn view_named(name: &str) -> u32 {
    match name {
        "report" => LVS_REPORT,
        "list" => LVS_LIST,
        "small icon" => LVS_SMALLICON,
        _ => LVS_ICON,
    }
}

/// A list's row (report) or column (list view): the pitch of its items
/// down or across.
fn unit_of(ctx: &ApiContext, list: u32, view: u32) -> i32 {
    match view {
        LVS_REPORT => row_height(ctx, list),
        LVS_LIST => {
            let font = ListFont::of(ctx, list);
            let widest = [icon_widest(ctx, list, LVS_LIST, &font)];
            IconLayout::of(ctx, list, LVS_LIST, &font, &widest).cell.0
        }
        _ => 0,
    }
}

/// The last position of a bar (min, max, page, pos).
fn last_of((min, max, page, _): (i32, i32, u32, i32)) -> i32 {
    user::scroll_position(min, max, page, i32::MAX)
}

/// One of lv1275's lines after "  ": the step, dx, dy, LVM_SCROLL's
/// answer, LVM_GETTOPINDEX, LVM_GETORIGIN's answer and point, and the
/// bars (min, max, page, pos), down and across.
struct Step {
    kind: String,
    by: (i32, i32),
    ret: u32,
    top: i32,
    origin: (u32, i32, i32),
    bars: [(i32, i32, u32, i32); 2],
}

fn parse(line: &str) -> Option<Step> {
    let (head, rest) = line.strip_prefix("  ")?.split_once(": ret ")?;
    let (kind, by) = head.rsplit_once(' ').unwrap_or((head, "0,0"));
    let by = by.split_once(',').map(|(x, y)| (x.parse().unwrap_or(0), y.parse().unwrap_or(0))).unwrap_or((0, 0));
    let n: Vec<i32> = rest.split(|c: char| !(c.is_ascii_digit() || c == '-')).filter(|s| !s.is_empty() && *s != "-").map(|s| s.parse().unwrap()).collect();
    // ret top origin x y item(0) l t v min max page pos h min max page pos
    let bar = |at: usize| (n[at], n[at + 1], n[at + 2] as u32, n[at + 3]);
    Some(Step { kind: kind.to_string(), by, ret: n[0] as u32, top: n[1], origin: (n[2] as u32, n[3], n[4]), bars: [bar(8), bar(12)] })
}

/// The bars of a list in OTW as (min, max, page, pos), down and across.
fn bars_of(ctx: &ApiContext, list: u32) -> [(i32, i32, u32, i32); 2] {
    [1, 0].map(|bar| {
        let (min, max, pos, page) = list_bar(ctx, list, bar);
        (min, max, page, pos)
    })
}

/// #1275: LVM_SCROLL(dx, dy) in each view, replayed from Windows Server
/// 2025 (Server 2022 the same to the byte; `scripts/windows-oracle/lv1066.c`
/// round lv1275, run 50893481373, `testdata/lv1275-windows.txt` and
/// `lv1275v6-windows.txt`): Segoe UI 9, Tahoma 8 and Arial 20, no small
/// images and small images of 16 and 32, each step from a new list, from
/// one scrolled first, or again on the same list. A report goes down by
/// dy in rows rounded to the nearest, a half away from 0, and across by
/// dx pixels; a list view across by dx in columns, a part of one a whole
/// one (version 5 back 2 pixels further), and with a dy not 0 not at all,
/// FALSE; the icons by the pixels (across where Windows had no room aside,
/// #1300); each kept inside its items. Nothing is
/// left over between steps. LVM_GETTOPINDEX is a report's first row;
/// LVM_GETORIGIN in a report or a list view FALSE in version 5, in
/// version 6 how far across and down it is in pixels. Where OTW's row or
/// column is not Windows' the block is set aside; where Windows went to
/// its last place, OTW goes to its own.
#[test]
fn lvm_scroll_moves_as_on_windows() {
    let mut wrong = Vec::new();
    let (mut checked, mut aside, mut aside_steps) = (0, 0, 0);
    for (oracle, v6) in [(include_str!("../../testdata/lv1275-windows.txt"), false), (include_str!("../../testdata/lv1275v6-windows.txt"), true)] {
        let (ctx, mut program, first) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
        let (mut name, mut view, mut font, mut images, mut skip) = (String::new(), 0, String::new(), 0, false);
        let (mut lv, mut before_ours, mut before_theirs, mut last_kind) = (0, [0; 2], [0; 2], String::new());
        for line in oracle.lines() {
            if let Some(rest) = line.strip_prefix("lv1275 ") {
                let (what, numbers) = rest.split_once(": ").unwrap();
                let parts: Vec<&str> = what.split(", ").collect();
                (name, view, font) = (what.to_string(), view_named(parts[0]), parts[1].to_string());
                images = parts[2].trim_start_matches("images ").parse().unwrap();
                let theirs: i32 = match view {
                    LVS_REPORT => numbers.split(" row ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap(),
                    LVS_LIST => numbers.rsplit(' ').next().unwrap().parse().unwrap(),
                    _ => 0,
                };
                let probe = make(&ctx, program, view, &font, images);
                let ours = unit_of(&ctx, probe, view);
                ctx.shared.borrow_mut().gui.window_mut(probe).unwrap().visible = false;
                // (Aside: Arial 20's report rows and version 6's list
                // columns with images are not Windows' size, #1301.)
                skip = ours != theirs;
                if skip {
                    aside += 1;
                    wrong.push(format!("version 6 {v6}, {name}: row or column {ours} for {theirs} (aside)"));
                }
                continue;
            }
            if skip {
                continue;
            }
            let Some(step) = parse(line) else { continue };
            // (Aside: a list view whose columns are wider than its client,
            // Arial 20 with images, its bar's page 0, goes a column past its
            // last in version 5, #1299.)
            if step.kind == "as" {
                if view == LVS_LIST && step.bars[1].2 == 0 {
                    (skip, aside) = (true, aside + 1);
                }
                continue;
            }
            // A new list for "fresh" and "start" and the first "again".
            if step.kind != "from" && !(step.kind == "again" && last_kind == "again") {
                if lv != 0 {
                    ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = false;
                }
                lv = make(&ctx, program, view, &font, images);
                before_ours = [0; 2];
                before_theirs = [0; 2];
            }
            last_kind = step.kind.clone();
            let ret = listview_proc(&ctx, program, lv, 0x1014, step.by.0 as u32, step.by.1 as u32);
            let what = format!("version 6 {v6}, {name}: {} {},{}", step.kind, step.by.0, step.by.1);
            if ret != step.ret {
                wrong.push(format!("{what}: answered {ret} for {}", step.ret));
            }
            let ours = bars_of(&ctx, lv);
            for bar in 0..2 {
                let theirs = step.bars[bar];
                let (their_last, our_last) = (last_of(theirs), last_of(ours[bar]));
                // (Aside: icons across where Windows has no room that way,
                // there not moved, though lv1085's large icons with no bar
                // across were, #1300.)
                let no_room = theirs.2 == 0 || theirs.2 as i32 > theirs.1 - theirs.0;
                if bar == 1 && matches!(view, LVS_ICON | LVS_SMALLICON) && no_room && step.by.0 != 0 {
                    aside_steps += 1;
                    before_ours[bar] = ours[bar].3;
                    before_theirs[bar] = theirs.3;
                    continue;
                }
                let want = if theirs.3 == their_last && their_last > 0 {
                    our_last
                } else if theirs.3 == 0 {
                    0
                } else {
                    before_ours[bar] + theirs.3 - before_theirs[bar]
                };
                if ours[bar].3 != want {
                    wrong.push(format!("{what}: {} at {} for {want} (Windows {} of {their_last}, ours of {our_last})", ["SB_VERT", "SB_HORZ"][bar], ours[bar].3, theirs.3));
                }
                before_ours[bar] = ours[bar].3;
                before_theirs[bar] = theirs.3;
            }
            // A report's top index is its bar's position.
            if view == LVS_REPORT {
                assert_eq!(step.top, step.bars[0].3, "{what}");
                let top = listview_proc(&ctx, program, lv, 0x1027, 0, 0) as i32;
                if top != ours[0].3 {
                    wrong.push(format!("{what}: LVM_GETTOPINDEX {top} with the bar at {}", ours[0].3));
                }
            }
            // LVM_GETORIGIN: none (the point as it was) or the pixels;
            // Windows' own where OTW is where Windows is.
            if matches!(view, LVS_REPORT | LVS_LIST) {
                program.write_u32(0x7_0000, -77i32 as u32).unwrap();
                program.write_u32(0x7_0004, -77i32 as u32).unwrap();
                let got = listview_proc(&ctx, program, lv, 0x1029, 0, 0x7_0000);
                let point = (program.read_u32(0x7_0000).unwrap() as i32, program.read_u32(0x7_0004).unwrap() as i32);
                let unit = unit_of(&ctx, lv, view);
                let want = match (step.origin.0, view) {
                    (0, _) => (-77, -77),
                    (_, LVS_REPORT) => (ours[1].3, ours[0].3 * unit),
                    _ => (ours[1].3 * unit, 0),
                };
                let same_place = ours.iter().zip(step.bars.iter()).all(|(o, t)| o.3 == t.3);
                if (got, point) != (step.origin.0, want) || (same_place && point != (step.origin.1, step.origin.2)) {
                    wrong.push(format!("{what}: LVM_GETORIGIN {got} {point:?} for {:?}", step.origin));
                }
            }
            checked += 1;
        }
    }
    let (set_aside, wrong): (Vec<String>, Vec<String>) = wrong.into_iter().partition(|w| w.ends_with("(aside)"));
    assert!(wrong.is_empty(), "{} of {checked} wrong:\n{}", wrong.len(), wrong.join("\n"));
    assert!(checked >= 2700 && aside <= 9 && aside_steps <= 280, "{checked} checked, {aside} blocks and {aside_steps} steps aside:\n{}", set_aside.join("\n"));
}

/// #1275: a list view's columns for every dx from 3 columns and 3 pixels
/// back to as far on, from 0 and from 5 columns across, replayed from
/// Windows Server 2025 (Server 2022 the same; lv1066.c round lv1275b, run
/// 50894406558, `testdata/lv1275b-windows.txt` and
/// `lv1275bv6-windows.txt`; from 1 and 3 columns measured too, the same
/// rule, not kept): on, a part of a column a whole one; back the same in
/// version 6 and 2 pixels further in version 5 (columns of 96: -94 one,
/// -95 two).
#[test]
fn a_list_views_columns_for_every_dx_as_on_windows() {
    let mut wrong = Vec::new();
    let mut checked = 0;
    for (oracle, v6) in [(include_str!("../../testdata/lv1275b-windows.txt"), false), (include_str!("../../testdata/lv1275bv6-windows.txt"), true)] {
        let (ctx, mut program, first) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
        for line in oracle.lines() {
            let Some(rest) = line.strip_prefix("lv1275b list, ") else { continue };
            let (what, steps) = rest.split_once(": ").unwrap();
            let parts: Vec<&str> = what.split(", ").collect();
            let images: i32 = parts[1].trim_start_matches("images ").parse().unwrap();
            let column: i32 = parts[2].trim_start_matches("column ").parse().unwrap();
            let start: i32 = parts[3].trim_start_matches("from ").parse().unwrap();
            let lv = make(&ctx, program, LVS_LIST, parts[0], images);
            assert_eq!(unit_of(&ctx, lv, LVS_LIST), column, "{what}");
            for pair in steps.split(' ') {
                let (dx, moved) = pair.split_once(':').unwrap();
                let (dx, moved): (i32, i32) = (dx.parse().unwrap(), moved.parse().unwrap());
                listview_proc(&ctx, program, lv, 0x1014, -100_000i32 as u32, 0);
                listview_proc(&ctx, program, lv, 0x1014, (start * column) as u32, 0);
                let before = list_bar(&ctx, lv, 0).2;
                assert_eq!(before, start, "{what}");
                listview_proc(&ctx, program, lv, 0x1014, dx as u32, 0);
                let got = list_bar(&ctx, lv, 0).2 - before;
                if got != moved {
                    wrong.push(format!("version 6 {v6}, {what}: dx {dx} moved {got} for {moved}"));
                }
                checked += 1;
            }
            ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = false;
        }
    }
    assert!(wrong.is_empty(), "{} of {checked} wrong:\n{}", wrong.len(), wrong.join("\n"));
    // (2 versions, 2 fonts, 2 images, 2 starts: 6 columns and 7 steps
    // each.)
    assert_eq!(checked, 9904, "{checked}");
}
