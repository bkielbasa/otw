//! Version 6's large icons' rectangles (#1208), replayed from Windows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_icon_line::{hit_at, rect_after, Bench};
use super::list_icons::lv_rect;
use super::list_scroll::list_bar;
use super::*;

/// The numbers of `text`, with their signs.
fn signed(text: &str) -> Vec<i32> {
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

/// #1208: version 6's large icons' LVIR_BOUNDS, LVIR_ICON and LVIR_LABEL
/// of item 0 and SB_VERT's range after each step in large icons,
/// replayed from Windows Server 2025 (`scripts/windows-oracle/lv1066.c`
/// rounds lv1124, lv1201 and lv1205, `testdata/lv1124v6-windows.txt`,
/// `lv1201v6-windows.txt` and `lv1205v6-windows.txt`; Server 2022 the
/// same): the icon rectangle the image and as much of the spacing either
/// side as it leaves, as high as the image or the state images and 4,
/// the label 1 under it in its middle, the bounds both ("Vicon" 0 0 42 22
/// of a spacing of 43, "Vicon L32" 0 0 74 54 of 75, "Vicon L32 P" 0 0 60
/// 54 of 60, "Vicon L16" 0 0 58 38 of 59); the large and state images'
/// rooms kept when their lists are taken away or smaller ones given
/// ("Vicon L32 L0" still at 21,2 and 0 0 74 54, "Vicon X32 X0" 0 0 42 54,
/// "Vicon X32 X16" 0 0 61 54, "Vicon X32 C1 C0" 0 0 42 35). The label's
/// width is taken as Windows' where OTW's text is within 2 of it (OTW's
/// Segoe UI being Selawik), in the middle of the icon rectangle all the
/// same.
///
/// Set aside, as in the small icons' replay (#1214): the steps of a run
/// after a font other than Segoe UI 9 was set (OTW's stand-ins for the
/// other fonts measure otherwise). Items 0 to 4's LVM_GETITEMPOSITION
/// are compared too: laid out in other cells, the items keep the order
/// of their indexes (#1308).
#[test]
fn version_6s_large_icons_rectangles_positions_and_bar_as_on_windows() {
    let mut wrong = Vec::new();
    let mut counts = Vec::new();
    for oracle in [
        include_str!("../../testdata/lv1124v6-windows.txt"),
        include_str!("../../testdata/lv1201v6-windows.txt"),
        include_str!("../../testdata/lv1205v6-windows.txt"),
    ] {
        let (ctx, mut program, _) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = true;
        let bench = Bench { ctx: &ctx, v6: true };
        let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
        let others = [("t", "Tahoma", -11), ("c", "Courier New", -16), ("s", "Segoe UI", -20), ("r", "Times New Roman", -24), ("b", "Segoe UI Bold", -12), ("m", "MS Sans Serif", -11), ("v", "Verdana", -13), ("g", "Georgia", -15), ("n", "Consolas", -13)]
            .map(|(letter, face, height)| (letter, font_handle(&ctx, face, height)));
        let (mut lv, mut name) = (0, "");
        let mut fonted = false;
        let (mut compared, mut same, mut for_font) = (0, 0, 0);
        for line in oracle.lines() {
            if let Some(run) = line.strip_prefix("lv1125: ") {
                (name, lv) = (run, bench.start(program, run));
                fonted = run.starts_with("G2");
                continue;
            }
            let Some((step, rest)) = line.strip_prefix("  ").and_then(|l| l.split_once(": ")) else { continue };
            if lv == 0 || step.contains(' ') || !["icon ", "small ", "list ", "report "].iter().any(|view| rest.starts_with(view)) {
                continue;
            }
            match others.iter().find(|(letter, _)| step.strip_prefix('F') == Some(letter)) {
                Some(&(_, font)) => drop(listview_proc(&ctx, program, lv, user::WM_SETFONT, font, 1)),
                None => bench.step(program, lv, step, fonts),
            }
            fonted |= (step.starts_with('F') && !matches!(step, "F" | "F0")) || step == "G2";
            if view_of(&ctx, lv) != LVS_ICON || ![" at ", " bounds ", " icon ", " label ", " SB_VERT "].iter().all(|key| rest.contains(key)) {
                continue;
            }
            let at = rest.find(" at ").unwrap();
            let points = signed(&rest[at..rest.find(" bounds ").unwrap()]);
            let (bounds, icon, mut label) = (rect_after(rest, " bounds "), rect_after(rest, " icon "), rect_after(rest, " label "));
            let ours_label = lv_rect(&ctx, program, lv, 0, 2);
            let width = ours_label.2 - ours_label.0;
            let mut bounds = bounds;
            if width != label[2] - label[0] && (width - (label[2] - label[0])).abs() <= 2 {
                let left = icon[0] + (icon[2] - icon[0] - width) / 2;
                label = [left, label[1], left + width, label[3]];
                bounds = [bounds[0].min(left), bounds[1], bounds[2].max(left + width).max(icon[2]), bounds[3]];
            }
            let theirs = (points, [bounds, icon, label], signed(&rest[rest.find(" SB_VERT ").unwrap()..])[1]);
            let ours_points: Vec<i32> = (0..5).flat_map(|index| <[i32; 2]>::from(super::list_icons::lv_position(&ctx, program, lv, index).1)).collect();
            let mut r = |part: u32| {
                let r = lv_rect(&ctx, program, lv, 0, part);
                [r.0, r.1, r.2, r.3]
            };
            let ours = (ours_points, [r(0), r(1), r(2)], list_bar(&ctx, lv, 1).1);
            compared += 1;
            if (&ours.1, ours.2) == (&theirs.1, theirs.2) {
                same += 1;
            } else if fonted {
                for_font += 1;
            } else {
                wrong.push(format!("{name}: {step}: OTW {:?} for {:?}", (&ours.1, ours.2), (&theirs.1, theirs.2)));
            }
            if ours.0 != theirs.0 {
                wrong.push(format!("{name}: {step}: OTW's items at {:?} for {:?}", ours.0, theirs.0));
            }
        }
        counts.push((compared, same, for_font));
    }
    assert!(wrong.is_empty(), "{} wrong ({counts:?}):\n{}", wrong.len(), wrong.iter().take(120).cloned().collect::<Vec<_>>().join("\n"));
    // (Large icon steps compared, those whose rectangles and bar are
    // Windows', those set aside for the font: lv1124, lv1201, lv1205.)
    assert_eq!(counts, [(123, 122, 1), (111, 104, 7), (87, 77, 10)]);
}

/// #1208: version 6's large icons under LVS_AUTOARRANGE go on to the
/// next cell however far down the item before them reaches: images of 32
/// in cells of 60 x 40 (their bounds 0 0 60 54) two to a row, at 14,2
/// 74,2 14,42 74,42 14,82, as Windows' "Vicon L32 P" (lv1124v6); version
/// 5's skip the cells the one before overlaps (#989).
#[test]
fn version_6s_large_icons_arrange_into_cells_their_bounds_overlap() {
    let (ctx, mut program, _) = program_list(4, 0);
    let program = &mut program;
    ctx.shared.borrow_mut().uxtheme.themed = true;
    let lv = sized_list(&ctx, program, LVS_ICON | LVS_AUTOARRANGE | 0x40, 150, 120);
    listview_proc(&ctx, program, lv, 0x1003, 0, image_list_of(&ctx, 0x00AB_0020, 32));
    listview_proc(&ctx, program, lv, 0x1035, 0, 60 | 40 << 16);
    for index in 0..5 {
        insert_item(&ctx, program, lv, Some(&format!("Item {index}")), index, 0, 0);
    }
    let points: Vec<(i32, i32)> = (0..5).map(|index| super::list_icons::lv_position(&ctx, program, lv, index).1).collect();
    assert_eq!(points, [(14, 2), (74, 2), (14, 42), (74, 42), (14, 82)]);
    let b = lv_rect(&ctx, program, lv, 0, 0);
    assert_eq!([b.0, b.1, b.2, b.3], [0, 0, 60, 54]);
}

/// #1208: version 6's large icon is hit on its image only as far either
/// side of it as version 5's (8 at most), not across its icon rectangle,
/// and on its label's rectangle 1 under it (lv1273 "Vicon L32", Windows
/// Server 2025, `testdata/lv1273v6-windows.txt`: icon 0 0 74 36, "hits at
/// y 27: -20:-1/1 13:0/2 61:-1/1"; "Vicon", no images, icon 0 0 42 4,
/// label 2 5 39 22: "hits at y 11: 2:0/4 39:-1/1").
#[test]
fn version_6s_large_icons_are_hit_on_the_image_and_label_not_the_whole_cell() {
    let (ctx, mut program, _) = program_list(4, 0);
    let program = &mut program;
    ctx.shared.borrow_mut().uxtheme.themed = true;
    let bench = Bench { ctx: &ctx, v6: true };
    let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
    let lv = bench.start(program, "Vicon");
    let i = lv_rect(&ctx, program, lv, 0, 1);
    assert_eq!([i.0, i.1, i.2, i.3], [0, 0, 42, 4]);
    let label = lv_rect(&ctx, program, lv, 0, 2);
    assert_eq!((label.1, label.3), (5, 22));
    assert_eq!(hit_at(&ctx, program, lv, label.0, 11), (0, 4));
    assert_eq!(hit_at(&ctx, program, lv, label.2, 11).0, -1);
    bench.step(program, lv, "L32", fonts);
    let i = lv_rect(&ctx, program, lv, 0, 1);
    assert_eq!([i.0, i.1, i.2, i.3], [0, 0, 74, 36]);
    let hits: Vec<i32> = [12, 13, 60, 61].iter().map(|&x| hit_at(&ctx, program, lv, x, 27).0).collect();
    assert_eq!(hits, [-1, 0, 0, -1]);
    assert_eq!(hit_at(&ctx, program, lv, 13, 27).1, 2);
}

/// #1308: the order large and small icons are laid out in when their
/// cells change, after an item was put somewhere (o: LVM_SETITEMPOSITION32
/// of item 4), LVM_ARRANGE (a) and LVS_AUTOARRANGE taken away and given
/// back (z0, z1): items 0 to 4's LVM_GETITEMPOSITION after each step,
/// replayed from Windows Server 2025 (Server 2022 the same;
/// `scripts/windows-oracle/lv1066.c` round lv1308, run 50909783438,
/// `testdata/lv1308v6-windows.txt` and `lv1308-windows.txt`). Version 6
/// lays the items out again in other cells by their indexes unless the
/// program put one somewhere (`arrange_icons`); version 5 by their places,
/// from the other icon view by its rows (`carry_order`, #1317, #1272:
/// "Vicon L16 Vsmall" 0,0 0,16 0,32 51,0 51,16, and back 21,2 21,61
/// 21,120 80,2 80,61), and holds them where they were with their bars
/// ("Vicon P L32" 30,2 90,2, #1317). Version 5's small icons from large
/// icons are as far apart as the widest label and 12, a pixel under
/// Windows' in OTW's Segoe UI ("Item 29" 38 wide, Windows' 39): their x
/// compared by cells.
#[test]
fn icons_laid_out_in_other_cells_keep_the_order_windows_gives_them() {
    let mut wrong = Vec::new();
    let mut counts = Vec::new();
    for (oracle, v6) in [(include_str!("../../testdata/lv1308-windows.txt"), false), (include_str!("../../testdata/lv1308v6-windows.txt"), true)] {
        let (ctx, mut program, _) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        let bench = Bench { ctx: &ctx, v6 };
        let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
        let (mut lv, mut name, mut compared) = (0, "", 0);
        for line in oracle.lines() {
            if let Some(run) = line.strip_prefix("lv1125: ") {
                (name, lv) = (run, bench.start(program, run));
                continue;
            }
            let Some((step, rest)) = line.strip_prefix("  ").and_then(|l| l.split_once(": ")) else { continue };
            if lv == 0 || step.contains(' ') || !rest.contains(" at ") {
                continue;
            }
            bench.step(program, lv, step, fonts);
            let theirs = signed(&rest[rest.find(" at ").unwrap()..rest.find(" bounds ").unwrap()]);
            let mut ours: Vec<i32> = (0..5).flat_map(|index| <[i32; 2]>::from(super::list_icons::lv_position(&ctx, program, lv, index).1)).collect();
            // (Version 5's small icons' cells counted, not the pixels.)
            if let (false, true) = (v6, rest.starts_with("small ")) {
                let mine = (listview_proc(&ctx, program, lv, 0x1033, 1, 0) & 0xFFFF) as i32;
                let theirs = signed(&rest[rest[6..].find(" small ").unwrap() + 6..])[0];
                if mine + 1 == theirs {
                    ours.iter_mut().step_by(2).for_each(|x| *x = *x / mine * theirs + *x % mine);
                }
            }
            compared += 1;
            if ours != theirs {
                wrong.push(format!("version 6 {v6}, {name}: {step}: OTW {ours:?} for {theirs:?}"));
            }
        }
        counts.push(compared);
    }
    assert!(wrong.is_empty(), "{} wrong ({counts:?}):\n{}", wrong.len(), wrong.join("\n"));
    // (Lines compared: version 5, version 6.)
    assert_eq!(counts, [211, 211]);
}

/// #1309: a large icon's empty label is the spacing wide, one line high,
/// in both versions (Windows Server 2025, `lv1066.c` round lv1273, run
/// 50884900474, `testdata/lv1273v6-windows.txt` and
/// `lv1273-windows.txt`). Version 6 centres it under its icon rectangle,
/// a pixel narrower than it, so with its 2 of room the view starts 2 left
/// of the items, and with no bar across the origin goes there: "Vicon
/// L32 t0" bounds 1 0 76 54, icon 2 0 76 36, label 1 37 76 54 (the label
/// a pixel left of the icon, as the client sees it: `v6_label_left`).
/// Without images (43 of 42, three columns and a bar across) nothing
/// moves: "Vicon t0" 0 0 43 22, 0 0 42 4, 0 5 43 22. Version 5's "Vicon
/// L32 t0": label 0 38 75 55 under 13 0 61 36.
#[test]
fn an_empty_large_icon_label_is_the_spacing_wide_as_on_windows() {
    for v6 in [true, false] {
        let (ctx, mut program, _) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        let bench = Bench { ctx: &ctx, v6 };
        let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
        let parts = |program: &mut Program, lv: u32| (0..3).map(|part| <[i32; 4]>::from(lv_rect(&ctx, program, lv, 0, part))).collect::<Vec<_>>();
        let origin = |program: &mut Program, lv: u32| {
            listview_proc(&ctx, program, lv, 0x1029, 0, 0x7_0000);
            (program.read_u32(0x7_0000).unwrap() as i32, program.read_u32(0x7_0004).unwrap() as i32)
        };
        let lv = bench.start(program, "Vicon");
        bench.step(program, lv, "L32", fonts);
        super::list_sort::set_item_text(&ctx, program, lv, 0, 0, Some(""));
        if v6 {
            assert_eq!(parts(program, lv), [[1, 0, 76, 54], [2, 0, 76, 36], [1, 37, 76, 54]]);
            assert_eq!(origin(program, lv), (-2, 0));
        } else {
            assert_eq!(parts(program, lv), [[0, 0, 75, 55], [13, 0, 61, 36], [0, 38, 75, 55]]);
        }
        let lv = bench.start(program, "Vicon");
        super::list_sort::set_item_text(&ctx, program, lv, 0, 0, Some(""));
        if v6 {
            assert_eq!(parts(program, lv), [[0, 0, 43, 22], [0, 0, 42, 4], [0, 5, 43, 22]]);
            assert_eq!(origin(program, lv), (0, 0));
        } else {
            assert_eq!(parts(program, lv), [[0, 0, 43, 23], [13, 0, 29, 4], [0, 6, 43, 23]]);
        }
    }
}

/// #1309: WM_SETTINGCHANGE that brings a new icon spacing breaks the
/// large icons' labels again in the room it leaves, in both versions
/// (Windows Server 2025, `lv1066.c` round lv1201, run 50833985995,
/// "Vicon L32 G3 T G0 T": in a spacing of 32 "Item 0" is two lines, 2 37
/// 30 69 in version 6, 2 38 30 70 in version 5, its widest line "Item"
/// and 4; back in 75 one line again, 18 37 55 54).
#[test]
fn a_new_icon_spacing_breaks_the_labels_again_as_on_windows() {
    for v6 in [true, false] {
        let (ctx, mut program, _) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        let bench = Bench { ctx: &ctx, v6 };
        let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
        let lv = bench.start(program, "Vicon");
        bench.step(program, lv, "L32", fonts);
        let line = lv_rect(&ctx, program, lv, 0, 2);
        for step in ["G3", "T"] {
            bench.step(program, lv, step, fonts);
        }
        let label = lv_rect(&ctx, program, lv, 0, 2);
        // (Two lines in the room of 32, narrower than it; the width is the
        // font's and the blank's after "Item", #1399.)
        assert_eq!((label.1, label.3), if v6 { (37, 69) } else { (38, 70) });
        assert!(label.2 - label.0 < 32 && label.0 >= 0 && label.2 <= 32, "{label:?}");
        for step in ["G0", "T"] {
            bench.step(program, lv, step, fonts);
        }
        assert_eq!(lv_rect(&ctx, program, lv, 0, 2), line);
    }
}
