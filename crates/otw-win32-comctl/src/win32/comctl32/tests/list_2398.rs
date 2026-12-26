//! #2398: a click on the label of a selected item of a list view with
//! the keyboard focus selects the item again when the double-click time
//! is over, by the list's own timer, against Windows' lines
//! (`scripts/windows-oracle/lv2398.c`, sections "click" and "after", run
//! 51933430720, Windows Server 2025 x64;
//! `testdata/lv2398click-windows.txt` is version 5's parts,
//! `lv2398clickv6-windows.txt` version 6's that are not version 5's).
//!
//! The kept lines are replayed as they are: each "create" makes the
//! probe's list with its item focused and selected, each line under it
//! (a click, a character, a key, a message; "later" is the double-click
//! time waited out: the list's timer, when it has one, comes) is done to
//! OTW's list, and what the list then tells its parent and its focused
//! item, selection, selection mark and top row are compared with the
//! lines under it. Nothing here waits or reads a clock.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_2377::{focus, probe_list, state};
use super::list_icons::lv_rect;
use super::*;
use super::super::listview_change::reselected;
use super::super::listview_header::EDIT_TIMER;

const V5: &str = include_str!("../../testdata/lv2398click-windows.txt");
const V6: &str = include_str!("../../testdata/lv2398clickv6-windows.txt");

const LVS_SHOWSELALWAYS: u32 = 0x8;
const LVS_EDITLABELS: u32 = 0x200;

/// One line done to a list, the notifications under it and the last
/// state under it.
#[derive(Debug)]
struct Step<'a> {
    line: &'a str,
    notes: Vec<&'a str>,
    after: Option<&'a str>,
}

/// A "create" and its steps.
#[derive(Debug)]
struct Part<'a> {
    name: &'a str,
    start: i32,
    steps: Vec<Step<'a>>,
}

fn parts(oracle: &str) -> Vec<Part<'_>> {
    let mut out = Vec::<Part>::new();
    for line in oracle.lines().filter(|l| l.starts_with(' ')) {
        if let Some(rest) = line.strip_prefix("  create ") {
            let (name, start) = rest.split_once(" from ").unwrap();
            out.push(Part { name, start: start.parse().unwrap(), steps: Vec::new() });
        } else if let Some(rest) = line.strip_prefix("    -> ") {
            out.last_mut().unwrap().steps.last_mut().unwrap().after = Some(rest);
        } else if let Some(rest) = line.strip_prefix("    notify ") {
            out.last_mut().unwrap().steps.last_mut().unwrap().notes.push(rest.split_once(' ').unwrap().1);
        } else if !line.starts_with("    ") {
            out.last_mut().unwrap().steps.push(Step { line: line.trim(), notes: Vec::new(), after: None });
        }
    }
    out
}

/// A kept notification without where the pointer was (the rows of the
/// two versions are not the same height).
fn short(note: &str) -> String {
    note.split(" pt ").next().unwrap().to_string()
}

/// What the parent was told since the last time, as the probe prints
/// it: the changes, the clicks and a label's edit.
fn told(program: &mut Program) -> Vec<String> {
    program.asked.clear();
    program.asked_states.clear();
    core::mem::take(&mut program.seen)
        .into_iter()
        .filter_map(|Seen(code, a, b, more)| match code {
            -101 => {
                let more = more.unwrap();
                let (new, old) = more.split_once(' ').unwrap();
                Some(format!("LVN_ITEMCHANGED item {a} sub {b} new {new} old {old}"))
            }
            -2 => Some(format!("NM_CLICK item {a} sub {b}")),
            -3 => Some(format!("NM_DBLCLK item {a} sub {b}")),
            -5 => Some(format!("NM_RCLICK item {a} sub {b}")),
            -114 => Some(format!("LVN_ITEMACTIVATE item {a} sub {b}")),
            -105 | -175 => Some("LVN_BEGINLABELEDITA".to_string()),
            _ => None,
        })
        .collect()
}

/// Whether the list waits for its timer.
fn waits(ctx: &ApiContext, list: u32) -> bool {
    ctx.shared.borrow().gui.timers.iter().any(|t| t.hwnd == list && t.id == u64::from(EDIT_TIMER))
}

/// A part replayed: what differs, in words.
fn replay(ptr_size: u32, v6: bool, part: &Part) -> Vec<String> {
    let style = LVS_REPORT | if part.name.ends_with("-plain") { 0 } else { LVS_SHOWSELALWAYS } | if part.name.ends_with("-edit") { LVS_EDITLABELS } else { 0 };
    let (ctx, mut program, list) = probe_list(ptr_size, v6, style, 45, 200, part.start);
    let program = &mut program;
    if part.name.ends_with("-many") {
        set_item_state(&ctx, program, list, 1, 2, 2);
        set_item_state(&ctx, program, list, 3, 2, 2);
    }
    told(program);
    let what = format!("{} {} {}", if v6 { "v6" } else { "v5" }, ptr_size, part.name);
    let mut wrong = Vec::new();
    let mut time = 5000u32;
    // Where an item's label is clicked, as the probe's.
    let label = |ctx: &ApiContext, program: &mut Program, item: u32| {
        let (l, t, _, b) = lv_rect(ctx, program, list, item, 2);
        at(l + 6, (t + b) / 2)
    };
    for step in &part.steps {
        let words: Vec<&str> = step.line.split(' ').collect();
        match words[..] {
            ["click", how, ..] => {
                let item = if words[2] == "item" { words[3].parse().unwrap() } else { 2 };
                assert!(matches!(how, "sent" | "real"), "{what}: {}", step.line);
                let point = label(&ctx, program, item);
                send(&ctx, program, list, 0x0201, 1, point);
                send(&ctx, program, list, 0x0202, 0, point);
            }
            ["double", "click", ..] => {
                let point = label(&ctx, program, 2);
                send(&ctx, program, list, 0x0203, 1, point);
                send(&ctx, program, list, 0x0202, 0, point);
            }
            // The double-click time waited out: the timer comes, when
            // the list has one.
            ["later"] => {
                if waits(&ctx, list) {
                    send(&ctx, program, list, 0x0113, EDIT_TIMER, 0);
                }
            }
            ["char", ..] => {
                time += 100;
                ctx.shared.borrow_mut().gui.message_time = time;
                send(&ctx, program, list, 0x0102, step.line.strip_prefix("char '").unwrap().chars().next().unwrap() as u32, 1);
            }
            [_, "key", key] => {
                send(&ctx, program, list, 0x0100, key.parse().unwrap(), 1);
                send(&ctx, program, list, 0x0101, key.parse().unwrap(), 0xC000_0001);
            }
            ["the", "focus", "away"] => focus(&ctx, program, list, false),
            ["the", "focus", "away", "and", "back"] => {
                focus(&ctx, program, list, false);
                focus(&ctx, program, list, true);
            }
            ["LVM_SETITEMSTATE", "5", "focused", ..] => {
                set_item_state(&ctx, program, list, u32::MAX, 0, 2);
                set_item_state(&ctx, program, list, 5, 3, 3);
            }
            ["LVM_SETITEMSTATE", "2", "not", "selected"] => {
                set_item_state(&ctx, program, list, 2, 0, 2);
            }
            ["LVM_SETITEMSTATE", "5", "selected", "too"] => {
                set_item_state(&ctx, program, list, 5, 2, 2);
            }
            ["LVM_ENSUREVISIBLE", item] => {
                listview_proc(&ctx, program, list, 0x1013, item.parse().unwrap(), 0);
            }
            ["LVM_DELETEITEM", item] => {
                listview_proc(&ctx, program, list, 0x1008, item.parse().unwrap(), 0);
            }
            ["WM_VSCROLL", "SB_LINEDOWN"] => {
                send(&ctx, program, list, 0x0115, 1, 0);
            }
            ["WM_LBUTTONUP", "off", "the", "item"] => {
                send(&ctx, program, list, 0x0202, 0, at(250, 150));
            }
            ["a", "right", "click", ..] => {
                send(&ctx, program, list, 0x0204, 2, at(30, 59));
            }
            _ => panic!("{what}: {}", step.line),
        }
        let theirs: Vec<String> = step.notes.iter().map(|n| short(n)).collect();
        let ours = told(program);
        if ours != theirs {
            wrong.push(format!("{what}: {}:\n  Windows: {theirs:#?}\n  OTW: {ours:#?}", step.line));
        }
        if let Some(after) = step.after {
            let ours = state(&ctx, program, list, false);
            if ours != after {
                wrong.push(format!("{what}: {}: -> {after}, OTW's {ours}", step.line));
            }
        }
        told(program);
    }
    wrong
}

fn judge(wrong: Vec<String>) {
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
}

/// Version 5, both layouts: a click on the label of a selected item
/// tells of nothing but NM_CLICK; the list's timer then selects the
/// focused item again, whichever it is by then; another click, a double
/// click, a right click, an item deleted and WM_VSCROLL forget it.
#[test]
fn a_click_on_a_selected_label_selects_again_when_the_timer_comes() {
    let mut wrong = Vec::new();
    let parts = parts(V5);
    assert_eq!(parts.len(), 7 + 18);
    for part in &parts {
        for ptr_size in [4, 8] {
            wrong.extend(replay(ptr_size, false, part));
        }
    }
    judge(wrong);
}

/// Version 6: its own parts (the item clicked is selected again while it
/// still has the focus, and not with others selected), and version 5's
/// that it printed the same.
#[test]
fn version_6_selects_the_clicked_item_again_while_it_has_the_focus() {
    let mut wrong = Vec::new();
    let own = parts(V6);
    assert_eq!(own.len(), 3 + 10);
    // (Version 6's too, the same but for where the click is; "scroll"
    // goes to another top row and "real-many" and "sent-many" are its
    // own.)
    const SAME: [&str; 12] = ["sent-away", "real-plain", "real-clicked", "sent-typed", "char-none", "key-shift", "double", "focus-away", "focus-back", "state-more", "up-off", "nothing"];
    let shared: Vec<Part> = parts(V5).into_iter().filter(|p| SAME.contains(&p.name) && !own.iter().any(|o| o.name == p.name)).collect();
    assert_eq!(shared.len(), 11);
    for part in own.iter().chain(&shared) {
        for ptr_size in [4, 8] {
            wrong.extend(replay(ptr_size, true, part));
        }
    }
    judge(wrong);
}

/// Which item the timer selects again.
#[test]
fn the_timer_selects_the_focused_item_again() {
    // Version 5: the focused item, whichever ("char-found": item 5 after
    // a character went there from item 2).
    assert_eq!(reselected(false, 2, Some(2)), Some(2));
    assert_eq!(reselected(false, 2, Some(5)), Some(5));
    assert_eq!(reselected(false, 2, None), None);
    // Version 6: the item clicked, while it has the focus.
    assert_eq!(reselected(true, 2, Some(2)), Some(2));
    assert_eq!(reselected(true, 2, Some(5)), None);
    assert_eq!(reselected(true, 2, None), None);
}

/// The timer is the double-click time long (lv2398.c "after": 500 ms,
/// and "quick", after SetDoubleClickTime(200), 200).
#[test]
fn the_timer_is_the_double_click_time_long() {
    for wait in [500, 200] {
        user::session_small::set_double_click_time(wait);
        let (ctx, mut program, list) = probe_list(4, false, LVS_REPORT | LVS_SHOWSELALWAYS, 45, 200, 2);
        let (l, t, _, b) = lv_rect(&ctx, &mut program, list, 2, 2);
        send(&ctx, &mut program, list, 0x0201, 1, at(l + 6, (t + b) / 2));
        let long = ctx.shared.borrow().gui.timers.iter().find(|t| t.hwnd == list && t.id == u64::from(EDIT_TIMER)).map(|t| t.interval);
        assert_eq!(long, Some(wait));
    }
    user::session_small::set_double_click_time(0);
}
