//! When a list view (LVS_LIST) measures its column, replayed from Windows
//! (#1285).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_focus_rect::apply;
use super::list_icon_line::Bench;
use super::list_items::font_handle;
use super::list_sort::{insert_item, set_item_text};
use super::*;

/// lv1066.c's long labels: `i1`'s and `i2`'s, then t4's.
const LONG: &str = "A much longer label than its column";
const T4: &str = "A longer label of item 0";

/// One of lv1299's `i` steps (`step1125` in lv1066.c) on OTW's list: i0
/// inserts "Iz" at the end, i1 `LONG` at the end, i2 at index 0; i3
/// deletes item 0, i4 the last item, i5 all; i6 LVM_SETITEMW of item 0's
/// text to `T4`; i7 LVM_SETITEMTEXTW of the last item's to "Iz", i14 of
/// item 0's; i8 LVM_REDRAWITEMS, i9 LVM_UPDATE; i10 the window 180 x
/// 120; i11 LVM_SETCOLUMNWIDTH 0, 60, i12 LVSCW_AUTOSIZE, i13
/// LVSCW_AUTOSIZE_USEHEADER. What it answers.
fn step(ctx: &ApiContext, program: &mut Program, lv: u32, n: u32) -> u32 {
    let count = listview_proc(ctx, program, lv, 0x1004, 0, 0);
    match n {
        0 => insert_item(ctx, program, lv, Some("Iz"), count, 0, 0),
        1 => insert_item(ctx, program, lv, Some(LONG), count, 0, 0),
        2 => insert_item(ctx, program, lv, Some(LONG), 0, 0, 0),
        3 => listview_proc(ctx, program, lv, 0x1008, 0, 0),
        4 => listview_proc(ctx, program, lv, 0x1008, count - 1, 0),
        5 => listview_proc(ctx, program, lv, 0x1009, 0, 0),
        6 => {
            use crate::win32::nt6::testing::wide;
            program.write_bytes(0x6_D000, &wide(T4)).unwrap();
            let view = crate::win32::x64::View::new(program, &crate::win32::x64::LVITEM, 0x5_2100);
            for (field, value) in [(0, LVIF_TEXT), (1, 0), (2, 0), (5, 0x6_D000)] {
                view.set(program, field, value);
            }
            listview_proc(ctx, program, lv, 0x104C, 0, 0x5_2100)
        }
        7 => set_item_text(ctx, program, lv, count - 1, 0, Some("Iz")),
        14 => set_item_text(ctx, program, lv, 0, 0, Some("Iz")),
        8 => listview_proc(ctx, program, lv, 0x1015, 0, count - 1),
        9 => listview_proc(ctx, program, lv, 0x102A, 0, 0),
        10 => {
            user::set_window_pos(ctx, program, lv, 0, 0, 0, 180, 120, 0x0002 | 0x0004);
            0
        }
        11 => listview_proc(ctx, program, lv, 0x101E, 0, 60),
        12 => listview_proc(ctx, program, lv, 0x101E, 0, 0xFFFF),
        13 => listview_proc(ctx, program, lv, 0x101E, 0, 0xFFFE),
        other => panic!("i{other}"),
    }
}

/// A list view's column in Windows (`theirs`) as OTW's fonts make it:
/// the column as made (96, LVM_SETCOLUMNWIDTH's 60, sixteen of Arial's
/// characters, each with small images of 16 or 32) as it is, a measured
/// one as the room before the label (none, small images of 16 or 32,
/// state images of 16, version 6's with 3) and the label it was measured
/// from (`LONG` in Segoe UI 9, 193 there, or in Arial -20, 307; `T4`,
/// 123; "Item N", 39) in OTW's width of that text and 12.
/// (Arial's sixteen characters and images of 16, 160 in version 6 and
/// 192 in version 5, are `arial` here: OTW's Arial is another font.)
fn ours_for(theirs: i32, widths: &[(i32, i32)], arial: i32) -> Option<i32> {
    if [60, 96, 112, 128].contains(&theirs) {
        return Some(theirs);
    }
    if [160, 192].contains(&theirs) {
        return Some(arial);
    }
    widths.iter().find_map(|&(windows, otw)| [0, 16, 19, 32].into_iter().find(|room| theirs == room + windows + 12).map(|room| room + otw + 12))
}

/// #1285: a list view of 30 items "Item N" (150 x 120) in each of
/// lv1299's runs (`scripts/windows-oracle/lv1066.c` rounds lv1299 and
/// lv1299 b, runs 50993638563 and 50994033655, Windows Server 2025,
/// `testdata/lv1299*-windows.txt`), in both versions: after each step
/// LVM_GETCOLUMNWIDTH and item 0's bounds' width are Windows' column (in
/// OTW's text widths, `ours_for`), and LVM_INSERTITEM and
/// LVM_SETCOLUMNWIDTH answer as Windows does. The column widens to a
/// label inserted, never to one set; WM_SETFONT, the theme, settings,
/// redraws and a resize leave it; LVM_DELETEALLITEMS undoes a measured
/// one; small images given and changes of view measure it as
/// `grow_list_column`, `note_view` and LVM_SETIMAGELIST say.
#[test]
fn a_list_views_column_widens_to_labels_inserted_not_set_as_on_windows() {
    let mut wrong = Vec::new();
    let mut checked = 0;
    for (oracle, v6) in [
        (include_str!("../../testdata/lv1299-windows.txt"), false),
        (include_str!("../../testdata/lv1299v6-windows.txt"), true),
        (include_str!("../../testdata/lv1299b-windows.txt"), false),
        (include_str!("../../testdata/lv1299bv6-windows.txt"), true),
    ] {
        let (ctx, mut program, first) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
        let bench = Bench { ctx: &ctx, v6 };
        let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
        let tahoma = font_handle(&ctx, "Tahoma", -11);
        let (mut lv, mut run, mut done, mut long) = (0, "", None, None);
        for line in oracle.lines() {
            if let Some(name) = line.strip_prefix("lv1125: ") {
                if lv != 0 {
                    ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = false;
                }
                run = name;
                lv = bench.start(program, run);
                long = None;
                continue;
            }
            let Some(rest) = line.strip_prefix("  ").filter(|_| lv != 0) else { continue };
            let at = |what: String| format!("version 6 {v6}, {run}: {what}");
            // ("i1 inserts at 30", "i11 answers 1": the step's answer,
            // printed before its line.)
            if let Some((name, theirs)) = rest.split_once(" inserts at ").or_else(|| rest.split_once(" answers ")) {
                let n = name[1..].parse().unwrap();
                if matches!(n, 1 | 2) {
                    long = Some(ListFont::of(&ctx, lv).line_width(&LONG.encode_utf16().collect::<Vec<_>>()));
                }
                let answer = step(&ctx, program, lv, n);
                done = Some(name);
                if theirs.parse::<u32>() != Ok(answer) {
                    wrong.push(at(format!("{name} answered {answer} for {theirs}")));
                }
                continue;
            }
            let Some((name, state)) = rest.split_once(": ") else { continue };
            if !["list ", "small ", "icon ", "report "].iter().any(|v| state.starts_with(v)) {
                continue;
            }
            // (The first step, the view the list was made in, sets that
            // view again, as lv1066.c's does.)
            if done.take() != Some(name) {
                match name.strip_prefix('i') {
                    Some(n) => drop(step(&ctx, program, lv, n.parse().unwrap())),
                    None => apply(&bench, program, lv, name, fonts, tahoma),
                }
            }
            if !state.starts_with("list ") {
                continue;
            }
            let theirs: i32 = state.split(" column ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
            // (Version 6's report view by LVM_SETVIEW keeps the list's
            // style: no column there.)
            if theirs == 0 {
                continue;
            }
            let font = ListFont::of(&ctx, lv);
            let item = (0..30).map(|i| font.line_width(&format!("Item {i}").encode_utf16().collect::<Vec<_>>())).max().unwrap();
            // (`LONG` as wide as in the font it was inserted in.)
            let long = long.unwrap_or_else(|| font.line_width(&LONG.encode_utf16().collect::<Vec<_>>()));
            let widths = [(193, long), (307, long), (123, font.line_width(&T4.encode_utf16().collect::<Vec<_>>())), (39, item)];
            let arial = font.column_base(v6).map_or(0, |base| 16 + base);
            let Some(want) = ours_for(theirs, &widths, arial) else { panic!("{}", at(format!("{name}: a column of {theirs}"))) };
            let column = listview_proc(&ctx, program, lv, 0x101D, 0, 0) as i32;
            let bounds = item_rects(&ctx, program, lv, 0).map(|rects| rects.bounds.right - rects.bounds.left);
            let count = listview_proc(&ctx, program, lv, 0x1004, 0, 0);
            if column != want || (count > 0 && bounds != Some(want)) {
                wrong.push(at(format!("{name}: column {column}, item 0 {bounds:?} wide, for Windows' {theirs} ({want} here)")));
            }
            checked += 1;
        }
    }
    assert!(wrong.is_empty(), "{} of {checked} wrong:\n{}", wrong.len(), wrong.join("\n"));
    assert_eq!(checked, 667);
}

/// #1285: a label set by LVM_SETITEMTEXT leaves a list view's column as
/// it is, one inserted widens it, LVM_DELETEALLITEMS takes it back to 96,
/// and LVM_SETCOLUMNWIDTH's stays over an insert (lv1299, both versions:
/// "Vlist t4" 96, "Vlist t4 i1" 205, "Vlist i1 i5 i0" 96, "Vlist i11 i1"
/// 60, for a label 193 wide on Windows).
#[test]
fn a_list_views_column_keeps_its_width_when_a_label_is_set() {
    for v6 in [false, true] {
        let (ctx, mut program, first) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
        let lv = Bench { ctx: &ctx, v6 }.start(program, "Vlist");
        let column = |program: &mut Program| listview_proc(&ctx, program, lv, 0x101D, 0, 0) as i32;
        assert_eq!(column(program), 96);
        set_item_text(&ctx, program, lv, 0, 0, Some(T4));
        assert_eq!(column(program), 96, "version 6 {v6}: a label set");
        let long = ListFont::of(&ctx, lv).line_width(&LONG.encode_utf16().collect::<Vec<_>>());
        step(&ctx, program, lv, 1);
        assert_eq!(column(program), long + 12, "version 6 {v6}: a label inserted");
        step(&ctx, program, lv, 4);
        assert_eq!(column(program), long + 12, "version 6 {v6}: that item deleted");
        step(&ctx, program, lv, 5);
        step(&ctx, program, lv, 0);
        assert_eq!(column(program), 96, "version 6 {v6}: all deleted, one inserted");
        step(&ctx, program, lv, 11);
        step(&ctx, program, lv, 1);
        assert_eq!(column(program), 60, "version 6 {v6}: a column set");
    }
}
