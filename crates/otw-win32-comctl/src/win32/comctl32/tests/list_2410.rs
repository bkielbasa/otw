//! #2410: where a list view's Home, End, Page Up, Page Down and arrows
//! go in each view, against Windows' lines
//! (`scripts/windows-oracle/lv2410.c` section "keys", run 51939081007,
//! Windows Server 2025 x64; `testdata/lv2410keysv6-windows.txt` of
//! comctl32 6.16 and `lv2410keys-windows.txt` of 5.82).
//!
//! Each kept part is replayed: the probe's list is made, each of its
//! steps done to OTW's list (the list at its start, an item focused,
//! selected and brought into view, then the key), and the focused item
//! and the view's origin (or top index) compared with the line.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_2377::{focus, probe_list};
use super::list_2378::images;
use super::list_icons::{lv_position, lv_rect, set_position, sized_list};
use super::list_selection::set_item_state;
use super::*;
use crate::win32::listselect::{VK_END, VK_HOME, VK_NEXT, VK_PRIOR, end_towards, list_page_columns};

const V6: &str = include_str!("../../testdata/lv2410keysv6-windows.txt");
/// Version 5's (the same run): some of the same lists.
const V5: &str = include_str!("../../testdata/lv2410keys-windows.txt");

const LVS_SHOWSELALWAYS: u32 = 0x8;
/// The probe's keys, in its lines' order.
const KEYS: [u32; 8] = [0x24, 0x23, 0x21, 0x22, 0x25, 0x26, 0x27, 0x28];

fn paint(ctx: &ApiContext, program: &mut Program, list: u32) {
    listview_proc(ctx, program, list, 0x000F, 0, 0);
}

/// The probe's `plain`: a list of `count` items "itemN" with image
/// lists of `large` and `small` pixels (0: none) given before the
/// items, and the keyboard focus.
pub(super) fn plain(ptr_size: u32, v6: bool, style: u32, (width, height): (i32, i32), count: u32, (large, small): (i32, i32)) -> (ApiContext, Program, u32) {
    let (ctx, mut program, first) = program_list(ptr_size, 0);
    ctx.shared.borrow_mut().uxtheme.themed = v6;
    ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
    let list = sized_list(&ctx, &mut program, style | LVS_SHOWSELALWAYS, width, height);
    fill(&ctx, &mut program, list, &[("Name", 100), ("Type", 80), ("Size", 60)], &[]);
    if large != 0 {
        listview_proc(&ctx, &mut program, list, 0x1003, 0, images(&ctx, 0x00A1_0020, large, 0x18));
    }
    if small != 0 {
        listview_proc(&ctx, &mut program, list, 0x1003, 1, images(&ctx, 0x00A1_0010, small, 0x18));
    }
    for index in 0..count {
        let (at, buffer) = (0x5_1000, 0x5_2000);
        program.write_bytes(buffer, &crate::win32::nt6::testing::wide(&format!("item{index}"))).unwrap();
        let item = crate::win32::x64::View::new(&program, &crate::win32::x64::LVITEM, at);
        for (field, value) in [(0, 3), (1, index), (2, 0), (5, buffer), (7, index % 3)] {
            item.set(&mut program, field, value);
        }
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x104D, 0, at), index);
    }
    focus(&ctx, &mut program, list, true);
    paint(&ctx, &mut program, list);
    program.seen.clear();
    (ctx, program, list)
}

/// The probe's `go`: the list back at its start, then item `item`
/// alone focused and selected and brought into view.
pub(super) fn go(ctx: &ApiContext, program: &mut Program, list: u32, item: u32) {
    set_item_state(ctx, program, list, u32::MAX, 0, 3);
    listview_proc(ctx, program, list, 0x1013, 0, 0);
    paint(ctx, program, list);
    set_item_state(ctx, program, list, item, 3, 3);
    listview_proc(ctx, program, list, 0x1013, item, 0);
    paint(ctx, program, list);
}

pub(super) fn key(ctx: &ApiContext, program: &mut Program, list: u32, vk: u32) {
    send(ctx, program, list, 0x0100, vk, 1);
    send(ctx, program, list, 0x0101, vk, 0xC000_0001);
    paint(ctx, program, list);
}

/// The probe's `spot`: "F@x,y", the focused item and the origin, or
/// "F@topT" where the view has no origin.
pub(super) fn spot(ctx: &ApiContext, program: &mut Program, list: u32) -> String {
    let focused = listview_proc(ctx, program, list, 0x100C, u32::MAX, 1) as i32;
    let at = 0x5_3000;
    program.write_bytes(at, &[0; 8]).unwrap();
    if listview_proc(ctx, program, list, 0x1029, 0, at) != 0 {
        return format!("{focused}@{},{}", program.read_u32(at).unwrap() as i32, program.read_u32(at + 4).unwrap() as i32);
    }
    format!("{focused}@top{}", listview_proc(ctx, program, list, 0x1027, 0, 0) as i32)
}

/// A section's parts: its heading line and the lines under it.
fn parts<'a>(oracle: &'a str, heading: &str) -> Vec<(&'a str, Vec<&'a str>)> {
    let mut out = Vec::<(&str, Vec<&str>)>::new();
    let mut inside = false;
    for line in oracle.lines().filter(|l| l.starts_with("  ")) {
        if !line.starts_with("    ") {
            inside = line.starts_with(heading);
            if inside {
                out.push((line.trim(), Vec::new()));
            }
        } else if inside {
            out.last_mut().unwrap().1.push(line.trim());
        }
    }
    out
}

/// The "create NAME" lists (lv2377.c's 45 items in 320 x 200): each
/// "from S" line's eight keys and the two chains.
fn replay_views(ptr_size: u32) -> Vec<String> {
    let mut wrong = Vec::new();
    let parts = parts(V6, "  create ");
    assert_eq!(parts.len(), 6);
    for (heading, lines) in parts {
        let name = heading.strip_prefix("create ").unwrap();
        let view = match name.split('-').next().unwrap() {
            "icon" => 0,
            "report" => 1,
            "small" => 2,
            _ => 3,
        };
        let (ctx, mut program, list) = probe_list(ptr_size, true, view | LVS_SHOWSELALWAYS, 45, 200, -1);
        let program = &mut program;
        if name.contains("images") {
            listview_proc(&ctx, program, list, 0x1003, 0, images(&ctx, 0x00A1_0020, 32, 0x18));
            listview_proc(&ctx, program, list, 0x1003, 1, images(&ctx, 0x00A1_0010, 16, 0x18));
        }
        paint(&ctx, program, list);
        for line in lines {
            let (what, spots) = line.split_once(": ").unwrap();
            let spots: Vec<&str> = spots.split(' ').collect();
            let mut ours = Vec::new();
            if let Some(start) = what.strip_prefix("from ") {
                for vk in KEYS {
                    go(&ctx, program, list, start.parse().unwrap());
                    key(&ctx, program, list, vk);
                    ours.push(spot(&ctx, program, list));
                }
            } else {
                let (vk, start) = if what == "chain prior" { (VK_PRIOR, 44) } else { (VK_NEXT, 0) };
                go(&ctx, program, list, start);
                for _ in 0..6 {
                    key(&ctx, program, list, vk);
                    ours.push(spot(&ctx, program, list));
                }
            }
            if ours != spots {
                wrong.push(format!("{ptr_size} {name} {what}:\n  Windows: {}\n  OTW:     {}", spots.join(" "), ours.join(" ")));
            }
        }
    }
    wrong
}

/// The "list pages" lines: a list view of each width, its page keys
/// from four items.
fn replay_pages(ptr_size: u32, v6: bool) -> Vec<String> {
    let mut wrong = Vec::new();
    let parts = parts(if v6 { V6 } else { V5 }, "  list pages ");
    assert_eq!(parts.len(), if v6 { 2 } else { 1 });
    for (heading, lines) in parts {
        let words: Vec<&str> = heading.split(' ').collect();
        let (column, count): (u32, u32) = (words[3].parse().unwrap(), words[7].parse().unwrap());
        for line in lines {
            let words: Vec<&str> = line.split(' ').collect();
            let width: i32 = words[1].parse().unwrap();
            let (ctx, mut program, list) = plain(ptr_size, v6, 3, (width + 4, 200), count, (0, 0));
            let program = &mut program;
            if column != 0 {
                listview_proc(&ctx, program, list, 0x101E, 0, column);
            }
            paint(&ctx, program, list);
            let (cw, ch) = client_size(&ctx, list);
            let (l, t, r, b) = lv_rect(&ctx, program, list, 0, 0);
            let per_column = (0..count).filter(|&i| lv_position(&ctx, program, list, i).1.0 == 0).count();
            let mut ours = format!("client {cw} {ch} item {} {} per column {per_column} per page {}:", r - l, b - t, listview_proc(&ctx, program, list, 0x1028, 0, 0));
            for (start, vk) in [(0, VK_NEXT), (13, VK_NEXT), (count - 1, VK_PRIOR), (40, VK_PRIOR)] {
                go(&ctx, program, list, start);
                key(&ctx, program, list, vk);
                ours.push(' ');
                ours.push_str(&spot(&ctx, program, list));
            }
            if ours != line {
                wrong.push(format!("{ptr_size} v6 {v6} {heading}:\n  Windows: {line}\n  OTW:     {ours}"));
            }
        }
    }
    wrong
}

/// The "ends" lists: End and Home from several items of an icon view
/// of each count, and of six items at their own places.
fn replay_ends(ptr_size: u32, v6: bool) -> Vec<String> {
    let mut wrong = Vec::new();
    let parts = parts(if v6 { V6 } else { V5 }, "  ends ");
    assert_eq!(parts.len(), if v6 { 7 } else { 4 });
    for (heading, lines) in parts {
        let name = heading.strip_prefix("ends ").unwrap().strip_suffix(" (from: end home)").unwrap();
        let view = if name.starts_with("small") { 2 } else { 0 };
        let both = |ctx: &ApiContext, program: &mut Program, list: u32, start: u32| {
            let mut out = format!(" {start}:");
            for vk in [VK_END, VK_HOME] {
                go(ctx, program, list, start);
                key(ctx, program, list, vk);
                out.push(' ');
                out.push_str(&spot(ctx, program, list));
            }
            out
        };
        if name.contains("placed") {
            let (ctx, mut program, list) = plain(ptr_size, v6, view, (400, 200), 6, (32, 16));
            let program = &mut program;
            let places: Vec<(i32, i32)> = lines[0].strip_prefix("places: ").unwrap().split(' ').map(|p| p.split_once(',').unwrap()).map(|(x, y)| (x.parse().unwrap(), y.parse().unwrap())).collect();
            for (index, place) in places.iter().enumerate() {
                set_position(&ctx, program, list, index as u32, *place);
            }
            paint(&ctx, program, list);
            let ours: String = (0..6).map(|start| both(&ctx, program, list, start)).collect();
            if ours.trim() != lines[1] {
                wrong.push(format!("{ptr_size} v6 {v6} ends {name}:\n  Windows: {}\n  OTW:     {}", lines[1], ours.trim()));
            }
            continue;
        }
        let sizes = if name.contains("images") { (32, 16) } else { (0, 0) };
        for line in lines {
            let (head, _) = line.split_once(':').unwrap();
            let words: Vec<&str> = head.split(' ').collect();
            let count: u32 = words[1].parse().unwrap();
            let (ctx, mut program, list) = plain(ptr_size, v6, view, (320, 200), count, sizes);
            let program = &mut program;
            let first = lv_position(&ctx, program, list, 0).1.1;
            let per_row = (0..count).filter(|&i| lv_position(&ctx, program, list, i).1.1 == first).count();
            let mut ours = format!("count {count} per row {per_row}:");
            for start in [0, 1, 3, 6, count / 2, count - 2, count - 1] {
                ours.push_str(&both(&ctx, program, list, start));
            }
            if ours != line {
                wrong.push(format!("{ptr_size} v6 {v6} ends {name}:\n  Windows: {line}\n  OTW:     {ours}"));
            }
        }
    }
    wrong
}

fn report(wrong: Vec<String>) {
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.iter().take(30).cloned().collect::<Vec<_>>().join("\n"));
}

#[test]
fn the_keys_of_every_view_go_where_windows_goes() {
    report([4, 8].into_iter().flat_map(replay_views).collect());
}

#[test]
fn a_list_views_page_keys_go_the_columns_windows_goes() {
    report([(4, true), (8, true), (8, false)].into_iter().flat_map(|(ptr_size, v6)| replay_pages(ptr_size, v6)).collect());
}

#[test]
fn home_and_end_of_the_icon_views_go_where_windows_goes() {
    report([(4, true), (8, true), (8, false)].into_iter().flat_map(|(ptr_size, v6)| replay_ends(ptr_size, v6)).collect());
}

/// The columns of a page, as lv2410.c "list pages" has them.
#[test]
fn a_list_views_page_counts_a_column_a_third_of_which_shows() {
    for (column, steps) in [(96, [116, 128, 224, 320, 416]), (112, [140, 152, 272, 380, 488]), (64, [116, 152, 224, 284, 344])] {
        for (at, &width) in steps.iter().enumerate() {
            let columns = if column == 64 { at + 2 } else { at + 1 };
            assert_eq!(list_page_columns(width, column), columns, "{column} in {width}");
            if at > 0 {
                assert_eq!(list_page_columns(width - 12, column), columns - 1, "{column} in {}", width - 12);
            }
        }
    }
    // (lv2325.c's and lv2398.c's.)
    assert_eq!((list_page_columns(316, 160), list_page_columns(396, 160), list_page_columns(316, 96)), (2, 3, 3));
    assert_eq!(list_page_columns(0, 96), 1);
}

/// Home's and End's item by the places alone.
#[test]
fn home_and_end_go_by_the_items_places() {
    // Large icons with no images have no rows: the first item of the
    // last row; with images of 32, and small icons, the last.
    let last_row = [(21, 260), (236, 260), (21, 303), (64, 303), (107, 303)];
    assert_eq!(end_towards(&last_row, VK_END, 0), Some(2));
    assert_eq!(end_towards(&last_row, VK_END, 32), Some(4));
    assert_eq!(end_towards(&last_row, VK_HOME, 0), Some(0));
    assert_eq!(end_towards(&last_row, VK_HOME, 32), Some(0));
    // Six items at their own places.
    let low = [(250, 150), (150, 20), (21, 2), (80, 90), (200, 100), (30, 140)];
    assert_eq!((end_towards(&low, VK_END, 32), end_towards(&low, VK_HOME, 32)), (Some(0), Some(2)));
    assert_eq!((end_towards(&low, VK_END, 17), end_towards(&low, VK_HOME, 17)), (Some(0), Some(2)));
    let large = [(21, 2), (150, 20), (250, 2), (80, 90), (200, 100), (30, 150)];
    assert_eq!((end_towards(&large, VK_END, 32), end_towards(&large, VK_HOME, 32)), (Some(5), Some(0)));
    let small = [(0, 0), (130, 5), (260, 0), (60, 30), (200, 40), (10, 70)];
    assert_eq!((end_towards(&small, VK_END, 17), end_towards(&small, VK_HOME, 17)), (Some(5), Some(0)));
    assert_eq!(end_towards(&[], VK_END, 17), None);
    assert_eq!(end_towards(&small, VK_NEXT, 17), None);
}
