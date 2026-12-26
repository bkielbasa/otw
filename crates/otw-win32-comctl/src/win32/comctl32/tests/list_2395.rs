//! #2395: where version 6's icon, small icon and list views bring an
//! item into view, and the LVN_BEGINSCROLL and LVN_ENDSCROLL they send
//! for it, against Windows' lines (`scripts/windows-oracle/lv2398.c`
//! section "icon", run 51933430720, Windows Server 2025 x64;
//! `testdata/lv2398iconv6-windows.txt`).
//!
//! The kept lines are replayed as `list_2377`'s: each "create" makes
//! the probe's list, each line under it (a character, a key,
//! LVM_ENSUREVISIBLE) is done to OTW's list, and the two notifications
//! with their dx and dy, the focused item's bounds and the view's origin
//! are compared with the lines under it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_2377::{probe_list, state};
use super::list_2378::images;
use super::*;
use super::super::listview_scroll::revealed;

const V6: &str = include_str!("../../testdata/lv2398iconv6-windows.txt");

const LVS_SHOWSELALWAYS: u32 = 0x8;
/// Known, #2410: the two steps whose key goes to another item on
/// Windows than in OTW (End in the icon view to item 42, the first of
/// the last row; Page Down in the list view to item 33). Left out.
const OTHER_ITEM: [&str; 2] = ["icon-keys key 35", "list-keys key 34"];

/// A "create", its list's height and its steps: (the line, the
/// notifications under it, the state after it).
struct Part<'a> {
    name: &'a str,
    height: i32,
    steps: Vec<(&'a str, Vec<&'a str>, &'a str)>,
}

fn parts(oracle: &str) -> Vec<Part<'_>> {
    let mut out = Vec::<Part>::new();
    for line in oracle.lines().filter(|l| l.starts_with(' ')) {
        if let Some(rest) = line.strip_prefix("  create ") {
            let (name, more) = rest.split_once(" from 0 height ").unwrap();
            out.push(Part { name, height: more.parse().unwrap(), steps: vec![("create", Vec::new(), "")] });
        } else if let Some(rest) = line.strip_prefix("    -> ") {
            out.last_mut().unwrap().steps.last_mut().unwrap().2 = rest;
        } else if let Some(rest) = line.strip_prefix("    notify ") {
            out.last_mut().unwrap().steps.last_mut().unwrap().1.push(rest.split_once(' ').unwrap().1);
        } else {
            out.last_mut().unwrap().steps.push((line.trim(), Vec::new(), ""));
        }
    }
    out
}

/// The two notifications the parent was sent since the last time, as
/// the probe prints them.
fn scrolls(program: &mut Program) -> Vec<String> {
    core::mem::take(&mut program.seen)
        .into_iter()
        .filter_map(|Seen(code, dx, dy, _)| match code {
            -180 => Some(format!("LVN_BEGINSCROLL dx {dx} dy {dy}")),
            -181 => Some(format!("LVN_ENDSCROLL dx {dx} dy {dy}")),
            _ => None,
        })
        .collect()
}

/// The probe's `report(1)`: the state, the focused item's bounds and
/// LVM_GETORIGIN's point.
fn place(ctx: &ApiContext, program: &mut Program, list: u32, shown: Option<u32>) -> String {
    let mut out = state(ctx, program, list, shown.is_none());
    if let Some(item) = shown {
        // (After LVM_ENSUREVISIBLE the probe prints that item as "focus"
        // and its bounds.)
        let (l, t, r, b) = super::list_icons::lv_rect(ctx, program, list, item, 0);
        out = format!("focus {item}{} at {l} {t} {r} {b}", out.split_once(" selected").map(|(_, rest)| format!(" selected{rest}")).unwrap());
    }
    let at = 0x5_3000;
    program.write_bytes(at, &[0; 8]).unwrap();
    if listview_proc(ctx, program, list, 0x1029, 0, at) != 0 {
        out.push_str(&format!(" origin {} {}", program.read_u32(at).unwrap() as i32, program.read_u32(at + 4).unwrap() as i32));
    }
    out
}

/// A part replayed in version `v6`: what differs, in words.
fn replay(ptr_size: u32, v6: bool, part: &Part) -> Vec<String> {
    let view = match part.name.split('-').next().unwrap() {
        "icon" => 0,
        "small" => 2,
        _ => 3,
    };
    let (ctx, mut program, list) = probe_list(ptr_size, v6, view | LVS_SHOWSELALWAYS, 45, part.height, 0);
    let program = &mut program;
    if part.name.contains("images") {
        listview_proc(&ctx, program, list, 0x1003, 0, images(&ctx, 0x00A1_0020, 32, 0x18));
        listview_proc(&ctx, program, list, 0x1003, 1, images(&ctx, 0x00A1_0010, 16, 0x18));
    }
    listview_proc(&ctx, program, list, 0x000F, 0, 0);
    scrolls(program);
    let what = format!("{} {} {}", if v6 { "v6" } else { "v5" }, ptr_size, part.name);
    let mut wrong = Vec::new();
    let mut time = 5000u32;
    for (line, notes, after) in &part.steps {
        let words: Vec<&str> = line.split(' ').collect();
        let mut shown = None;
        match words[..] {
            ["create"] => {}
            ["char", ..] => {
                let ch = match line.strip_prefix("char '") {
                    Some(quoted) => quoted.chars().next().unwrap() as u32,
                    None => words[1].parse().unwrap(),
                };
                time += 100;
                ctx.shared.borrow_mut().gui.message_time = time;
                send(&ctx, program, list, 0x0102, ch, 1);
            }
            [_, "key", key] => {
                send(&ctx, program, list, 0x0100, key.parse().unwrap(), 1);
                send(&ctx, program, list, 0x0101, key.parse().unwrap(), 0xC000_0001);
            }
            ["LVM_ENSUREVISIBLE", item] => {
                shown = Some(item.parse().unwrap());
                listview_proc(&ctx, program, list, 0x1013, item.parse().unwrap(), 0);
            }
            _ => panic!("{what}: {line}"),
        }
        let ours = place(&ctx, program, list, shown);
        let told = scrolls(program);
        if OTHER_ITEM.contains(line) {
            // (Left out: see `OTHER_ITEM`.)
        } else if !v6 {
            // Version 5 sends neither.
            if !told.is_empty() {
                wrong.push(format!("{what}: {line}: {told:?}"));
            }
        } else {
            if told != *notes {
                wrong.push(format!("{what}: {line}:\n  Windows: {notes:?}\n  OTW: {told:?}"));
            }
            if ours != *after {
                wrong.push(format!("{what}: {line}: -> {after}, OTW's {ours}"));
            }
        }
        listview_proc(&ctx, program, list, 0x000F, 0, 0);
        scrolls(program);
    }
    wrong
}

/// Every kept part, both layouts.
#[test]
fn version_6_brings_an_item_into_view_and_tells_of_it_as_windows() {
    let parts = parts(V6);
    assert_eq!(parts.len(), 11);
    let mut wrong = Vec::new();
    for part in &parts {
        for ptr_size in [4, 8] {
            wrong.extend(replay(ptr_size, true, part));
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
}

/// Version 5 sends neither notification, whatever moves (lv2398.c
/// "icon" without the manifest: none in any of its lists).
#[test]
fn version_5_sends_no_scroll_notifications() {
    let parts = parts(V6);
    let mut wrong = Vec::new();
    for part in &parts {
        wrong.extend(replay(8, false, part));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Where a view goes for an item, one way.
#[test]
fn a_typed_character_brings_its_item_to_the_top_in_version_6() {
    // By the least (LVM_ENSUREVISIBLE, the keys, version 5): an item
    // under a view of 196 comes to its bottom, one above to its top, one
    // in view stays.
    assert_eq!(revealed(0, (301, 323), 196, false), 127);
    assert_eq!(revealed(127, (43, 65), 196, false), 43);
    assert_eq!(revealed(43, (215, 237), 196, false), 43);
    assert_eq!(revealed(0, (300, 354), 196, false), 158);
    // To the top (version 6's typed character): "n", item 12 of the
    // images' list, from under the view to origin 300; "d", item 10
    // shown in part (150 to 204 of 196), to 225; one above the view the
    // same as by the least; one whole in view stays.
    assert_eq!(revealed(0, (300, 354), 196, true), 300);
    assert_eq!(revealed(0, (225, 279), 196, true), 225);
    assert_eq!(revealed(910, (225, 279), 196, true), 225);
    assert_eq!(revealed(225, (300, 354), 196, true), 225);
}
