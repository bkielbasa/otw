//! What a drag of the left button in a list tells and selects, replayed
//! from Windows (#1541): the marquee from no item and from a version 5
//! full row, LVN_BEGINDRAG from an item, with Ctrl and Shift, in every
//! view, both versions.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_icons::image_list_of;
use super::list_row_clicks::{drag, items_line, told_by_otw, told_of};
use super::*;

/// lv1066.c's lists of rounds lv1541 and lv1541b: 8 items "Item N" with
/// image N % 3, 300 x 200; the view (r report with a column of 100, l
/// list, s small icons, i large icons), F LVS_EX_FULLROWSELECT, 1
/// LVS_SINGLESEL, C check boxes, I small images of 16, X the parent
/// answering LVN_MARQUEEBEGIN with 1.
fn start(ctx: &ApiContext, program: &mut Program, spec: &str) -> u32 {
    let view = match &spec[..1] {
        "r" => LVS_REPORT,
        "s" => LVS_SMALLICON,
        "l" => LVS_LIST,
        _ => LVS_ICON,
    };
    let single = if spec.contains('1') { LVS_SINGLESEL } else { 0 };
    let params = user::CreateParams { class: "SysListView32".into(), style: 0x5000_0000 | view | single | 0x0100 | 0x0040, parent: PARENT, width: 300, height: 200, ..Default::default() };
    let lv = user::create_window(ctx, program, params);
    if spec.contains('I') {
        listview_proc(ctx, program, lv, 0x1003, 1, image_list_of(ctx, 0x00AE_0000, 16));
    }
    let columns: &[(&str, i32)] = if view == LVS_REPORT { &[("Name", 100)] } else { &[] };
    let labels: Vec<String> = (0..8).map(|i| format!("Item {i}")).collect();
    fill(ctx, program, lv, columns, &labels.iter().map(String::as_str).collect::<Vec<_>>());
    with_list(ctx, lv, |list| list.items.kept.iter_mut().enumerate().for_each(|(i, item)| item.image = i as i32 % 3));
    let ex = if spec.contains('C') { LVS_EX_CHECKBOXES } else { 0 } | if spec.contains('F') { LVS_EX_FULLROWSELECT } else { 0 };
    if ex != 0 {
        listview_proc(ctx, program, lv, 0x1036, ex, ex);
    }
    program.answers.clear();
    if spec.contains('X') {
        program.answers.insert(-156, 1);
    }
    lv
}

/// A drag's line, "B: 5,162 5,156 12,123 focus 1" (lv1541b's names
/// "1-20"): its name and points.
fn drag_line(rest: &str) -> Option<(&str, Vec<(i32, i32)>)> {
    let (name, what) = rest.split_once(": ")?;
    let points: Vec<(i32, i32)> = what.split_whitespace().map_while(|p| p.split_once(',')).map(|(x, y)| (x.parse().unwrap(), y.parse().unwrap())).collect();
    (!points.is_empty()).then_some((name, points))
}

/// The drags of `oracle` (lv1541's or lv1541b's lines of one version)
/// made on OTW's lists, each with item 3 selected and focused and the
/// selection mark before it: what differs, and the drags and Windows'
/// notifications compared.
fn replay(oracle: &str, v6: bool) -> (Vec<String>, (usize, usize)) {
    let (ctx, mut program, first) = program_list(4, 0);
    let program = &mut program;
    ctx.shared.borrow_mut().uxtheme.themed = v6;
    user::destroy_window(&ctx, program, first);
    let (mut lv, mut name, mut boxes) = (0, String::new(), false);
    let mut wrong = Vec::new();
    let (mut drags, mut told) = (0, 0);
    // The drag compared: its name, Windows' notifications, OTW's.
    let mut pending: Option<(String, Vec<String>, Vec<String>)> = None;
    for line in oracle.lines() {
        if let Some(run) = line.strip_prefix("lv1541: ").or_else(|| line.strip_prefix("lv1541b: ")) {
            if run.starts_with("drag") || run.starts_with("foreground") {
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
            let ours = items_line(&ctx, program, lv, boxes, 8);
            if ours != items {
                wrong.push(format!("version 6 {v6}, {name}: {step}: items {ours} for {items}"));
            }
            drags += 1;
            continue;
        }
        let Some((step, points)) = drag_line(rest) else { continue };
        let keys = if step[1..].contains('c') { MK_CONTROL } else { 0 } | if step[1..].contains('s') { MK_SHIFT } else { 0 };
        super::list_selection::set_item_state(&ctx, program, lv, u32::MAX, 0, 3);
        super::list_selection::set_item_state(&ctx, program, lv, 3, 3, 3);
        listview_proc(&ctx, program, lv, 0x1043, 0, 3);
        user::set_focus(&ctx, program, lv);
        program.seen.clear();
        drag(&ctx, program, lv, points[0], &points[1..], keys);
        pending = Some((step.to_string(), Vec::new(), told_by_otw(program)));
    }
    (wrong, (drags, told))
}

/// #1541: drags from no item (below the rows, right of the report's
/// column, a version 5 report row off its parts), from a version 5 full
/// row's first column off its parts, and from an item's text, through
/// items and back, plain, with Ctrl and with Shift, in the report (full
/// rows, LVS_SINGLESEL, check boxes, the parent refusing the marquee),
/// list, small and large icon views, both versions, replayed from Windows
/// Server 2025 (Server 2022 the same; `scripts/windows-oracle/lv1066.c`
/// round lv1541, run 51445779016, `testdata/lv1541*-windows.txt`):
/// LVN_MARQUEEBEGIN, each LVN_ITEMCHANGING and LVN_ITEMCHANGED as the
/// frame grows and shrinks, NM_RELEASEDCAPTURE and NM_CLICK after it,
/// LVN_BEGINDRAG, and the items' states and selection mark after.
#[test]
fn drags_tell_and_select_as_windows() {
    let mut wrong = Vec::new();
    let mut counts = Vec::new();
    for (oracle, v6) in [(include_str!("../../testdata/lv1541-windows.txt"), false), (include_str!("../../testdata/lv1541v6-windows.txt"), true)] {
        let (mut differs, count) = replay(oracle, v6);
        wrong.append(&mut differs);
        counts.push(count);
    }
    assert!(wrong.is_empty(), "{} wrong ({counts:?}):\n{}", wrong.len(), wrong.iter().take(60).cloned().collect::<Vec<_>>().join("\n"));
    // (Drags compared, Windows' notifications in them.)
    assert_eq!(counts, [(51, 589), (51, 590)]);
}

/// #1541: which report rows a marquee takes, by where its frame is
/// across the row, without LVS_EX_FULLROWSELECT, with and without images
/// and check boxes, both versions (`lv1066.c` round lv1541b, run
/// 51446674410, `testdata/lv1541b*-windows.txt`).
#[test]
fn a_report_marquee_takes_rows_as_windows() {
    let mut wrong = Vec::new();
    let mut counts = Vec::new();
    for (oracle, v6) in [(include_str!("../../testdata/lv1541b-windows.txt"), false), (include_str!("../../testdata/lv1541bv6-windows.txt"), true)] {
        let (mut differs, count) = replay(oracle, v6);
        wrong.append(&mut differs);
        counts.push(count);
    }
    assert!(wrong.is_empty(), "{} wrong ({counts:?}):\n{}", wrong.len(), wrong.iter().take(60).cloned().collect::<Vec<_>>().join("\n"));
    assert_eq!(counts, [(39, 418), (39, 410)]);
}

/// #1541: without full rows a report marquee takes a row when its frame
/// reaches the middle half of the row's LVIR_SELECTBOUNDS (its image,
/// its label's text and 8): Windows' counts of rows 4 to 7 taken by
/// frames from x 1 to 2..44 and from 98..6 to 99, with and without an
/// image, with check boxes, and row 4's text longer than its column of
/// 100, both versions (`lv1066.c` round lv1541c, run 51447678539,
/// `testdata/lv1541c*-windows.txt`; Server 2022 the same).
#[test]
fn a_report_marquee_takes_the_middle_of_a_row() {
    use crate::win32::listselect::{marquee_middle, overlaps};
    let mut frames = 0;
    for oracle in [include_str!("../../testdata/lv1541c-windows.txt"), include_str!("../../testdata/lv1541cv6-windows.txt")] {
        // Rows 5 to 7's ("Item N") and row 4's middles.
        let mut middles = ((0, 0), (0, 0));
        for line in oracle.lines() {
            if let Some(run) = line.strip_prefix("lv1541c: ") {
                // "r icon 2..2 label 2..100 text 33"
                let w: Vec<&str> = run.split_whitespace().collect();
                let span = |s: &str| s.split_once("..").map(|(a, b)| (a.parse::<i32>().unwrap(), b.parse::<i32>().unwrap())).unwrap();
                let (icon, label, text) = (span(w[2]), span(w[4]), w[6].parse::<i32>().unwrap());
                let select = |text: i32| marquee_middle(icon.0, (label.0 + text + 8).min(label.1));
                // (Row 4's text is the one measured; the others "Item N".)
                middles = (select(if run.starts_with("rL") { 33 } else { text }), select(text));
                continue;
            }
            let Some((span, count)) = line.trim().split_once(' ') else { continue };
            let Some((x0, x1)) = span.split_once('-') else { continue };
            let frame = (x0.parse::<i32>().unwrap(), 0, x1.parse::<i32>().unwrap(), 10);
            let takes = |(l, r): (i32, i32)| overlaps((l, 0, r, 10), frame) as usize;
            assert_eq!(3 * takes(middles.0) + takes(middles.1), count.parse::<usize>().unwrap(), "{line} of {middles:?}");
            frames += 1;
        }
    }
    assert_eq!(frames, 2 * 4 * 90);
    assert_eq!(marquee_middle(2, 43), (12, 33));
}

/// #1541: of the items a marquee's frame holds, the selection mark is
/// the one nearest the corner it was dragged from.
#[test]
fn the_mark_is_the_framed_item_nearest_the_marquees_corner() {
    let rows: Vec<(usize, (i32, i32, i32, i32))> = (5..8).map(|i| (i, (0, 16 * i as i32, 100, 16 * (i as i32 + 1)))).collect();
    // From below the rows up: the last; from inside row 5 down: it.
    assert_eq!(super::super::listview_drag::nearest(&rows, (5, 164)), Some(7));
    assert_eq!(super::super::listview_drag::nearest(&rows, (5, 85)), Some(5));
    assert_eq!(super::super::listview_drag::nearest(&[], (5, 85)), None);
}
