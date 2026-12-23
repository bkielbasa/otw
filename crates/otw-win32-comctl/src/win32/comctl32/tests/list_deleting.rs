//! A list view's LVN_INSERTITEM, LVN_DELETEITEM and LVN_DELETEALLITEMS,
//! and the LVN_ITEMCHANGING and LVN_ITEMCHANGED around them, replayed
//! from Windows (#1524).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The window holding a run's list, the program's (its procedure is the
/// parent's), as lv1066.c's `host1524`.
const HOST: u32 = 0x180;

/// Windows' line of a notification, as compared: LVN_ITEMCHANGING ("ING
/// item new/old"), LVN_ITEMCHANGED ("ED ..."), and LVN_INSERTITEM,
/// LVN_DELETEITEM and LVN_DELETEALLITEMS whole but for "window 1" and the
/// parent's answer. Not the list's and its window's WM_DESTROY and
/// WM_NCDESTROY.
fn told_of(line: &str) -> Option<String> {
    let w: Vec<&str> = line.split_whitespace().collect();
    Some(match w[0] {
        "LVN_ITEMCHANGING" | "LVN_ITEMCHANGED" => {
            assert_eq!(w[6], "8", "uChanged LVIF_STATE: {line}");
            format!("{} {} {}/{}", if w[0] == "LVN_ITEMCHANGING" { "ING" } else { "ED" }, w[2], w[8], w[10])
        }
        "LVN_INSERTITEM" | "LVN_DELETEITEM" | "LVN_DELETEALLITEMS" => line[..line.find(" window ").unwrap()].to_string(),
        _ => return None,
    })
}

/// What OTW's list told its parent, as `told_of` keeps Windows'.
fn told_by_otw(program: &mut Program) -> Vec<String> {
    core::mem::take(&mut program.seen)
        .into_iter()
        .filter_map(|s| {
            let name = match s.0 {
                -100 | -101 => return Some(format!("{} {} {}", if s.0 == -100 { "ING" } else { "ED" }, s.1, s.3.unwrap_or_default().replace(' ', "/"))),
                -102 => "LVN_INSERTITEM",
                -103 => "LVN_DELETEITEM",
                -104 => "LVN_DELETEALLITEMS",
                _ => return None,
            };
            Some(format!("{name} item {} sub {} {}", s.1, s.2, s.3.unwrap_or_default()))
        })
        .collect()
}

/// lv1066.c's `items1524` line of OTW's list.
fn items_line(ctx: &ApiContext, program: &mut Program, lv: u32) -> String {
    let count = listview_proc(ctx, program, lv, 0x1004, 0, 0) as usize;
    let mut line = format!("count {count}");
    let item = 0x5_8000;
    for i in 0..count.min(8) {
        for (field, value) in [(0, 4 | 8), (1, i as u32), (3, 0), (4, 3), (8, 0)] {
            View::new(program, &LVITEM, item).set(program, field, value);
        }
        listview_proc(ctx, program, lv, 0x104B, 0, item);
        let view = View::new(program, &LVITEM, item);
        let (state, param) = (view.get32(program, 3), view.get32(program, 8));
        line += &format!(" {i}:{param:x}{}{}", if state & 2 != 0 { "s" } else { "" }, if state & 1 != 0 { "f" } else { "" });
    }
    line + &format!(" mark {}", listview_proc(ctx, program, lv, 0x1042, 0, 0) as i32)
}

use crate::win32::x64::{View, LVITEM};

/// LVM_INSERTITEMW of an item labelled "Item {lParam:x}" at `at`; lv1066.c's
/// "inserted at" line.
fn insert(ctx: &ApiContext, program: &mut Program, lv: u32, at: u32, param: u32) -> String {
    let text = 0x6_8000;
    program.write_bytes(text, &crate::win32::nt6::testing::wide(&format!("Item {param:x}"))).unwrap();
    let item = 0x5_1000;
    for (field, value) in [(0, 1 | 4), (1, at), (2, 0), (5, text), (8, param)] {
        View::new(program, &LVITEM, item).set(program, field, value);
    }
    let answer = listview_proc(ctx, program, lv, 0x104D, 0, item) as i32;
    format!("inserted at {at} answers {answer}")
}

/// Makes a run's list as lv1066.c's `lv1524` does: r report with a
/// column of 100, i large icons; W LVS_OWNERDATA, O LVS_SORTASCENDING; in
/// a window of its own.
fn start(ctx: &ApiContext, program: &mut Program, spec: &str) -> u32 {
    let mut style = if spec.starts_with('i') { LVS_ICON } else { LVS_REPORT } | 0x0040 | 0x0100;
    if spec.contains('W') {
        style |= LVS_OWNERDATA;
    }
    if spec.contains('O') {
        style |= LVS_SORTASCENDING;
    }
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: HOST, parent: PARENT, style: 0x5000_0000, wndproc: PARENT_PROC, width: 400, height: 300, visible: true, class: "Program".into(), ..Default::default() });
    let params = user::CreateParams { class: "SysListView32".into(), style: 0x5000_0000 | style, parent: HOST, width: 300, height: 200, ..Default::default() };
    let lv = user::create_window(ctx, program, params);
    if style & LVS_REPORT != 0 {
        fill(ctx, program, lv, &[("Name", 100)], &[]);
    }
    lv
}

/// What a step does in OTW (lv1066.c's `step1524`): its notifications
/// and the lines it prints, in order ("inserted at", "answers", D's and
/// Q's windows), and whether the list is still there.
fn step(ctx: &ApiContext, program: &mut Program, lv: u32, step: &str) -> (Vec<String>, bool) {
    let mut lines = Vec::new();
    let number = || step[1..].parse::<i32>().unwrap_or(0);
    match &step[..1] {
        "F" if step.len() == 1 => {
            for i in 0..6 {
                let line = insert(ctx, program, lv, i, 0x100 + i);
                lines.extend(told_by_otw(program));
                lines.push(line);
            }
        }
        "i" => {
            let line = insert(ctx, program, lv, number() as u32, 0x200 + number() as u32);
            lines.extend(told_by_otw(program));
            lines.push(line);
        }
        "A" => {
            super::list_selection::set_item_state(ctx, program, lv, u32::MAX, 0, 3);
            super::list_selection::set_item_state(ctx, program, lv, 1, 2, 2);
            super::list_selection::set_item_state(ctx, program, lv, 2, 3, 3);
            program.seen.clear();
        }
        "F" | "S" => {
            super::list_selection::set_item_state(ctx, program, lv, u32::MAX, 0, 3);
            let bits = if step.starts_with('S') { 3 } else { 1 };
            super::list_selection::set_item_state(ctx, program, lv, number() as u32, bits, bits);
            listview_proc(ctx, program, lv, 0x1043, 0, number() as u32);
            program.seen.clear();
        }
        "P" => {
            program.answers.insert(-104, number() as u32);
        }
        "d" | "x" | "c" | "o" => {
            let answer = match &step[..1] {
                "d" => listview_proc(ctx, program, lv, 0x1008, number() as u32, 0),
                "x" => listview_proc(ctx, program, lv, 0x1009, 0, 0),
                "c" => listview_proc(ctx, program, lv, 0x102F, number() as u32, 0),
                _ => {
                    program.compare = Some(|a, b, _| if a < b { 1 } else if a > b { -1 } else { 0 });
                    listview_proc(ctx, program, lv, 0x1030, 0, COMPARE_PROC)
                }
            };
            lines.extend(told_by_otw(program));
            lines.push(format!("{step} answers {}", answer as i32));
        }
        _ => {
            user::destroy_window(ctx, program, if step == "D" { lv } else { HOST });
            lines.extend(told_by_otw(program));
            lines.push(format!("{step}: list a window {}, its window {}", u8::from(user::is_window(ctx, lv)), u8::from(user::is_window(ctx, HOST))));
            return (lines, false);
        }
    }
    lines.extend(told_by_otw(program));
    (lines, true)
}

/// #1524: what a list tells its parent as its items come and go, replayed
/// from Windows Server 2025 (Server 2022 the same, both comctl32 versions
/// the same; `scripts/windows-oracle/lv1066.c` round lv1524, run
/// 51249504513, and lv1524 b, run 51249890410,
/// `testdata/lv1524*-windows.txt`): LVN_INSERTITEM once the item is in
/// (lParam 0; a sorted list's place), LVM_DELETEITEM's deselection, the
/// focus handed on, then LVN_DELETEITEM with the item still there,
/// LVM_DELETEALLITEMS' LVN_DELETEALLITEMS and, answered 0, LVN_DELETEITEM
/// from the last, WM_DESTROY's the same (of the list and of its window),
/// a virtual list's (none when destroyed), LVM_SETITEMCOUNT and
/// LVM_SORTITEMS telling nothing; after each step the count, the first
/// eight items' lParam, selection and focus, and the selection mark.
#[test]
fn items_inserted_and_deleted_are_told_as_windows() {
    let mut wrong = Vec::new();
    let mut counts = Vec::new();
    for (oracle, v6) in [
        (include_str!("../../testdata/lv1524-windows.txt"), false),
        (include_str!("../../testdata/lv1524v6-windows.txt"), true),
        (include_str!("../../testdata/lv1524b-windows.txt"), false),
        (include_str!("../../testdata/lv1524bv6-windows.txt"), true),
    ] {
        let (ctx, mut program, first) = program_list(8, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        program.asks_list = Some(ctx.clone());
        user::destroy_window(&ctx, program, first);
        let (mut lv, mut alive, mut name) = (0, false, String::new());
        // The step being compared: its name, Windows' notifications and
        // lines, OTW's.
        let mut pending: Option<(String, Vec<String>, Vec<String>)> = None;
        let (mut steps, mut told) = (0, 0);
        let finish = |pending: &mut Option<(String, Vec<String>, Vec<String>)>, name: &str, wrong: &mut Vec<String>, told: &mut usize| {
            if let Some((step, theirs, ours)) = pending.take() {
                if ours != theirs {
                    wrong.push(format!("version 6 {v6}, {name}: {step}:\n  ours   {ours:?}\n  theirs {theirs:?}"));
                }
                *told += theirs.len();
            }
        };
        for line in oracle.lines() {
            if let Some(run) = line.strip_prefix("lv1524: ") {
                finish(&mut pending, &name, &mut wrong, &mut told);
                if user::is_window(&ctx, HOST) {
                    user::destroy_window(&ctx, program, HOST);
                }
                program.answers.clear();
                name = run.to_string();
                lv = start(&ctx, program, run.split(' ').next().unwrap());
                alive = true;
                program.seen.clear();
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
                finish(&mut pending, &name, &mut wrong, &mut told);
                let ours = items_line(&ctx, program, lv);
                if ours != items {
                    wrong.push(format!("version 6 {v6}, {name}: items {ours} for {items}"));
                }
                program.seen.clear();
                continue;
            }
            if let Some(step_name) = rest.strip_suffix(':').filter(|s| !s.contains(' ')) {
                finish(&mut pending, &name, &mut wrong, &mut told);
                assert!(alive, "{name}: a step after the list went");
                program.seen.clear();
                let (ours, still) = step(&ctx, program, lv, step_name);
                alive = still;
                pending = Some((step_name.to_string(), Vec::new(), ours));
                steps += 1;
                continue;
            }
            // ("inserted at", "answers" and D's and Q's lines: in order
            // after the step's notifications.)
            if let Some((_, theirs, _)) = pending.as_mut() {
                theirs.push(rest.to_string());
            }
        }
        finish(&mut pending, &name, &mut wrong, &mut told);
        counts.push((steps, told));
    }
    assert!(wrong.is_empty(), "{} wrong ({counts:?}):\n{}", wrong.len(), wrong.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
    // (Steps compared; Windows' notifications and lines in them.)
    assert_eq!(counts, [(68, 307), (68, 307), (41, 186), (41, 186)]);
}

/// #1524: a parent that frees what an item's lParam points to in
/// LVN_DELETEITEM hears each item's lParam once, whether the item goes by
/// LVM_DELETEITEM, LVM_DELETEALLITEMS or the list's WM_DESTROY; a parent
/// answering LVN_DELETEALLITEMS TRUE hears no LVN_DELETEITEM.
#[test]
fn every_items_lparam_is_told_deleted_once() {
    let (ctx, mut program, lv) = program_list(4, LVS_REPORT);
    let program = &mut program;
    fill(&ctx, program, lv, &[("Name", 100)], &[]);
    let freed = |program: &mut Program| -> Vec<u32> { core::mem::take(&mut program.seen).into_iter().filter(|s| s.0 == -103).map(|s| u32::from_str_radix(s.3.unwrap().rsplit(' ').next().unwrap(), 16).unwrap()).collect() };
    for i in 0..5 {
        insert(&ctx, program, lv, i, 0x300 + i);
    }
    super::list_selection::set_item_state(&ctx, program, lv, 1, 3, 3);
    program.seen.clear();
    listview_proc(&ctx, program, lv, 0x1008, 1, 0);
    let mut all = freed(program);
    listview_proc(&ctx, program, lv, 0x1009, 0, 0);
    all.extend(freed(program));
    for i in 0..3 {
        insert(&ctx, program, lv, i, 0x310 + i);
    }
    program.seen.clear();
    user::destroy_window(&ctx, program, lv);
    all.extend(freed(program));
    assert_eq!(all, [0x301, 0x304, 0x303, 0x302, 0x300, 0x312, 0x311, 0x310]);
    // Answered TRUE: LVN_DELETEALLITEMS alone, of LVM_DELETEALLITEMS and
    // of WM_DESTROY.
    let (ctx, mut program, lv) = program_list(8, LVS_REPORT);
    let program = &mut program;
    for i in 0..3 {
        insert(&ctx, program, lv, i, 0x320 + i);
    }
    program.answers.insert(-104, 1);
    program.seen.clear();
    listview_proc(&ctx, program, lv, 0x1009, 0, 0);
    insert(&ctx, program, lv, 0, 0x330);
    user::destroy_window(&ctx, program, lv);
    let codes: Vec<(i32, i32)> = program.seen.iter().filter(|s| (-104..=-102).contains(&s.0)).map(|s| (s.0, s.1)).collect();
    assert_eq!(codes, [(-104, -1), (-102, 0), (-104, -1)]);
}
