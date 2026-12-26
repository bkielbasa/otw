//! #2396: a report's subitems of a drop target under a callback mask,
//! against Windows' lines (`scripts/windows-oracle/lv2398.c` section
//! "drop", run 51933430720, Windows Server 2025 x64;
//! `testdata/lv2398drop-windows.txt` version 5's,
//! `lv2398dropv6-windows.txt` version 6's).
//!
//! Each kept list is made as the probe's (`list_2378`'s report with the
//! subitems' texts) and painted; the columns of pixels of a row that
//! have the highlight colour are compared with the "highlight" lines
//! (their runs; not how many pixels, which is the font's glyphs).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_2356::set_text;
use super::list_2378::{look, painted};
use super::list_icons::lv_rect;
use super::*;
use super::super::listview_looks::{subitem_drop_rect, subitem_lit};

const V5: &str = include_str!("../../testdata/lv2398drop-windows.txt");
const V6: &str = include_str!("../../testdata/lv2398dropv6-windows.txt");

/// The runs of columns of a row that have the highlight colour, as the
/// probe's `spans` prints them.
fn spans(ctx: &ApiContext, list: u32, [left, top, right, bottom]: [i32; 4]) -> String {
    let want = crate::win32::gdi::sys_color(13);
    let rows = painted(ctx, list, [left, top, right, bottom]);
    let (mut out, mut start) = (String::new(), None);
    for x in 0..=(right - left) as usize {
        let any = (x as i32) < right - left && rows.iter().any(|row| row[x] == want);
        match (any, start) {
            (true, None) => start = Some(x),
            (false, Some(from)) => {
                out.push_str(&format!(" {}-{}", from as i32 + left, x as i32 + left));
                start = None;
            }
            _ => {}
        }
    }
    out
}

/// The kept lists of one version: what differs, in words.
fn replay(oracle: &str, ptr_size: u32, v6: bool) -> (usize, Vec<String>) {
    let (mut wrong, mut lists, mut made) = (Vec::new(), 0, None);
    for line in oracle.lines().filter(|l| l.starts_with(' ')) {
        if let Some(name) = line.strip_prefix("  create ") {
            lists += 1;
            let masked = name.contains("callback");
            let (ctx, mut program, list) = look(ptr_size, v6, if name.starts_with("fullrow") { "fullrow" } else { name }, LVS_REPORT, masked);
            if name.ends_with("-text") {
                for index in 0..13 {
                    set_text(&ctx, &mut program, list, index, 1, &format!("sub{index}"));
                }
            } else {
                // (The probe's parent's text of item 4's subitem.)
                program.dispinfo = ("cb4.1".into(), 0, 0);
            }
            program.first_states = name.contains("sub0");
            listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
            made = Some((ctx, program, list, name, masked));
        } else if let Some(rest) = line.strip_prefix("    highlight row") {
            let (ctx, program, list, name, masked) = made.as_mut().unwrap();
            let (head, runs) = rest.split_once(':').unwrap();
            let mut words = head.split(' ');
            let item: u32 = words.next().unwrap().parse().unwrap();
            let theirs: Vec<i32> = words.map(|w| w.parse().unwrap()).collect();
            // (The test's parent keeps eight items' states, item `N & 7`'s:
            // items 9 and 12 are not what the probe's parent says of
            // them. Without the mask every row is compared.)
            if *masked && item >= 8 {
                continue;
            }
            // (The parent's text is item 4's.)
            if !name.ends_with("-text") && item != 4 {
                continue;
            }
            let (l, t, r, b) = lv_rect(ctx, program, *list, item, 0);
            let what = format!("{} {ptr_size} {name} row {item}", if v6 { "v6" } else { "v5" });
            if (l, r, b - t) != (theirs[0], theirs[2], theirs[3] - theirs[1]) {
                wrong.push(format!("{what}: at {theirs:?}, OTW's {:?}", [l, t, r, b]));
                continue;
            }
            let theirs = runs.split(" pixels").next().unwrap();
            let ours = spans(ctx, *list, [l, t, r, b]);
            if ours != theirs {
                wrong.push(format!("{what}:{theirs}, OTW's{ours}"));
            }
        }
    }
    (lists, wrong)
}

/// Every kept list, both versions and both layouts.
#[test]
fn a_drop_targets_subitem_is_highlighted_by_its_parents_answer() {
    let mut wrong = Vec::new();
    for (oracle, v6) in [(V5, false), (V6, true)] {
        for ptr_size in [4, 8] {
            let (lists, differ) = replay(oracle, ptr_size, v6);
            assert_eq!(lists, 6);
            wrong.extend(differ);
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}

/// What a subitem's cell and text are highlighted by.
#[test]
fn a_subitem_goes_by_its_own_answer_under_a_callback_mask() {
    // A list that keeps the state: plain, and the item's with
    // LVS_EX_FULLROWSELECT.
    assert_eq!(subitem_lit(false, 8, None), (0, false));
    assert_eq!(subitem_lit(true, 8, None), (8, false));
    assert_eq!(subitem_lit(true, 2, None), (2, false));
    // Under the mask: its text when its answer says so.
    assert_eq!(subitem_lit(false, 8, Some(8)), (0, true));
    assert_eq!(subitem_lit(false, 8, Some(0)), (0, false));
    assert_eq!(subitem_lit(false, 0, Some(8)), (0, true));
    // With LVS_EX_FULLROWSELECT its cell, by its answer and not the
    // item's.
    assert_eq!(subitem_lit(true, 8, Some(8)), (8, false));
    assert_eq!(subitem_lit(true, 8, Some(0)), (0, false));
    assert_eq!(subitem_lit(true, 0x10A, Some(0)), (0x102, false));
    // The text's highlight: 12 wider than the text, inside the cell
    // ("sub4", 25 wide: 150 to 187).
    let cell = crate::win32::gfx::Rect::new(150, 87, 230, 104);
    assert_eq!(subitem_drop_rect(cell, 25), crate::win32::gfx::Rect::new(150, 87, 187, 104));
    assert_eq!(subitem_drop_rect(cell, 31), crate::win32::gfx::Rect::new(150, 87, 193, 104));
    assert_eq!(subitem_drop_rect(cell, 200), cell);
}
