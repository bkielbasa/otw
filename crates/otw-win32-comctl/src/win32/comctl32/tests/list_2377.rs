//! #2377: a list view's type-ahead (WM_CHAR, LVN_INCREMENTALSEARCH,
//! LVN_ODFINDITEM), against Windows' lines
//! (`scripts/windows-oracle/lv2377.c`, run 51927488836, Windows Server
//! 2025 x64; `testdata/lv2377-windows.txt` is version 5's parts,
//! `lv2377v6-windows.txt` version 6's that are not version 5's).
//!
//! The kept lines are replayed as they are: each "create" makes the
//! probe's list of that name with its item focused and selected, each
//! line under it (a character, a key, a click, a message) is done to
//! OTW's list, and what the list then tells and asks its parent, and
//! its focused item, selection, selection mark and top row, are compared
//! with the lines under it. The characters come 100 ms apart by the
//! messages' times, which the test sets: nothing here waits or reads a
//! clock.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_icons::{lv_rect, sized_list};
use super::*;
use super::super::listview_search::{found_top, search_of, starts_with, Typed, TYPING_TIMEOUT};

const V5: &str = include_str!("../../testdata/lv2377-windows.txt");
const V6: &str = include_str!("../../testdata/lv2377v6-windows.txt");

const LVS_SINGLESEL: u32 = 0x4;
const LVS_SHOWSELALWAYS: u32 = 0x8;
const LVS_OWNERDATA: u32 = 0x1000;
const COUNT: u32 = 45;
/// The probe's first items; item 11's text is its parent's ("cb11.0").
const TEXTS: [Option<&str>; 14] = [
    Some("apple"), Some("Apricot"), Some("banana"), Some("berry"), Some("blue"), Some("cherry"), Some("avocado"), Some("b"), Some("Banana split"),
    Some("bbq"), Some("date"), None, Some("new york"), Some("new jersey"),
];

/// One line done to a list, and the lines under it.
#[derive(Debug)]
struct Step<'a> {
    line: &'a str,
    notes: Vec<&'a str>,
    after: &'a str,
}

/// A "create" and its steps.
#[derive(Debug)]
struct Part<'a> {
    section: &'a str,
    name: &'a str,
    start: i32,
    steps: Vec<Step<'a>>,
}

fn parts(oracle: &str) -> Vec<Part<'_>> {
    let (mut out, mut section) = (Vec::<Part>::new(), "");
    for line in oracle.lines().filter(|l| !l.starts_with('#')) {
        if !line.starts_with(' ') {
            section = line.trim_end_matches(':');
        } else if let Some(rest) = line.strip_prefix("  create ") {
            let (name, start) = rest.split_once(" from ").unwrap();
            out.push(Part { section, name, start: start.parse().unwrap(), steps: Vec::new() });
        } else if let Some(rest) = line.strip_prefix("    -> ") {
            out.last_mut().unwrap().steps.last_mut().unwrap().after = rest;
        } else if let Some(rest) = line.strip_prefix("    notify ") {
            out.last_mut().unwrap().steps.last_mut().unwrap().notes.push(rest.split_once(' ').unwrap().1);
        } else {
            out.last_mut().unwrap().steps.push(Step { line: line.trim(), notes: Vec::new(), after: "" });
        }
    }
    out
}

/// The notifications the replay compares: the search's, the changes,
/// what the parent is asked and the cache hints. (Not LVN_KEYDOWN, the
/// clicks' and the focus's, which other tests replay, nor version 6's
/// LVN_BEGINSCROLL and LVN_ENDSCROLL, "code -180", "code -181".)
fn compared(note: &str) -> bool {
    ["LVN_INCREMENTALSEARCH", "LVN_ODFINDITEM", "LVN_ITEMCHANGED", "LVN_GETDISPINFO", "LVN_ODCACHEHINT"].iter().any(|name| note.starts_with(name))
}

/// What the parent was told and asked since the last time, as the
/// probe prints it.
fn told(program: &mut Program) -> Vec<String> {
    let states = core::mem::take(&mut program.asked_states);
    let mut asked = core::mem::take(&mut program.asked).into_iter().zip(states);
    let (found, answer) = (program.found as i32, program.search_answer);
    core::mem::take(&mut program.seen)
        .into_iter()
        .filter_map(|Seen(code, a, b, more)| match code {
            -162 | -163 => Some(format!("LVN_INCREMENTALSEARCHA start {a} flags {b:x} {}{}", more.unwrap(), answer.map_or(String::new(), |n| format!(" answered {n}")))),
            -152 | -179 => Some(format!("LVN_ODFINDITEMA start {a} flags {b:x} text \"{}\" answered {found}", more.unwrap_or_default())),
            -150 | -177 => {
                let ((item, sub, mask, max), _) = asked.next().unwrap();
                Some(format!("LVN_GETDISPINFOA item {item} sub {sub} mask {mask:x} max {max}"))
            }
            -101 => {
                let more = more.unwrap();
                let (new, old) = more.split_once(' ').unwrap();
                Some(format!("LVN_ITEMCHANGED item {a} sub {b} new {new} old {old} changed 8 pt 0 0 lparam 0"))
            }
            -113 => Some(format!("LVN_ODCACHEHINT from {a} to {b}")),
            _ => None,
        })
        .collect()
}

/// The keyboard focus given to the list, or taken from it.
pub(super) fn focus(ctx: &ApiContext, program: &mut Program, list: u32, given: bool) {
    ctx.shared.borrow_mut().gui.focus_hwnd = if given { list } else { PARENT };
    send(ctx, program, list, if given { 0x0007 } else { 0x0008 }, PARENT, 0);
}

/// The probe's list `name` of a section (lv2377.c `fresh`): 320 x 200
/// with a client edge, LVS_SHOWSELALWAYS, a column of 200, 45 items (the
/// parent's in "virtual"), the keyboard focus, and item `start` focused
/// and selected.
fn fresh(ptr_size: u32, v6: bool, part: &Part) -> (ApiContext, Program, u32) {
    let view = match part.name {
        "icon-far" => 0,
        "small" => 2,
        "list-far" => 3,
        _ => LVS_REPORT,
    };
    let owner = part.section == "virtual";
    let style = view | LVS_SHOWSELALWAYS | if part.name == "single" { LVS_SINGLESEL } else { 0 } | if owner { LVS_OWNERDATA } else { 0 };
    let (ctx, mut program, list) = probe_list(ptr_size, v6, style, COUNT, 200, part.start);
    // The parts' own: three items selected; Shift held; the keyboard
    // focus elsewhere; the parent's answer to LVN_INCREMENTALSEARCH.
    match part.name {
        "many" => {
            set_item_state(&ctx, &mut program, list, 1, 2, 2);
            set_item_state(&ctx, &mut program, list, 2, 2, 2);
        }
        "shift" => ctx.shared.borrow_mut().gui.keys[0x10] = 0x80,
        "unfocused" => focus(&ctx, &mut program, list, false),
        name => program.search_answer = name.strip_prefix("answer").map(|n| n.parse().unwrap()),
    }
    told(&mut program);
    (ctx, program, list)
}

/// The probes' list (lv2377.c and lv2398.c `fresh`) of `style`
/// (LVS_OWNERDATA: the parent's items), 320 wide and `height` high with
/// a client edge, a column of 200, `count` items, the keyboard focus,
/// and item `start` focused and selected (-1: none).
pub(super) fn probe_list(ptr_size: u32, v6: bool, style: u32, count: u32, height: i32, start: i32) -> (ApiContext, Program, u32) {
    let owner = style & LVS_OWNERDATA != 0;
    let (ctx, mut program, first) = program_list(ptr_size, 0);
    ctx.shared.borrow_mut().uxtheme.themed = v6;
    ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
    let list = sized_list(&ctx, &mut program, style, 320, height);
    fill(&ctx, &mut program, list, &[("Name", 200)], &[]);
    if owner {
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x102F, count, 0), 1);
        program.dispinfo = ("cb".into(), 0, 0);
    } else {
        for index in 0..count {
            let text = match index {
                0..=13 => TEXTS[index as usize].map(String::from),
                last if last == count - 1 => Some("zebra".to_string()),
                _ => Some(format!("item{index}")),
            };
            let (at, buffer) = (0x5_1000, 0x5_2000);
            if let Some(text) = &text {
                program.write_bytes(buffer, &crate::win32::nt6::testing::wide(text)).unwrap();
            }
            let item = crate::win32::x64::View::new(&program, &crate::win32::x64::LVITEM, at);
            for (field, value) in [(0, 1), (1, index), (2, 0), (5, if text.is_some() { buffer } else { u32::MAX })] {
                item.set(&mut program, field, value);
            }
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x104D, 0, at), index);
        }
        program.dispinfo = ("cb11.0".into(), 0, 0);
    }
    focus(&ctx, &mut program, list, true);
    if start >= 0 {
        set_item_state(&ctx, &mut program, list, start as u32, 3, 3);
    }
    told(&mut program);
    (ctx, program, list)
}

/// The list's state as the probe's `report` prints it: the focused
/// item, the selected ones, the selection mark, the top index and, in
/// the views that are no report, the focused item's bounds.
pub(super) fn state(ctx: &ApiContext, program: &mut Program, list: u32, place: bool) -> String {
    let focused = listview_proc(ctx, program, list, 0x100C, u32::MAX, 1) as i32;
    let mut selected = String::new();
    let mut at = u32::MAX;
    loop {
        at = listview_proc(ctx, program, list, 0x100C, at, 2);
        if at == u32::MAX {
            break;
        }
        selected.push_str(&format!(" {at}"));
    }
    if selected.is_empty() {
        selected.push_str(" -");
    }
    let mark = listview_proc(ctx, program, list, 0x1042, 0, 0) as i32;
    let top = listview_proc(ctx, program, list, 0x1027, 0, 0) as i32;
    let mut out = format!("focus {focused} selected{selected} mark {mark} top {top}");
    if place && focused >= 0 {
        let (l, t, r, b) = lv_rect(ctx, program, list, focused as u32, 0);
        out.push_str(&format!(" at {l} {t} {r} {b}"));
    }
    out
}

/// A part replayed: what differs, in words.
fn replay(ptr_size: u32, v6: bool, part: &Part) -> Vec<String> {
    let (ctx, mut program, list) = fresh(ptr_size, v6, part);
    let program = &mut program;
    let what = format!("{} {} {} {}", if v6 { "v6" } else { "v5" }, ptr_size, part.section, part.name);
    let report = !matches!(part.name, "icon-far" | "small" | "list-far");
    let mut wrong = Vec::new();
    let mut time = 5000u32;
    for step in &part.steps {
        let words: Vec<&str> = step.line.split(' ').collect();
        match words[..] {
            ["char", ..] => {
                let ch = match step.line.strip_prefix("char '") {
                    Some(quoted) => quoted.chars().next().unwrap() as u32,
                    None => words[1].parse().unwrap(),
                };
                // (The parent's answer to LVN_ODFINDITEM, as the probe's.)
                program.found = step.notes.iter().find(|n| n.starts_with("LVN_ODFINDITEM")).map_or(-1, |n| n.rsplit_once(' ').unwrap().1.parse::<i32>().unwrap()) as u32;
                time += 100;
                ctx.shared.borrow_mut().gui.message_time = time;
                send(&ctx, program, list, 0x0102, ch, 1);
            }
            [_, "key", key] => {
                send(&ctx, program, list, 0x0100, key.parse().unwrap(), 1);
                send(&ctx, program, list, 0x0101, key.parse().unwrap(), 0xC000_0001);
            }
            ["click", "left", "click", ..] => {
                // (On banana's label, as the probe's.)
                let (l, t, _, b) = lv_rect(&ctx, program, list, 2, 2);
                let at = ((l + 6) as u32 & 0xFFFF) | (((t + b) / 2) as u32) << 16;
                send(&ctx, program, list, 0x0201, 1, at);
                send(&ctx, program, list, 0x0202, 0, at);
            }
            ["LVM_SETITEMSTATE", "3", ..] => {
                set_item_state(&ctx, program, list, u32::MAX, 0, 2);
                set_item_state(&ctx, program, list, 3, 3, 3);
            }
            ["the", "focus", "away", "and", "back"] => {
                focus(&ctx, program, list, false);
                focus(&ctx, program, list, true);
            }
            ["LVM_ENSUREVISIBLE", item] => {
                listview_proc(&ctx, program, list, 0x1013, item.parse().unwrap(), 0);
            }
            _ => panic!("{what}: {}", step.line),
        }
        // (Known, #2394: version 5's hint of a list scrolled to its end
        // names two rows above its top, "from 32 to 44" under a top of
        // 34; OTW's the rows shown. Its range is left out there.)
        let odd_hint = !v6 && (part.section, part.name, step.line) == ("virtual", "ends", "char 'a'");
        let hint = |note: &str| if odd_hint && note.starts_with("LVN_ODCACHEHINT") { "LVN_ODCACHEHINT".to_string() } else { note.to_string() };
        let theirs: Vec<String> = step.notes.iter().copied().filter(|n| compared(n)).map(hint).collect();
        let ours: Vec<String> = told(program).into_iter().filter(|n| compared(n)).map(|n| hint(&n)).collect();
        // (The click on the focused, selected item's label tells of no
        // change: the item is selected again when the double-click time
        // is over, #2398, `list_2398`.)
        if ours != theirs {
            wrong.push(format!("{what}: {}:\n  Windows: {theirs:#?}\n  OTW: {ours:#?}", step.line));
        }
        let ours = state(&ctx, program, list, !report);
        // (Known, #2395: version 6's icon view scrolls two pixels
        // further for the item than OTW's. Its place is left out there.)
        let place = |text: &str| if v6 && part.name == "icon-far" { text.split(" at ").next().unwrap().to_string() } else { text.to_string() };
        if place(&ours) != place(step.after) {
            wrong.push(format!("{what}: {}: -> {}, OTW's {ours}", step.line, step.after));
        }
        // The list painted, as the probe's between two steps (what it
        // asks for that is not the step's).
        listview_proc(&ctx, program, list, 0x000F, 0, 0);
        told(program);
    }
    wrong
}

fn judge(wrong: Vec<String>) {
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
}

/// Every kept part of version 5, both layouts.
#[test]
fn a_character_typed_goes_to_the_item_windows_goes_to() {
    let mut wrong = Vec::new();
    let parts = parts(V5);
    assert_eq!(parts.len(), 35);
    for part in &parts {
        for ptr_size in [4, 8] {
            wrong.extend(replay(ptr_size, false, part));
        }
    }
    judge(wrong);
}

/// Version 6: its own parts, and version 5's that it printed the same
/// (the ones whose name is not among its own).
#[test]
fn a_character_typed_in_version_6_goes_to_the_item_windows_goes_to() {
    let mut wrong = Vec::new();
    let own = parts(V6);
    assert_eq!(own.len(), 10);
    // (Not version 6's the same, and not kept: its lines differ from
    // version 5's.)
    const DIFFER: [(&str, &str); 6] = [("kept", "same"), ("kept", "many"), ("virtual", "word"), ("virtual", "answer6"), ("views", "small"), ("between", "click")];
    let shared: Vec<Part> = parts(V5).into_iter().filter(|p| !DIFFER.contains(&(p.section, p.name)) && !own.iter().any(|o| (o.section, o.name) == (p.section, p.name))).collect();
    assert_eq!(shared.len(), 19);
    for part in own.iter().chain(&shared) {
        for ptr_size in [4, 8] {
            wrong.extend(replay(ptr_size, true, part));
        }
    }
    judge(wrong);
}

/// The string typed starts anew a second after its last character, by
/// the messages' times (lv2377.c "timing": "b", a wait, "a" from apple
/// goes to banana, "ba", after 975 ms and to avocado, "a" anew, after
/// 1025; b, a and n 700 ms apart go to banana, "ban").
#[test]
fn the_string_typed_starts_anew_a_second_after_its_last_character() {
    let mut typed = Typed::default();
    typed.add(b'b' as u16, 10_000);
    typed.add(b'a' as u16, 10_000 + TYPING_TIMEOUT - 1);
    assert_eq!(typed.text, [b'b' as u16, b'a' as u16]);
    // (From the last character, not the first.)
    typed.add(b'n' as u16, 10_000 + 2 * TYPING_TIMEOUT - 2);
    assert_eq!(typed.text.len(), 3);
    typed.add(b'a' as u16, 10_000 + 3 * TYPING_TIMEOUT);
    assert_eq!(typed.text, [b'a' as u16]);
    // (The tick count wrapping.)
    let mut typed = Typed::default();
    typed.add(b'b' as u16, u32::MAX - 100);
    typed.add(b'a' as u16, 200);
    assert_eq!(typed.text.len(), 2);
    // The list itself, by the time of the message it is handling.
    let part = Part { section: "kept", name: "timing", start: 0, steps: Vec::new() };
    for (wait, focused) in [(0, 2), (800, 2), (975, 2), (1025, 6), (6400, 6)] {
        let (ctx, mut program, list) = fresh(4, false, &part);
        for (ch, time) in [(b'b', 70_000), (b'a', 70_000 + wait)] {
            ctx.shared.borrow_mut().gui.message_time = time;
            send(&ctx, &mut program, list, 0x0102, u32::from(ch), 1);
        }
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, u32::MAX, 1), focused, "after {wait}");
    }
    // Characters that come with one message's time (sent, not posted)
    // go on with the string however long after.
    let (ctx, mut program, list) = fresh(4, false, &part);
    for ch in [b'b', b'a'] {
        send(&ctx, &mut program, list, 0x0102, u32::from(ch), 1);
    }
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, u32::MAX, 1), 2);
}

/// What a string looks for and from where.
#[test]
fn a_string_of_one_character_looks_after_the_focused_item() {
    let text = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    // One character, and one typed again: that character, from the item
    // after the focused one (LVN_ODFINDITEM: "start 1", "start 6",
    // "start 45" of 45 after the last, "start 0" with none focused).
    assert_eq!(search_of(&text("c"), Some(0), 45), (text("c"), 1, 1));
    assert_eq!(search_of(&text("ccc"), Some(5), 45), (text("c"), 6, 6));
    assert_eq!(search_of(&text("z"), Some(44), 45), (text("z"), 0, 45));
    assert_eq!(search_of(&text("q"), None, 45), (text("q"), 0, 0));
    // Any other: the whole, from the focused item ("start 9" from item
    // 9, "start 5" from 5, "start 45" from item 0, "start 44" with none
    // focused).
    assert_eq!(search_of(&text("cccd"), Some(9), 45), (text("cccd"), 9, 9));
    assert_eq!(search_of(&text("cb"), Some(5), 45), (text("cb"), 5, 5));
    assert_eq!(search_of(&text("zab"), Some(0), 45), (text("zab"), 0, 45));
    assert_eq!(search_of(&text("za"), Some(44), 45), (text("za"), 44, 44));
    assert_eq!(search_of(&text("qc"), None, 45), (text("qc"), 0, 44));
    // A label's start, whatever the case.
    assert!(starts_with(&text("Banana split"), &text("ba")));
    assert!(starts_with(&text("apple"), &text("A")));
    assert!(starts_with(&text("new york"), &text("new ")));
    assert!(!starts_with(&text("berry"), &text("berx")));
    assert!(!starts_with(&text("b"), &text("bb")));
}

/// Where a report's top row goes for the item found.
#[test]
fn the_item_found_is_brought_into_view_as_on_windows() {
    // Version 5, eleven whole rows of 45 items.
    assert_eq!(found_top(false, 0, 9, 45, 11), 0);
    assert_eq!(found_top(false, 0, 11, 45, 11), 1);
    assert_eq!(found_top(false, 0, 12, 45, 11), 2);
    assert_eq!(found_top(false, 2, 13, 45, 11), 3);
    assert_eq!(found_top(false, 0, 44, 45, 11), 34);
    assert_eq!(found_top(false, 34, 0, 45, 11), 0);
    assert_eq!(found_top(false, 20, 4, 45, 11), 4);
    // Version 6, nine whole rows.
    assert_eq!(found_top(true, 0, 8, 45, 9), 0);
    assert_eq!(found_top(true, 0, 9, 45, 9), 9);
    assert_eq!(found_top(true, 9, 2, 45, 9), 2);
    assert_eq!(found_top(true, 0, 12, 45, 9), 12);
    assert_eq!(found_top(true, 12, 13, 45, 9), 12);
    assert_eq!(found_top(true, 0, 44, 45, 9), 36);
    assert_eq!(found_top(true, 36, 0, 45, 9), 0);
    assert_eq!(found_top(true, 22, 4, 45, 9), 4);
    // (Fewer items than rows.)
    assert_eq!(found_top(true, 0, 3, 4, 9), 0);
}
