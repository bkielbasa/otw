//! How far LVM_SCROLL moves a list in each view, replayed from Windows
//! (#1275).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_icons::{image_list_of, sized_list};
use super::list_items::font_handle;
use super::list_scroll::{list_bar, list_bars};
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
    item0: (i32, i32),
    bars: [(i32, i32, u32, i32); 2],
}

fn parse(line: &str) -> Option<Step> {
    let (head, rest) = line.strip_prefix("  ")?.split_once(": ret ")?;
    let (kind, by) = head.rsplit_once(' ').unwrap_or((head, "0,0"));
    let by = by.split_once(',').map(|(x, y)| (x.parse().unwrap_or(0), y.parse().unwrap_or(0))).unwrap_or((0, 0));
    let n: Vec<i32> = rest.split(|c: char| !(c.is_ascii_digit() || c == '-')).filter(|s| !s.is_empty() && *s != "-").map(|s| s.parse().unwrap()).collect();
    // ret top origin x y item(0) l t v min max page pos h min max page pos
    let bar = |at: usize| (n[at], n[at + 1], n[at + 2] as u32, n[at + 3]);
    Some(Step { kind: kind.to_string(), by, ret: n[0] as u32, top: n[1], origin: (n[2] as u32, n[3], n[4]), item0: (n[6], n[7]), bars: [bar(8), bar(12)] })
}

/// LVM_GETORIGIN of a list in OTW: its answer and the point (-77,-77
/// where it writes none).
fn origin_of(ctx: &ApiContext, program: &mut Program, list: u32) -> (u32, (i32, i32)) {
    program.write_u32(0x7_0000, -77i32 as u32).unwrap();
    program.write_u32(0x7_0004, -77i32 as u32).unwrap();
    let got = listview_proc(ctx, program, list, 0x1029, 0, 0x7_0000);
    (got, (program.read_u32(0x7_0000).unwrap() as i32, program.read_u32(0x7_0004).unwrap() as i32))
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
/// FALSE; the icons by the pixels, each kept inside its items (across,
/// where their items fit, not at all: they start at the client's left,
/// #1300). Nothing is
/// left over between steps. LVM_GETTOPINDEX is a report's first row;
/// LVM_GETORIGIN in a report or a list view FALSE in version 5, in
/// version 6 how far across and down it is in pixels. Each list's row
/// (report) or column (list view) and item 0's and 1's bounds are
/// Windows', none set aside (#1301: Arial 20's report rows of 33 and 36
/// are its tmHeight of 32 and 1 or 4, `ListFont::row_height`; version 6's
/// list columns of 208 and 224 sixteen of its average 12 and the images,
/// `ListFont::column_base`); where Windows went to its last place, OTW
/// goes to its own.
#[test]
fn lvm_scroll_moves_as_on_windows() {
    // Every step of all 72 lists (none set aside since #1301).
    const CHECKED: usize = 3420;
    let mut wrong = Vec::new();
    let (mut checked, mut rows) = (0, 0);
    for (oracle, v6) in [(include_str!("../../testdata/lv1275-windows.txt"), false), (include_str!("../../testdata/lv1275v6-windows.txt"), true)] {
        let (ctx, mut program, first) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
        let (mut name, mut view, mut font, mut images) = (String::new(), 0, String::new(), 0);
        let (mut lv, mut before_ours, mut before_theirs, mut last_kind) = (0, [0; 2], [0; 2], String::new());
        let (mut made_ours, mut made_theirs) = (0, 0);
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
                // Item 0's and 1's bounds in a report and a list view are
                // Windows' too (#1301: Arial 20's report rows of 33 and 36,
                // version 6's list columns of 208 and 224 with images).
                if matches!(view, LVS_REPORT | LVS_LIST) {
                    let n: Vec<i32> = numbers.split(|c: char| !(c.is_ascii_digit() || c == '-')).filter_map(|s| s.parse().ok()).collect();
                    for item in 0..2 {
                        let want = (n[1 + 5 * item], n[2 + 5 * item], n[3 + 5 * item], n[4 + 5 * item]);
                        let got = item_rects(&ctx, program, probe, item).map(|r| (r.bounds.left, r.bounds.top, r.bounds.right, r.bounds.bottom));
                        if got != Some(want) {
                            wrong.push(format!("version 6 {v6}, {name}: item {item} at {got:?} for {want:?}"));
                        }
                    }
                }
                ctx.shared.borrow_mut().gui.window_mut(probe).unwrap().visible = false;
                if ours != theirs {
                    wrong.push(format!("version 6 {v6}, {name}: row or column {ours} for {theirs}"));
                }
                rows += 1;
                continue;
            }
            let Some(step) = parse(line) else { continue };
            if step.kind == "as" {
                made_theirs = step.origin.1;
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
                made_ours = origin_of(&ctx, program, lv).1 .0;
            }
            last_kind = step.kind.clone();
            let ret = listview_proc(&ctx, program, lv, 0x1014, step.by.0 as u32, step.by.1 as u32);
            let what = format!("version 6 {v6}, {name}: {} {},{}", step.kind, step.by.0, step.by.1);
            if ret != step.ret {
                wrong.push(format!("{what}: answered {ret} for {}", step.ret));
            }
            let ours = bars_of(&ctx, lv);
            // (Version 5's large icons in Tahoma 8 across, a label furthest
            // left at 1 ("Item 0" 35 wide, "item0 4 0 39 21"), as on
            // Windows since OTW's Tahoma measures as Windows', #1377.
            // Version 6's small icons in Arial 20 go one to a row beside
            // the bar their items bring since #1312 (`rows_beside_bar`), its
            // large icons from 0 since #1208.)
            for bar in 0..2 {
                let theirs = step.bars[bar];
                let (their_last, our_last) = (last_of(theirs), last_of(ours[bar]));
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
            // Large and small icons across: as far as Windows' from where
            // each list was made (#1300: not at all where the items fit).
            if matches!(view, LVS_ICON | LVS_SMALLICON) {
                let ours = origin_of(&ctx, program, lv).1 .0 - made_ours;
                if ours != step.origin.1 - made_theirs {
                    wrong.push(format!("{what}: {ours} across for {}", step.origin.1 - made_theirs));
                }
            }
            // A report's top index is its bar's position.
            if view == LVS_REPORT {
                assert_eq!(step.top, step.bars[0].3, "{what}");
                let top = listview_proc(&ctx, program, lv, 0x1027, 0, 0) as i32;
                if top != ours[0].3 {
                    wrong.push(format!("{what}: LVM_GETTOPINDEX {top} with the bar at {}", ours[0].3));
                }
            }
            // A list view's top index and item 0's left are Windows' (a
            // column past the bar's last in version 5, #1299).
            if view == LVS_LIST {
                let top = listview_proc(&ctx, program, lv, 0x1027, 0, 0) as i32;
                let left = item_rects(&ctx, program, lv, 0).map_or(i32::MIN, |rects| rects.bounds.left);
                if (top, left) != (step.top, step.item0.0) {
                    wrong.push(format!("{what}: LVM_GETTOPINDEX {top}, item 0 at {left} for {} and {}", step.top, step.item0.0));
                }
            }
            // LVM_GETORIGIN: none (the point as it was) or the pixels;
            // Windows' own where OTW is where Windows is.
            if matches!(view, LVS_REPORT | LVS_LIST) {
                let (got, point) = origin_of(&ctx, program, lv);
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
    assert!(wrong.is_empty(), "{} of {checked} wrong:\n{}", wrong.len(), wrong.join("\n"));
    assert!(checked >= CHECKED && rows == 72, "{checked} steps and {rows} lists checked");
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

/// LVM_GETORIGIN's point of a list in a line of lv1066.c's rounds
/// lv1085 and lv1300 ("origin 1: x,y").
fn origin_in(line: &str) -> (i32, i32) {
    let (x, y) = line.split_once("; origin ").unwrap().1.split_once(": ").unwrap().1.split_once(';').unwrap().0.split_once(',').unwrap();
    (x.parse().unwrap(), y.parse().unwrap())
}

/// lv1300's list `title` ("LVS_ICON, 190 x 150, 6 items[, no images |
/// LVS_ALIGNLEFT | LVS_NOSCROLL | LVS_AUTOARRANGE], before"): lv1085's
/// lists in their own font, the icon title font, as Windows' are in both
/// versions (#1353), labels as wide as Windows' ("item 3" 33, "item 10"
/// 39), and what is done before the step.
pub(super) fn make1300(ctx: &ApiContext, program: &mut Program, title: &str) -> u32 {
    let parts: Vec<&str> = title.split(", ").collect();
    let view = if parts[0] == "LVS_ICON" { LVS_ICON } else { LVS_SMALLICON };
    let (width, height) = parts[1].split_once(" x ").unwrap();
    let count: u32 = parts[2].split_once(' ').unwrap().0.parse().unwrap();
    let style = parts[3..parts.len() - 1].iter().fold(0, |style, part| {
        style
            | match *part {
                "LVS_ALIGNLEFT" => LVS_ALIGNLEFT,
                "LVS_NOSCROLL" => LVS_NOSCROLL,
                "LVS_AUTOARRANGE" => LVS_AUTOARRANGE,
                _ => 0,
            }
    });
    let list = sized_list(ctx, program, view | style | 0x40, width.parse().unwrap(), height.parse().unwrap());
    if !parts.contains(&"no images") {
        listview_proc(ctx, program, list, 0x1003, 1, image_list_of(ctx, 0x00AC_0010, 16));
        listview_proc(ctx, program, list, 0x1003, 0, image_list_of(ctx, 0x00AC_0020, 32));
    }
    for index in 0..count {
        insert_item(ctx, program, list, Some(&format!("item {index}")), index, 0, 0);
    }
    let widths: Vec<i32> = (0..count).map(|index| if index < 10 { 33 } else { 39 }).collect();
    super::list_icon_arrange::windows_labels(ctx, program, list, &widths);
    // (The probe's list has painted before the step, `spin(30)`: its
    // items are where they were added, before one is put elsewhere.)
    settle_icons(ctx, list);
    let pre = parts[parts.len() - 1];
    match pre.strip_prefix("item 0 at ") {
        Some(point) => {
            let (x, y) = point.split_once(',').unwrap();
            super::list_icon_arrange::set_position32(ctx, program, list, 0, (x.parse().unwrap(), y.parse().unwrap()));
        }
        None => {
            let by: Vec<i32> = pre.trim_start_matches("after ").trim_end_matches(" twice").split(',').filter_map(|n| n.parse().ok()).collect();
            for _ in 0..if pre.ends_with("twice") { 2 } else if by.is_empty() { 0 } else { 1 } {
                listview_proc(ctx, program, list, 0x1014, by[0] as u32, by[1] as u32);
            }
        }
    }
    list
}

/// #1300: LVM_SCROLL of large and small icons where a bar has little or
/// no room, replayed from Windows Server 2025 (Server 2022 the same to
/// the byte; `scripts/windows-oracle/lv1066.c` round lv1300, run
/// 50903915099, `testdata/lv1300-windows.txt` and
/// `lv1300v6-windows.txt`): lv1085's lists, new, scrolled first or with
/// item 0 put outside the client, each step from a new list. Where no bar
/// shows that way they go as far as their items alone leave
/// (`no_bar_scroll`): six large icons from 13 in a client 169 wide go 10
/// for 10,0 and 13 for 14,0, eight with no images from 3 go 3, and back
/// not at all; not at all with LVS_NOSCROLL, in version 6 with neither
/// bar, and in version 5 where the hidden bar has a range that leaves
/// none. Each step's answer and how far the origin went, down and
/// across, against Windows'.
#[test]
fn lvm_scroll_of_icons_with_no_room_as_on_windows() {
    let mut elsewhere = Vec::new();
    let mut same = 0;
    for (oracle, v6) in [(include_str!("../../testdata/lv1300-windows.txt"), false), (include_str!("../../testdata/lv1300v6-windows.txt"), true)] {
        let (ctx, mut program, first) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
        let (mut title, mut theirs_before) = ("", (0, 0));
        for line in oracle.lines() {
            if let Some(rest) = line.strip_prefix("lv1300 ") {
                title = rest;
                continue;
            }
            let Some((what, _)) = line.strip_prefix("  ").and_then(|l| l.split_once(": style ")) else { continue };
            if what == "before" {
                theirs_before = origin_in(line);
                continue;
            }
            let (by, ret) = what.split_once(" ret ").unwrap();
            let (dx, dy) = by.split_once(',').unwrap();
            let (dx, dy): (i32, i32) = (dx.parse().unwrap(), dy.parse().unwrap());
            let list = make1300(&ctx, program, title);
            let ours_before = origin_of(&ctx, program, list).1;
            let got = listview_proc(&ctx, program, list, 0x1014, dx as u32, dy as u32);
            let ours = origin_of(&ctx, program, list).1;
            let theirs = origin_in(line);
            let (moved, wanted) = ((ours.0 - ours_before.0, ours.1 - ours_before.1), (theirs.0 - theirs_before.0, theirs.1 - theirs_before.1));
            assert_eq!(got.to_string(), ret, "version 6 {v6}: {title}: {what}");
            if moved == wanted {
                same += 1;
            } else {
                elsewhere.push(format!("version 6 {v6}: {title}: {what}: moved {moved:?} for {wanted:?}"));
            }
            ctx.shared.borrow_mut().gui.window_mut(list).unwrap().visible = false;
        }
    }
    // (Version 5's are all Windows' since #1207 (50 elsewhere before):
    // LVS_AUTOARRANGE large icons' hidden bar takes its range with item
    // 0 where it was put, before they are arranged again (0..90 page 91:
    // 10,0 then moves none), 24; small icons under LVS_AUTOARRANGE stay
    // arranged as the view scrolls, and are not taken up for 0,-3 with
    // SB_VERT at 0, 18; LVM_SCROLL takes LVS_ALIGNLEFT's large icons'
    // view rectangle again, so that -10,0 after 10,0 goes back none, 8.
    // Version 6's 8 since #1312: large icons 190 x 150 with item 0 at
    // 2,-30 or 2,400 have no bar across for a view 168 wide in a client
    // 169 wide (OTW's had one for the bounds and 2), so 0,100000 goes 60
    // and 308, 2; small icons with item 0 at 400,2 keep the origin 2
    // above the view with no bar down (0,-2), so 0,3 to 0,100000 go 2, 6.
    // 67 and 85 before #1307 put the items where they were added before
    // item 0 is put aside, as the probe's painted list has them, and
    // made version 6's LVS_ALIGNLEFT columns as high as fit above the bar
    // across; version 6's 107 before #1305's origin inside the view, 253
    // before #1208's rectangles.)
    let v5 = elsewhere.iter().filter(|line| line.starts_with("version 6 false")).count();
    assert_eq!((same, v5, elsewhere.len() - v5), (3456, 0, 0), "{}", elsewhere.join("\n"));
}

/// #1300: `no_bar_scroll`'s rule alone, in Windows' numbers (lv1085,
/// lv1275 and lv1300, version 5).
#[test]
fn no_bar_scroll_goes_as_far_as_the_items_leave() {
    // Six large icons from 13 to 138 in a client 169 x 146.
    let six = Some((13, 0, 138, 207));
    assert_eq!([10, 14, 100_000, -10].map(|by| no_bar_scroll(by, six, (169, 146), false, NoBar::Items)), [10, 13, 13, 0]);
    // Eight with no images from 3 to 85 in 109: 3; lv1275's 100 items
    // from 0 to 174 in 179: none.
    assert_eq!(no_bar_scroll(10, Some((3, 0, 85, 154)), (109, 66), false, NoBar::Items), 3);
    assert_eq!(no_bar_scroll(100_000, Some((0, 0, 174, 1057)), (179, 156), false, NoBar::Items), 0);
    // Left of the client by 20: back 20 at most; down past it by the
    // rest.
    assert_eq!([-10, -100_000].map(|by| no_bar_scroll(by, Some((-20, 0, 150, 100)), (169, 146), false, NoBar::Items)), [-10, -20]);
    assert_eq!(no_bar_scroll(100, Some((0, 0, 150, 200)), (169, 146), true, NoBar::Items), 54);
    // None, a range that leaves none, LVS_NOSCROLL.
    assert_eq!(no_bar_scroll(10, None, (169, 146), false, NoBar::Items), 0);
    assert_eq!(no_bar_scroll(10, six, (169, 146), false, NoBar::Bar { pos: 0, last: 0 }), 0);
    assert_eq!([7, -9].map(|by| no_bar_scroll(by, None, (0, 0), false, NoBar::Bar { pos: 3, last: 5 })), [2, -3]);
    assert_eq!(no_bar_scroll(10, six, (169, 146), false, NoBar::Still), 0);
}

/// lv1207's list `title` ("LVS_ICON, 190 x 90, 12 items[, LVS_ALIGNLEFT
/// [| LVS_AUTOARRANGE]], pre"), made and taken through `pre` as the
/// probe does: lv1300's lists, labels as wide as Windows'.
fn make1207(ctx: &ApiContext, program: &mut Program, title: &str) -> u32 {
    let parts: Vec<&str> = title.split(", ").collect();
    let view = if parts[0] == "LVS_ICON" { LVS_ICON } else { LVS_SMALLICON };
    let (width, height) = parts[1].split_once(" x ").unwrap();
    let count: u32 = parts[2].split_once(' ').unwrap().0.parse().unwrap();
    let styled = parts[3].starts_with("LVS_");
    let style = if !styled {
        0
    } else {
        parts[3].split(" | ").fold(0, |style, part| style | if part == "LVS_ALIGNLEFT" { LVS_ALIGNLEFT } else { LVS_AUTOARRANGE })
    };
    let pre = parts[if styled { 4 } else { 3 }..].join(", ");
    let list = faced(ctx, sized_list(ctx, program, view | style | 0x40, width.parse().unwrap(), height.parse().unwrap()));
    listview_proc(ctx, program, list, 0x1003, 1, image_list_of(ctx, 0x00AC_0010, 16));
    listview_proc(ctx, program, list, 0x1003, 0, image_list_of(ctx, 0x00AC_0020, 32));
    for index in 0..count {
        insert_item(ctx, program, list, Some(&format!("item {index}")), index, 0, 0);
    }
    let widths: Vec<i32> = (0..count).map(|index| if index < 10 { 33 } else { 39 }).collect();
    super::list_icon_arrange::windows_labels(ctx, program, list, &widths);
    settle_icons(ctx, list);
    let put = |program: &mut Program, at: (i32, i32)| super::list_icon_arrange::set_position32(ctx, program, list, 3, at);
    match pre.as_str() {
        "after 35,20" => _ = listview_proc(ctx, program, list, 0x1014, 35, 20),
        "after 3,0" => _ = listview_proc(ctx, program, list, 0x1014, 3, 0),
        "after 0,30, SB_RIGHT" => {
            listview_proc(ctx, program, list, 0x1014, 0, 30);
            listview_proc(ctx, program, list, 0x0114, 7, 0);
        }
        _ => {
            put(program, (-50, -40));
            listview_proc(ctx, program, list, 0x0115, 6, 0);
            listview_proc(ctx, program, list, 0x0114, 6, 0);
            if pre.ends_with("after 20,10") {
                listview_proc(ctx, program, list, 0x1014, 20, 10);
            }
            put(program, (30, 20));
        }
    }
    list
}

/// #1207: version 5's LVM_ARRANGE and LVS_AUTOARRANGE of large and small
/// icons with the origin moved first, and LVM_SCROLL and the bars' ends
/// after, replayed from Windows Server 2025 (Server 2022 the same to the
/// byte; `scripts/windows-oracle/lv1066.c` round lv1207, run
/// 50980062175, `testdata/lv1207-windows.txt`): each step's bars,
/// origin, view rectangle and items' bounds, and the items' points
/// after it is arranged, against Windows'.
#[test]
fn version_5s_icons_arranged_with_the_origin_moved_as_on_windows() {
    use super::list_view_rect::{signed, state};
    let oracle = include_str!("../../testdata/lv1207-windows.txt");
    let (ctx, mut program, first) = program_list(4, 0);
    let program = &mut program;
    ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
    let (mut same, mut elsewhere, mut list, mut title) = (0, Vec::new(), 0, "");
    for line in oracle.lines() {
        if let Some(rest) = line.strip_prefix("lv1207 ") {
            if list != 0 {
                ctx.shared.borrow_mut().gui.window_mut(list).unwrap().visible = false;
            }
            title = rest;
            list = make1207(&ctx, program, title);
            continue;
        }
        let Some((what, rest)) = line.strip_prefix("  ").and_then(|l| l.split_once(": ")) else { continue };
        if let Some(places) = rest.strip_prefix("places") {
            let theirs: Vec<(i32, i32)> = places.split('|').filter(|p| !p.trim().is_empty()).map(|p| {
                let (x, y) = p.trim().split_once(' ').unwrap().0.split_once(',').unwrap();
                (x.parse().unwrap(), y.parse().unwrap())
            }).collect();
            let ours: Vec<(i32, i32)> = (0..theirs.len() as u32).map(|index| super::list_icons::lv_position(&ctx, program, list, index).1).collect();
            match ours == theirs {
                true => same += 1,
                false => elsewhere.push(format!("{title}: {what}: places {ours:?} for {theirs:?}")),
            }
            continue;
        }
        match what {
            "before" => {}
            "arranged" if title.contains("LVS_AUTOARRANGE") => {
                insert_item(&ctx, program, list, Some("item 0"), 0, 0, 0);
                let widths: Vec<i32> = (0..13).map(|index| if (1..11).contains(&index) || index == 0 { 33 } else { 39 }).collect();
                super::list_icon_arrange::windows_labels(&ctx, program, list, &widths);
            }
            "arranged" => assert_eq!(listview_proc(&ctx, program, list, 0x1016, 0, 0), 1),
            "LVM_SCROLL 6,6" => _ = listview_proc(&ctx, program, list, 0x1014, 6, 6),
            "SB_LEFT, SB_TOP" => {
                listview_proc(&ctx, program, list, 0x0114, 6, 0);
                listview_proc(&ctx, program, list, 0x0115, 6, 0);
            }
            "LVM_SCROLL -4,-4" => _ = listview_proc(&ctx, program, list, 0x1014, -4i32 as u32, -4i32 as u32),
            _ => panic!("{what}"),
        }
        // The bars shown; H and V (min, max, page, pos); lv1085's state
        // (`list_view_rect::state`).
        let shown = u32::from_str_radix(rest.split_once("style ").unwrap().1.split_once(' ').unwrap().0, 16).unwrap() & (user::WS_HSCROLL | user::WS_VSCROLL);
        let numbers = signed(rest.split_once("; H ").unwrap().1);
        let theirs = [&[shown as i32], &numbers[1..5], &numbers[6..10], &numbers[10..]].concat();
        let bars = [0, 1].map(|bar| list_bar(&ctx, list, bar)).map(|(min, max, pos, page)| [min, max, page as i32, pos]).concat();
        let ours = [&[list_bars(&ctx, list) as i32], &bars[..], &state(&ctx, program, list)[..]].concat();
        // (But for the items' right: the labels' as `windows_labels` says.)
        let cut = |s: &[i32]| [&s[..20], &s[21..]].concat();
        match cut(&ours) == cut(&theirs) {
            true => same += 1,
            false => elsewhere.push(format!("{title}: {what}:\n  OTW     {:?}\n  Windows {:?}", cut(&ours), cut(&theirs))),
        }
    }
    // (40 lists, 5 state lines and 2 places lines each.)
    assert_eq!((same, elsewhere.len()), (280, 0), "{}", elsewhere.join("\n"));
}
