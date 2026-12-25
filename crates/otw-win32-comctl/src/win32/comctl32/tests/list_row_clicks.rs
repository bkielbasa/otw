//! What a click, a double click and a right click at each place of a
//! list's row tell and select, and what LVM_HITTEST and
//! LVM_SUBITEMHITTEST find there, replayed from Windows (#1526).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_icons::image_list_of;
use super::*;

/// lv1066.c's lv1526 list of a run: its view (r report with columns of
/// 100 and 80, l list, s small icons, i large icons), I small and large
/// images of 16, C check boxes, F LVS_EX_FULLROWSELECT; 4 items "Item N"
/// with image N % 3, the report's second column "Sub N".
pub(super) fn start(ctx: &ApiContext, program: &mut Program, spec: &str) -> u32 {
    let view = match &spec[..1] {
        "r" => LVS_REPORT,
        "s" => LVS_SMALLICON,
        "l" => LVS_LIST,
        _ => LVS_ICON,
    };
    let params = user::CreateParams { class: "SysListView32".into(), style: 0x5000_0000 | view | 0x0100 | 0x0040, parent: PARENT, width: 300, height: 200, ..Default::default() };
    let lv = user::create_window(ctx, program, params);
    if spec.contains('I') {
        let images = image_list_of(ctx, 0x00AE_0000, 16);
        listview_proc(ctx, program, lv, 0x1003, 1, images);
        listview_proc(ctx, program, lv, 0x1003, 0, images);
    }
    let columns: &[(&str, i32)] = if view == LVS_REPORT { &[("Name", 100), ("Two", 80)] } else { &[] };
    fill(ctx, program, lv, columns, &["Item 0", "Item 1", "Item 2", "Item 3"]);
    with_list(ctx, lv, |list| list.items.kept.iter_mut().enumerate().for_each(|(i, item)| item.image = i as i32 % 3));
    if view == LVS_REPORT {
        for i in 0..4 {
            set_text(ctx, program, lv, i, 1, &format!("Sub {i}"));
        }
    }
    let ex = if spec.contains('C') { LVS_EX_CHECKBOXES } else { 0 } | if spec.contains('F') { 0x20 } else { 0 };
    if ex != 0 {
        listview_proc(ctx, program, lv, 0x1036, ex, ex);
    }
    lv
}

/// LVM_SETITEMTEXTW of item `index`'s subitem `sub`.
fn set_text(ctx: &ApiContext, program: &mut Program, lv: u32, index: u32, sub: u32, text: &str) {
    use crate::win32::nt6::testing::wide;
    let at = 0x6_C000 + 0x100 * index;
    program.write_bytes(at, &wide(text)).unwrap();
    let item = 0x5_2000;
    let view = crate::win32::x64::View::new(program, &crate::win32::x64::LVITEM, item);
    for (field, value) in [(0, 1), (1, index), (2, sub), (5, at)] {
        view.set(program, field, value);
    }
    listview_proc(ctx, program, lv, 0x1074, index, item);
}

/// Windows' line of a notification, as compared (None: not compared:
/// NM_SETFOCUS). Version 6's -189 is the probe's "(after the header: K"
/// line, K the DWORD after the header (#1525); the rounds printing it
/// know no other code the probe does not name.
pub(super) fn told_of(line: &str) -> Option<String> {
    let w: Vec<&str> = line.split_whitespace().collect();
    Some(match w[0] {
        "(after" => format!("N189 {}", u32::from_str_radix(w[3], 16).unwrap()),
        "LVN_ITEMCHANGING" | "LVN_ITEMCHANGED" => format!("{} {} {}/{}", if w[0] == "LVN_ITEMCHANGING" { "ING" } else { "ED" }, w[2], w[8], w[10]),
        "NM_RELEASEDCAPTURE" => "RC".into(),
        "NM_CLICK" | "NM_DBLCLK" | "NM_RCLICK" | "LVN_ITEMACTIVATE" => format!("{} {}.{}", w[0], w[2], w[4]),
        "LVN_BEGINDRAG" => format!("LVN_BEGINDRAG {}", w[2]),
        "LVN_MARQUEEBEGIN" => "LVN_MARQUEEBEGIN".into(),
        _ => return None,
    })
}

/// What OTW's list told its parent, as `told_of` keeps Windows'.
pub(super) fn told_by_otw(program: &mut Program) -> Vec<String> {
    core::mem::take(&mut program.seen)
        .into_iter()
        .filter_map(|s| {
            let states = || s.3.clone().unwrap_or_default().replace(' ', "/");
            Some(match s.0 {
                -100 => format!("ING {} {}", s.1, states()),
                -101 => format!("ED {} {}", s.1, states()),
                -16 => "RC".into(),
                -2 => format!("NM_CLICK {}.{}", s.1, s.2),
                -3 => format!("NM_DBLCLK {}.{}", s.1, s.2),
                -5 => format!("NM_RCLICK {}.{}", s.1, s.2),
                -114 => format!("LVN_ITEMACTIVATE {}.{}", s.1, s.2),
                -109 => format!("LVN_BEGINDRAG {}", s.1),
                -156 => "LVN_MARQUEEBEGIN".into(),
                -189 => format!("N189 {}", s.1),
                _ => return None,
            })
        })
        .collect()
}

/// lv1066.c's `items1243` line of OTW's list (items 0 to `count` - 1;
/// lv1541's `items1541`, 8).
pub(super) fn items_line(ctx: &ApiContext, program: &mut Program, lv: u32, boxes: bool, count: u32) -> String {
    let mut line: Vec<String> = (0..count)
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

/// The left button pressed at client point `from` with the keys of
/// `keys` (MK_CONTROL, MK_SHIFT), the pointer moved through `moves`
/// (client points) and let go at the last (#1541).
pub(super) fn drag(ctx: &ApiContext, program: &mut Program, lv: u32, from: (i32, i32), moves: &[(i32, i32)], keys: u32) {
    use crate::win32::RawInput;
    let (sx, sy) = user::client_screen_origin(&ctx.shared.borrow().gui, lv);
    program.host = true;
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.keys[1] = 0x80;
        shared.gui.keys[0x11] = if keys & MK_CONTROL != 0 { 0x80 } else { 0 };
        shared.gui.keys[0x10] = if keys & MK_SHIFT != 0 { 0x80 } else { 0 };
        for &(x, y) in moves {
            shared.gui.push_input(RawInput::Move { x: sx + x, y: sy + y });
        }
        let last = moves.last().copied().unwrap_or(from);
        shared.gui.push_input(RawInput::Button { x: sx + last.0, y: sy + last.1, button: 0, down: false });
    }
    listview_proc(ctx, program, lv, 0x0201, 1 | keys, at(from.0, from.1));
    let mut shared = ctx.shared.borrow_mut();
    (shared.gui.keys[1], shared.gui.keys[0x10], shared.gui.keys[0x11]) = (0, 0, 0);
    shared.gui.input.clear();
    drop(shared);
    program.host = false;
}

/// Action `action` (c click, d double click, m right click, g a drag 40
/// down in steps of 10) at (x, y).
pub(super) fn act(ctx: &ApiContext, program: &mut Program, lv: u32, action: char, (x, y): (i32, i32)) {
    let point = at(x, y);
    match action {
        'g' => drag(ctx, program, lv, (x, y), &[(x, y + 10), (x, y + 20), (x, y + 30), (x, y + 40)], 0),
        'c' => {
            listview_proc(ctx, program, lv, 0x0201, 1, point);
            listview_proc(ctx, program, lv, 0x0202, 0, point);
        }
        'd' => {
            listview_proc(ctx, program, lv, 0x0201, 1, point);
            listview_proc(ctx, program, lv, 0x0202, 0, point);
            listview_proc(ctx, program, lv, 0x0203, 1, point);
            listview_proc(ctx, program, lv, 0x0202, 0, point);
        }
        _ => {
            // (Let go where pressed: WM_RBUTTONDOWN's loop takes it.)
            let (sx, sy) = user::client_screen_origin(&ctx.shared.borrow().gui, lv);
            program.host = true;
            ctx.shared.borrow_mut().gui.push_input(crate::win32::RawInput::Button { x: sx + x, y: sy + y, button: 1, down: false });
            ctx.shared.borrow_mut().gui.keys[2] = 0x80;
            listview_proc(ctx, program, lv, 0x0204, 2, point);
            ctx.shared.borrow_mut().gui.keys[2] = 0;
            ctx.shared.borrow_mut().gui.input.clear();
            program.host = false;
        }
    }
}

/// A place's line, "Pc: at 96,52 hit -1/1 sub 1.0/1 focus 1": the step,
/// the point, LVM_HITTEST's item and flags, LVM_SUBITEMHITTEST's.
pub(super) fn place_line(rest: &str) -> Option<(&str, (i32, i32), (i32, u32), (i32, i32, u32))> {
    let (step, what) = rest.split_once(": at ")?;
    let w: Vec<&str> = what.split_whitespace().collect();
    let (x, y) = w[0].split_once(',')?;
    let (item, flags) = w[2].split_once('/')?;
    let (sitem, rest) = w[4].split_once('.')?;
    let (sub, sflags) = rest.split_once('/')?;
    let hex = |s: &str| u32::from_str_radix(s, 16).unwrap();
    Some((step, (x.parse().unwrap(), y.parse().unwrap()), (item.parse().unwrap(), hex(flags)), (sitem.parse().unwrap(), sub.parse().unwrap(), hex(sflags))))
}

/// #1526: at each place of item 1's row (and below the rows), in every
/// view, with and without images, check boxes and
/// LVS_EX_FULLROWSELECT, both versions: LVM_HITTEST, LVM_SUBITEMHITTEST,
/// and a click's, a double click's, a right click's and a drag's (#1541:
/// 40 down) notifications and selection, replayed from Windows Server
/// 2025 (Server 2022 the same; `scripts/windows-oracle/lv1066.c` round
/// lv1526, run 51253222556, `testdata/lv1526*-windows.txt`). Before each,
/// item 3 selected and focused, the list with the focus. Not compared:
/// the row sweeps (the ends of the labels' text, Segoe UI's on Windows,
/// OTW's Selawik narrower).
#[test]
fn a_row_is_hit_and_clicked_as_windows() {
    let mut wrong = Vec::new();
    let mut counts = Vec::new();
    for (oracle, v6) in [(include_str!("../../testdata/lv1526-windows.txt"), false), (include_str!("../../testdata/lv1526v6-windows.txt"), true)] {
        let (ctx, mut program, first) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        user::destroy_window(&ctx, program, first);
        let (mut lv, mut name, mut boxes) = (0, String::new(), false);
        // The step compared: its name, Windows' notifications, OTW's.
        let mut pending: Option<(String, Vec<String>, Vec<String>)> = None;
        let (mut steps, mut told, mut hits) = (0, 0, 0);
        for line in oracle.lines() {
            if let Some(run) = line.strip_prefix("lv1526: ") {
                if run.starts_with("double-click") {
                    continue;
                }
                if lv != 0 {
                    user::destroy_window(&ctx, program, lv);
                }
                name = run.to_string();
                lv = start(&ctx, program, run);
                boxes = run.contains('C');
                continue;
            }
            if lv == 0 {
                continue;
            }
            if let Some(told_line) = line.strip_prefix("    ") {
                if let (Some((_, theirs, _)), Some(t)) = (pending.as_mut(), told_of(told_line)) {
                    theirs.push(t);
                }
                continue;
            }
            let Some(rest) = line.strip_prefix("  ") else { continue };
            if let Some(items) = rest.strip_prefix("items: ") {
                let Some((step, theirs, ours)) = pending.take() else { continue };
                if ours != theirs {
                    wrong.push(format!("version 6 {v6}, {name}: {step}: told {ours:?} for {theirs:?}"));
                }
                told += theirs.len();
                let ours = items_line(&ctx, program, lv, boxes, 6);
                if ours != items {
                    wrong.push(format!("version 6 {v6}, {name}: {step}: items {ours} for {items}"));
                }
                steps += 1;
                continue;
            }
            let Some((step, point, hit, sub_hit)) = place_line(rest) else { continue };
            let action = step.chars().nth(1).unwrap();
            // (Each place's hit tests once, with its click.)
            if action == 'c' {
                let ours = hit_test(&ctx, program, lv, point.0, point.1, false);
                if (ours.0, ours.2) != hit {
                    wrong.push(format!("version 6 {v6}, {name}: {step}: LVM_HITTEST at {point:?} found {:?} for {hit:?}", (ours.0, ours.2)));
                }
                let ours = hit_test(&ctx, program, lv, point.0, point.1, true);
                if ours != sub_hit {
                    wrong.push(format!("version 6 {v6}, {name}: {step}: LVM_SUBITEMHITTEST at {point:?} found {ours:?} for {sub_hit:?}"));
                }
                hits += 1;
            }
            super::list_selection::set_item_state(&ctx, program, lv, u32::MAX, 0, 3);
            super::list_selection::set_item_state(&ctx, program, lv, 3, 3, 3);
            listview_proc(&ctx, program, lv, 0x1043, 0, 3);
            user::set_focus(&ctx, program, lv);
            program.seen.clear();
            act(&ctx, program, lv, action, point);
            pending = Some((step.to_string(), Vec::new(), told_by_otw(program)));
        }
        counts.push((steps, told, hits));
    }
    assert!(wrong.is_empty(), "{} wrong ({counts:?}):\n{}", wrong.len(), wrong.iter().take(80).cloned().collect::<Vec<_>>().join("\n"));
    // (Clicks, double clicks and right clicks compared; Windows'
    // notifications in them; places hit-tested.)
    assert_eq!(counts, [(328, 2214, 82), (328, 2283, 82)]);
}

/// #1526: version 6's report view names the row clicked right of its
/// label's text in NM_CLICK, NM_DBLCLK and NM_RCLICK, selects nothing
/// there and takes the selection away; version 5 names no item.
#[test]
fn version_6_names_the_row_clicked_past_its_label() {
    for v6 in [false, true] {
        let (ctx, mut program, first) = program_list(8, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        user::destroy_window(&ctx, program, first);
        let lv = start(&ctx, program, "r");
        let y = { let r = super::list_icons::lv_rect(&ctx, program, lv, 1, 0); (r.1 + r.3) / 2 };
        assert_eq!(told_item(&ctx, program, lv, 90, y), if v6 { 1 } else { -1 });
        // (The second column and below the rows: no item in both.)
        assert_eq!(told_item(&ctx, program, lv, 120, y), -1);
        assert_eq!(told_item(&ctx, program, lv, 10, 150), -1);
        for action in ['c', 'd', 'm'] {
            super::list_selection::set_item_state(&ctx, program, lv, 3, 3, 3);
            user::set_focus(&ctx, program, lv);
            program.seen.clear();
            act(&ctx, program, lv, action, (90, y));
            let told: Vec<String> = told_by_otw(program).into_iter().filter(|t| t.starts_with("NM_") || t.starts_with("LVN_ITEMACTIVATE")).collect();
            let item = if v6 { 1 } else { -1 };
            let want = match action {
                'c' => vec![format!("NM_CLICK {item}.0")],
                'd' => vec![format!("NM_CLICK {item}.0"), format!("NM_DBLCLK {item}.0")],
                _ => vec![format!("NM_RCLICK {item}.0")],
            };
            assert_eq!(told, want, "version 6 {v6}, {action}");
            assert_eq!(items_line(&ctx, program, lv, false, 6), "0: 1: 2: 3:f 4: 5: mark 3 count 0", "version 6 {v6}, {action}");
        }
    }
}
