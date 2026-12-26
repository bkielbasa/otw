//! A list view's LVN_ITEMCHANGING and LVN_ITEMCHANGED, in order, for
//! clicks, keys and messages, replayed from Windows (#1243).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_icon_line::hit_at;
use super::list_icons::lv_rect;
use super::*;

/// The parent's refusals of lv1066.c's R steps: 1 every LVN_ITEMCHANGING,
/// 2 those that select, 3 those of item 1, 4 those that focus.
const REFUSALS: [fn(i32, u32, u32) -> bool; 4] = [
    |_, _, _| true,
    |_, new, old| new & LVIS_SELECTED != 0 && old & LVIS_SELECTED == 0,
    |item, _, _| item == 1,
    |_, new, old| new & LVIS_FOCUSED != 0 && old & LVIS_FOCUSED == 0,
];

/// Windows' line of a notification, as compared: LVN_ITEMCHANGING
/// ("ING item new/old"), LVN_ITEMCHANGED ("ED ..."), LVN_ODSTATECHANGED,
/// NM_RELEASEDCAPTURE, NM_CLICK, LVN_KEYDOWN; LVN_DELETEITEM ("DEL
/// item") and LVN_DELETEALLITEMS ("ALL"), which the probe prints as codes
/// it does not know, the DWORDs after their header (`unknown`: the code
/// last printed, iItem first, #1524); version 6's -189 ("N189 kind",
/// #1525). Not NM_SETFOCUS.
fn told_of(line: &str, unknown: &mut i32) -> Option<String> {
    let w: Vec<&str> = line.split_whitespace().collect();
    if let Some(code) = line.strip_prefix("(code ") {
        *unknown = code.trim_end_matches(')').parse().unwrap();
        return None;
    }
    if line.starts_with("(after the header:") {
        let item = u32::from_str_radix(w[3], 16).unwrap() as i32;
        return match core::mem::take(unknown) {
            -103 => Some(format!("DEL {item}")),
            // (Version 6's -189: the DWORD after the header, #1525.)
            -189 => Some(format!("N189 {item}")),
            -104 => Some("ALL".into()),
            _ => None,
        };
    }
    Some(match w[0] {
        "LVN_ITEMCHANGING" | "LVN_ITEMCHANGED" => {
            let what = if w[0] == "LVN_ITEMCHANGING" { "ING" } else { "ED" };
            assert_eq!(w[6], "8", "uChanged LVIF_STATE: {line}");
            format!("{what} {} {}/{}", w[2], w[8], w[10])
        }
        "LVN_ODSTATECHANGED" => format!("OD {}..{} {}/{}", w[2], w[4], w[6], w[8]),
        "NM_RELEASEDCAPTURE" => "RC".into(),
        "NM_CLICK" => format!("CLICK {}", w[2]),
        "LVN_KEYDOWN" => format!("KEY {}", w[1]),
        _ => return None,
    })
}

/// What OTW's list told its parent, as `told_of` keeps Windows'.
fn told_by_otw(program: &mut Program) -> Vec<String> {
    core::mem::take(&mut program.seen)
        .into_iter()
        .filter_map(|s| {
            let states = || s.3.clone().unwrap_or_default().replace(' ', "/");
            Some(match s.0 {
                -100 => format!("ING {} {}", s.1, states()),
                -101 => format!("ED {} {}", s.1, states()),
                -115 => {
                    let (new, old) = states().split_once('/').map(|(a, b)| (a.to_string(), b.to_string())).unwrap();
                    // (NMLVODSTATECHANGE's iFrom, iTo, uNewState and
                    // uOldState are NMLISTVIEW's iItem, iSubItem, uNewState
                    // and uOldState in the test's record.)
                    format!("OD {}..{} {new}/{old}", s.1, s.2)
                }
                -16 => "RC".into(),
                -2 => format!("CLICK {}", s.1),
                -155 => format!("KEY {:x}", s.1),
                -103 => format!("DEL {}", s.1),
                -104 => "ALL".into(),
                -189 => format!("N189 {}", s.1),
                _ => return None,
            })
        })
        .collect()
}

/// lv1066.c's `items1243` line of OTW's list.
fn items_line(ctx: &ApiContext, program: &mut Program, lv: u32, boxes: bool) -> String {
    let mut line: Vec<String> = (0..6)
        .map(|i| {
            let state = listview_proc(ctx, program, lv, 0x102C, i, 3 | if boxes { 0xF000 } else { 0 });
            let mut text = format!("{i}:{}{}", if state & 2 != 0 { "s" } else { "" }, if state & 1 != 0 { "f" } else { "" });
            if boxes {
                text += &(state >> 12).to_string();
            }
            text
        })
        .collect();
    let mark = listview_proc(ctx, program, lv, 0x1042, 0, 0) as i32;
    line.push(format!("mark {mark} count {}", listview_proc(ctx, program, lv, 0x1032, 0, 0)));
    line.join(" ")
}

/// Where OTW's LVM_HITTEST finds item `index`'s label on the middle row
/// of its label rectangle: 3 into its first run, as lv1066.c's round b
/// clicks.
fn label_point(ctx: &ApiContext, program: &mut Program, lv: u32, index: usize) -> Option<(i32, i32)> {
    listview_proc(ctx, program, lv, 0x1013, index as u32, 0);
    let r = lv_rect(ctx, program, lv, index as u32, 2);
    let y = (r.1 + r.3) / 2;
    (r.0..r.2).find(|&x| hit_at(ctx, program, lv, x, y) == (index as i32, 4)).map(|x| (x + 3, y))
}

/// Makes a run's list as lv1066.c's `lv1243` does: its view (r report
/// with a column of 100, s small icons, l list, i large icons), S
/// LVS_SINGLESEL, W LVS_OWNERDATA, C check boxes; 30 items.
fn start(ctx: &ApiContext, program: &mut Program, spec: &str) -> (u32, bool) {
    let view = match &spec[..1] {
        "r" => LVS_REPORT,
        "s" => LVS_SMALLICON,
        "l" => LVS_LIST,
        _ => LVS_ICON,
    };
    let mut style = view | 0x0100 | 0x0040;
    if spec.contains('S') {
        style |= LVS_SINGLESEL;
    }
    if spec.contains('W') {
        style |= LVS_OWNERDATA;
    }
    let params = user::CreateParams { class: "SysListView32".into(), style: 0x5000_0000 | style, parent: PARENT, width: 300, height: 200, ..Default::default() };
    let lv = user::create_window(ctx, program, params);
    let names: Vec<String> = (0..30).map(|i| format!("Item {i}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let columns: &[(&str, i32)] = if view == LVS_REPORT { &[("Name", 100)] } else { &[] };
    if style & LVS_OWNERDATA != 0 {
        fill(ctx, program, lv, columns, &[]);
        listview_proc(ctx, program, lv, 0x102F, 30, 0);
    } else {
        fill(ctx, program, lv, columns, &names);
    }
    let boxes = spec.contains('C');
    if boxes {
        listview_proc(ctx, program, lv, 0x1036, 4, 4);
    }
    (lv, boxes)
}

/// What a step does in OTW (lv1066.c's `step1243`); whether it was made
/// (a click whose part OTW does not have is not). A click is made at
/// `point` when given (Windows' point where its LVM_HITTEST missed the
/// part aimed at, #1526).
fn step(ctx: &ApiContext, program: &mut Program, lv: u32, step: &str, point: Option<(i32, i32)>) -> bool {
    let rest = step.trim_start_matches(['^', '+']);
    let prefix = &step[..step.len() - rest.len()];
    let (ctrl, shift) = (prefix.contains('^'), prefix.contains('+'));
    match &rest[..1] {
        "A" => {
            super::list_selection::set_item_state(ctx, program, lv, u32::MAX, 0, 3);
            super::list_selection::set_item_state(ctx, program, lv, 1, 2, 2);
            super::list_selection::set_item_state(ctx, program, lv, 2, 3, 3);
        }
        "R" => {
            let n: usize = rest[1..].parse().unwrap();
            program.refuse_changing = n.checked_sub(1).map(|n| REFUSALS[n]);
        }
        "c" | "b" | "e" => {
            let at = if point.is_some() {
                point
            } else if rest.starts_with('c') {
                label_point(ctx, program, lv, rest[1..].parse().unwrap())
            } else if rest.starts_with('e') {
                // (Right of item 0's row: no item.)
                let r = lv_rect(ctx, program, lv, 0, 0);
                Some((r.2 + 10, (r.1 + r.3) / 2))
            } else {
                let r = lv_rect(ctx, program, lv, 0, 0);
                let y = (r.1 + r.3) / 2;
                (r.0.max(0)..r.2).find(|&x| hit_at(ctx, program, lv, x, y) == (0, 8)).map(|x| (x + 2, y))
            };
            let Some((x, y)) = at else { return false };
            program.seen.clear();
            // (The keys held go to the list when it has the focus.)
            let focused = ctx.shared.borrow().gui.focus_hwnd == lv;
            let mut keys = 0;
            for (held, vk, mk) in [(ctrl, 0x11, 8), (shift, 0x10, 4)] {
                if held {
                    ctx.shared.borrow_mut().gui.keys[vk] = 0x80;
                    keys |= mk;
                    if focused {
                        listview_proc(ctx, program, lv, 0x0100, vk as u32, 0);
                    }
                }
            }
            let point = (x as u32 & 0xFFFF) | (y as u32) << 16;
            listview_proc(ctx, program, lv, 0x0201, 1 | keys, point);
            listview_proc(ctx, program, lv, 0x0202, keys, point);
            // (The probe waits the double-click time out after each
            // click: the list's timer of a click on a selected label,
            // #2398.)
            listview_proc(ctx, program, lv, 0x0113, super::super::listview_header::EDIT_TIMER, 0);
            ctx.shared.borrow_mut().gui.keys[0x10] = 0;
            ctx.shared.borrow_mut().gui.keys[0x11] = 0;
        }
        "k" => {
            user::set_focus(ctx, program, lv);
            program.seen.clear();
            let vk = match &rest[1..] {
                "down" => 0x28,
                "up" => 0x26,
                "left" => 0x25,
                "right" => 0x27,
                "home" => 0x24,
                "end" => 0x23,
                _ => 0x20,
            };
            for (held, key) in [(ctrl, 0x11), (shift, 0x10)] {
                if held {
                    ctx.shared.borrow_mut().gui.keys[key] = 0x80;
                    listview_proc(ctx, program, lv, 0x0100, key as u32, 0);
                }
            }
            listview_proc(ctx, program, lv, 0x0100, vk, 0);
            ctx.shared.borrow_mut().gui.keys[0x10] = 0;
            ctx.shared.borrow_mut().gui.keys[0x11] = 0;
        }
        "s" | "t" => {
            let (index, values) = rest[1..].split_once('=').unwrap();
            let (state, mask) = values.split_once('/').unwrap();
            let (state, mask) = (u32::from_str_radix(state, 16).unwrap(), u32::from_str_radix(mask, 16).unwrap());
            let index: i32 = index.parse().unwrap();
            program.seen.clear();
            let item = 0x5_8000;
            for (offset, value) in [(0, 8), (4, index as u32), (8, 0), (12, state), (16, mask)] {
                program.write_u32(item + offset, value).unwrap();
            }
            let answer = if rest.starts_with('s') { listview_proc(ctx, program, lv, 0x102B, index as u32, item) } else { listview_proc(ctx, program, lv, 0x104C, 0, item) };
            program.answers.insert(i32::MIN, answer);
        }
        "d" => {
            program.seen.clear();
            let answer = listview_proc(ctx, program, lv, 0x1008, rest[1..].parse().unwrap(), 0);
            program.answers.insert(i32::MIN, answer);
        }
        "x" => {
            program.seen.clear();
            let answer = listview_proc(ctx, program, lv, 0x1009, 0, 0);
            program.answers.insert(i32::MIN, answer);
        }
        _ => return false,
    }
    true
}

/// #1243: every LVN_ITEMCHANGING and LVN_ITEMCHANGED (and
/// LVN_ODSTATECHANGED, NM_RELEASEDCAPTURE, NM_CLICK, LVN_KEYDOWN) a list
/// sends, in order, replayed from Windows Server 2025 (Server 2022 the
/// same; `scripts/windows-oracle/lv1066.c` rounds lv1243, run
/// 51242316271, and lv1243b, run 51243029700, both versions,
/// `testdata/lv1243*-windows.txt`): clicks on items' labels with and
/// without Ctrl and Shift, keys, LVM_SETITEMSTATE of one item and of -1,
/// LVM_SETITEM, LVM_DELETEITEM, LVS_SINGLESEL and LVS_OWNERDATA lists,
/// a parent refusing some; after each step items 0 to 5's selection,
/// focus and check box, the selection mark and the selected count.
/// LVM_DELETEITEM's and LVM_DELETEALLITEMS' LVN_DELETEITEM and
/// LVN_DELETEALLITEMS too (#1524). Round lv1243's report and list clicks
/// Windows made right of the labels' text, where its LVM_HITTEST found no
/// label, are made at its points (#1526). Version 6's code -189 is
/// compared (#1525). Left out: the steps `UNLIKE` names.
#[test]
fn item_changes_are_asked_and_told_in_windows_order() {
    let mut wrong = Vec::new();
    let mut counts = Vec::new();
    for (oracle, v6) in [
        (include_str!("../../testdata/lv1243-windows.txt"), false),
        (include_str!("../../testdata/lv1243v6-windows.txt"), true),
        (include_str!("../../testdata/lv1243b-windows.txt"), false),
        (include_str!("../../testdata/lv1243bv6-windows.txt"), true),
    ] {
        let (ctx, mut program, first) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        user::destroy_window(&ctx, program, first);
        let (mut lv, mut boxes, mut name) = (0, false, String::new());
        // The step being compared: its name, Windows' notifications and
        // OTW's; whether OTW made it.
        let mut pending: Option<(String, Vec<String>, Vec<String>)> = None;
        let (mut steps, mut told, mut lines, mut unlike) = (0, 0, 0, 0);
        let mut unknown = 0;
        let finish = |pending: &mut Option<(String, Vec<String>, Vec<String>)>, name: &str, wrong: &mut Vec<String>, told: &mut usize| {
            if let Some((step, theirs, ours)) = pending.take() {
                if ours != theirs {
                    wrong.push(format!("version 6 {v6}, {name}: {step}: told {ours:?} for {theirs:?}"));
                }
                *told += theirs.len();
            }
        };
        for line in oracle.lines() {
            if let Some(run) = line.strip_prefix("lv1243: ") {
                if run.starts_with("double-click") {
                    continue;
                }
                finish(&mut pending, &name, &mut wrong, &mut told);
                if lv != 0 {
                    user::destroy_window(&ctx, program, lv);
                }
                program.refuse_changing = None;
                name = run.to_string();
                (lv, boxes) = start(&ctx, program, run.split(' ').next().unwrap());
                program.seen.clear();
                continue;
            }
            if lv == 0 {
                continue;
            }
            if let Some(told_line) = line.strip_prefix("    ") {
                if let (Some((_, theirs, _)), Some(t)) = (pending.as_mut(), told_of(told_line, &mut unknown)) {
                    theirs.push(t);
                }
                continue;
            }
            let Some(rest) = line.strip_prefix("  ") else { continue };
            if let Some(items) = rest.strip_prefix("items: ") {
                let Some((step_name, _, _)) = pending.as_ref() else { continue };
                let step_name = step_name.clone();
                if let Some((_, _, ours)) = pending.as_mut() {
                    ours.extend(told_by_otw(program));
                }
                finish(&mut pending, &name, &mut wrong, &mut told);
                let mut ours = items_line(&ctx, program, lv, boxes);
                let mut items = items.to_string();
                if MISCOUNTED.contains(&name.as_str()) {
                    for line in [&mut ours, &mut items] {
                        *line = line[..line.find(" count ").unwrap()].to_string();
                    }
                }
                if ours != items {
                    wrong.push(format!("version 6 {v6}, {name}: {step_name}: items {ours} for {items}"));
                }
                lines += 1;
                continue;
            }
            if let Some((step_name, answer)) = rest.split_once(" answers ") {
                let ours = program.answers.remove(&i32::MIN).unwrap_or(u32::MAX);
                if ours.to_string() != answer {
                    wrong.push(format!("version 6 {v6}, {name}: {step_name} answers {ours} for {answer}"));
                }
                continue;
            }
            let (step_name, what) = rest.split_once(':').unwrap();
            // (A click where Windows' LVM_HITTEST did not find the part
            // aimed at.)
            let kind = step_name.trim_start_matches(['^', '+']);
            let aimed = match &kind[..1] {
                "c" => Some(format!(" hit {}/4", &kind[1..])),
                "b" => Some(" hit 0/8".to_string()),
                "e" => Some(" hit -1/1".to_string()),
                _ => None,
            };
            // (Made at Windows' point, compared all the same: round
            // lv1243's report and list clicks right of the labels' text,
            // #1526.)
            let missed = aimed.is_some_and(|aimed| !what.ends_with(&aimed));
            let point = missed.then(|| {
                let (x, y) = what.trim().strip_prefix("at ").unwrap().split_once(' ').unwrap().0.split_once(',').unwrap();
                (x.parse().unwrap(), y.parse().unwrap())
            });
            if UNLIKE.iter().any(|&(run, s)| run == name && s == step_name) {
                // (Made in OTW all the same, nothing compared, so that the
                // next steps start where Windows' did.)
                step(&ctx, program, lv, step_name, point);
                program.seen.clear();
                pending = None;
                unlike += 1;
                continue;
            }
            if !step(&ctx, program, lv, step_name, point) {
                wrong.push(format!("version 6 {v6}, {name}: {step_name}: not made in OTW"));
                continue;
            }
            // (A and R are made unheard.)
            if matches!(&kind[..1], "A" | "R") {
                program.seen.clear();
            }
            pending = Some((step_name.to_string(), Vec::new(), told_by_otw(program)));
            steps += 1;
        }
        finish(&mut pending, &name, &mut wrong, &mut told);
        counts.push((steps, told, lines, unlike));
    }
    assert!(wrong.is_empty(), "{} wrong ({counts:?}):\n{}", wrong.len(), wrong.iter().take(80).cloned().collect::<Vec<_>>().join("\n"));
    // (Steps compared; Windows' notifications in them; items lines;
    // steps of `UNLIKE`.)
    assert_eq!(counts, [(142, 733, 142, 2), (142, 748, 142, 2), (77, 421, 77, 1), (77, 425, 77, 1)]);
}

/// The steps OTW does not make as Windows' (run, step), in both versions:
/// a parent refusing every change of a click's or key's selection leaves
/// Windows' list with items 1 and 2 selected and LVM_GETSELECTEDCOUNT 0,
/// and its next click on no item asks once ("2 0/2 refused"); OTW's
/// count stays 2 and that click asks of both items.
/// So too the click of "r A R1 c0", after which Windows asks once more
/// ("2 0/2 refused") before NM_CLICK.
const UNLIKE: &[(&str, &str)] = &[("r A R1 c0 kdown e", "kdown"), ("r A R1 c0 kdown e", "e"), ("r A R1 c0", "c0")];

/// The runs whose LVM_GETSELECTEDCOUNT is not compared: Windows' counts
/// the deselections its parent refused (lv1243b "r A R3 c0": items 0
/// and 1 selected, the count 1).
const MISCOUNTED: &[&str] = &["r A R3 c0 +c4", "r A R1 c0"];

/// #1243: a parent refusing LVN_ITEMCHANGING keeps the item's state and
/// hears no LVN_ITEMCHANGED; LVM_SETITEMSTATE answers FALSE. Asked again
/// of a state it has, the item is asked ("3 3") and nothing is told.
#[test]
fn a_refused_change_keeps_the_state_and_tells_nothing() {
    let (ctx, mut program, lv) = program_list(4, LVS_REPORT);
    let program = &mut program;
    fill(&ctx, program, lv, &[("Name", 100)], &["a", "b", "c"]);
    program.seen.clear();
    program.refuse_changing = Some(REFUSALS[0]);
    assert_eq!(super::list_selection::set_item_state(&ctx, program, lv, 1, 3, 3), 0);
    assert_eq!(told_by_otw(program), ["ING 1 3/0"]);
    assert_eq!(items_line(&ctx, program, lv, false), "0: 1: 2: 3: 4: 5: mark -1 count 0");
    program.refuse_changing = None;
    assert_eq!(super::list_selection::set_item_state(&ctx, program, lv, 1, 3, 3), 1);
    assert_eq!(super::list_selection::set_item_state(&ctx, program, lv, 1, 3, 3), 1);
    assert_eq!(told_by_otw(program), ["ING 1 3/0", "ED 1 3/0", "ING 1 3/3"]);
}

/// #1243: a click on a selected item's label is selected again after
/// NM_CLICK when the list had the focus, on the label, and the item was
/// selected (version 6: and focused) before it.
#[test]
fn a_second_click_on_a_label_selects_again_as_windows() {
    assert!(reselects(true, true, LVIS_SELECTED, false, false));
    assert!(!reselects(true, true, LVIS_SELECTED, true, false));
    assert!(reselects(true, true, LVIS_SELECTED | LVIS_FOCUSED, true, false));
    assert!(!reselects(false, true, LVIS_SELECTED | LVIS_FOCUSED, false, false));
    assert!(!reselects(true, false, LVIS_SELECTED | LVIS_FOCUSED, false, false));
    // (Others selected too, lv2398.c "real-many": version 5 does,
    // version 6 does not.)
    assert!(reselects(true, true, LVIS_SELECTED | LVIS_FOCUSED, false, true));
    assert!(!reselects(true, true, LVIS_SELECTED | LVIS_FOCUSED, true, true));
}
