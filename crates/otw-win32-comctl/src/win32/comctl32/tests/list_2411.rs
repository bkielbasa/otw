//! #2411: the LVN_BEGINSCROLL and LVN_ENDSCROLL version 6's list view
//! sends when its scroll bars, the wheel, LVM_SCROLL or a report's Left
//! and Right keys scroll it, against Windows' lines
//! (`scripts/windows-oracle/lv2410.c` section "scroll", run
//! 51939081007, Windows Server 2025 x64, comctl32 6.16;
//! `testdata/lv2410scrollv6-windows.txt`).
//!
//! Each kept part is replayed: the probe's list is made (45 items,
//! columns of 260, 80 and 60 in a window 320 x 200), each step is sent
//! to OTW's list, and the notifications with their dx and dy, the
//! answer, the focused item, the top index, the origin and the bars
//! are compared with the lines under it. Version 5 sent no notification
//! in any part of the same run, and OTW's sends none.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_2410::plain;
use super::list_selection::set_item_state;
use super::*;

const V6: &str = include_str!("../../testdata/lv2410scrollv6-windows.txt");

const CODES: [&str; 9] = ["SB_LINEUP", "SB_LINEDOWN", "SB_PAGEUP", "SB_PAGEDOWN", "SB_THUMBPOSITION", "SB_THUMBTRACK", "SB_TOP", "SB_BOTTOM", "SB_ENDSCROLL"];

/// The notifications the parent was sent since the last time, as the
/// probe prints them after "notify NAME ".
fn told(program: &mut Program) -> Vec<String> {
    core::mem::take(&mut program.seen)
        .into_iter()
        .filter_map(|Seen(code, dx, dy, _)| match code {
            -180 => Some(format!("LVN_BEGINSCROLL dx {dx} dy {dy}")),
            -181 => Some(format!("LVN_ENDSCROLL dx {dx} dy {dy}")),
            _ => None,
        })
        .collect()
}

/// The probe's `where`: "-> ANSWER focus F top T origin X Y v ... h ...".
fn place(ctx: &ApiContext, program: &mut Program, list: u32, answer: u32) -> String {
    let focused = listview_proc(ctx, program, list, 0x100C, u32::MAX, 1) as i32;
    let top = listview_proc(ctx, program, list, 0x1027, 0, 0) as i32;
    let mut line = format!("-> {answer} focus {focused} top {top}");
    let at = 0x5_3000;
    program.write_bytes(at, &[0; 8]).unwrap();
    if listview_proc(ctx, program, list, 0x1029, 0, at) != 0 {
        line.push_str(&format!(" origin {} {}", program.read_u32(at).unwrap() as i32, program.read_u32(at + 4).unwrap() as i32));
    }
    let window = ctx.shared.borrow().gui.window(list).map(|w| (w.style, w.scroll)).unwrap();
    for (tag, bar, style) in [("v", 1, user::WS_VSCROLL), ("h", 0, user::WS_HSCROLL)] {
        let (min, max, pos, page) = window.1[bar];
        if window.0 & style != 0 {
            line.push_str(&format!(" {tag} {min}..{max} page {page} pos {pos}"));
        } else {
            line.push_str(&format!(" {tag} -"));
        }
    }
    line
}

/// The parts: each a name and its steps (the step's line, the
/// notifications under it, the "->" line).
fn parts() -> Vec<(&'static str, Vec<(&'static str, Vec<&'static str>, &'static str)>)> {
    let mut out = Vec::<(&str, Vec<(&str, Vec<&str>, &str)>)>::new();
    for line in V6.lines().filter(|l| l.starts_with("  ") && !l.starts_with("  (")) {
        if let Some(name) = line.strip_prefix("  create ") {
            out.push((name, vec![("create", Vec::new(), "")]));
        } else if let Some(under) = line.strip_prefix("    ") {
            let (name, steps) = out.last_mut().unwrap();
            let step = steps.last_mut().unwrap();
            match under.strip_prefix("notify ").and_then(|rest| rest.strip_prefix(*name)) {
                Some(note) => step.1.push(note.trim()),
                None => step.2 = under,
            }
        } else {
            out.last_mut().unwrap().1.push((line.trim(), Vec::new(), ""));
        }
    }
    out
}

/// A part replayed in version `v6`: what differs, in words.
fn replay(ptr_size: u32, v6: bool, name: &str, steps: &[(&str, Vec<&str>, &str)]) -> Vec<String> {
    let view = match name {
        "report" => LVS_REPORT,
        "icon" => 0,
        "small" => 2,
        _ => 3,
    };
    let (ctx, mut program, list) = plain(ptr_size, v6, view, (320, 200), 45, (0, 0));
    let program = &mut program;
    // (The probe's first column is 260 wide.)
    if view == LVS_REPORT {
        listview_proc(&ctx, program, list, 0x101E, 0, 260);
    }
    listview_proc(&ctx, program, list, 0x000F, 0, 0);
    told(program);
    let what = format!("{} {ptr_size} {name}", if v6 { "v6" } else { "v5" });
    let mut wrong = Vec::new();
    let mut keyed = false;
    for (line, notes, after) in steps {
        let words: Vec<&str> = line.split(' ').collect();
        let number = |word: &str| word.parse::<i32>().unwrap() as u32;
        let answer = match words[..] {
            ["create"] => 0,
            [bar @ ("WM_VSCROLL" | "WM_HSCROLL"), code, pos] => {
                let code = CODES.iter().position(|c| *c == code).unwrap() as u32;
                listview_proc(&ctx, program, list, if bar == "WM_VSCROLL" { 0x0115 } else { 0x0114 }, code | number(pos) << 16, 0)
            }
            [wheel @ ("WM_MOUSEWHEEL" | "WM_MOUSEHWHEEL"), delta] => {
                listview_proc(&ctx, program, list, if wheel == "WM_MOUSEWHEEL" { 0x020A } else { 0x020E }, (number(delta) & 0xFFFF) << 16, 0)
            }
            ["LVM_SCROLL", dx, dy] => listview_proc(&ctx, program, list, 0x1014, number(dx), number(dy)),
            ["LVM_ENSUREVISIBLE", item] => listview_proc(&ctx, program, list, 0x1013, number(item), 0),
            ["key", key] => {
                // (The probe focuses and selects item 0 before its keys.)
                if !keyed {
                    keyed = true;
                    set_item_state(&ctx, program, list, 0, 3, 3);
                    listview_proc(&ctx, program, list, 0x000F, 0, 0);
                    told(program);
                }
                send(&ctx, program, list, 0x0100, number(key), 1);
                send(&ctx, program, list, 0x0101, number(key), 0xC000_0001);
                0
            }
            _ => panic!("{what}: {line}"),
        };
        listview_proc(&ctx, program, list, 0x000F, 0, 0);
        let sent = told(program);
        let ours = place(&ctx, program, list, answer);
        if !v6 {
            if !sent.is_empty() {
                wrong.push(format!("{what}: {line}: {sent:?}"));
            }
            continue;
        }
        if sent != *notes {
            wrong.push(format!("{what}: {line}:\n  Windows: {notes:?}\n  OTW:     {sent:?}"));
        }
        if ours != *after {
            wrong.push(format!("{what}: {line}:\n  Windows: {after}\n  OTW:     {ours}"));
        }
    }
    wrong
}

fn all(v6: bool) -> Vec<String> {
    let parts = parts();
    assert_eq!(parts.iter().map(|(name, steps)| (*name, steps.len())).collect::<Vec<_>>(), [("report", 73), ("icon", 37), ("list", 45)]);
    let mut wrong = Vec::new();
    for ptr_size in [4, 8] {
        for (name, steps) in &parts {
            wrong.extend(replay(ptr_size, v6, name, steps));
        }
    }
    wrong
}

#[test]
fn version_6_tells_of_what_scrolls_it_as_windows_does() {
    let wrong = all(true);
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn version_5_tells_of_no_scrolling() {
    let wrong = all(false);
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}

/// The notifications of one message to a version 6 list of `view`.
fn one(view: u32, msg: u32, wparam: u32, lparam: u32) -> Vec<String> {
    let (ctx, mut program, list) = plain(8, true, view, (320, 200), 45, (0, 0));
    if view == LVS_REPORT {
        listview_proc(&ctx, &mut program, list, 0x101E, 0, 260);
    }
    listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
    told(&mut program);
    listview_proc(&ctx, &mut program, list, msg, wparam, lparam);
    told(&mut program)
}

#[test]
fn a_reports_bars_tell_of_the_rows_and_pixels_they_moved() {
    // A line down, a page down, to the bottom: rows.
    assert_eq!(one(LVS_REPORT, 0x0115, 1, 0), ["LVN_BEGINSCROLL dx 0 dy 1", "LVN_ENDSCROLL dx 0 dy 1"]);
    assert_eq!(one(LVS_REPORT, 0x0115, 3, 0), ["LVN_BEGINSCROLL dx 0 dy 8", "LVN_ENDSCROLL dx 0 dy 8"]);
    assert_eq!(one(LVS_REPORT, 0x0115, 7, 0), ["LVN_BEGINSCROLL dx 0 dy 37", "LVN_ENDSCROLL dx 0 dy 37"]);
    // Across: pixels.
    assert_eq!(one(LVS_REPORT, 0x0114, 1, 0), ["LVN_BEGINSCROLL dx 6 dy 0", "LVN_ENDSCROLL dx 6 dy 0"]);
    // Nothing moved: nothing told.
    assert!(one(LVS_REPORT, 0x0115, 0, 0).is_empty());
    assert!(one(LVS_REPORT, 0x0115, 8, 0).is_empty());
    assert!(one(LVS_REPORT, 0x0114, 0, 0).is_empty());
}

#[test]
fn lvm_scroll_tells_even_of_no_move() {
    assert_eq!(one(LVS_REPORT, 0x1014, 0, 0), ["LVN_BEGINSCROLL dx 0 dy 0", "LVN_ENDSCROLL dx 0 dy 0"]);
    assert_eq!(one(LVS_REPORT, 0x1014, 0, 40), ["LVN_BEGINSCROLL dx 0 dy 2", "LVN_ENDSCROLL dx 0 dy 2"]);
    // A list view refuses one down, and tells nothing.
    assert!(one(3, 0x1014, 0, 40).is_empty());
    assert_eq!(one(3, 0x1014, 0, 0), ["LVN_BEGINSCROLL dx 0 dy 0", "LVN_ENDSCROLL dx 0 dy 0"]);
}

#[test]
fn the_wheel_across_scrolls_a_report_three_lines() {
    assert_eq!(one(LVS_REPORT, 0x020E, 120 << 16, 0), ["LVN_BEGINSCROLL dx 18 dy 0", "LVN_ENDSCROLL dx 18 dy 0"]);
    // (And large icons down.)
    assert_eq!(one(0, 0x020E, 120 << 16, 0), ["LVN_BEGINSCROLL dx 0 dy 63", "LVN_ENDSCROLL dx 0 dy 63"]);
}
