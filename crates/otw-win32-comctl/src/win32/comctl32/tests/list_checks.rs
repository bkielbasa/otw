//! A list view's check boxes by click and by Space, replayed from
//! Windows (#1237).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_icon_line::{hit_at, Bench};
use super::list_icons::lv_rect;
use super::*;

const NM_CLICK_CODE: i32 = -2;
const NM_DBLCLK_CODE: i32 = -3;
const LVN_ITEMCHANGING_CODE: i32 = -100;
const LVN_ITEMCHANGED_CODE: i32 = -101;
const LVN_ITEMACTIVATE_CODE: i32 = -114;
const LVN_KEYDOWN_CODE: i32 = -155;

/// A notification compared: its code, item (LVN_KEYDOWN: the key) and
/// for LVN_ITEMCHANGING and LVN_ITEMCHANGED uNewState and uOldState.
type Told = (i32, i32, u32, u32);

/// Where on item 0's bounds LVM_HITTEST finds `flags` (a state image 8,
/// an image 2, a label 4): the middle of the widest run of it on a row,
/// as lv1066.c's `part_of1237` clicks.
fn part_of(ctx: &ApiContext, program: &mut Program, lv: u32, flags: u32) -> Option<(i32, i32)> {
    let b = lv_rect(ctx, program, lv, 0, 0);
    let mut best = (0, None);
    for y in b.1..b.3 {
        let mut from = None;
        for x in b.0 - 20..=b.2 + 5 {
            let on = x >= 0 && hit_at(ctx, program, lv, x, y) == (0, flags);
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
    }
    best.1
}

/// Windows' line of a notification, if it is one compared: NM_CLICK,
/// NM_DBLCLK, LVN_ITEMACTIVATE and LVN_KEYDOWN; LVN_ITEMCHANGING of the
/// state image index; and LVN_ITEMCHANGED of it, or of anything after a
/// key (`all_changes`).
fn told_of(line: &str, all_changes: bool) -> Option<Told> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let hex = |at: usize| u32::from_str_radix(words[at], 16).unwrap();
    let told = match words[0] {
        "NM_CLICK" => (NM_CLICK_CODE, words[2].parse().unwrap(), 0, 0),
        "NM_DBLCLK" => (NM_DBLCLK_CODE, words[2].parse().unwrap(), 0, 0),
        "LVN_ITEMACTIVATE" => (LVN_ITEMACTIVATE_CODE, words[2].parse().unwrap(), 0, 0),
        "LVN_KEYDOWN" => (LVN_KEYDOWN_CODE, i32::from_str_radix(words[1], 16).unwrap(), 0, 0),
        "LVN_ITEMCHANGING" => (LVN_ITEMCHANGING_CODE, words[2].parse().unwrap(), hex(6), hex(8)),
        "LVN_ITEMCHANGED" => (LVN_ITEMCHANGED_CODE, words[2].parse().unwrap(), hex(6), hex(8)),
        _ => return None,
    };
    kept(told, all_changes).then_some(told)
}

fn kept((code, _, new, old): Told, all_changes: bool) -> bool {
    match code {
        LVN_ITEMCHANGING_CODE => (new ^ old) & 0xF000 != 0,
        LVN_ITEMCHANGED_CODE => all_changes || (new ^ old) & 0xF000 != 0,
        _ => true,
    }
}

/// What OTW's list told its parent, kept as `told_of` keeps Windows'.
fn told_by_otw(program: &mut Program, all_changes: bool) -> Vec<Told> {
    let seen = core::mem::take(&mut program.seen);
    seen.into_iter()
        .filter_map(|s| {
            let states = |s: &Seen| {
                let text = s.3.clone().unwrap_or_default();
                let (new, old) = text.split_once(' ').unwrap_or(("0", "0"));
                (u32::from_str_radix(new, 16).unwrap(), u32::from_str_radix(old, 16).unwrap())
            };
            let told = match s.0 {
                NM_CLICK_CODE | NM_DBLCLK_CODE | LVN_ITEMACTIVATE_CODE | LVN_KEYDOWN_CODE => (s.0, s.1, 0, 0),
                LVN_ITEMCHANGING_CODE | LVN_ITEMCHANGED_CODE => {
                    let (new, old) = states(&s);
                    (s.0, s.1, new, old)
                }
                _ => return None,
            };
            kept(told, all_changes).then_some(told)
        })
        .collect()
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
/// notifications (NM_CLICK, NM_DBLCLK, LVN_ITEMACTIVATE, LVN_KEYDOWN and
/// the LVN_ITEMCHANGING and LVN_ITEMCHANGED of the state image index, or
/// after a key every LVN_ITEMCHANGED) are compared in order, and items 0
/// to 2's state image index, selection and focus after every step. The
/// parent refuses LVN_ITEMCHANGING after Z1. Windows' NM_RELEASEDCAPTURE,
/// version 6's undocumented code -189 after each click and the
/// LVN_ITEMCHANGING of selections OTW does not send (#1243) are left
/// out, as are clicks Windows made on no item. Round lv1237b (run
/// 50851880483, `testdata/lv1237b-windows.txt` and
/// `lv1237bv6-windows.txt`): where LVM_HITTEST finds item 0's state image
/// and image on each row of its bounds, from its icon rectangle's top
/// left (version 6's large icons left out: #1245).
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
        let mut all_changes = false;
        let (mut clicks, mut keys, mut lines, mut rows, mut skipped) = (0, 0, 0, 0, 0);
        // Windows' icon rectangle of item 0 at a g step.
        let mut grid: Option<[i32; 4]> = None;
        for line in oracle.lines() {
            if let Some(run) = line.strip_prefix("lv1125: ") {
                (name, lv) = (run, bench.start(program, run));
                program.answers.remove(&LVN_ITEMCHANGING_CODE);
                program.seen.clear();
                // (Version 6's large icons with a state list are laid out
                // otherwise: #1245.)
                // (Nor are a report view's state images without check
                // boxes: #1236.)
                if v6 && run.starts_with("Vicon") || run.starts_with("Vreport") && !run.contains("C1") {
                    (lv, skipped) = (0, skipped + 1);
                }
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
                if let (Some((_, theirs, _)), Some(told)) = (pending.as_mut(), told_of(told, all_changes)) {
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
                all_changes = false;
                let point = (x as u32 & 0xFFFF) | (y as u32) << 16;
                listview_proc(&ctx, program, lv, 0x0201, 1, point);
                listview_proc(&ctx, program, lv, 0x0202, 0, point);
                if step.starts_with('D') {
                    listview_proc(&ctx, program, lv, 0x0203, 1, point);
                    listview_proc(&ctx, program, lv, 0x0202, 0, point);
                }
                pending = Some((step.to_string(), Vec::new(), told_by_otw(program, false)));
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
                all_changes = true;
                let ctrl = step == "Wc";
                if ctrl {
                    ctx.shared.borrow_mut().gui.keys[0x11] = 0x80;
                    listview_proc(&ctx, program, lv, 0x0100, 0x11, 0);
                }
                listview_proc(&ctx, program, lv, 0x0100, 0x20, 0);
                ctx.shared.borrow_mut().gui.keys[0x11] = 0;
                pending = Some((step.to_string(), Vec::new(), told_by_otw(program, true)));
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
                    if on == "1" {
                        program.answers.insert(LVN_ITEMCHANGING_CODE, 1);
                    } else {
                        program.answers.remove(&LVN_ITEMCHANGING_CODE);
                    }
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
                    ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().get_mut(&(0x00AB_0000 + size as u32)).unwrap().images = vec![image; 3];
                }
                _ => bench.step(program, lv, step, fonts),
            }
            program.seen.clear();
        }
        counts.push((clicks, keys, lines, rows, skipped));
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.iter().take(80).cloned().collect::<Vec<_>>().join("\n"));
    // (Clicks replayed, keys, lines of items compared, rows of hits,
    // runs left out.)
    assert_eq!(counts, [(58, 21, 251, 0, 1), (73, 20, 227, 0, 6), (2, 0, 62, 509, 0), (0, 0, 21, 123, 9)]);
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
    assert_eq!(told_by_otw(program, true), [(NM_CLICK_CODE, 0, 0, 0), (LVN_ITEMCHANGING_CODE, 0, 0x2000, 0x1000), (LVN_ITEMCHANGED_CODE, 0, 0x2000, 0x1000)]);
    assert_eq!(items_line(&ctx, program, lv), "0:2 1:1 2:0");
    program.answers.insert(LVN_ITEMCHANGING_CODE, 1);
    listview_proc(&ctx, program, lv, 0x0201, 1, point);
    assert_eq!(items_line(&ctx, program, lv), "0:2 1:1 2:0");
    // Its label: selected, the box as it was.
    let (lx, ly) = part_of(&ctx, program, lv, 4).expect("a label");
    listview_proc(&ctx, program, lv, 0x0201, 1, (lx as u32 & 0xFFFF) | (ly as u32) << 16);
    assert_eq!(items_line(&ctx, program, lv), "0:2sf 1:1 2:0");
}
