//! #2325 and #2326: a report's LVS_EX_GRIDLINES lines, and more of what
//! the three-way comparison's list view differed in, against Windows'
//! lines (`scripts/windows-oracle/lv2325.c`; `testdata/
//! lv2325-windows.txt` and `lv2325v6-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_columns::list_pixel;
use super::list_icons::{image_list_of, lv_origin, lv_position, lv_rect, set_position, sized_list};
use super::*;
use crate::win32::gdi::sys_color;
use crate::win32::header::{CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW};
use crate::win32::listselect::{list_page, nearest_towards, page_towards, VK_DOWN, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RIGHT, VK_UP};

const V5: &str = include_str!("../../testdata/lv2325-windows.txt");
const V6: &str = include_str!("../../testdata/lv2325v6-windows.txt");

const LVS_EX_GRIDLINES: u32 = 1;
const KEYS: [u32; 6] = [VK_LEFT, VK_UP, VK_RIGHT, VK_DOWN, VK_PRIOR, VK_NEXT];

fn numbers(text: &str) -> Vec<i32> {
    text.split(|c: char| !c.is_ascii_digit() && c != '-').filter(|n| !n.is_empty() && *n != "-").map(|n| n.parse().unwrap()).collect()
}

/// The lines of `oracle`'s section `name` ("grid:", ...).
fn section<'a>(oracle: &'a str, name: &str) -> impl Iterator<Item = &'a str> {
    let name = name.to_string();
    oracle.lines().skip_while(move |l| *l != name).skip(1).take_while(|l| l.starts_with(' '))
}

/// A list of version `v6` in a program of `ptr_size`: 320 x 200 with a
/// client edge (a client area of 316 x 196), as the probe's.
fn list_of(ptr_size: u32, v6: bool, style: u32, width: i32) -> (ApiContext, Program, u32) {
    let (ctx, mut program, _) = program_list(ptr_size, LVS_REPORT);
    ctx.shared.borrow_mut().uxtheme.themed = v6;
    let list = sized_list(&ctx, &mut program, style, width, 200);
    (ctx, program, list)
}

/// LVM_SETITEMSTATE.
fn set_state(ctx: &ApiContext, program: &mut Program, list: u32, index: u32, state: u32, mask: u32) {
    let item = 0x5_1000;
    let view = crate::win32::x64::View::new(program, &crate::win32::x64::LVITEM, item);
    for (field, value) in [(0, 8), (3, state), (4, mask)] {
        view.set(program, field, value);
    }
    assert_eq!(listview_proc(ctx, program, list, 0x102B, index, item), 1);
}

/// The dump `tag` of the probe's list `name`: the client area's size
/// and, for each run of rows, the x of its pixels in COLOR_BTNFACE.
fn dump(oracle: &str, name: &str, tag: &str) -> ((i32, i32), Vec<(i32, i32, Vec<bool>)>) {
    let mut lines = section(oracle, "grid:").skip_while(|l| *l != format!("  list {name}")).skip(1).skip_while(|l| !l.starts_with(&format!("  grid {tag} ")));
    let heading = numbers(&lines.next().unwrap_or_else(|| panic!("{name}: {tag}"))[tag.len() + 7..]);
    let rows = lines
        .take_while(|l| l.starts_with("    y "))
        .map(|l| {
            let (ys, runs) = l[6..].split_once(": ").unwrap();
            let ys = numbers(&ys.replace('-', " "));
            let face = runs.split(' ').flat_map(|run| core::iter::repeat_n(run.starts_with('F'), run[1..].parse().unwrap())).collect();
            (ys[0], ys[1], face)
        })
        .collect();
    ((heading[0], heading[1]), rows)
}

/// The probe's `grid_list`: a report of three columns (`widths`; one
/// under 0: not made), small images of `images` (0: none), `items`
/// items, and LVS_EX_GRIDLINES.
fn grid_list(ptr_size: u32, v6: bool, style: u32, images: i32, items: usize, widths: [i32; 3]) -> (ApiContext, Program, u32) {
    let (ctx, mut program, list) = list_of(ptr_size, v6, LVS_REPORT | style, 320);
    let columns: Vec<(&str, i32)> = widths.iter().filter(|w| **w >= 0).map(|w| ("", *w)).collect();
    fill(&ctx, &mut program, list, &columns, &[]);
    if images != 0 {
        listview_proc(&ctx, &mut program, list, 0x1003, 1, image_list_of(&ctx, 0x00A1_0010, images));
    }
    listview_proc(&ctx, &mut program, list, 0x1036, LVS_EX_GRIDLINES, LVS_EX_GRIDLINES);
    fill(&ctx, &mut program, list, &[], &vec!["  "; items]);
    (ctx, program, list)
}

/// The list painted has COLOR_BTNFACE where the dump has it and nowhere
/// else, from row `from` down (the header's band is the header's).
fn assert_lines(ctx: &ApiContext, program: &mut Program, list: u32, (size, rows): &((i32, i32), Vec<(i32, i32, Vec<bool>)>), from: i32, what: &str) {
    listview_proc(ctx, program, list, 0x000F, 0, 0);
    assert_eq!(client_size(ctx, list), *size, "{what}: the client area");
    let face = sys_color(15);
    for (first, last, wanted) in rows {
        assert_eq!(wanted.len() as i32, size.0, "{what}");
        for y in (*first..=*last).filter(|y| *y >= from) {
            let got: Vec<bool> = (0..size.0).map(|x| list_pixel(ctx, list, x, y) == face).collect();
            let differs = (0..wanted.len()).find(|&x| got[x] != wanted[x]);
            assert_eq!(differs, None, "{what}: row {y} (rows {first} to {last}), x of the first pixel that differs");
        }
    }
}

/// #2325: LVS_EX_GRIDLINES draws a report's lines in COLOR_BTNFACE: an
/// upright one a pixel wide at each column's right edge (scrolled with
/// the columns; one for two columns that end at the same place), from
/// the client area's top to its bottom, and a level one across the whole
/// client area under each row's place, items or not, down to the
/// bottom: the first a pixel above the rows (20 under version 5's
/// header, 23 under version 6's; 1 and 18 with no header), then a row
/// apart (17 and 19; 33 with images of 32). Rows scrolled stay where
/// they are. The row cut by the client area's bottom is drawn.
#[test]
fn a_reports_grid_lines_are_where_windows_draws_them() {
    for (oracle, v6) in [(V5, false), (V6, true)] {
        let rows_top = if v6 { 23 } else { 20 };
        for ptr_size in [4, 8] {
            let what = |name: &str| format!("{name}, {ptr_size} {v6}");
            let (ctx, mut program, list) = grid_list(ptr_size, v6, 0, 16, 3, [100, 60, 80]);
            assert_lines(&ctx, &mut program, list, &dump(oracle, "images of 16, 3 items", "as made"), rows_top, &what("as made"));
            // The style taken away: no line left.
            listview_proc(&ctx, &mut program, list, 0x1036, LVS_EX_GRIDLINES, 0);
            assert_lines(&ctx, &mut program, list, &dump(oracle, "images of 16, 3 items", "the style taken away"), rows_top, &what("taken away"));

            let (ctx, mut program, list) = grid_list(ptr_size, v6, LVS_NOCOLUMNHEADER, 16, 3, [100, 60, 80]);
            assert_lines(&ctx, &mut program, list, &dump(oracle, "no header", "as made"), 0, &what("no header"));

            let (ctx, mut program, list) = grid_list(ptr_size, v6, 0, 32, 3, [100, 60, 80]);
            assert_lines(&ctx, &mut program, list, &dump(oracle, "images of 32", "as made"), rows_top, &what("images of 32"));

            if !v6 {
                let (ctx, mut program, list) = grid_list(ptr_size, v6, 0, 16, 3, [100, 0, 80]);
                assert_lines(&ctx, &mut program, list, &dump(oracle, "a column of no width", "as made"), rows_top, &what("no width"));

                let (ctx, mut program, list) = grid_list(ptr_size, v6, 0, 16, 30, [100, 60, 80]);
                listview_proc(&ctx, &mut program, list, 0x1014, 0, 40);
                assert_eq!(listview_proc(&ctx, &mut program, list, 0x1027, 0, 0), 2, "scrolled by whole rows");
                assert_lines(&ctx, &mut program, list, &dump(oracle, "30 items", "scrolled down by 40"), rows_top, &what("scrolled down"));

                let (ctx, mut program, list) = grid_list(ptr_size, v6, 0, 16, 3, [200, 200, 80]);
                listview_proc(&ctx, &mut program, list, 0x1014, 30, 0);
                assert_lines(&ctx, &mut program, list, &dump(oracle, "wide columns", "scrolled across by 30"), rows_top, &what("scrolled across"));

                // A list view has none.
                let (ctx, mut program, list) = grid_list(ptr_size, v6, 0, 16, 3, [100, 60, 80]);
                {
                    let mut shared = ctx.shared.borrow_mut();
                    let window = shared.gui.window_mut(list).unwrap();
                    window.style = window.style & !3 | LVS_LIST;
                }
                assert_lines(&ctx, &mut program, list, &dump(oracle, "to the other views", "list view"), 0, &what("list view"));
            }
        }
    }
}

/// A parent that answers CDRF_SKIPDEFAULT to the first stage of the
/// custom drawing gets no grid line (lv2325.c "the first stage answered
/// CDRF_SKIPDEFAULT": every pixel the window's colour).
#[test]
fn a_report_the_parent_draws_all_of_has_no_grid_lines() {
    for (oracle, v6) in [(V5, false), (V6, true)] {
        let (_, rows) = dump(oracle, "images of 16, 3 items", "the first stage answered CDRF_SKIPDEFAULT");
        assert!(rows.iter().all(|(_, _, face)| !face.contains(&true)));
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = grid_list(ptr_size, v6, 0, 16, 3, [100, 60, 80]);
            program.draw_answers.insert(CDDS_PREPAINT, crate::win32::header::CDRF_SKIPDEFAULT);
            listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
            let face = sys_color(15);
            for y in 24..196 {
                assert!((0..316).all(|x| list_pixel(&ctx, list, x, y) != face), "{ptr_size} {v6}: row {y}");
            }
        }
    }
}

/// The pure rule: the lines of a layout (`grid_lines`).
#[test]
fn grid_lines_are_the_columns_right_edges_and_a_line_above_each_row() {
    let lines = |left: i32, rows_top: i32, size: (i32, i32)| grid_lines_of([100, 0, 80].into_iter(), left, rows_top, 17, size);
    assert_eq!(lines(0, 21, (316, 60)), (vec![100, 100, 180], vec![20, 37, 54]));
    assert_eq!(lines(30, 2, (160, 40)).0, vec![70, 70, 150]);
    assert_eq!(lines(30, 2, (150, 40)), (vec![70, 70], vec![1, 18, 35]));
    assert_eq!(lines(0, 0, (50, 40)), (vec![], vec![16, 33]));
}

/// A key section's lists: the items' places and, for each item, where
/// the six keys go from it.
fn key_lists<'a>(oracle: &'a str) -> Vec<(&'a str, Vec<(i32, i32)>, Vec<Vec<usize>>)> {
    let mut lists: Vec<(&str, Vec<(i32, i32)>, Vec<Vec<usize>>)> = Vec::new();
    for line in section(oracle, "keys:").skip(1) {
        if let Some(from) = line.strip_prefix("    from ") {
            let n = numbers(from);
            lists.last_mut().unwrap().2.push(n[1..].iter().map(|&to| to as usize).collect());
        } else {
            let (name, places) = line.trim_start().split_once(": ").unwrap();
            let n = numbers(places);
            lists.push((name, n.chunks(2).map(|p| (p[0], p[1])).collect(), Vec::new()));
        }
    }
    lists
}

/// #2326: the arrow keys and the page keys of the icon views go by the
/// items' places, and the list view's page keys by its columns: every
/// kept line of lv2325.c "keys" replayed through the rules
/// (`nearest_towards`, `page_towards`, `list_page`). The client area is
/// 196 high: two whole rows of large icons (75) and eleven of small
/// ones (17) in version 5, the nearest three and ten (19) in version 6.
#[test]
fn the_keys_of_the_icon_and_list_views_go_where_windows_goes() {
    let mut replayed = 0;
    for (oracle, v6) in [(V5, false), (V6, true)] {
        for (name, places, moves) in key_lists(oracle) {
            assert_eq!(places.len(), moves.len(), "{name}");
            for (from, wanted) in moves.iter().enumerate() {
                let got: Vec<usize> = if name.starts_with("list view") {
                    // (Ten to a column of 160 in 316: two columns shown.
                    // The arrows go by the grid, `Grid::next`.)
                    KEYS[4..].iter().map(|&vk| list_page(places.len(), 10, 2, from, vk)).collect()
                } else {
                    let cell = if name.starts_with("large") { 75 } else if v6 { 19 } else { 17 };
                    let rows = if v6 { (2 * 196 + cell) / (2 * cell) } else { 196 / cell };
                    let arrows = KEYS[..4].iter().map(|&vk| nearest_towards(&places, from, vk).unwrap_or(from));
                    arrows.chain(KEYS[4..].iter().map(|&vk| page_towards(&places, from, vk, rows * cell, v6).unwrap())).collect()
                };
                assert_eq!(got, wanted[wanted.len() - got.len()..], "{name} from {from} (version 6: {v6})");
                replayed += 1;
            }
        }
    }
    assert_eq!(replayed, 5 + 6 + 6 + 24 + 40 + 45 + 6 + 6 + 24 + 40);
}

/// The same through the window: five small icons in a list 320 wide
/// (Windows' two to a row, the long label's row its own), Down from
/// item 1 is item 4 under it and Right from item 2 item 1, in both
/// versions (lv2222.c's and lv2325.c's "small icons, 5 in 320").
#[test]
fn a_small_icon_lists_arrows_go_by_the_items_places() {
    let wanted = key_lists(V5).into_iter().find(|l| l.0 == "small icons, 5 in 320").unwrap();
    assert_eq!((wanted.2[1][3], wanted.2[2][2], wanted.2[4][1], wanted.2[3][2]), (4, 1, 1, 4));
    for v6 in [false, true] {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = list_of(ptr_size, v6, LVS_SMALLICON, 320);
            let row = if v6 { 19 } else { 17 };
            fill(&ctx, &mut program, list, &[], &["a", "b", "c", "d", "e"]);
            for (index, at) in [(0, 0), (112, 0), (0, row), (0, 2 * row), (112, 2 * row)].into_iter().enumerate() {
                set_position(&ctx, &mut program, list, index as u32, at);
                assert_eq!(lv_position(&ctx, &mut program, list, index as u32).1, at);
            }
            ctx.shared.borrow_mut().gui.focus_hwnd = list;
            for (from, vk, to) in [(1, VK_DOWN, 4), (2, VK_RIGHT, 1), (4, VK_UP, 1), (3, VK_RIGHT, 4), (1, VK_RIGHT, 1), (0, VK_DOWN, 2)] {
                set_state(&ctx, &mut program, list, u32::MAX, 0, 3);
                set_state(&ctx, &mut program, list, from, 3, 3);
                listview_proc(&ctx, &mut program, list, 0x0100, vk, 1);
                assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, u32::MAX, 1), to, "{ptr_size} {v6}: from {from} key {vk:x}");
            }
        }
    }
}

/// The custom drawing's item states of the paints of `list` in
/// `oracle`'s "selected:" section, by the paint's name.
fn kept_states<'a>(oracle: &'a str, list: &str) -> Vec<(&'a str, Vec<(i32, i32)>)> {
    let mut paints: Vec<(&str, Vec<(i32, i32)>)> = Vec::new();
    let heading = format!("  paint {list} ");
    let stage = format!("    custom draw {list} stage 10001 item ");
    let mut ours = false;
    for line in section(oracle, "selected:") {
        if line.starts_with("  paint ") {
            ours = line.starts_with(&heading);
            if ours {
                paints.push((&line[heading.len()..line.rfind(" 316").unwrap()], Vec::new()));
            }
        } else if let (true, Some(rest)) = (ours, line.strip_prefix(&stage)) {
            let item = numbers(rest)[0];
            let state = rest.split(" state ").nth(1).unwrap().split(' ').next().unwrap();
            paints.last_mut().unwrap().1.push((item, i32::from_str_radix(state, 16).unwrap()));
        }
    }
    paints
}

/// #2326: custom draw's CDIS_SELECTED in the icon views is the report
/// view's: every item with LVS_SHOWSELALWAYS; without it a selected
/// item while the list has the focus (lv2325.c "selected", large icons:
/// "state 201" for all three under the style, "state 200" for a
/// selected item of a list without the focus and "state 201" with it,
/// "state 210" for the focused one not selected). The items of an icon
/// view are drawn from the last to the first.
#[test]
fn an_icon_views_items_are_drawn_cdis_selected_as_windows_draws_them() {
    for (oracle, v6, lists) in [(V5, false, &["icons", "icons-always"][..]), (V6, true, &["icons-always"][..])] {
        for name in lists {
            let style = if name.ends_with("always") { 0x8 } else { 0 };
            for (paint, wanted) in kept_states(oracle, name) {
                for ptr_size in [4, 8] {
                    let (ctx, mut program, list) = list_of(ptr_size, v6, LVS_ICON | style, 320);
                    fill(&ctx, &mut program, list, &[], &["A", "A", "A"]);
                    if paint.starts_with("1 selected") {
                        set_state(&ctx, &mut program, list, 1, 2, 2);
                        set_state(&ctx, &mut program, list, 2, 1, 1);
                    }
                    ctx.shared.borrow_mut().gui.focus_hwnd = if paint.ends_with(", focus") { list } else { PARENT };
                    program.draw_answers.insert(CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW);
                    program.seen.clear();
                    listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
                    let got: Vec<(i32, i32)> = program.seen.iter().filter(|s| s.0 == -12 && s.1 == 0x1_0001).map(|s| (s.2, numbers(s.3.as_deref().unwrap())[4])).collect();
                    assert_eq!(got, wanted, "{name}, {paint}: {ptr_size} {v6}");
                }
            }
        }
    }
}

/// The notifications a line of the section "asks:" was followed by:
/// the LVN_GETDISPINFO asks under the line `after` of list `name`, as
/// (item, subitem, mask, cchTextMax or -1, stateMask or 0).
fn kept_asks(oracle: &str, name: &str, after: &str) -> Vec<(i32, i32, u32, i32, u32)> {
    let made = format!("  create {name} ");
    section(oracle, "asks:")
        .skip_while(|l| !l.starts_with(&made))
        .skip_while(|l| *l != after)
        .skip(1)
        .take_while(|l| l.starts_with("    "))
        .filter_map(|l| l.strip_prefix(&format!("    notify {name} LVN_GETDISPINFOA item ")))
        .map(|l| {
            let word = |key: &str| l.split(&format!("{key} ")).nth(1).map(|rest| rest.split(' ').next().unwrap());
            let hex = |key: &str| word(key).map_or(0, |n| u32::from_str_radix(n, 16).unwrap());
            (numbers(l)[0], word("sub").unwrap().parse().unwrap(), hex("mask"), word("max").unwrap().parse().unwrap(), hex("statemask"))
        })
        .collect()
}

/// A list whose parent keeps the items, as the probe's "virtual": two
/// columns, a hundred rows.
fn virtual_list(ptr_size: u32, v6: bool, height: i32) -> (ApiContext, Program, u32) {
    let (ctx, mut program, _) = program_list(ptr_size, LVS_REPORT);
    ctx.shared.borrow_mut().uxtheme.themed = v6;
    let list = sized_list(&ctx, &mut program, LVS_REPORT | 0x1000 | 0x8, 320, height);
    fill(&ctx, &mut program, list, &[("Name", 120), ("Size", 80)], &[]);
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x102F, 100, 0), 1);
    program.dispinfo = ("cb".into(), 0, 0);
    program.asked.clear();
    program.asked_states.clear();
    (ctx, program, list)
}

/// What the parent was asked since the last time, with each ask's
/// stateMask (0 where the state was not asked).
fn asked(program: &mut Program) -> Vec<(i32, i32, u32, i32, u32)> {
    let states = core::mem::take(&mut program.asked_states);
    core::mem::take(&mut program.asked).into_iter().zip(states).map(|((item, sub, mask, max), state)| (item, sub, mask, max, state)).collect()
}

/// #2326: version 6 asks the parent of an LVS_OWNERDATA list for the
/// state bits 0xF00 too: LVM_GETITEMSTATE and LVM_GETITEM whose
/// stateMask has one of them ("mask 8 max -1 statemask f00"; not for
/// stateMask 3 or f000), and LVM_GETITEM's text and image with it
/// ("mask 1b max 64 statemask f00"). Version 5 never asks the state
/// ("mask 13 max 64"). LVIR_SELECTBOUNDS asks the indent, then the
/// text, in both.
#[test]
fn a_virtual_lists_state_is_asked_as_windows_asks_it() {
    for (oracle, v6) in [(V5, false), (V6, true)] {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = virtual_list(ptr_size, v6, 200);
            let what = format!("{ptr_size} {v6}");
            for mask in [0xFFFF_u32, 3, 0xF000, 0xF04] {
                let line = format!("  LVM_GETITEMSTATE 2 {mask:x}");
                let wanted = if section(oracle, "asks:").any(|l| l == line) { kept_asks(oracle, "virtual", &line) } else { Vec::new() };
                assert_eq!(wanted.len(), usize::from(v6 && mask & 0xF00 != 0), "{line}");
                listview_proc(&ctx, &mut program, list, 0x102C, 2, mask);
                assert_eq!(asked(&mut program), wanted, "{what}: {line}");
            }
            for (mask, state_mask) in [(8_u32, 0xFFFF_u32), (8, 0), (8, 2), (1, 0), (0x1F, 0xFFFF)] {
                let line = format!("  LVM_GETITEMA 2 mask {mask:x} stateMask {state_mask:x}");
                let kept = section(oracle, "asks:").any(|l| l == line);
                assert!(kept || !v6, "{line}");
                let item = 0x5_1000;
                let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVITEM, item);
                for (field, value) in [(0, mask), (1, 2), (2, 0), (4, state_mask), (5, 0x5_3000), (6, 64)] {
                    view.set(&mut program, field, value);
                }
                assert_eq!(listview_proc(&ctx, &mut program, list, 0x1005, 0, item), 1);
                if kept {
                    assert_eq!(asked(&mut program), kept_asks(oracle, "virtual", &line), "{what}: {line}");
                }
                program.asked.clear();
                program.asked_states.clear();
            }
            lv_rect(&ctx, &mut program, list, 2, LVIR_BOUNDS);
            assert_eq!(asked(&mut program), kept_asks(oracle, "virtual", "  LVM_GETITEMRECT 2 LVIR_BOUNDS"), "{what}");
            lv_rect(&ctx, &mut program, list, 2, LVIR_SELECTBOUNDS);
            let wanted = kept_asks(oracle, "virtual", "  LVM_GETITEMRECT 2 LVIR_SELECTBOUNDS");
            assert_eq!(wanted, [(2, 0, 0x10, -1, 0), (2, 0, 1, 264, 0)]);
            assert_eq!(asked(&mut program), wanted, "{what}: LVIR_SELECTBOUNDS");
        }
    }
}

/// #2326: version 6 draws the rows of an LVS_OWNERDATA list from the
/// first to the last, the focused one after the others, and the row the
/// client area's bottom cuts with them (lv2325.c "paint virtual 176
/// high": a client area 172 high holds seven whole rows of 19 under the
/// header's 24; LVN_ODCACHEHINT says 0 to 7, rows 0 to 7 are asked,
/// row 3, the focused one, last; each row its indent, its text
/// measured, text, image, indent and state together, the indent again,
/// and its subitem).
#[test]
fn version_6_draws_a_virtual_lists_focused_row_last_and_the_cut_row_too() {
    let heading = "  paint virtual 176 high 299 x 172:";
    let wanted = kept_asks(V6, "virtual", heading);
    let hint = section(V6, "asks:").skip_while(|l| *l != heading).nth(1).unwrap();
    assert_eq!(hint, "    notify virtual LVN_ODCACHEHINT from 0 to 7");
    let row = |item: i32| [(item, 0, 0x10, -1, 0), (item, 0, 1, 264, 0), (item, 0, 0x1B, 260, 0xF00), (item, 0, 0x10, -1, 0), (item, 1, 1, 260, 0)];
    assert_eq!(wanted[..5], row(0));
    assert_eq!(wanted[wanted.len() - 10..], [row(7), row(3)].concat());
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = virtual_list(ptr_size, true, 176);
        assert_eq!(client_size(&ctx, list), (299, 172), "{ptr_size}");
        set_state(&ctx, &mut program, list, 3, 3, 3);
        program.asked.clear();
        program.asked_states.clear();
        program.seen.clear();
        listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
        let hints: Vec<(i32, i32)> = program.seen.iter().filter(|s| s.0 == -113).map(|s| (s.1, s.2)).collect();
        assert_eq!(hints, [(0, 7)], "{ptr_size}");
        let got = asked(&mut program);
        let order: Vec<i32> = got.chunks(5).map(|asks| asks[0].0).collect();
        assert_eq!(order, [0, 1, 2, 4, 5, 6, 7, 3], "{ptr_size}: {got:?}");
        for asks in got.chunks(5) {
            assert_eq!(asks, row(asks[0].0), "{ptr_size}");
        }
    }
    // Version 5: in their order, the cut row too.
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = virtual_list(ptr_size, false, 176);
        set_state(&ctx, &mut program, list, 3, 3, 3);
        program.asked.clear();
        listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
        let mut order: Vec<i32> = program.asked.iter().map(|ask| ask.0).collect();
        order.dedup();
        let (room, row) = (client_size(&ctx, list).1 - rows_top(&ctx, list), row_height(&ctx, list));
        assert!(room % row != 0, "{ptr_size}: a row is cut");
        assert_eq!(order, (0..room / row + 1).collect::<Vec<i32>>(), "{ptr_size}");
    }
}

/// #2326: LVSCW_AUTOSIZE of the first column asks a kept item's text
/// and image the parent keeps together, with a cchTextMax of 264
/// (lv2325.c "asks", the list "kept": "item 1 sub 0 mask 3 max 264",
/// "item 2 sub 0 mask 1 max 264", "item 3 sub 0 mask 2 max -1", nothing
/// for item 0 that has both); and LVIR_SELECTBOUNDS of a row under
/// LVS_EX_FULLROWSELECT is the row, the parent not asked ("0 38 200
/// 55" of a row of two columns of 120 and 80).
#[test]
fn a_kept_lists_callback_items_are_asked_as_windows_asks_them() {
    for (oracle, v6) in [(V5, false), (V6, true)] {
        let line = if v6 { "    -> 1 4 43 56 62" } else { "    -> 1 2 36 54 53" };
        let wanted = kept_asks(oracle, "kept", line);
        assert_eq!(wanted, [(1, 0, 3, 264, 0), (2, 0, 1, 264, 0), (3, 0, 2, -1, 0)]);
        let whole = numbers(section(oracle, "asks:").skip_while(|l| !l.starts_with("  create kept-fullrow")).find(|l| l.starts_with("    -> 1 ")).unwrap());
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = list_of(ptr_size, v6, LVS_REPORT | 0x8, 320);
            fill(&ctx, &mut program, list, &[("Name", 120), ("Size", 80)], &[]);
            listview_proc(&ctx, &mut program, list, 0x1003, 1, image_list_of(&ctx, 0x00A1_0010, 16));
            // Item 0: a text and an image; 1: both the parent's; 2: the
            // text the parent's; 3: the image.
            for (index, (text, image)) in [(false, 0_u32), (true, u32::MAX), (true, 0), (false, u32::MAX)].into_iter().enumerate() {
                let at = 0x6_8000;
                program.write_bytes(at, &crate::win32::nt6::testing::wide("Item")).unwrap();
                let item = 0x5_1000;
                let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVITEM, item);
                for (field, value) in [(0, 1 | 2), (1, index as u32), (2, 0), (5, if text { u32::MAX } else { at }), (7, image)] {
                    view.set(&mut program, field, value);
                }
                if text && ptr_size == 8 {
                    program.write_u32(view.at(5) + 4, u32::MAX).unwrap();
                }
                assert_eq!(listview_proc(&ctx, &mut program, list, 0x104D, 0, item), index as u32);
            }
            program.dispinfo = ("cb".into(), 0, 0);
            listview_proc(&ctx, &mut program, list, 0x1036, LVS_EX_FULLROWSELECT, LVS_EX_FULLROWSELECT);
            program.asked.clear();
            let bounds = lv_rect(&ctx, &mut program, list, 1, LVIR_BOUNDS);
            assert_eq!([1, bounds.0, bounds.1, bounds.2, bounds.3], whole[..], "{ptr_size} {v6}");
            assert_eq!(lv_rect(&ctx, &mut program, list, 1, LVIR_SELECTBOUNDS), bounds, "{ptr_size} {v6}");
            assert_eq!(program.asked, [], "{ptr_size} {v6}: not asked");
            program.asked_states.clear();
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x101E, 0, u32::MAX), 1);
            assert_eq!(asked(&mut program), wanted, "{ptr_size} {v6}: LVSCW_AUTOSIZE");
        }
    }
}

/// An "arranged:" case's lines: the first three items' places, the
/// view rectangle and the origin at each step.
fn arranged_case<'a>(name: &str) -> Vec<(&'a str, Vec<i32>)> {
    section(V6, "arranged:")
        .skip_while(|l| *l != format!("  {name}"))
        .skip(1)
        .take_while(|l| l.starts_with("    "))
        .map(|l| {
            let (step, rest) = l.trim_start().split_once(": ").unwrap();
            (step, numbers(rest))
        })
        .collect()
}

/// #2326: version 6's LVM_ARRANGE puts the origin back at the view's
/// start along a side the arranged items fit in, and leaves it where
/// it was scrolled to along one they do not (lv2325.c "arranged": five
/// large icons, item 1 moved to 10,130: "view 0 0 310 184 origin -11
/// 0", after LVM_ARRANGE "view 0 0 299 131 origin 0 0"; moved to
/// 100,-60: "origin 0 -62" and then "0 0"; forty scrolled down by 100:
/// "origin 0 100" stays; LVA_SNAPTOGRID the same).
#[test]
fn version_6s_arranged_icons_start_at_the_views_start() {
    for (name, items, moved, scrolled, how) in [
        ("5 large icons, item 1 at 10,130, LVA_DEFAULT", 5, Some((10, 130)), (0, 0), 0),
        ("5 large icons, item 1 at 10,130, LVA_SNAPTOGRID", 5, Some((10, 130)), (0, 0), 5),
        ("5 large icons, item 1 at 100,-60, LVA_DEFAULT", 5, Some((100, -60)), (0, 0), 0),
        ("40 large icons scrolled down, LVA_DEFAULT", 40, None, (0, 100), 0),
        ("40 large icons, item 1 at 500,20, scrolled across and down, LVA_DEFAULT", 40, Some((500, 20)), (150, 100), 0),
    ] {
        let kept = arranged_case(name);
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = list_of(ptr_size, true, if name.contains("small") { LVS_SMALLICON } else { LVS_ICON }, 320);
            listview_proc(&ctx, &mut program, list, 0x1003, 0, image_list_of(&ctx, 0x00A1_0020, 32));
            listview_proc(&ctx, &mut program, list, 0x1003, 1, image_list_of(&ctx, 0x00A1_0010, 16));
            fill(&ctx, &mut program, list, &[], &vec!["Item"; items]);
            listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
            let mut step = 0;
            let mut check = |ctx: &ApiContext, program: &mut Program, name: &str| {
                let (what, wanted) = &kept[step];
                step += 1;
                let mut got: Vec<i32> = (0..3).flat_map(|i| <[i32; 2]>::from(lv_position(ctx, program, list, i).1)).collect();
                assert_eq!(listview_proc(ctx, program, list, 0x1022, 0, 0x7_0000), 1);
                got.extend((0..4).map(|i| program.read_u32(0x7_0000 + 4 * i).unwrap() as i32));
                got.extend(<[i32; 2]>::from(lv_origin(ctx, program, list)));
                assert_eq!(&got, wanted, "{name}, {what}: {ptr_size}");
            };
            check(&ctx, &mut program, name);
            if let Some(at) = moved {
                set_position(&ctx, &mut program, list, 1, at);
                listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
                check(&ctx, &mut program, name);
            }
            if scrolled != (0, 0) {
                listview_proc(&ctx, &mut program, list, 0x1014, scrolled.0 as u32, scrolled.1 as u32);
                listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
                check(&ctx, &mut program, name);
            }
            listview_proc(&ctx, &mut program, list, 0x1016, how, 0);
            check(&ctx, &mut program, name);
            listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
            check(&ctx, &mut program, name);
        }
    }
}
