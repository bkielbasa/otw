#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_icon_arrange::{lv_view, set_position32, windows_labels};
use super::*;

const V5: &str = include_str!("../../testdata/lv1085-windows.txt");
const V6: &str = include_str!("../../testdata/lv1085v6-windows.txt");

/// The numbers of `text`, with their signs.
pub(super) fn signed(text: &str) -> Vec<i32> {
    let mut numbers = Vec::new();
    let mut digits = String::new();
    for c in text.chars().chain([' ']) {
        if c.is_ascii_digit() || c == '-' && digits.is_empty() {
            digits.push(c);
        } else {
            if let Ok(number) = digits.parse() {
                numbers.push(number);
            }
            digits.clear();
        }
    }
    numbers
}

/// A state line of lv1066.c's round lv1085: its step, and what follows
/// "origin": LVM_GETORIGIN's answer and point, LVM_GETVIEWRECT's answer
/// and rectangle, the items' count and their bounds together.
fn state_line(line: &str) -> Option<(&str, Vec<i32>)> {
    let (what, rest) = line.trim_start().split_once(": style ")?;
    Some((what, signed(rest.split_once("; origin ")?.1)))
}

/// The client area of a state line.
fn client_of(line: &str) -> (i32, i32) {
    let size = signed(line.split_once(" client ").unwrap().1.split_once(';').unwrap().0);
    (size[0], size[1])
}

/// The rule (#1085): a view rectangle's left, top and bottom from a
/// state's items' bounds together (the right is the labels').
/// Version 5: the bounds and 2 under them, and the client area.
/// Version 6: large icons' bounds and 2 under them; small icons' 2
/// above (and left of, where they are 2 right of their points: no
/// images and no Explorer theme) and 4 under; the client area too with
/// LVS_NOSCROLL only.
fn ruled(v6: bool, view: u32, noscroll: bool, plain: bool, state: &[i32], client: (i32, i32)) -> [i32; 3] {
    let (left, top, bottom) = (state[9], state[10], state[12]);
    let (left, top, bottom) = match (v6, view) {
        (false, _) | (true, LVS_ICON) => (left, top, bottom + 2),
        _ => (left - if plain { 2 } else { 0 }, top - 2, bottom + 4),
    };
    if v6 && !noscroll { [left, top, bottom] } else { [left.min(0), top.min(0), bottom.max(client.1)] }
}

/// The same of a list of OTW's, asked in the probe's order.
pub(super) fn state(ctx: &ApiContext, program: &mut Program, list: u32) -> Vec<i32> {
    program.write_u32(0x7_0000, 7777).unwrap();
    program.write_u32(0x7_0004, 7777).unwrap();
    let got = listview_proc(ctx, program, list, 0x1029, 0, 0x7_0000);
    let origin = (program.read_u32(0x7_0000).unwrap() as i32, program.read_u32(0x7_0004).unwrap() as i32);
    let (viewed, view) = lv_view(ctx, program, list);
    let count = listview_proc(ctx, program, list, 0x1004, 0, 0);
    let mut all = (0, 0, 0, 0);
    for index in 0..count {
        let b = lv_rect(ctx, program, list, index, 0);
        all = if index == 0 { b } else { (all.0.min(b.0), all.1.min(b.1), all.2.max(b.2), all.3.max(b.3)) };
    }
    vec![got as i32, origin.0, origin.1, viewed as i32, view.0, view.1, view.2, view.3, count as i32, all.0, all.1, all.2, all.3]
}

/// The sections of a round's part: each title and its lines.
fn sections<'a>(oracle: &'a str, part: &str) -> Vec<(&'a str, Vec<&'a str>)> {
    let mut found: Vec<(&str, Vec<&str>)> = Vec::new();
    for line in oracle.lines().skip_while(|line| *line != part).skip(1).take_while(|line| line.starts_with(' ')) {
        match line.starts_with("  ") {
            true => found.last_mut().unwrap().1.push(line),
            false => found.push((line.trim(), Vec::new())),
        }
    }
    assert!(!found.is_empty(), "{part}");
    found
}

/// One of the probe's steps that both kinds of list take; false for
/// another.
fn common_step(ctx: &ApiContext, program: &mut Program, list: u32, what: &str, size: (i32, i32)) -> bool {
    let send = |program: &mut Program, msg: u32, wparam: u32, lparam: u32| {
        listview_proc(ctx, program, list, msg, wparam, lparam);
    };
    let resize = |program: &mut Program, width: i32, height: i32| {
        user::set_window_pos(ctx, program, list, 0, 10, 10, width, height, 0x14);
    };
    match what {
        "made" => {}
        "SB_LINEDOWN" => send(program, 0x0115, 1, 0),
        "SB_LINERIGHT" => send(program, 0x0114, 1, 0),
        "SB_BOTTOM, SB_RIGHT" => {
            send(program, 0x0115, 7, 0);
            send(program, 0x0114, 7, 0);
        }
        "SB_TOP, SB_LEFT" => {
            send(program, 0x0115, 6, 0);
            send(program, 0x0114, 6, 0);
        }
        "no items" => send(program, 0x1009, 0, 0),
        "arranged" => send(program, 0x1016, 0, 0),
        "column 0 of 37" => send(program, 0x101E, 0, 37),
        "its size again" => resize(program, size.0, size.1),
        _ => match (what.strip_prefix("LVM_SCROLL "), what.split_once(" x ")) {
            (Some(by), _) => {
                let by = signed(by);
                send(program, 0x1014, by[0] as u32, by[1] as u32);
            }
            (_, Some((width, height))) => resize(program, width.parse().unwrap(), height.parse().unwrap()),
            _ => return false,
        },
    }
    true
}

/// The "lv1085 icons" part replayed: the steps whose origin, view
/// rectangle and items are Windows', and those whose origin or items
/// are not (the view rectangle is then not compared with Windows': it
/// is those scrolled). A view rectangle that differs with the origin
/// and the items Windows' fails, and so does one, Windows' or OTW's,
/// that is not its own items' by the rule (`ruled`).
fn replay_icons(oracle: &str, v6: bool) -> (usize, Vec<String>) {
    let (ctx, mut program, _) = program_list(4, 0);
    let program = &mut program;
    ctx.shared.borrow_mut().uxtheme.themed = v6;
    let (mut same, mut elsewhere) = (0, Vec::new());
    for (title, lines) in sections(oracle, "lv1085 icons") {
        let parts: Vec<&str> = title.split(", ").collect();
        let view = if parts[0] == "LVS_ICON" { LVS_ICON } else { LVS_SMALLICON };
        let size = signed(parts[1]);
        let count = parts[2].split_once(' ').and_then(|(count, _)| count.parse::<u32>().ok()).unwrap_or(0);
        let style = match parts.get(3) {
            Some(&"LVS_AUTOARRANGE") => LVS_AUTOARRANGE,
            Some(&"LVS_NOSCROLL") => LVS_NOSCROLL,
            Some(&"LVS_ALIGNLEFT") => LVS_ALIGNLEFT,
            _ => 0,
        };
        let list = sized_list(&ctx, program, view | style | 0x40, size[0], size[1]);
        let list = if v6 { list } else { faced(&ctx, list) };
        if parts.contains(&"Explorer") {
            assert_eq!(crate::win32::uxtheme::set_window_theme(&ctx, program, list, Some("Explorer".to_string()), None), 0);
        }
        if !parts.contains(&"no images") {
            listview_proc(&ctx, program, list, 0x1003, 1, image_list_of(&ctx, 0x00AC_0010, 16));
            listview_proc(&ctx, program, list, 0x1003, 0, image_list_of(&ctx, 0x00AC_0020, 32));
        }
        for index in 0..count {
            insert_item(&ctx, program, list, Some(&format!("item {index}")), index, 0, 0);
        }
        // (Windows' labels: "item 3" 33 wide, "item 10" 39.)
        let mut widths: Vec<i32> = signed(lines[0].split_once(" widths").unwrap().1);
        widths.resize(count as usize, 39);
        windows_labels(&ctx, program, list, &widths);
        for line in &lines[1..] {
            let Some((what, windows)) = state_line(line) else { continue };
            if !common_step(&ctx, program, list, what, (size[0], size[1])) {
                match what.strip_prefix("item 3 at ") {
                    Some(point) => {
                        let point = signed(point);
                        set_position32(&ctx, program, list, 3, (point[0], point[1]));
                    }
                    None => {
                        assert!(matches!(what, "one item" | "two items"), "{what}");
                        insert_item(&ctx, program, list, Some("item 0"), 0, 0, 0);
                        let items = if what == "one item" { 1 } else { 2 };
                        windows_labels(&ctx, program, list, &[33; 2][..items]);
                    }
                }
            }
            let otw = state(&ctx, program, list);
            // The rule, in Windows' numbers and in OTW's, wherever each
            // has its items.
            let plain = parts.contains(&"no images") && !parts.contains(&"Explorer");
            for (who, s, client) in [("Windows", &windows, client_of(line)), ("OTW", &otw, client_size(&ctx, list))] {
                if s[8] > 0 {
                    assert_eq!([s[4], s[5], s[7]], ruled(v6, view, style == LVS_NOSCROLL, plain, s, client), "{who}, version 6 {v6}: {title}: {what}: {s:?}");
                }
            }
            // (But for the items' right: a small icon's bounds are its
            // label's as the font measures it, the view's what
            // `windows_labels` says.)
            let (otw, windows) = ([&otw[..11], &otw[12..]].concat(), [&windows[..11], &windows[12..]].concat());
            let around = |s: &[i32]| [&s[..3], &s[8..]].concat();
            if otw == windows {
                same += 1;
            } else if around(&otw) == around(&windows) {
                panic!("version 6 {v6}: {title}: {what}:\n  OTW:     {otw:?}\n  Windows: {windows:?}");
            } else {
                elsewhere.push(format!("{title}: {what}: OTW {otw:?} Windows {windows:?}"));
            }
        }
    }
    (same, elsewhere)
}

/// #1085: LVM_GETVIEWRECT of version 5's large and small icons is their
/// items' bounds, to 2 past the right and bottom, where the view is
/// scrolled to, and the client area. Replayed from Windows Server 2025
/// (`scripts/windows-oracle/lv1066.c` round lv1085, run 50818262551,
/// kept as `testdata/lv1085-windows.txt`; Server 2022 the same): lists
/// of both views, with and without images, LVS_AUTOARRANGE, LVS_NOSCROLL
/// and LVS_ALIGNLEFT, scrolled by LVM_SCROLL and the bars, an item moved
/// left of, above and far past the others, arranged, the window made
/// larger and smaller, the items deleted and added.
#[test]
fn lvm_getviewrect_of_version_5s_icons_is_their_bounds_and_the_client_area() {
    let (same, elsewhere) = replay_icons(V5, false);
    // (Every step Windows', with the LVS_NOSCROLL list as made answering
    // its window's width, 130, for its client area's, 126. 19 elsewhere
    // before #1207: LVM_SCROLL takes the view rectangle again, so that
    // LVS_ALIGNLEFT's large icons' SB_LEFT goes back to 10, not 0;
    // LVM_ARRANGE puts the items' left at the origin's, 35 and 25, not
    // in their cells left of the client; a size arranges small icons
    // under LVS_AUTOARRANGE again. LVM_SCROLL with no bar that way is
    // Windows' since #1300.)
    assert_eq!((same, elsewhere.len()), (308, 0), "{}", elsewhere.join("\n"));
}

/// #1085, the same run's version 6 (`testdata/lv1085v6-windows.txt`):
/// its view rectangle is the items alone, scrolled: large icons' bounds
/// and 2 under them, small icons from their points to 4 past their
/// bounds; with LVS_NOSCROLL the client area too.
#[test]
fn lvm_getviewrect_of_version_6s_icons_is_their_items_alone() {
    let (same, elsewhere) = replay_icons(V6, true);
    // (Version 6's large icons' bounds are their cells', #1208: "made" 0
    // 0 149 204. Its origin goes inside the view rectangle where that is
    // taken again, the view not the origin's (#1305: item 3 at -20,2,
    // -35,0; at 300,200, 0,5), is 0,0 with LVS_NOSCROLL and before the
    // first item (#1306), and past 0 goes back to 0 at
    // LVM_DELETEALLITEMS (#1305). Its small icons' origin across as made
    // is Windows', #1213, and down, kept inside the view, #1214, by the
    // page the bars leave: LVS_ALIGNLEFT with item 3 at -50,-30, origin
    // 0,-8, SB_VERT 0..92 page 69 pos 24. LVS_ALIGNLEFT's columns are as
    // high as fit above the bar across, #1307: small icons three of 19 in
    // a client 86 high, "made" items 0 2 395 59 (18 steps elsewhere
    // before #1307, 150 before #1305 and #1306, 183 before #1300).)
    assert_eq!((same, elsewhere.len()), (308, 0), "{}", elsewhere.join("\n"));
}

/// #1305, #1306: where version 6's origin of large and small icons is
/// not their view's (`v6_origin`), from lv1085v6 (OTW's origin of small
/// icons 2 down, and 2 across without the small images' room, from its
/// answer: offset 2,2).
#[test]
fn version_6s_origin_with_no_scrolling_no_items_and_emptied() {
    // LVS_NOSCROLL: 0,0 whatever OTW had.
    assert_eq!(v6_origin((-20, 30), (2, 2), false, true, false), Some((2, 2)));
    assert_eq!(v6_origin((-20, 30), (0, 0), false, true, true), Some((0, 0)));
    // A list that never had an item: 0,0; one that has: its view's.
    assert_eq!(v6_origin((0, 0), (2, 2), true, false, false), Some((2, 2)));
    assert_eq!(v6_origin((0, 0), (2, 2), true, true, false), None);
    // Emptied: large icons 0,34 to 0,0, 32,0 to 0,0; small icons 0,7 to
    // 0,0, -2,7 (no images) to -2,0, 10,-2 to 0,-2.
    assert_eq!(v6_origin((0, 34), (0, 0), true, true, true), Some((0, 0)));
    assert_eq!(v6_origin((32, 0), (0, 0), true, true, true), Some((0, 0)));
    assert_eq!(v6_origin((0, 9), (0, 2), true, true, true), Some((0, 2)));
    assert_eq!(v6_origin((0, 9), (2, 2), true, true, true), Some((0, 2)));
    assert_eq!(v6_origin((10, 0), (0, 2), true, true, true), Some((0, 0)));
}

/// #1085, the same run's "lv1085 rows": version 5's list and report
/// views answer TRUE and 2147483647 0 0 0. Version 6's report view is
/// the small icons' spacing wide and as many of it high as it has
/// items, whatever its columns and its header (four items, 112 x 19
/// with images of 16: 0 0 112 76; without images 96 wide), scrolled by
/// its rows and its columns' pixels (-30 -19 82 57); its list
/// view is its columns, as high as the rows of one above the
/// horizontal bar, taken when its items are counted: 30 items in a
/// client area 116 high, six columns of 112 and five rows of 17, are 0 0
/// 672 85 and stay it when the window is made 400 x 300; none left in
/// one made 100 x 60 are 0 0 0 34.
#[test]
fn lvm_getviewrect_of_a_list_and_a_report_view_as_on_windows() {
    for (oracle, v6) in [(V5, false), (V6, true)] {
        let (ctx, mut program, _) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        let mut compared = 0;
        for (title, lines) in sections(oracle, "lv1085 rows") {
            let name = title.strip_suffix(", 300 x 120").unwrap();
            let parts: Vec<&str> = name.split(", ").collect();
            let view = if parts[0] == "LVS_LIST" { LVS_LIST } else { LVS_REPORT };
            let count = parts[1].split_once(' ').and_then(|(count, _)| count.parse::<u32>().ok()).unwrap_or(0);
            let header = if parts.contains(&"LVS_NOCOLUMNHEADER") { 0x4000 } else { 0 };
            let list = sized_list(&ctx, program, view | header | 0x40, 300, 120);
            if parts.contains(&"Explorer") {
                assert_eq!(crate::win32::uxtheme::set_window_theme(&ctx, program, list, Some("Explorer".to_string()), None), 0);
            }
            if !parts.contains(&"no images") {
                listview_proc(&ctx, program, list, 0x1003, 1, image_list_of(&ctx, 0x00AC_0010, 16));
            }
            let columns: Vec<(&str, i32)> = parts.iter().find(|part| part.contains("column") && !part.starts_with("no ")).map_or(Vec::new(), |part| signed(part).into_iter().map(|width| ("Name", width)).collect());
            fill(&ctx, program, list, &columns, &[]);
            for index in 0..count {
                insert_item(&ctx, program, list, Some(&format!("item {index}")), index, 0, 0);
            }
            for line in &lines {
                let Some((what, windows)) = state_line(line) else { continue };
                if what == "400 x 300" {
                    assert!(common_step(&ctx, program, list, "SB_TOP, SB_LEFT", (300, 120)));
                }
                assert!(common_step(&ctx, program, list, what, (300, 120)), "{what}");
                let (got, rect) = lv_view(&ctx, program, list);
                // (Where each is scrolled to, in rows, which are as high
                // as Windows' here (#1313). Version 6's origin is the
                // columns' pixels and the rows above the top one.)
                let scrolled = v6 && view == LVS_REPORT;
                let items = listview_proc(&ctx, program, list, 0x1004, 0, 0);
                // (Each's rows: Windows' are its small spacing's height.)
                let (row, row_windows) = if scrolled && items > 0 { (lv_rect(&ctx, program, list, 0, 0), signed(lines[0])[3]) } else { ((0, 0, 0, 1), 1) };
                let row = row.3 - row.1;
                // (Version 6's report rows: 19 in Segoe UI 9, as Windows'.)
                assert_eq!(row, row_windows, "version 6 {v6}: {title}: {what}");
                let by = if scrolled { (list_bar(&ctx, list, 0).2, list_bar(&ctx, list, 1).2 * row) } else { (0, 0) };
                let from = if scrolled { (windows[1], windows[2]) } else { (0, 0) };
                assert_eq!((rect.1 % row, rect.3 % row, windows[5] % row_windows, windows[7] % row_windows), (0, 0, 0, 0), "version 6 {v6}: {title}: {what}");
                assert_eq!(
                    [got as i32, rect.0 + by.0, (rect.1 + by.1) / row, rect.2 + by.0, (rect.3 + by.1) / row],
                    [windows[3], windows[4] + from.0, (windows[5] + from.1) / row_windows, windows[6] + from.0, (windows[7] + from.1) / row_windows],
                    "version 6 {v6}: {title}: {what}"
                );
                compared += 1;
            }
        }
        assert_eq!(compared, 5 * 6 + 14 * 8, "version 6 {v6}");
    }
}

/// #1085, the same run's "lv1085 no rectangle": LVM_GETVIEWRECT with no
/// rectangle answers FALSE in every view of both versions.
#[test]
fn lvm_getviewrect_of_no_rectangle_is_false() {
    for (oracle, v6) in [(V5, false), (V6, true)] {
        let (ctx, mut program, _) = program_list(4, 0);
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        for (view, name) in [(LVS_ICON, "LVS_ICON"), (LVS_SMALLICON, "LVS_SMALLICON"), (LVS_LIST, "LVS_LIST"), (LVS_REPORT, "LVS_REPORT")] {
            assert!(oracle.contains(&format!(" {name}: LVM_GETVIEWRECT of no rectangle 0 fault 0,")), "{name}");
            let list = sized_list(&ctx, &mut program, view, 190, 150);
            for index in 0..4 {
                insert_item(&ctx, &mut program, list, Some(&format!("item {index}")), index, 0, 0);
            }
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1022, 0, 0), 0, "version 6 {v6}: {name}");
        }
    }
}
