//! #2394: the rows version 5's LVN_ODCACHEHINT names, against Windows'
//! lines (`scripts/windows-oracle/lv2398.c` section "hint", run
//! 51933430720, Windows Server 2025 x64;
//! `testdata/lv2398hint-windows.txt`).
//!
//! Every kept list's hint is what `hinted_rows` says of the numbers its
//! line prints (the top index, the whole rows, the row's height and
//! where the top row is: the header's height). The lists in the list's
//! own font are made too (lv2377.c's report of LVS_OWNERDATA), scrolled
//! to that top index, painted and deselected, and what OTW's list tells
//! its parent is compared.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_2377::probe_list;
use super::*;
use super::super::listview_state::hinted_rows;

const V5: &str = include_str!("../../testdata/lv2398hint-windows.txt");

const LVS_SHOWSELALWAYS: u32 = 0x8;
const LVS_OWNERDATA: u32 = 0x1000;
const LVS_NOCOLUMNHEADER: u32 = 0x4000;

/// A kept list: its name and count of items, the top index, the whole
/// rows, the row's height and the header's, and the hint of a paint and
/// of a deselection.
#[derive(Debug, Default)]
struct Part<'a> {
    name: &'a str,
    count: usize,
    top: usize,
    page: usize,
    row: i32,
    header: i32,
    paint: Option<(usize, usize)>,
    deselect: Option<(usize, usize)>,
}

fn parts(oracle: &str) -> Vec<Part<'_>> {
    let (mut out, mut step) = (Vec::<Part>::new(), "");
    for line in oracle.lines().filter(|l| l.starts_with(' ')) {
        let words: Vec<&str> = line.split_whitespace().collect();
        let number = |after: &str| words[words.iter().position(|w| *w == after).unwrap() + 1].parse::<i32>().unwrap();
        if let Some(rest) = line.strip_prefix("  create ") {
            let (name, count) = rest.split_once(" count ").unwrap();
            out.push(Part { name, count: count.parse().unwrap(), ..Default::default() });
        } else if line.contains(" -> top ") {
            let part = out.last_mut().unwrap();
            (part.top, part.page, part.row, part.header) = (number("top") as usize, number("page") as usize, number("row"), number("at"));
        } else if line.starts_with("    notify ") {
            let hint = Some((number("from") as usize, number("to") as usize));
            let part = out.last_mut().unwrap();
            match step {
                "paint" => part.paint = hint,
                _ => part.deselect = hint,
            }
        } else {
            step = line.trim();
        }
    }
    out
}

/// The hints the parent was sent since the last time.
fn hints(program: &mut Program) -> Vec<(usize, usize)> {
    core::mem::take(&mut program.seen).into_iter().filter_map(|Seen(code, from, to, _)| (code == -113).then_some((from as usize, to as usize))).collect()
}

/// Every kept list's hint is the rule's.
#[test]
fn version_5s_hint_starts_at_the_row_that_would_be_under_the_header() {
    let parts = parts(V5);
    assert_eq!(parts.len(), 27);
    for part in &parts {
        assert_eq!(Some(hinted_rows(false, part.top, part.page, part.header, part.row, part.count)), part.paint, "{part:?}");
        if part.deselect.is_some() {
            assert_eq!(part.deselect, part.paint, "{part:?}");
        }
    }
    // Version 6 names the top index (lv2398.c with the manifest: rows of
    // 19 under a header of 24, nine whole ones, "top 20: from 20 to 29",
    // "top 36: from 36 to 44"; rows of 41, "top 2: from 2 to 6").
    assert_eq!(hinted_rows(true, 20, 9, 24, 19, 45), (20, 29));
    assert_eq!(hinted_rows(true, 36, 9, 24, 19, 45), (36, 44));
    assert_eq!(hinted_rows(true, 2, 4, 24, 41, 45), (2, 6));
    assert_eq!(hinted_rows(true, 1, 10, 0, 19, 45), (1, 11));
}

/// The lists in the list's own font, made and scrolled: what OTW's
/// list tells its parent as it paints and before it deselects all.
#[test]
fn a_scrolled_version_5_list_hints_the_rows_windows_does() {
    let mut wrong = Vec::new();
    let mut made = 0;
    for part in parts(V5).iter().filter(|p| p.row == 16) {
        for ptr_size in [4, 8] {
            made += 1;
            let style = LVS_REPORT | LVS_SHOWSELALWAYS | LVS_OWNERDATA | if part.header == 0 { LVS_NOCOLUMNHEADER } else { 0 };
            let (ctx, mut program, list) = probe_list(ptr_size, false, style, part.count as u32, 200, -1);
            let program = &mut program;
            listview_proc(&ctx, program, list, 0x000F, 0, 0);
            // (LVM_SCROLL by rows' pixels to the top index Windows' list
            // came to, however it did.)
            listview_proc(&ctx, program, list, 0x1014, 0, part.top as u32 * 16);
            let what = format!("{ptr_size} {}", part.name);
            let at = (listview_proc(&ctx, program, list, 0x1027, 0, 0) as usize, listview_proc(&ctx, program, list, 0x1028, 0, 0) as usize);
            if at != (part.top, part.page) {
                wrong.push(format!("{what}: top and page {:?}, OTW's {at:?}", (part.top, part.page)));
                continue;
            }
            set_item_state(&ctx, program, list, part.top as u32, 2, 2);
            hints(program);
            listview_proc(&ctx, program, list, 0x000F, 0, 0);
            let ours = hints(program);
            if ours != [part.paint.unwrap()] {
                wrong.push(format!("{what}: paint {:?}, OTW's {ours:?}", part.paint));
            }
            set_item_state(&ctx, program, list, u32::MAX, 0, 2);
            let ours = hints(program);
            if ours != [part.deselect.unwrap()] {
                wrong.push(format!("{what}: deselect {:?}, OTW's {ours:?}", part.deselect));
            }
        }
    }
    assert_eq!(made, 38);
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}
