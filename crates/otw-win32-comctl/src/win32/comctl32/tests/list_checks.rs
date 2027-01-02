//! A list view's check boxes by click and by Space, replayed from
//! Windows (#1237).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_icon_line::{hit_at, Bench};
use super::list_columns::list_pixel;
use super::list_icons::lv_rect;
use super::list_report_labels::{text_width, WINDOWS_ITEM_0};
use super::*;

const NM_RELEASEDCAPTURE_CODE: i32 = -16;
const NM_CLICK_CODE: i32 = -2;
const NM_DBLCLK_CODE: i32 = -3;
const LVN_ITEMCHANGING_CODE: i32 = -100;
const LVN_ITEMCHANGED_CODE: i32 = -101;
const LVN_ITEMACTIVATE_CODE: i32 = -114;
const LVN_KEYDOWN_CODE: i32 = -155;
const CODE_189: i32 = -189;

/// A notification compared: its code, item (LVN_KEYDOWN: the key) and
/// for LVN_ITEMCHANGING and LVN_ITEMCHANGED uNewState and uOldState.
type Told = (i32, i32, u32, u32);

/// Where on item 0's bounds LVM_HITTEST finds `flags` (a state image 8,
/// an image 2, a label 4): the middle of the widest run of it on a row,
/// as lv1066.c's `part_of1237` clicks. Each part is a rectangle, so its
/// middle row (icon, label or bounds) finds the run at once instead of
/// scanning every row of the bounds on every click.
fn part_of(ctx: &ApiContext, program: &mut Program, lv: u32, flags: u32) -> Option<(i32, i32)> {
    let b = lv_rect(ctx, program, lv, 0, 0);
    let icon = lv_rect(ctx, program, lv, 0, 1);
    let label = lv_rect(ctx, program, lv, 0, 2);
    let row_run = |program: &mut Program, y: i32| {
        let mut best = (0, None);
        let mut from = None;
        for x in (b.0 - 20).max(0)..=b.2 + 5 {
            let on = hit_at(ctx, program, lv, x, y) == (0, flags);
            match (on, from) {
                (true, None) => from = Some(x),
                (false, Some(start)) => {
                    if x - start > best.0 {
                        best = (x - start, Some(((start + x - 1) / 2, y)));
                    }
                    from = None;
                }
                _ => {}
            }
        }
        best
    };
    let sample_rows: &[i32] = match flags {
        4 => &[(label.1 + label.3) / 2, label.1 + 2],
        2 => &[(icon.1 + icon.3) / 2, b.1 + 2],
        _ => &[(icon.1 + icon.3) / 2, (b.1 + b.3) / 2, (label.1 - 1).max(b.1), b.1 + 4],
    };
    for &y in sample_rows {
        if (b.1..b.3).contains(&y) {
            if let (_, Some(at)) = row_run(program, y) {
                return Some(at);
            }
        }
    }
    let mut best = (0, None);
    for y in b.1..b.3 {
        let got = row_run(program, y);
        if got.0 > best.0 {
            best = got;
        }
    }
    best.1
}

/// Windows' line of a notification, if it is one compared:
/// NM_RELEASEDCAPTURE, NM_CLICK, NM_DBLCLK, LVN_ITEMACTIVATE, LVN_KEYDOWN,
/// LVN_ITEMCHANGING and LVN_ITEMCHANGED (#1243: all of them, the
/// selection's too). Not NM_SETFOCUS, nor the codes the probe does not
/// know (-163). Version 6's -189 is one (#1525).
fn told_of(line: &str) -> Option<Told> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let hex = |at: usize| u32::from_str_radix(words[at], 16).unwrap();
    Some(match words[0] {
        "NM_RELEASEDCAPTURE" => (NM_RELEASEDCAPTURE_CODE, 0, 0, 0),
        "NM_CLICK" => (NM_CLICK_CODE, words[2].parse().unwrap(), 0, 0),
        "NM_DBLCLK" => (NM_DBLCLK_CODE, words[2].parse().unwrap(), 0, 0),
        "LVN_ITEMACTIVATE" => (LVN_ITEMACTIVATE_CODE, words[2].parse().unwrap(), 0, 0),
        "LVN_KEYDOWN" => (LVN_KEYDOWN_CODE, i32::from_str_radix(words[1], 16).unwrap(), 0, 0),
        // Version 6's code -189, which this round's lines name only by
        // its code: after a click on a state image, its DWORD 1 (#1525).
        "(code" if words.get(1) == Some(&"-189)") => (CODE_189, 1, 0, 0),
        "LVN_ITEMCHANGING" => (LVN_ITEMCHANGING_CODE, words[2].parse().unwrap(), hex(6), hex(8)),
        "LVN_ITEMCHANGED" => (LVN_ITEMCHANGED_CODE, words[2].parse().unwrap(), hex(6), hex(8)),
        _ => return None,
    })
}

/// What OTW's list told its parent, kept as `told_of` keeps Windows'.
fn told_by_otw(program: &mut Program) -> Vec<Told> {
    let seen = core::mem::take(&mut program.seen);
    seen.into_iter()
        .filter_map(|s| {
            let states = |s: &Seen| {
                let text = s.3.clone().unwrap_or_default();
                let (new, old) = text.split_once(' ').unwrap_or(("0", "0"));
                (u32::from_str_radix(new, 16).unwrap(), u32::from_str_radix(old, 16).unwrap())
            };
            Some(match s.0 {
                NM_RELEASEDCAPTURE_CODE => (s.0, 0, 0, 0),
                NM_CLICK_CODE | NM_DBLCLK_CODE | LVN_ITEMACTIVATE_CODE | LVN_KEYDOWN_CODE | CODE_189 => (s.0, s.1, 0, 0),
                LVN_ITEMCHANGING_CODE | LVN_ITEMCHANGED_CODE => {
                    let (new, old) = states(&s);
                    (s.0, s.1, new, old)
                }
                _ => return None,
            })
        })
        .collect()
}

/// lv1066.c's Z1 parent: it refuses an LVN_ITEMCHANGING of the state
/// image index.
fn refuses_a_box(_: i32, new: u32, old: u32) -> bool {
    (new ^ old) & 0xF000 != 0
}

/// Items 0 to 2 as lv1066.c's "items:" line has them: the state image
/// index, "s" selected, "f" focused.
fn items_line(ctx: &ApiContext, program: &mut Program, lv: u32) -> String {
    (0..3)
        .map(|i| {
            let state = listview_proc(ctx, program, lv, 0x102C, i, 0xF003);
            format!("{i}:{}{}{}", state >> 12, if state & 2 != 0 { "s" } else { "" }, if state & 1 != 0 { "f" } else { "" })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// #1237: a click on an item's state image, a double click and Space,
/// replayed from Windows Server 2025 (Server 2022 the same to the byte;
/// `scripts/windows-oracle/lv1066.c` round lv1237, run 50849381202,
/// `testdata/lv1237-windows.txt` and `lv1237v6-windows.txt`). Each click
/// is made where OTW's LVM_HITTEST finds the part Windows' found under
/// Windows' click (its state image, image or label), in each view, with
/// check boxes and with a state list of the program's; then the
/// notifications (NM_RELEASEDCAPTURE, NM_CLICK, NM_DBLCLK,
/// LVN_ITEMACTIVATE, LVN_KEYDOWN, every LVN_ITEMCHANGING and
/// LVN_ITEMCHANGED, #1243) are compared in order, and items 0 to 2's
/// state image index, selection and focus after every step. After Z1 the
/// parent refuses an LVN_ITEMCHANGING of the state image index
/// (`refuses_a_box`). Version 6's undocumented code -189 after a click on
/// a check box is compared (#1525); NM_SETFOCUS and -163 are left out, as are clicks
/// Windows made on no item. Round lv1237b (run
/// 50851880483, `testdata/lv1237b-windows.txt` and
/// `lv1237bv6-windows.txt`): where LVM_HITTEST finds item 0's state image
/// and image on each row of its bounds, from its icon rectangle's top
/// left (version 6's large icons with a state list laid out otherwise,
/// #1245).
#[test]
fn a_click_on_a_state_image_and_space_toggle_check_boxes_as_on_windows() {
    let mut wrong = Vec::new();
    let mut counts = Vec::new();
    let oracles = [
        (include_str!("../../testdata/lv1237-windows.txt"), false),
        (include_str!("../../testdata/lv1237v6-windows.txt"), true),
        (include_str!("../../testdata/lv1237b-windows.txt"), false),
        (include_str!("../../testdata/lv1237bv6-windows.txt"), true),
    ];
    for (oracle, v6) in oracles {
        let (ctx, mut program, _) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        let bench = Bench { ctx: &ctx, v6 };
        let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
        let (mut lv, mut name) = (0, "");
        // The click or key being replayed: its step, Windows' and OTW's
        // notifications; whether it was made.
        let mut pending: Option<(String, Vec<Told>, Vec<Told>)> = None;
        let (mut clicks, mut keys, mut lines, mut rows) = (0, 0, 0, 0);
        // Windows' icon rectangle of item 0 at a g step.
        let mut grid: Option<[i32; 4]> = None;
        for line in oracle.lines() {
            if let Some(run) = line.strip_prefix("lv1125: ") {
                (name, lv) = (run, bench.start(program, run));
                program.refuse_changing = None;
                program.seen.clear();
                continue;
            }
            if lv == 0 {
                continue;
            }
            if let Some(g) = line.strip_prefix("  g: bounds ") {
                let n: Vec<i32> = g.split(' ').filter_map(|n| n.parse().ok()).collect();
                grid = Some([n[4], n[5], n[6], n[7]]);
                continue;
            }
            if let (Some(theirs), Some(along)) = (grid, line.strip_prefix("  hits at y ")) {
                // A row of the g step's: where Windows hits item 0's
                // state image and image, each run's first and last
                // pixel, from the icon rectangle's top left.
                rows += 1;
                let ours = lv_rect(&ctx, program, lv, 0, 1);
                let (y, list) = along.split_once(": ").unwrap();
                let y: i32 = y.parse().unwrap();
                let points: Vec<(i32, i32, u32)> = list
                    .split(' ')
                    .map(|p| {
                        let (x, what) = p.split_once(':').unwrap();
                        let (item, flags) = what.split_once('/').unwrap();
                        (x.parse().unwrap(), item.parse().unwrap(), u32::from_str_radix(flags, 16).unwrap())
                    })
                    .collect();
                for (i, &(x, item, flags)) in points.iter().enumerate() {
                    if item != 0 || !matches!(flags, 2 | 8) || x < 0 {
                        continue;
                    }
                    let end = points.get(i + 1).map_or(x, |next| next.0 - 1);
                    for at in [x, end] {
                        let got = hit_at(&ctx, program, lv, at - theirs[0] + ours.0, y - theirs[1] + ours.1);
                        if got != (0, flags) {
                            wrong.push(format!("version 6 {v6}, {name}: the hit at {},{} from the icon found {got:?} for {flags:x}", at - theirs[0], y - theirs[1]));
                        }
                    }
                }
                continue;
            }
            grid = None;
            if let Some(told) = line.strip_prefix("    ") {
                if let (Some((_, theirs, _)), Some(told)) = (pending.as_mut(), told_of(told)) {
                    theirs.push(told);
                }
                continue;
            }
            let Some(rest) = line.strip_prefix("  ") else { continue };
            if rest.starts_with("system") || rest.starts_with("hits ") {
                continue;
            }
            if let Some(items) = rest.strip_prefix("items: ") {
                let theirs = items.split(" boxes").next().unwrap();
                let ours = items_line(&ctx, program, lv);
                if ours != theirs {
                    wrong.push(format!("version 6 {v6}, {name}: items {ours} for {theirs}"));
                }
                lines += 1;
                continue;
            }
            let (step, what) = rest.split_once(": ").unwrap();
            let click = step.starts_with('B') || step.starts_with('D');
            if click && what.starts_with("at ") {
                // "at x,y hit item/flags": the same part clicked in OTW.
                let (item, flags) = what.rsplit_once(' ').unwrap().1.split_once('/').unwrap();
                let (item, flags): (i32, u32) = (item.parse().unwrap(), u32::from_str_radix(flags, 16).unwrap());
                let at = if item == 0 { part_of(&ctx, program, lv, flags) } else { None };
                let Some((x, y)) = at else {
                    if item == 0 {
                        wrong.push(format!("version 6 {v6}, {name}: {step}: no part {flags:x} in OTW"));
                    }
                    pending = None;
                    continue;
                };
                program.seen.clear();
                let point = (x as u32 & 0xFFFF) | (y as u32) << 16;
                listview_proc(&ctx, program, lv, 0x0201, 1, point);
                listview_proc(&ctx, program, lv, 0x0202, 0, point);
                if step.starts_with('D') {
                    listview_proc(&ctx, program, lv, 0x0203, 1, point);
                    listview_proc(&ctx, program, lv, 0x0202, 0, point);
                }
                // (The double-click time the probe waits out after each:
                // the list's timer of a click on a selected label, #2398.)
                listview_proc(&ctx, program, lv, 0x0113, super::super::listview_header::EDIT_TIMER, 0);
                pending = Some((step.to_string(), Vec::new(), told_by_otw(program)));
                clicks += 1;
                continue;
            }
            if click && what == "no such part" {
                pending = None;
                continue;
            }
            if step.starts_with('W') && what.contains("Space") {
                // Space (Ctrl+Space), the list having the keyboard focus.
                user::set_focus(&ctx, program, lv);
                program.seen.clear();
                let ctrl = step == "Wc";
                if ctrl {
                    ctx.shared.borrow_mut().gui.keys[0x11] = 0x80;
                    listview_proc(&ctx, program, lv, 0x0100, 0x11, 0);
                }
                listview_proc(&ctx, program, lv, 0x0100, 0x20, 0);
                ctx.shared.borrow_mut().gui.keys[0x11] = 0;
                pending = Some((step.to_string(), Vec::new(), told_by_otw(program)));
                keys += 1;
                continue;
            }
            // A step's own line: the click's or key's notifications
            // compared, or the step made.
            if click || step.starts_with('W') {
                if let Some((step, theirs, ours)) = pending.take() {
                    if ours != theirs {
                        wrong.push(format!("version 6 {v6}, {name}: {step}: told {ours:?} for {theirs:?}"));
                    }
                }
                continue;
            }
            match step.split_at(1) {
                ("Z", on) => {
                    program.refuse_changing = (on == "1").then_some(refuses_a_box as fn(i32, u32, u32) -> bool);
                }
                ("g", _) => {}
                ("O", _) => fill(&ctx, program, lv, &[("Name", 100)], &[]),
                ("A", one) => {
                    for index in 0..30 {
                        super::list_selection::set_item_state(&ctx, program, lv, index, 0, 3);
                    }
                    if one == "1" {
                        super::list_selection::set_item_state(&ctx, program, lv, 1, 2, 2);
                        super::list_selection::set_item_state(&ctx, program, lv, 2, 3, 3);
                    }
                }
                // (The probe's state lists have three images: lv1066.c's
                // `images`.)
                ("X", size) if size != "0" => {
                    let size: i32 = size.parse().unwrap();
                    let image = crate::win32::icon::IconImage { width: size, height: size, pixels: vec![None; (size * size) as usize] };
                    bench.step(program, lv, step, fonts);
                    ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().get_mut(&(0x00AB_0000 + size as u32)).unwrap().images = vec![image.into(); 3];
                }
                _ => bench.step(program, lv, step, fonts),
            }
            // (The probe's line of the icon views' bar, which leaves the
            // list at its top: "Vsmall E S16 C1" bounds 2 -487 before it,
            // #1214.)
            if matches!(view_of(&ctx, lv), LVS_ICON | LVS_SMALLICON) {
                for code in [6, 1, 6] {
                    listview_proc(&ctx, program, lv, 0x0115, code, 0);
                }
            }
            program.seen.clear();
        }
        counts.push((clicks, keys, lines, rows));
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.iter().take(80).cloned().collect::<Vec<_>>().join("\n"));
    // (Clicks replayed, keys, lines of items compared, rows of hits.)
    assert_eq!(counts, [(59, 21, 256, 0), (82, 21, 256, 0), (2, 0, 62, 509), (2, 0, 62, 536)]);
}

/// "a b c d" of a line after `key`.
fn four_after(line: &str, key: &str) -> Option<[i32; 4]> {
    let rest = &line[line.find(key)? + key.len()..];
    let n: Vec<i32> = rest.split(' ').take(4).map(|n| n.parse().unwrap()).collect();
    Some([n[0], n[1], n[2], n[3]])
}

/// LVM_GETSUBITEMRECT of item 0's column 0, part `code`.
fn sub0_rect(ctx: &ApiContext, program: &mut Program, lv: u32, code: u32) -> [i32; 4] {
    for (offset, value) in [(0, code), (4, 0), (8, 0), (12, 0)] {
        program.write_u32(0x7_2000 + offset, value).unwrap();
    }
    assert_eq!(listview_proc(ctx, program, lv, 0x1038, 0, 0x7_2000), 1);
    [0, 4, 8, 12].map(|offset| program.read_u32(0x7_2000 + offset).unwrap() as i32)
}

/// lv1066.c's `parts_of1219` ink of OTW's list: the client's columns
/// from x `from` to `to` with at least 12 dark pixels (the images'
/// black, the boxes' edges) between rows `top` and `bottom`.
fn ink_runs(ctx: &ApiContext, lv: u32, (from, to): (i32, i32), (top, bottom): (i32, i32)) -> Vec<(i32, i32)> {
    let mut runs: Vec<(i32, i32)> = Vec::new();
    for x in from..=to {
        let count = (top..bottom).filter(|&y| (0..3).all(|i| list_pixel(ctx, lv, x, y) >> (8 * i) & 0xFF < 0x80)).count();
        if count >= 12 {
            match runs.last_mut() {
                Some(last) if last.1 + 1 == x => last.1 = x,
                _ => runs.push((x, x)),
            }
        }
    }
    runs
}

/// #1236: the state images and check boxes of a report view's rows,
/// replayed from Windows Server 2025 (Server 2022 the same but for the
/// ink of the theme's check boxes; `scripts/windows-oracle/lv1066.c`
/// round lv1236, run 50856691219, `testdata/lv1236-windows.txt` and
/// `lv1236v6-windows.txt`), a column of 100 at the client's left. After
/// each step, from item 0's bounds' top left: its bounds, icon
/// rectangle, label and select bounds (LVM_GETITEMRECT) and column 0's
/// LVM_GETSUBITEMRECT; what LVM_HITTEST finds across its row (each run's
/// first and last pixel of the state image and the image, the first of
/// the label and of nothing after the state images); and where the paint
/// puts ink in the row (the state list's and the small images as black
/// squares; of a check box its first column, the classic box's edge, the
/// theme's a pixel in). Nothing before the column is added. Where the
/// label's text ends (the select bounds' right, the end of the label's
/// hits) is taken from Windows' less its "Item 0" (33 wide in Segoe UI 9,
/// lv1249) and its own measure of it (OTW's Segoe UI is Selawik, #1249),
/// where it is not the column's end.
#[test]
fn state_images_and_check_boxes_in_a_report_views_rows_as_on_windows() {
    use crate::win32::{commctrl::ImageLists, icon::IconImage};
    let mut wrong = Vec::new();
    let mut counts = Vec::new();
    for (oracle, v6) in [(include_str!("../../testdata/lv1236-windows.txt"), false), (include_str!("../../testdata/lv1236v6-windows.txt"), true)] {
        let (ctx, mut program, first) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        // (The list program_list makes hidden: it is over the ones painted.)
        ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
        let bench = Bench { ctx: &ctx, v6 };
        let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
        let (mut lv, mut name, mut step) = (0, "", "");
        // Windows' item 0's bounds and label at the last step.
        let (mut theirs, mut their_label) = ([0; 4], [0; 4]);
        let (mut steps, mut hits, mut inks) = (0, 0, 0);
        for line in oracle.lines() {
            if let Some(run) = line.strip_prefix("lv1125: ") {
                // (Each run's list shown alone, to be painted.)
                if lv != 0 {
                    ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = false;
                }
                (name, lv) = (run, bench.start(program, run));
                // (The probe's items' images: the first, second, third.)
                with_list(&ctx, lv, |list| list.items.kept.iter_mut().enumerate().for_each(|(i, item)| item.image = i as i32 % 3));
                continue;
            }
            let Some(rest) = line.strip_prefix("  ") else { continue };
            if lv == 0 || rest.starts_with("system") || rest.contains(" answers ") || rest.starts_with("g: bounds") {
                continue;
            }
            // (Before the column, nothing compared: no room in the rows.)
            let bare = with_list(&ctx, lv, |list| list.columns.is_empty());
            if bare && !rest.contains(": report ") {
                continue;
            }
            let ours = lv_rect(&ctx, program, lv, 0, 0);
            // How much further OTW's text ends than Windows' (none where
            // Windows' ends at the column's end).
            let longer = |end: i32| if end >= their_label[2] { 0 } else { text_width(&ctx, lv, "Item 0") - WINDOWS_ITEM_0 };
            // Theirs and ours from the bounds' top left.
            let mut check = |what: &str, ours: i32, theirs: i32| {
                if ours != theirs {
                    wrong.push(format!("version 6 {v6}, {name}: {step}: {what} {ours} for {theirs}"));
                }
            };
            if let Some(along) = rest.strip_prefix("hits at y ") {
                let (y, list) = along.split_once(": ").unwrap();
                let y = y.parse::<i32>().unwrap() - theirs[1] + ours.1;
                let points: Vec<(i32, i32, u32)> = list
                    .split(' ')
                    .map(|p| {
                        let (x, what) = p.split_once(':').unwrap();
                        let (item, flags) = what.split_once('/').unwrap();
                        (x.parse().unwrap(), item.parse().unwrap(), u32::from_str_radix(flags, 16).unwrap())
                    })
                    .collect();
                for (i, &(x, item, flags)) in points.iter().enumerate() {
                    let after = |flags: u32| i > 0 && points[i - 1].2 == flags;
                    let end = points.get(i + 1).map_or(x, |next| next.0 - 1);
                    // (A label's run up to where nothing is hit ends
                    // where its text does.)
                    let text_end = points.get(i + 1).is_some_and(|next| next.1 == -1);
                    let ends = match flags {
                        2 | 8 => vec![x, end],
                        4 if text_end => vec![x, end + longer(end + 1)],
                        4 => vec![x, end],
                        _ => vec![x + if item == -1 && after(4) { longer(x) } else { 0 }],
                    };
                    for at in ends {
                        let got = hit_at(&ctx, program, lv, at - theirs[0] + ours.0, y);
                        let want = if item == -1 { -1 } else { 0 };
                        if got.0 != want || item == 0 && got.1 != flags {
                            wrong.push(format!("version 6 {v6}, {name}: {step}: the hit at {at} found {got:?} for {item}/{flags:x}"));
                        }
                    }
                    hits += 1;
                }
            } else if let Some(select) = rest.strip_prefix("select ") {
                let n = four_after(select, "").unwrap();
                let rect = lv_rect(&ctx, program, lv, 0, 3);
                check("select's left", rect.0 - ours.0, n[0] - theirs[0]);
                check("select's right", rect.2 - ours.0, n[2] - theirs[0] + longer(n[2]));
            } else if let Some(ink) = rest.strip_prefix("ink:") {
                let mut runs: Vec<(i32, i32)> = ink
                    .split(' ')
                    .filter(|r| !r.is_empty())
                    .map(|r| {
                        let (a, b) = r.split_once('-').unwrap();
                        (a.parse::<i32>().unwrap() - theirs[0], b.parse::<i32>().unwrap() - theirs[0])
                    })
                    .collect();
                // (Shown: the view steps' SetWindowLong of the style
                // here leaves WS_VISIBLE out.)
                ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = true;
                user::invalidate_all(&mut ctx.shared.borrow_mut().gui, lv);
                listview_proc(&ctx, program, lv, 0x000F, 0, 0);
                let mut got: Vec<(i32, i32)> = ink_runs(&ctx, lv, (ours.0.max(0), ours.2 + 4), (ours.1, ours.3)).into_iter().map(|(a, b)| (a - ours.0, b - ours.0)).collect();
                let columns = [("Name".encode_utf16().collect(), 100)];
                let layout = report_layout(&ctx, lv, &columns);
                let index = listview_proc(&ctx, program, lv, 0x102C, 0, 0xF000) >> 12;
                if let (true, Some((width, _)), true) = (layout.check_boxes, layout.state, index != 0) {
                    // The box's first column of ink; the rest of the box
                    // left out.
                    let boxed = report_check_box(layout.state_left(), ours.1, ours.3 - ours.1, width, v6);
                    let (left, right) = (boxed.left - ours.0, boxed.right - ours.0);
                    check("check box", left + i32::from(v6), runs.first().map_or(i32::MIN, |r| r.0));
                    check("check box's ink", got.first().map_or(i32::MIN, |r| r.0), left);
                    runs.retain(|r| r.0 > right);
                    got.retain(|r| r.0 >= right);
                }
                if got != runs {
                    wrong.push(format!("version 6 {v6}, {name}: {step}: ink {got:?} for {runs:?}"));
                }
                inks += 1;
            } else if let Some(sub) = rest.strip_prefix("sub0 ") {
                for (key, code) in [("bounds ", 0), ("icon ", 1), ("label ", 2)] {
                    let n = four_after(sub, key).unwrap();
                    let r = sub0_rect(&ctx, program, lv, code);
                    for (k, what) in ["left", "top", "right", "bottom"].iter().enumerate() {
                        let (o, t) = if k % 2 == 0 { (ours.0, theirs[0]) } else { (ours.1, theirs[1]) };
                        check(&format!("column 0's {key}{what}"), r[k] - o, n[k] - t);
                    }
                }
            } else {
                let (named, line) = rest.split_once(": ").unwrap();
                step = named;
                match step.split_at(1) {
                    ("g", _) => {}
                    ("O", _) => fill(&ctx, program, lv, &[("Name", 100)], &[]),
                    // (The probe's images: three black squares.)
                    ("X" | "S", size) if size != "0" => {
                        bench.step(program, lv, step, fonts);
                        let size: i32 = size.parse().unwrap();
                        let image = IconImage { width: size, height: size, pixels: vec![Some(0); (size * size) as usize] };
                        ctx.shared.borrow_mut().ext.get_mut::<ImageLists>().get_mut(&(0x00AB_0000 + size as u32)).unwrap().images = vec![image.into(); 3];
                    }
                    _ => bench.step(program, lv, step, fonts),
                }
                theirs = four_after(line, " bounds ").unwrap();
                if with_list(&ctx, lv, |list| list.columns.is_empty()) {
                    continue;
                }
                let ours = lv_rect(&ctx, program, lv, 0, 0);
                let mut check = |what: &str, ours: i32, theirs: i32| {
                    if ours != theirs {
                        wrong.push(format!("version 6 {v6}, {name}: {step}: {what} {ours} for {theirs}"));
                    }
                };
                check("bounds' width", ours.2 - ours.0, theirs[2] - theirs[0]);
                check("bounds' height", ours.3 - ours.1, theirs[3] - theirs[1]);
                let icon = four_after(line, " icon ").unwrap();
                let our_icon = lv_rect(&ctx, program, lv, 0, 1);
                check("icon's left", our_icon.0 - ours.0, icon[0] - theirs[0]);
                check("icon's right", our_icon.2 - ours.0, icon[2] - theirs[0]);
                check("icon's top", our_icon.1 - ours.1, icon[1] - theirs[1]);
                check("icon's bottom", our_icon.3 - ours.1, icon[3] - theirs[1]);
                their_label = four_after(line, " label ").unwrap();
                let label = their_label;
                let our_label = lv_rect(&ctx, program, lv, 0, 2);
                check("label's left", our_label.0 - ours.0, label[0] - theirs[0]);
                check("label's right", our_label.2 - ours.0, label[2] - theirs[0]);
                steps += 1;
            }
        }
        counts.push((steps, hits, inks));
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.iter().take(80).cloned().collect::<Vec<_>>().join("\n"));
    // (Steps; parts of item 0 hit; rows of ink compared.)
    assert_eq!(counts, [(80, 828, 80), (80, 657, 80)]);
}

/// The state image index a click on a check box or Space gives: the
/// next of the state list's, the first past its last, 1 after none
/// (#1237: 1, 2, 1 with check boxes; 1, 2, 3, 1 with a program's list of
/// three; 0 then 1).
#[test]
fn a_check_box_goes_to_the_next_state_image_and_round() {
    assert_eq!([next_check(0, 2), next_check(1, 2), next_check(2, 2)], [1, 2, 1]);
    assert_eq!([next_check(1, 3), next_check(2, 3), next_check(3, 3)], [2, 3, 1]);
    assert_eq!(next_check(5, 2), 1);
}

/// #1237: a click on a check box in a report view toggles it where
/// LVM_HITTEST finds the state image and not elsewhere, without
/// selecting the item; the parent's nonzero answer to LVN_ITEMCHANGING
/// leaves it.
#[test]
fn a_report_views_check_box_toggles_where_the_hit_test_finds_it() {
    let (ctx, mut program, lv) = program_list(4, 1);
    let program = &mut program;
    fill(&ctx, program, lv, &[("Name", 100)], &["one", "two"]);
    listview_proc(&ctx, program, lv, 0x1036, 4, 4);
    let (x, y) = part_of(&ctx, program, lv, 8).expect("a state image");
    let point = (x as u32 & 0xFFFF) | (y as u32) << 16;
    program.seen.clear();
    listview_proc(&ctx, program, lv, 0x0201, 1, point);
    assert_eq!(told_by_otw(program), [(NM_RELEASEDCAPTURE_CODE, 0, 0, 0), (NM_CLICK_CODE, 0, 0, 0), (LVN_ITEMCHANGING_CODE, 0, 0x2000, 0x1000), (LVN_ITEMCHANGED_CODE, 0, 0x2000, 0x1000)]);
    assert_eq!(items_line(&ctx, program, lv), "0:2 1:1 2:0");
    program.refuse_changing = Some(refuses_a_box);
    listview_proc(&ctx, program, lv, 0x0201, 1, point);
    assert_eq!(items_line(&ctx, program, lv), "0:2 1:1 2:0");
    // Its label: selected, the box as it was.
    let (lx, ly) = part_of(&ctx, program, lv, 4).expect("a label");
    listview_proc(&ctx, program, lv, 0x0201, 1, (lx as u32 & 0xFFFF) | (ly as u32) << 16);
    assert_eq!(items_line(&ctx, program, lv), "0:2sf 1:1 2:0");
}

/// #1245 and #1253: large icons with a state list (check boxes or a
/// program's), replayed from Windows Server 2025 (Server 2022 the same
/// but for the ink inside version 6's theme's boxes; `scripts/windows-
/// oracle/lv1066.c` round lv1245, run 50863640659, version 5's
/// `testdata/lv1245-windows.txt` and version 6's `lv1245v6-windows.txt`).
/// After each step: the large
/// spacing, the first five items' LVM_GETITEMPOSITION and item 0's
/// bounds, icon and label rectangles; at a g step what LVM_HITTEST finds
/// on each row of its bounds (the first and the last pixel of each part
/// of item 0); at a k step where the paint puts the state image (or the
/// check box) and the image on the rows of the icon rectangle (the
/// rectangle round Windows' ink left of the image and round the rest).
/// Version 6's lines of lists with no state list compare only the
/// items' positions: their rectangles are #1208's.
#[test]
fn version_6_large_icons_with_a_state_list_place_hit_and_paint_as_on_windows() {
    let mut wrong = Vec::new();
    let mut counts = Vec::new();
    for (oracle, v6) in [(include_str!("../../testdata/lv1245-windows.txt"), false), (include_str!("../../testdata/lv1245v6-windows.txt"), true)] {
        let (ctx, mut program, _) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        let bench = Bench { ctx: &ctx, v6 };
        let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
        let (mut lv, mut name) = (0, "");
        // Whether the list's lines are compared; Windows' label's top at
        // a k step and the ink found on its icon rectangle's rows: left of
        // OTW's image and from it on.
        let (mut compared, mut label_top) = (false, 0);
        let mut inks: Option<[Option<[i32; 4]>; 2]> = None;
        let (mut lines, mut hits, mut painted, mut resized, mut placed) = (0, 0, 0, 0, 0);
        // How far OTW's label is right of Windows' (its left, its right).
        let mut label_shift = (0, 0);
        // (After a k step's ink: OTW's places of the state image and the
        // image against it.)
        // (Version 5's check boxes are drawn 2 into their images, as big
        // as the images less 3: "Vicon L32 C1" ink at -9..20 and 4..33 of
        // an image of 32 at -11,2. Windows' ink is what shows: from the
        // client's left and the bounds' top to the label's top, where the
        // label's rectangle is painted over it: "Vicon C1" with no images
        // a box drawn at 7,4 whose rows 4 and 5 show.)
        let finish = |ctx: &ApiContext, program: &mut Program, lv: u32, name: &str, label_top: i32, inks: &mut Option<[Option<[i32; 4]>; 2]>, wrong: &mut Vec<String>| {
            let Some(inks) = inks.take() else { return };
            let font = ListFont::of(ctx, lv);
            let layout = IconLayout::of(ctx, lv, LVS_ICON, &font, &[]);
            let rects = item_rects(ctx, program, lv, 0).unwrap();
            let state = listview_proc(ctx, program, lv, 0x102C, 0, 0xF000);
            let (large, states) = with_list(ctx, lv, |list| (list.images[0], list.images[2]));
            let state_at = layout.state_image_at(&rects, state).map(|(x, y, _)| match layout.check_box_left(x) {
                Some(left) if v6 => [left, rects.icon.top + (rects.icon.height() - 13).max(0) / 2, left + 13, rects.icon.top + (rects.icon.height() - 13).max(0) / 2 + 13],
                Some(left) => {
                    let (w, h) = list_image(ctx, states, -1).0.unwrap();
                    [left, y + 2, x + w - 1, y + h - 1]
                }
                None => {
                    let (w, h) = list_image(ctx, states, -1).0.unwrap();
                    [x, y, x + w, y + h]
                }
            });
            let shown = |r: [i32; 4]| [r[0].max(0), r[1].max(rects.bounds.top.max(0)), r[2], r[3].min(label_top)];
            let state_at = state_at.map(shown);
            let image_at = list_image(ctx, large, -1).0.map(|(w, h)| {
                let (x, y) = layout.image_at(&rects);
                shown([x, y, x + w, y + h])
            });
            // (Windows draws the image as high as the icon rectangle less
            // 4, where the state images are the taller: "Vicon L32 X48 I1"
            // the ink of an image of 32 at 72..103 from 2 down to 49, the
            // rows under the image's of the image list's bitmap. OTW draws
            // the image alone.)
            let inks = match (inks, image_at) {
                ([state, Some(ink)], Some(image)) if ink[..3] == image[..3] && ink[3] == rects.icon.bottom - 2 => [state, Some(image)],
                _ => inks,
            };
            if [state_at, image_at] != inks {
                wrong.push(format!("version 6 {v6}, {name}: drawn at {:?} for Windows' ink {inks:?}", [state_at, image_at]));
            }
        };
        for line in oracle.lines() {
            if let Some(run) = line.strip_prefix("lv1125: ") {
                finish(&ctx, program, lv, name, label_top, &mut inks, &mut wrong);
                (name, lv) = (run, bench.start(program, run));
                continue;
            }
            let Some(rest) = line.strip_prefix("  ") else { continue };
            if rest.starts_with("system") || lv == 0 {
                continue;
            }
            if let Some(along) = rest.strip_prefix("ink at y ") {
                let (y, runs) = along.split_once(':').unwrap();
                let y: i32 = y.parse().unwrap();
                if !compared || y >= label_top {
                    continue;
                }
                let font = ListFont::of(&ctx, lv);
                let layout = IconLayout::of(&ctx, lv, LVS_ICON, &font, &[]);
                let split = layout.image_at(&item_rects(&ctx, program, lv, 0).unwrap()).0;
                // (Ink right of the image is the next item's: version 5's
                // "Vicon L32 C1" item 1's check box at 34..62, under and
                // after item 0's image at 21..52. Version 5's state image
                // touches the image: "Vicon L32 X48 I1" one run 0-52.)
                let large = with_list(&ctx, lv, |list| list.images[0]);
                let end = split + list_image(&ctx, large, -1).0.map_or(0, |(w, _)| w);
                let inks = inks.get_or_insert([None, None]);
                for run in runs.split(' ').filter(|r| !r.is_empty()) {
                    let (a, b) = run.split_once('-').unwrap();
                    let (a, b): (i32, i32) = (a.parse().unwrap(), b.parse().unwrap());
                    for (part, a, b) in [(0, a, b.min(split - 1)), (1, a.max(split), b.min(end - 1))] {
                        if a > b {
                            continue;
                        }
                        let part = &mut inks[part];
                        *part = Some(match *part {
                            None => [a, y, b + 1, y + 1],
                            Some(r) => [r[0].min(a), r[1].min(y), r[2].max(b + 1), r[3].max(y + 1)],
                        });
                    }
                }
                continue;
            }
            if let Some(along) = rest.strip_prefix("hits at y ") {
                if !compared {
                    continue;
                }
                let (y, list) = along.split_once(": ").unwrap();
                let y: i32 = y.parse().unwrap();
                let points: Vec<(i32, i32, u32)> = list
                    .split(' ')
                    .map(|p| {
                        let (x, what) = p.split_once(':').unwrap();
                        let (item, flags) = what.split_once('/').unwrap();
                        (x.parse().unwrap(), item.parse().unwrap(), u32::from_str_radix(flags, 16).unwrap())
                    })
                    .collect();
                for (i, &(x, item, flags)) in points.iter().enumerate() {
                    if item != 0 || x < 0 {
                        continue;
                    }
                    let end = points.get(i + 1).map_or(x, |next| next.0 - 1);
                    let (x, end) = if flags == 4 { (x + label_shift.0, end + label_shift.1) } else { (x, end) };
                    for at in [x, end] {
                        let got = hit_at(&ctx, program, lv, at, y);
                        if got != (0, flags) {
                            wrong.push(format!("version 6 {v6}, {name}: the hit at {at},{y} found {got:?} for {flags:x}"));
                        }
                    }
                    hits += 1;
                }
                continue;
            }
            let (named, what) = rest.split_once(": ").unwrap();
            if named == "g" && what.starts_with("bounds ") {
                continue;
            }
            if let Some(label) = what.strip_prefix("label ") {
                label_top = four_after(label, "").unwrap()[1];
                if compared {
                    (inks, painted) = (Some([None, None]), painted + 1);
                }
                continue;
            }
            finish(&ctx, program, lv, name, label_top, &mut inks, &mut wrong);
            match named.split_at(1) {
                ("g" | "k", _) => {}
                ("n", _) => drop(super::list_sort::set_item_text(&ctx, program, lv, 0, 0, Some("A longer label of item 0"))),
                // (The probe's state lists have three images.)
                ("X", size) if size != "0" => {
                    let size: i32 = size.parse().unwrap();
                    let image = crate::win32::icon::IconImage { width: size, height: size, pixels: vec![None; (size * size) as usize] };
                    bench.step(program, lv, named, fonts);
                    ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().get_mut(&(0x00AB_0000 + size as u32)).unwrap().images = vec![image.into(); 3];
                }
                _ => bench.step(program, lv, named, fonts),
            }
            compared = !v6 || with_list(&ctx, lv, |list| list.images[2]) != 0;
            if !compared {
                // (Their positions all the same: laid out again by their
                // indexes, #1308.)
                let at = &what[what.find(" at ").unwrap() + 4..what.find(" bounds ").unwrap()];
                let ours: Vec<String> = (0..5).map(|i| super::list_icons::lv_position(&ctx, program, lv, i).1).map(|(x, y)| format!("{x},{y}")).collect();
                if ours.join(" ") != at {
                    wrong.push(format!("version 6 {v6}, {name}: {named}: positions {} for {at}", ours.join(" ")));
                }
                placed += 1;
                continue;
            }
            let mut check = |what: &str, ours: String, theirs: String| {
                if ours != theirs {
                    wrong.push(format!("version 6 {v6}, {name}: {named}: {what} {ours} for {theirs}"));
                }
            };
            let spacing = listview_proc(&ctx, program, lv, 0x1033, 0, 0);
            let large = what.split(" small ").next().unwrap();
            check("spacing", format!("icon large {} x {}", spacing & 0xFFFF, spacing >> 16), large.to_string());
            let at = &what[what.find(" at ").unwrap() + 4..what.find(" bounds ").unwrap()];
            let ours: Vec<String> = (0..5).map(|i| super::list_icons::lv_position(&ctx, program, lv, i).1).map(|(x, y)| format!("{x},{y}")).collect();
            // (Version 5's "Vicon L32 C1 P" in cells of 60 x 40 at 40,2
            // 100,2 40,82: the next cell across taken, rows every other
            // one, #1271.)
            check("positions", ours.join(" "), at.to_string());
            for (part, key) in [(2, " label "), (0, " bounds "), (1, " icon ")] {
                let r = lv_rect(&ctx, program, lv, 0, part);
                let mut theirs = four_after(what, key).unwrap();
                if part == 0 {
                    // (Bounds that end at the label's sides end at OTW's:
                    // version 5's "Vicon" 3 0 40 23 of a label 3 6 40 23.)
                    let label = four_after(what, " label ").unwrap();
                    // (Or as far left of it as version 5's state images:
                    // "Vicon L32 C1 n" -30 of a label 2 38 72 70.)
                    let icon = four_after(what, " icon ").unwrap();
                    if label[0] <= icon[0] {
                        theirs[0] += label_shift.0;
                    }
                    if label[2] >= icon[2] {
                        theirs[2] += label_shift.1;
                    }
                }
                if part == 2 {
                    // (A label a pixel or two narrower or wider than
                    // Windows', its text in OTW's Segoe UI: in the middle of
                    // Windows' icon rectangle all the same, and hit as far
                    // in.)
                    let icon = four_after(what, " icon ").unwrap();
                    if r.2 - r.0 != theirs[2] - theirs[0] && (r.2 - r.0 - (theirs[2] - theirs[0])).abs() <= 2 {
                        let left = icon[0] + (icon[2] - icon[0] - (r.2 - r.0)) / 2;
                        label_shift = (left - theirs[0], left + r.2 - r.0 - theirs[2]);
                        theirs = [left, theirs[1], left + r.2 - r.0, theirs[3]];
                        resized += 1;
                    } else {
                        label_shift = (0, 0);
                    }
                }
                check(key.trim(), format!("{:?}", [r.0, r.1, r.2, r.3]), format!("{theirs:?}"));
            }
            lines += 1;
        }
        finish(&ctx, program, lv, name, label_top, &mut inks, &mut wrong);
        counts.push((lines, hits, painted, resized, placed));
    }
    // ("A longer label of item 0" breaks as on Windows since #1399 and #1377.)
    assert!(wrong.is_empty(), "{} wrong ({counts:?}):\n{}", wrong.len(), wrong.iter().take(120).cloned().collect::<Vec<_>>().join("\n"));
    // (Lines compared, parts hit, k steps' ink compared, labels of
    // another width (none since OTW's Segoe UI measures as Windows',
    // #1377), lines with no state list whose positions alone are
    // compared.)
    assert_eq!(counts, [(67, 445, 13, 0, 0), (38, 382, 12, 0, 29)]);
}

/// #1253: version 5's large icons under LVS_AUTOARRANGE stay where they
/// are when images or check boxes are given, until WM_SETTINGCHANGE, a
/// spacing or another view arranges them, those with a state image
/// with their bounds in the middle of their cells or from their left
/// (`scripts/windows-oracle/lv1066.c` round lv1125, run 50810622124,
/// `testdata/lv1125-windows.txt`): each large icon line's positions.
#[test]
fn version_5_large_icons_stay_until_arranged_and_arrange_with_their_state_images() {
    let oracle = include_str!("../../testdata/lv1125-windows.txt");
    let runs = ["Vicon L32 C1 T", "Vicon L16 C1 Vsmall Vicon", "Vicon L32 P T R T", "Vicon L32 X16 T", "Vicon L16 X32 P R"];
    let (ctx, mut program, _) = program_list(4, 0);
    let program = &mut program;
    let bench = Bench { ctx: &ctx, v6: false };
    let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
    let (mut lv, mut compared, mut wrong) = (0, 0, Vec::new());
    for line in oracle.lines() {
        if let Some(run) = line.strip_prefix("lv1125: ") {
            lv = if runs.contains(&run) { bench.start(program, run) } else { 0 };
            continue;
        }
        let Some((named, what)) = line.strip_prefix("  ").and_then(|rest| rest.split_once(": ")) else { continue };
        if lv == 0 || named.contains(' ') || !what.contains(" at ") {
            continue;
        }
        bench.step(program, lv, named, fonts);
        if !what.starts_with("icon ") {
            continue;
        }
        let at = &what[what.find(" at ").unwrap() + 4..what.find(" bounds ").unwrap()];
        // (Back from small icons in the order of their rows, #1272:
        // "Vicon L16 C1 Vsmall Vicon" 0, 3, 1, 4, 2, `carry_order`.)
        let ours: Vec<String> = (0..5).map(|i| super::list_icons::lv_position(&ctx, program, lv, i).1).map(|(x, y)| format!("{x},{y}")).collect();
        if ours.join(" ") != at {
            wrong.push(format!("{named}: {} for {at}", ours.join(" ")));
        }
        compared += 1;
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert_eq!(compared, 23);
}

/// #1317: version 5's large icons held where they were arranged keep
/// their bars as images or check boxes are given (`hold_arrangement`,
/// `sync_list_scroll`), so no bar across comes to size the list and
/// arrange them: SB_VERT's range after each step of three runs
/// (`scripts/windows-oracle/lv1066.c` rounds lv1125 and lv1308, runs
/// 50810622124 and 50909783438, `testdata/lv1125-windows.txt` and
/// `lv1308-windows.txt`): "Vicon P L32" 0..584 after P and L32, "Vicon
/// L32 C1 T" 0..411 until T arranges them (0..2231), and the items
/// where they were.
#[test]
fn version_5_large_icons_held_keep_their_bars() {
    let (ctx, mut program, _) = program_list(4, 0);
    let program = &mut program;
    let bench = Bench { ctx: &ctx, v6: false };
    let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
    let mut wrong = Vec::new();
    let mut compared = 0;
    for (oracle, run) in [(include_str!("../../testdata/lv1308-windows.txt"), "Vicon P L32"), (include_str!("../../testdata/lv1125-windows.txt"), "Vicon L32 C1 T")] {
        let lines: Vec<&str> = oracle.lines().skip_while(|line| *line != format!("lv1125: {run}")).skip(1).take_while(|line| line.starts_with("  ")).collect();
        let lv = bench.start(program, run);
        for line in lines {
            let (step, rest) = line[2..].split_once(": ").unwrap();
            bench.step(program, lv, step, fonts);
            let at = &rest[rest.find(" at ").unwrap() + 4..rest.find(" bounds ").unwrap()];
            let ours: Vec<String> = (0..5).map(|i| super::list_icons::lv_position(&ctx, program, lv, i).1).map(|(x, y)| format!("{x},{y}")).collect();
            let range = &rest[rest.find(" SB_VERT ").unwrap() + 9..];
            let range = range.split(' ').next().unwrap();
            let bar = super::list_scroll::list_bar(&ctx, lv, 1);
            let bar = format!("{}..{}", bar.0, bar.1);
            if (ours.join(" "), &bar) != (at.to_string(), &range.to_string()) {
                wrong.push(format!("{run}: {step}: {} {bar} for {at} {range}", ours.join(" ")));
            }
            compared += 1;
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert_eq!(compared, 7);
}
