//! Where LVM_HITTEST and LVM_SUBITEMHITTEST find a list view's (LVS_LIST)
//! labels, replayed from Windows (#1277).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_icons::{image_list_of, lv_rect, sized_list};
use super::list_items::font_handle;
use super::list_report_labels::text_width;
use super::list_sort::insert_item;
use super::*;

/// LVM_HITTEST and LVM_SUBITEMHITTEST at (x, y), iItem and iSubItem
/// preset to 85, as lv1066.c prints them: "item/flags item.sub/flags".
fn answer(ctx: &ApiContext, program: &mut Program, lv: u32, x: i32, y: i32) -> String {
    let mut ask = |msg: u32| {
        for (offset, value) in [(0, x as u32), (4, y as u32), (8, 0), (12, 85), (16, 85)] {
            program.write_u32(0x7_1000 + offset, value).unwrap();
        }
        let item = listview_proc(ctx, program, lv, msg, 0, 0x7_1000) as i32;
        (item, program.read_u32(0x7_100C).unwrap() as i32, program.read_u32(0x7_1010).unwrap() as i32, program.read_u32(0x7_1008).unwrap())
    };
    let (item, _, _, flags) = ask(0x1012);
    let (_, sub_item, sub, sub_flags) = ask(0x1039);
    format!("{item}/{flags:x} {sub_item}.{sub}/{sub_flags:x}")
}

/// lv1066.c's `lv1277` list of case `case`: 300 x 200, LVS_LIST, the
/// six texts, Segoe UI 9 or the list's own font, small images of 16, a
/// state list of 16 (state image 1), the Explorer theme, the column set
/// to 60.
fn make(ctx: &ApiContext, program: &mut Program, case: &str, texts: &[String]) -> u32 {
    let lv = sized_list(ctx, program, LVS_LIST | 0x40, 300, 200);
    if case.contains("Explorer") {
        ctx.shared.borrow_mut().uxtheme.window_names.insert(lv, (Some("Explorer".into()), None));
    }
    if case.starts_with("Segoe UI 9") {
        listview_proc(ctx, program, lv, user::WM_SETFONT, font_handle(ctx, "Segoe UI", -12), 1);
    }
    let (small, state) = (case.contains("small"), case.contains("state"));
    if small {
        listview_proc(ctx, program, lv, 0x1003, 1, image_list_of(ctx, 0x00AC_0010, 16));
    }
    if state {
        listview_proc(ctx, program, lv, 0x1003, 2, image_list_of(ctx, 0x00AC_1010, 16));
    }
    for (index, text) in texts.iter().enumerate() {
        insert_item(ctx, program, lv, Some(text), index as u32, 0, if state { 0x1000 } else { 0 });
    }
    with_list(ctx, lv, |list| list.items.kept.iter_mut().enumerate().for_each(|(i, item)| item.image = i as i32 % 3));
    if case.ends_with("column 60") {
        listview_proc(ctx, program, lv, 0x101E, 0, 60);
    }
    lv
}

/// The four numbers after `key` in `line`.
fn four(line: &str, key: &str) -> [i32; 4] {
    let mut numbers = line.split(key).nth(1).unwrap().split(' ').map(|n| n.parse().unwrap());
    [(); 4].map(|_| numbers.next().unwrap())
}

/// Runs "x0..x1:answer" as (x0, x1, answer).
fn runs_of(line: &str) -> Vec<(i32, i32, String)> {
    let mut runs: Vec<(i32, i32, String)> = Vec::new();
    for part in line.trim().split(' ').collect::<Vec<_>>().chunks(2) {
        let (span, hit) = part[0].split_once(':').unwrap();
        let (from, to) = span.split_once("..").unwrap();
        runs.push((from.parse().unwrap(), to.parse().unwrap(), format!("{hit} {}", part[1])));
    }
    runs
}

/// Adjacent runs of the same answer as one.
fn merged(runs: Vec<(i32, i32, String)>) -> Vec<(i32, i32, String)> {
    let mut out: Vec<(i32, i32, String)> = Vec::new();
    for run in runs.into_iter().filter(|r| r.0 <= r.1) {
        match out.last_mut() {
            Some(last) if last.2 == run.2 && last.1 + 1 == run.0 => last.1 = run.1,
            _ => out.push(run),
        }
    }
    out
}

/// #1277: a list view's label is hit as far as its text and 4 (an empty
/// text's as if 39 wide), to its cell's end at most, version 6's with
/// the Explorer theme to its cell's end, and past it in the cell
/// LVM_HITTEST finds the item with LVHT_NOWHERE; replayed pixel by pixel across
/// every item from Windows Server 2025 (Server 2022 the same;
/// `scripts/windows-oracle/lv1066.c` round lv1277, run 50896363663,
/// `testdata/lv1277-windows.txt` and `lv1277v6-windows.txt`): six texts
/// in Segoe UI 9 and the list's own font, with and without small and
/// state images, under the Explorer theme, the column as made and of
/// 60. Windows' Segoe UI is OTW's Selawik, of other widths: where
/// Windows' label ends short of its cell, OTW's is to end as much
/// further as OTW's text is wider (LVM_GETSTRINGWIDTH; an empty text's
/// the same), and what Windows finds at and past its cell's end OTW is
/// to find as far past its own; the item's rectangles the same way.
#[test]
fn list_labels_are_hit_as_on_windows() {
    let mut wrong = Vec::new();
    let mut checked = 0;
    for (oracle, v6) in [(include_str!("../../testdata/lv1277-windows.txt"), false), (include_str!("../../testdata/lv1277v6-windows.txt"), true)] {
        // (The cases and their items' texts, as printed.)
        let mut cases: Vec<(&str, Vec<(String, &str, &str)>)> = Vec::new();
        let mut lines = oracle.lines().peekable();
        while let Some(line) = lines.next() {
            if let Some(rest) = line.strip_prefix("lv1277 ") {
                cases.push((rest, Vec::new()));
            } else if let Some(rest) = line.strip_prefix("  item ") {
                let text = rest.split('"').nth(1).unwrap().to_string();
                let hits = lines.next().unwrap();
                cases.last_mut().unwrap().1.push((text, line, hits));
            }
        }
        assert_eq!(cases.len(), 24, "version 6 {v6}: cases");
        let (ctx, mut program, first) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
        let mut lv = 0;
        for (case, items) in &cases {
            let (name, column) = case.split_once(": column ").unwrap();
            if lv != 0 {
                ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = false;
            }
            let texts: Vec<String> = items.iter().map(|i| i.0.clone()).collect();
            lv = make(&ctx, program, name, &texts);
            let column: i32 = column.parse().unwrap();
            let ours_column = listview_proc(&ctx, program, lv, 0x101D, 0, 0) as i32;
            if name.ends_with("column 60") && ours_column != column {
                wrong.push(format!("version 6 {v6}, {name}: column {ours_column} for {column}"));
            }
            for (index, (text, line, hits)) in items.iter().enumerate() {
                let what = format!("version 6 {v6}, {name}, item {index} {text:?}");
                // (After the text, which may say "label" itself.)
                let numbers = line.rsplit("\": string ").next().unwrap();
                let theirs_string: i32 = numbers.split(' ').next().unwrap().parse().unwrap();
                let shift = text_width(&ctx, lv, text) - theirs_string;
                let theirs: Vec<[i32; 4]> = [" bounds ", " icon ", " label ", " select "].iter().map(|key| four(numbers, key)).collect();
                let ours: Vec<[i32; 4]> = (0..4).map(|code| {
                    let r = lv_rect(&ctx, program, lv, index as u32, code);
                    [r.0, r.1, r.2, r.3]
                }).collect();
                let (theirs_right, ours_right) = (theirs[0][2], ours[0][2]);
                // (A value at or past the cell's end is as far past OTW's.)
                let at = |v: i32| if v >= theirs_right { v - theirs_right + ours_right } else { v };
                for (k, part) in ["bounds", "icon", "label", "select"].iter().enumerate() {
                    let want = [at(theirs[k][0]), theirs[k][1], at(theirs[k][2]), theirs[k][3]];
                    if ours[k] != want {
                        wrong.push(format!("{what}: {part} {:?} for {want:?} (Windows' {:?})", ours[k], theirs[k]));
                    }
                }
                // Windows' runs, OTW's label end as much further as its
                // text is wider when Windows' ends short of the cell.
                let mut want = Vec::new();
                let mut moved: Option<i32> = None;
                for (from, to, hit) in runs_of(hits) {
                    let label = hit.split(' ').next().unwrap().ends_with("/4") && from >= theirs[0][0];
                    let from = moved.take().unwrap_or(if from >= theirs_right - 1 { from - theirs_right + ours_right } else { from });
                    let to = if to >= theirs_right - 1 {
                        to - theirs_right + ours_right
                    } else if label {
                        let end = (to + shift).min(ours_right - 1);
                        moved = Some(end + 1);
                        end
                    } else {
                        to
                    };
                    want.push((from, to, hit));
                }
                let want = merged(want);
                let y = (ours[0][1] + ours[0][3]) / 2;
                let got = merged((ours[0][0] - 3..=ours_right + 3).map(|x| (x, x, answer(&ctx, program, lv, x, y))).collect());
                checked += (ours_right + 7 - ours[0][0]) as usize;
                if got != want {
                    wrong.push(format!("{what}: hits {got:?} for {want:?} (OTW's text {shift} wider)"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong of {checked} points:\n{}", wrong.len(), wrong.join("\n"));
}
