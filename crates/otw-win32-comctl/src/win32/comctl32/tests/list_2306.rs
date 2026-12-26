//! #2306: what the three-way comparison's list view still differed in,
//! against Windows' lines (`scripts/windows-oracle/lv2222.c` and
//! `lv2306.c`; `testdata/lv2222-windows.txt`, `lv2222v6-windows.txt`,
//! `lv2306-windows.txt` and `lv2306v6-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_icons::{image_list_of, lv_position, lv_rect, set_position, sized_list};
use super::*;

const V5: &str = include_str!("../../testdata/lv2222-windows.txt");
const V6: &str = include_str!("../../testdata/lv2222v6-windows.txt");
const MORE_V5: &str = include_str!("../../testdata/lv2306-windows.txt");
const MORE_V6: &str = include_str!("../../testdata/lv2306v6-windows.txt");

fn numbers(text: &str) -> Vec<i32> {
    text.split(|c: char| !c.is_ascii_digit() && c != '-').filter(|n| !n.is_empty() && *n != "-").map(|n| n.parse().unwrap()).collect()
}

/// A line's own part: the notifications printed into it cut off.
fn own(line: &str) -> &str {
    line.split("    notify").next().unwrap()
}

/// lv2306's "autosize" case `name`: the client area's width, the six
/// texts' widths (three items' and three headers') and the six fitted
/// widths (LVSCW_AUTOSIZE and LVSCW_AUTOSIZE_USEHEADER of each column).
fn autosize_case(oracle: &str, name: &str) -> (i32, Vec<i32>, Vec<i32>) {
    let start = format!("  {name}: client ");
    let mut lines = oracle.lines().skip_while(|l| !l.starts_with(&start));
    let first = numbers(&own(lines.next().unwrap())[start.len()..]);
    let fitted = numbers(own(lines.next().unwrap()));
    (first[0], first[1..].to_vec(), fitted)
}

fn fitted(ctx: &ApiContext, program: &mut Program, list: u32, column: u32, mode: i32) -> i32 {
    assert_eq!(listview_proc(ctx, program, list, 0x101E, column, mode as u32), 1);
    listview_proc(ctx, program, list, 0x101D, column, 0) as i32
}

/// A WM_PAINT into a bitmap.
fn paint(ctx: &ApiContext, program: &mut Program, list: u32) {
    let gdi = |program: &mut Program, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(ctx, program, "GDI32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).unwrap().value;
    let dc = gdi(program, "CreateCompatibleDC", &[0]);
    let bitmap = gdi(program, "CreateBitmap", &[300, 200, 1, 32, 0]);
    gdi(program, "SelectObject", &[dc, bitmap]);
    send(ctx, program, list, 0x000F, dc, 0);
}

/// LVSCW_AUTOSIZE: the first column its widest text and 8, the small
/// images and the state images (version 6: and 3); another its widest
/// text and 12, version 6 at least 25; a list of no items 6 (25).
/// LVSCW_AUTOSIZE_USEHEADER: that or the header's text and 12; the last
/// column the rest of the client area, a WS_BORDER border counted in.
#[test]
fn fitted_columns_are_as_wide_as_windows_measures_them() {
    for (oracle, v6) in [(MORE_V5, false), (MORE_V6, true)] {
        let least = if v6 { 25 } else { 0 };
        let state = if v6 { 19 } else { 16 };
        for (name, images) in [("client edge", 0), ("small 16", 16), ("state 16", state), ("check boxes", 16)] {
            let (_, texts, widths) = autosize_case(oracle, name);
            assert_eq!(widths[0], texts[0] + 8 + images, "{name} {v6}");
            assert_eq!(widths[1], widths[0].max(texts[3] + 12), "{name} {v6}");
            assert_eq!(widths[2], (texts[1] + 12).max(least), "{name} {v6}");
            assert_eq!(widths[4], texts[2] + 12, "{name} {v6}");
        }
        for (name, border) in [("no border", 0), ("WS_BORDER", 2), ("client edge", 0)] {
            let (client, _, widths) = autosize_case(oracle, name);
            assert_eq!(widths[5], client + border - widths[1] - widths[3], "{name} {v6}");
        }
        assert_eq!(autosize_case(oracle, "no items").2[..3], [if v6 { 25 } else { 6 }, 44, if v6 { 25 } else { 12 }]);
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            ctx.shared.borrow_mut().uxtheme.themed = v6;
            fill(&ctx, &mut program, list, &[("Name", 100), ("Kind of thing", 60), ("Type", 80)], &["Alpha", "A longer text here"]);
            let font = ListFont::of(&ctx, list);
            let wide = |text: &str| font.extent_width(&text.encode_utf16().collect::<Vec<u16>>());
            let label = wide("A longer text here");
            let what = format!("{ptr_size} {v6}");
            assert_eq!(fitted(&ctx, &mut program, list, 0, LVSCW_AUTOSIZE), label + 8, "{what}");
            assert_eq!(fitted(&ctx, &mut program, list, 1, LVSCW_AUTOSIZE), 12.max(least), "{what}: no text");
            let small = image_list_of(&ctx, 0x9100, 16);
            listview_proc(&ctx, &mut program, list, 0x1003, 1, small);
            assert_eq!(fitted(&ctx, &mut program, list, 0, LVSCW_AUTOSIZE), label + 8 + 16, "{what}: small images");
            let states = image_list_of(&ctx, 0x9200, 16);
            listview_proc(&ctx, &mut program, list, 0x1003, 2, states);
            let first = label + 8 + 16 + state;
            assert_eq!(fitted(&ctx, &mut program, list, 0, LVSCW_AUTOSIZE), first, "{what}: and state images");
            assert_eq!(fitted(&ctx, &mut program, list, 0, LVSCW_AUTOSIZE_USEHEADER), first.max(wide("Name") + 12), "{what}");
            let second = fitted(&ctx, &mut program, list, 1, LVSCW_AUTOSIZE_USEHEADER);
            assert_eq!(second, wide("Kind of thing") + 12, "{what}");
            let client = client_size(&ctx, list).0;
            let rest = (client - first.max(wide("Name") + 12) - second).max(wide("Type") + 12);
            assert_eq!(fitted(&ctx, &mut program, list, 2, LVSCW_AUTOSIZE_USEHEADER), rest, "{what}: the rest of {client}");
            // After columns that leave nothing: what its texts measure.
            listview_proc(&ctx, &mut program, list, 0x101E, 0, 200);
            listview_proc(&ctx, &mut program, list, 0x101E, 1, 200);
            assert_eq!(fitted(&ctx, &mut program, list, 2, LVSCW_AUTOSIZE_USEHEADER), (wide("Type") + 12).max(least), "{what}");
            // WS_BORDER: its two pixels are counted in.
            listview_proc(&ctx, &mut program, list, 0x101E, 0, 40);
            listview_proc(&ctx, &mut program, list, 0x101E, 1, 30);
            ctx.shared.borrow_mut().gui.window_mut(list).unwrap().style |= 0x0080_0000;
            let client = client_size(&ctx, list).0;
            assert_eq!(fitted(&ctx, &mut program, list, 2, LVSCW_AUTOSIZE_USEHEADER), client + 2 - 70, "{what}: WS_BORDER");

            // Check boxes, and a list of no items.
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            ctx.shared.borrow_mut().uxtheme.themed = v6;
            fill(&ctx, &mut program, list, &[("Name", 100)], &["Alpha"]);
            listview_proc(&ctx, &mut program, list, 0x1036, 4, 4);
            let label = ListFont::of(&ctx, list).extent_width(&"Alpha".encode_utf16().collect::<Vec<u16>>());
            assert_eq!(fitted(&ctx, &mut program, list, 0, LVSCW_AUTOSIZE), label + 8 + 16, "{what}: check boxes");
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            ctx.shared.borrow_mut().uxtheme.themed = v6;
            fill(&ctx, &mut program, list, &[("Name", 100), ("Type", 80)], &[]);
            let small = image_list_of(&ctx, 0x9100, 16);
            listview_proc(&ctx, &mut program, list, 0x1003, 1, small);
            assert_eq!(fitted(&ctx, &mut program, list, 0, LVSCW_AUTOSIZE), if v6 { 25 } else { 6 }, "{what}: no items");
            assert_eq!(fitted(&ctx, &mut program, list, 1, LVSCW_AUTOSIZE), if v6 { 25 } else { 12 }, "{what}: no items");
        }
    }
}

/// LVM_HITTEST and LVM_SUBITEMHITTEST above a report's first row: the
/// row is the distance from it over the rows' height, truncated toward
/// zero, so the rows' height above the first row finds it (lv2222.c,
/// rows of 17 under a header of 19: "hit 5 5 -> 0 flags 2", "hit 30 8 ->
/// 0 flags 4"; version 6, rows of 19 under 24: "hit 5 5 -> -1 flags 1").
#[test]
fn a_hit_in_the_header_band_finds_the_first_row_a_rows_height_above_it() {
    assert!(V5.lines().any(|l| l == "    hit 5 5 -> 0 flags 2 item 0 subitem -> 0 flags 2 item 0 sub 0"));
    assert!(V5.lines().any(|l| l == "    hit 30 8 -> 0 flags 4 item 0 subitem -> 0 flags 4 item 0 sub 0"));
    assert!(V6.lines().any(|l| l == "    hit 5 5 -> -1 flags 1 item -1 subitem -> -1 flags 1 item -1 sub 0"));
    assert!(V6.lines().any(|l| l == "    hit 30 8 -> 0 flags 4 item 0 subitem -> 0 flags 4 item 0 sub 0"));
    for v6 in [false, true] {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            ctx.shared.borrow_mut().uxtheme.themed = v6;
            fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &["alpha", "beta", "gamma"]);
            let (left, top, _, bottom) = lv_rect(&ctx, &mut program, list, 0, LVIR_LABEL);
            let row = bottom - top;
            let mut hit = |msg: u32, y: i32| {
                let info = 0x7_6000;
                let _ = program.write_u32(info, (left + 3) as u32);
                let _ = program.write_u32(info + 4, y as u32);
                listview_proc(&ctx, &mut program, list, msg, 0, info) as i32
            };
            for msg in [0x1012, 0x1039] {
                let what = format!("{ptr_size} {v6} {msg:x}");
                assert_eq!(hit(msg, top), 0, "{what}");
                assert_eq!(hit(msg, top + row), 1, "{what}");
                assert_eq!(hit(msg, top - 1), 0, "{what}: just above the first row");
                assert_eq!(hit(msg, top - row + 1), 0, "{what}: a row's height above it");
                assert_eq!(hit(msg, top - row), -1, "{what}: and no further");
            }
        }
    }
}

/// The list view's LVM_GETCOUNTPERPAGE: the rows of a column, above
/// where the horizontal bar goes, times the whole columns across
/// (lv2306.c "listview", 316 x 196, rows of 17: "per page 10" in a
/// column of 160, "per page 40" in columns of 70; both versions).
#[test]
fn the_list_views_count_per_page_is_its_rows_times_its_whole_columns() {
    for oracle in [MORE_V5, MORE_V6] {
        let mut lines = oracle.lines().skip_while(|l| *l != "  5 items, images of 16").skip(1);
        assert!(lines.next().unwrap().starts_with("    as made: count 5 per page 10 "));
        assert!(lines.next().unwrap().starts_with("    column 70: count 5 per page 40 "));
        assert_eq!(((196 - 17) / 17) * (316 / 160), 10);
        assert_eq!(((196 - 17) / 17) * (316 / 70), 40);
    }
    for v6 in [false, true] {
        for ptr_size in [4, 8] {
            let (ctx, mut program, _) = program_list(ptr_size, LVS_REPORT);
            ctx.shared.borrow_mut().uxtheme.themed = v6;
            let list = sized_list(&ctx, &mut program, LVS_LIST, 320, 200);
            let small = image_list_of(&ctx, 0x9100, 16);
            listview_proc(&ctx, &mut program, list, 0x1003, 1, small);
            fill(&ctx, &mut program, list, &[], &["alpha", "beta", "gamma", "delta", "epsilon"]);
            let (_, top, _, bottom) = lv_rect(&ctx, &mut program, list, 0, LVIR_BOUNDS);
            let (width, height) = client_size(&ctx, list);
            let rows = (height - user::bar_width(&ctx, list)) / (bottom - top);
            for column in [70, 100, 160] {
                listview_proc(&ctx, &mut program, list, 0x101E, 0, column);
                let per_page = listview_proc(&ctx, &mut program, list, 0x1028, 0, 0) as i32;
                assert_eq!(per_page, rows * (width / column as i32), "{ptr_size} {v6}: columns of {column}");
            }
        }
    }
}

/// Version 5's LVM_GETVIEWRECT in the list view: 2147483647 0 0 0 for a
/// list made in it (lv2306.c "listview"), and after small icons their
/// bounds as they were (lv2222.c "list": "view rect 1 0 0 154 87" where
/// the five small icons, rows of 17, answered the client area's 316 x
/// 196).
#[test]
fn version_5s_list_view_answers_the_icons_bounds_it_had() {
    assert!(MORE_V5.lines().any(|l| l.starts_with("    as made: count 5 per page 10 top 0 view 1 2147483647 0 0 0 origin 0 ")));
    let line = V5.lines().skip_while(|l| *l != "list:").find(|l| l.starts_with("    view rect ")).unwrap();
    assert_eq!(line, "    view rect 1 0 0 154 87 origin 0 -777 -777");
    assert_eq!(87, 5 * 17 + 2);
    for ptr_size in [4, 8] {
        let view_rect = |ctx: &ApiContext, program: &mut Program, list: u32| {
            assert_eq!(listview_proc(ctx, program, list, 0x1022, 0, 0x7_7000), 1);
            let r = crate::win32::gdi::read_rect(program, 0x7_7000).unwrap();
            (r.left, r.top, r.right, r.bottom)
        };
        let (ctx, mut program, _) = program_list(ptr_size, LVS_REPORT);
        let list = sized_list(&ctx, &mut program, LVS_LIST, 320, 200);
        fill(&ctx, &mut program, list, &[], &["alpha", "beta"]);
        assert_eq!(view_rect(&ctx, &mut program, list), (i32::MAX, 0, 0, 0), "{ptr_size}: made a list view");

        let (ctx, mut program, _) = program_list(ptr_size, LVS_REPORT);
        let list = sized_list(&ctx, &mut program, LVS_SMALLICON, 320, 200);
        fill(&ctx, &mut program, list, &[], &["alpha", "beta", "gamma", "delta", "epsilon"]);
        let (width, height) = client_size(&ctx, list);
        assert_eq!(view_rect(&ctx, &mut program, list), (0, 0, width, height), "{ptr_size}: small icons");
        let last = lv_rect(&ctx, &mut program, list, 4, LVIR_BOUNDS);
        listview_proc(&ctx, &mut program, list, 0x108E, LVS_LIST, 0);
        let (left, top, right, bottom) = view_rect(&ctx, &mut program, list);
        assert_eq!((left, top, bottom), (0, 0, last.3 + 2), "{ptr_size}: the list view after them");
        assert!(right > 0 && right < width, "{ptr_size}: {right}");
    }
}

/// A report row's text the parent keeps is asked for only when it is
/// needed, with the cchTextMax Windows gives: none for LVIR_BOUNDS,
/// LVIR_ICON and LVIR_LABEL, 264 to measure it (LVIR_SELECTBOUNDS in
/// version 5), the program's own for LVM_GETITEM, 260 to draw it; and a
/// paint asks after its first custom-draw stage (lv2222.c "report").
#[test]
fn a_callback_text_is_asked_for_when_needed_with_windows_sizes() {
    for oracle in [V5, V6] {
        for line in ["    notify list LVN_GETDISPINFOA item 2 sub 0 mask 1 max 64", "    notify list LVN_GETDISPINFOA item 2 sub 0 mask 1 max 260", "    notify list LVN_GETDISPINFOA item 2 sub 1 mask 1 max 260"] {
            assert!(oracle.lines().any(|l| l == line), "{line}");
        }
    }
    assert!(V5.lines().any(|l| l == "    notify list LVN_GETDISPINFOA item 2 sub 0 mask 1 max 264"));
    for v6 in [false, true] {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            ctx.shared.borrow_mut().uxtheme.themed = v6;
            fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &[]);
            let item = 0x5_1000;
            let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVITEM, item);
            for (field, value) in [(0, 1), (1, 0), (2, 0), (5, LPSTR_TEXTCALLBACK)] {
                view.set(&mut program, field, value);
            }
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x104D, 0, item), 0);
            program.dispinfo = ("cb".into(), 0, 0);
            program.asked.clear();
            let what = format!("{ptr_size} {v6}");
            for code in [LVIR_BOUNDS, LVIR_ICON, LVIR_LABEL] {
                lv_rect(&ctx, &mut program, list, 0, code);
                assert_eq!(program.asked, [], "{what}: part {code}");
            }
            lv_rect(&ctx, &mut program, list, 0, LVIR_SELECTBOUNDS);
            assert_eq!(core::mem::take(&mut program.asked), [(0, 0, 1, 264)], "{what}: to measure");
            for (field, value) in [(0, 1), (1, 0), (2, 0), (5, 0x5_3000), (6, 64)] {
                view.set(&mut program, field, value);
            }
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x104B, 0, item), 1);
            assert_eq!(core::mem::take(&mut program.asked), [(0, 0, 1, 64)], "{what}: LVM_GETITEM");
            program.seen.clear();
            paint(&ctx, &mut program, list);
            assert_eq!(core::mem::take(&mut program.asked), [(0, 0, 1, 260), (0, 1, 1, 260)], "{what}: drawn");
            let codes: Vec<i32> = program.seen.iter().map(|s| s.0).filter(|c| [-12, -150, -177].contains(c)).collect();
            assert_eq!(codes[0], -12, "{what}: the first stage before the asking, {codes:?}");
        }
    }
}

/// A list that asks its parent for its items (LVS_OWNERDATA): a row's
/// indent for its bounds, its text alone for LVIR_SELECTBOUNDS, text
/// and image at once for LVM_GETITEM with the program's cchTextMax,
/// LVN_ODCACHEHINT before a paint's asking, and each row drawn asked as
/// Windows asks it (lv2222.c "ownerdata").
#[test]
fn a_virtual_lists_rows_are_asked_as_windows_asks_them() {
    for (oracle, v6) in [(V5, false), (V6, true)] {
        let wanted: &[&str] = if v6 {
            &["item 5 sub 0 mask b max 64", "item 0 sub 0 mask 1b max 260"]
        } else {
            &["item 5 sub 0 mask 3 max 64", "item 0 sub 0 mask 13 max 260"]
        };
        for line in wanted.iter().chain(&["item 0 sub 0 mask 10 max -1", "item 0 sub 0 mask 1 max 264", "item 0 sub 1 mask 1 max 260"]) {
            assert!(oracle.lines().skip_while(|l| *l != "ownerdata:").any(|l| l == format!("    notify list LVN_GETDISPINFOA {line}")), "{line}");
        }
        let hint = if v6 { "    notify list LVN_ODCACHEHINT from 0 to 9" } else { "    notify list LVN_ODCACHEHINT from 0 to 10" };
        assert!(oracle.lines().any(|l| l == hint));
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | 0x1000);
            ctx.shared.borrow_mut().uxtheme.themed = v6;
            fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &[]);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x102F, 100, 0), 1);
            program.dispinfo = ("cb".into(), 0, 0);
            program.asked.clear();
            let what = format!("{ptr_size} {v6}");
            for code in [LVIR_BOUNDS, LVIR_ICON, LVIR_LABEL] {
                lv_rect(&ctx, &mut program, list, 0, code);
                // (The bounds ask nothing: lv2325.c "asks", #2326.)
                let wanted: &[(i32, i32, u32, i32)] = if code == LVIR_BOUNDS { &[] } else { &[(0, 0, 0x10, -1)] };
                assert_eq!(core::mem::take(&mut program.asked), wanted, "{what}: part {code}");
            }
            lv_rect(&ctx, &mut program, list, 0, LVIR_SELECTBOUNDS);
            // (The indent before the text: lv2325.c "asks", #2326.)
            assert_eq!(core::mem::take(&mut program.asked), [(0, 0, 0x10, -1), (0, 0, 1, 264)], "{what}");
            let item = 0x5_1000;
            let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVITEM, item);
            // (The probe's stateMask, 0xFFFF: version 6 asks the state
            // for its bits 0xF00 alone, #2326.)
            for (field, value) in [(0, 0xF), (1, 5), (2, 0), (4, 0xFFFF), (5, 0x5_3000), (6, 64)] {
                view.set(&mut program, field, value);
            }
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x104B, 0, item), 1);
            assert_eq!(core::mem::take(&mut program.asked), [(5, 0, if v6 { 0xB } else { 3 }, 64)], "{what}: LVM_GETITEM");
            let per_page = listview_proc(&ctx, &mut program, list, 0x1028, 0, 0) as i32;
            program.seen.clear();
            paint(&ctx, &mut program, list);
            let hints: Vec<(i32, i32)> = program.seen.iter().filter(|s| s.0 == -113).map(|s| (s.1, s.2)).collect();
            assert_eq!(hints, [(0, per_page)], "{what}");
            let first: &[(i32, i32, u32, i32)] = if v6 {
                &[(0, 0, 0x10, -1), (0, 0, 1, 264), (0, 0, 0x1B, 260), (0, 0, 0x10, -1), (0, 1, 1, 260)]
            } else {
                &[(0, 0, 0x13, 260), (0, 0, 0x10, -1), (0, 1, 1, 260)]
            };
            assert_eq!(&program.asked[..first.len()], first, "{what}: the first row drawn");
            // (The row the client area's bottom cuts too, #2326; where
            // the rows fit it exactly version 6 measures the next one.)
            let drawn = rows_drawn(&ctx, list);
            let next = if v6 && drawn == per_page as usize { 2 } else { 0 };
            assert_eq!(program.asked.len(), first.len() * drawn + next, "{what}: each row shown, no other");
        }
    }
}

/// LVS_SHOWSELALWAYS: custom draw's uItemState has CDIS_SELECTED for
/// every item, selected or not, in both versions (lv2222.c "custom draw
/// every item", no item selected: "state 211" of the focused one,
/// "state 201" of the others); without the style only the selected.
#[test]
fn every_item_is_drawn_cdis_selected_under_lvs_showselalways() {
    for oracle in [V5, V6] {
        // (Version 6's lines have the item's rectangle too.)
        assert!(oracle.lines().any(|l| l.starts_with("    custom draw list stage 10001 item 1 ") && l.contains(" state 201 lparam 101 ")));
        assert!(oracle.lines().any(|l| l.starts_with("    custom draw list stage 10001 item 0 ") && l.contains(" state 211 lparam 100 ")));
    }
    for v6 in [false, true] {
        for (style, drawn_selected) in [(0x8, true), (0, false)] {
            for ptr_size in [4, 8] {
                let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | style);
                ctx.shared.borrow_mut().uxtheme.themed = v6;
                fill(&ctx, &mut program, list, &[("Name", 100)], &["alpha", "beta"]);
                program.draw_answers.insert(1, 0x20);
                program.seen.clear();
                paint(&ctx, &mut program, list);
                let states: Vec<i32> = program.seen.iter().filter(|s| s.0 == -12 && s.1 == 0x1_0001).map(|s| numbers(s.3.as_deref().unwrap())[4] & 1).collect();
                assert_eq!(states, [i32::from(drawn_selected); 2], "{ptr_size} {v6} style {style:x}");
                assert_eq!(listview_proc(&ctx, &mut program, list, 0x1032, 0, 0), 0, "none selected");
            }
        }
    }
}

/// Version 5 without LVS_AUTOARRANGE carries the icons' places from
/// small icons to large and back, scaled by the two views' cells
/// (lv2306.c "places": small icons at 0,0 112,0 0,17 112,17 0,34 in
/// cells of 112 x 17 are large icons at 21,2 96,2 21,77 96,77 21,152 in
/// cells of 75; a large icon moved to 150,100 is a small one at 112,22
/// in cells of 65 x 17, and a large one again at 150,99).
#[test]
fn version_5_carries_the_icons_places_to_the_other_icon_view_scaled() {
    use crate::win32::trackbar::mul_div;
    let places = |start: &str, line: &str| -> Vec<(i32, i32)> {
        let found = MORE_V5.lines().skip_while(|l| *l != start).find(|l| l.starts_with(line)).unwrap();
        let n = numbers(&found[line.len()..found.find(" view ").unwrap()]);
        n.chunks(2).map(|p| (p[0], p[1])).collect()
    };
    let small = places("  small icons to large and back", "    as made: ");
    let large = places("  small icons to large and back", "    large: ");
    assert_eq!(large, small.iter().map(|&(x, y)| (mul_div(x, 75, 112) + 21, mul_div(y, 75, 17) + 2)).collect::<Vec<_>>());
    let moved = places("  large icons, an item moved, to small and back", "    item 1 to 150,100: ");
    let smaller = places("  large icons, an item moved, to small and back", "    small: ");
    assert_eq!(smaller, moved.iter().map(|&(x, y)| (mul_div(x - 21, 65, 75), mul_div(y - 2, 17, 75))).collect::<Vec<_>>());
    let back = places("  large icons, an item moved, to small and back", "    large: ");
    assert_eq!(back, smaller.iter().map(|&(x, y)| (mul_div(x, 75, 65) + 21, mul_div(y, 75, 17) + 2)).collect::<Vec<_>>());

    for ptr_size in [4, 8] {
        let (ctx, mut program, _) = program_list(ptr_size, LVS_REPORT);
        let list = sized_list(&ctx, &mut program, LVS_SMALLICON, 320, 200);
        let images = image_list_of(&ctx, 0x9300, 32);
        listview_proc(&ctx, &mut program, list, 0x1003, 0, images);
        fill(&ctx, &mut program, list, &[], &["Alpha", "Beta", "Gamma", "Delta", "Epsilon"]);
        let spacing = |program: &mut Program, small: u32| {
            let answer = listview_proc(&ctx, program, list, 0x1033, small, 0);
            ((answer & 0xFFFF) as i32, (answer >> 16) as i32)
        };
        let at = |program: &mut Program| (0..5).map(|i| lv_position(&ctx, program, list, i).1).collect::<Vec<_>>();
        let (first, cell) = (at(&mut program), spacing(&mut program, 1));
        listview_proc(&ctx, &mut program, list, 0x108E, LVS_ICON, 0);
        let (wide, high) = spacing(&mut program, 0);
        let lead = ((wide - 32) / 2, 2);
        let scaled: Vec<(i32, i32)> = first.iter().map(|&(x, y)| (mul_div(x, wide, cell.0) + lead.0, mul_div(y, high, cell.1) + lead.1)).collect();
        assert_eq!(at(&mut program), scaled, "{ptr_size}: large icons, cells of {cell:?} to {wide} x {high}");
        set_position(&ctx, &mut program, list, 1, (150, 100));
        let moved = at(&mut program);
        assert_eq!(moved[1], (150, 100));
        listview_proc(&ctx, &mut program, list, 0x108E, LVS_SMALLICON, 0);
        let cell = spacing(&mut program, 1);
        let scaled: Vec<(i32, i32)> = moved.iter().map(|&(x, y)| (mul_div(x - lead.0, cell.0, wide), mul_div(y - lead.1, cell.1, high))).collect();
        assert_eq!(at(&mut program), scaled, "{ptr_size}: small icons again, cells of {cell:?}");
    }
}
