//! #2407, #2433: the list view's tile view (LV_VIEW_TILE) and
//! LVM_SETVIEW, against Windows' lines (`scripts/windows-oracle/lv2407.c`,
//! run 51943553046, Windows Server 2025 x64, comctl32 6.16 and 5.82;
//! `testdata/lv2407*-windows.txt`).
//!
//! Each kept file is replayed line by line: a line that says what the
//! probe did is done here, a line that says what Windows answered is
//! compared with what this answers. The pictures are compared by their
//! extents: where the image is, what the highlight fills, the focus
//! rectangle, and which rows the lines of text are in.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_2378::images;
use super::list_2407::{geometry, item_line};
use super::list_2410::{go, key, plain, spot};
use super::list_icons::{lv_position, lv_rect};
use super::list_selection::set_item_state;
use super::*;

const VIEWS5: &str = include_str!("../../testdata/lv2407views-windows.txt");
const VIEWS6: &str = include_str!("../../testdata/lv2407viewsv6-windows.txt");
const GRID: &str = include_str!("../../testdata/lv2407gridv6-windows.txt");
const TILE: &str = include_str!("../../testdata/lv2407tilev6-windows.txt");
const KEYS: &str = include_str!("../../testdata/lv2407keysv6-windows.txt");

const NAMES: [&str; 8] = ["Alpha", "Beta", "Charlie with a long name", "Delta", "Echo", "Fox", "Golf", "Hotel"];
const CODES: [&str; 9] = ["SB_LINEUP", "SB_LINEDOWN", "SB_PAGEUP", "SB_PAGEDOWN", "SB_THUMBPOSITION", "SB_THUMBTRACK", "SB_TOP", "SB_BOTTOM", "SB_ENDSCROLL"];
/// Home, End, Prior, Next, Left, Up, Right, Down: the probe's keys.
const VKS: [u32; 8] = [0x24, 0x23, 0x21, 0x22, 0x25, 0x26, 0x27, 0x28];

const LVM_SETVIEW: u32 = 0x108E;
const LVM_GETVIEW: u32 = 0x108F;
const LVM_SETTILEVIEWINFO: u32 = 0x10A2;
const LVM_GETTILEVIEWINFO: u32 = 0x10A3;
const LVM_SETTILEINFO: u32 = 0x10A4;
const LVM_GETTILEINFO: u32 = 0x10A5;

/// LVM_SETITEMTEXT of a subitem.
pub(super) fn set_text(ctx: &ApiContext, program: &mut Program, list: u32, index: u32, sub: u32, text: &str) {
    let (at, buffer) = (0x5_1000, 0x5_2000);
    program.write_bytes(at, &[0; 96]).unwrap();
    program.write_bytes(buffer, &crate::win32::nt6::testing::wide(text)).unwrap();
    let item = crate::win32::x64::View::new(program, &crate::win32::x64::LVITEM, at);
    item.set(program, 2, sub);
    item.set(program, 5, buffer);
    listview_proc(ctx, program, list, 0x1074, index, at);
}

/// The probe's `add_item`: a name of the eight, the image `index % 3`,
/// and the subitems "Type N" and "N KB".
fn add_item(ctx: &ApiContext, program: &mut Program, list: u32, index: u32) {
    let (at, buffer) = (0x5_1000, 0x5_2000);
    program.write_bytes(at, &[0; 96]).unwrap();
    program.write_bytes(buffer, &crate::win32::nt6::testing::wide(NAMES[index as usize % 8])).unwrap();
    let item = crate::win32::x64::View::new(program, &crate::win32::x64::LVITEM, at);
    for (field, value) in [(0, 3), (1, index), (2, 0), (5, buffer), (7, index % 3)] {
        item.set(program, field, value);
    }
    assert_eq!(listview_proc(ctx, program, list, 0x104D, 0, at), index);
    set_text(ctx, program, list, index, 1, &format!("Type {index}"));
    set_text(ctx, program, list, index, 2, &format!("{} KB", index * 37 + 1));
}

/// The probe's `plain`: the list with its columns, image lists and
/// `count` items.
fn made(ptr_size: u32, v6: bool, style: u32, size: (i32, i32), count: u32, image_sizes: (i32, i32)) -> (ApiContext, Program, u32) {
    let (ctx, mut program, list) = plain(ptr_size, v6, style, size, 0, image_sizes);
    for index in 0..count {
        add_item(&ctx, &mut program, list, index);
    }
    paint(&ctx, &mut program, list);
    (ctx, program, list)
}

fn paint(ctx: &ApiContext, program: &mut Program, list: u32) {
    listview_proc(ctx, program, list, 0x000F, 0, 0);
}

/// LVM_SETTILEVIEWINFO: an LVTILEVIEWINFO of `size` bytes with the
/// mask, the flags, the tile's size, the lines and a margin of 4 3 2 1
/// or none.
fn set_tiles(ctx: &ApiContext, program: &mut Program, list: u32, size: u32, fields: [i32; 6]) -> u32 {
    let at = 0x5_4000;
    let [mask, flags, cx, cy, lines, margin] = fields;
    let margin = if margin != 0 { [4, 3, 2, 1] } else { [0; 4] };
    let words = [size as i32, mask, flags, cx, cy, lines, margin[0], margin[1], margin[2], margin[3]];
    program.write_bytes(at, &words.iter().flat_map(|word| word.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
    listview_proc(ctx, program, list, LVM_SETTILEVIEWINFO, 0, at)
}

/// The probe's `tile_info` line.
fn tile_info(ctx: &ApiContext, program: &mut Program, list: u32) -> String {
    let at = 0x5_4000;
    let words: [i32; 10] = [40, 7, 0x99, -9, -9, -9, -9, -9, -9, -9];
    program.write_bytes(at, &words.iter().flat_map(|word| word.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
    let answer = listview_proc(ctx, program, list, LVM_GETTILEVIEWINFO, 0, at) as i32;
    let got: Vec<i32> = (0..10).map(|index| program.read_u32(at + index * 4).unwrap() as i32).collect();
    format!("tile info -> {answer} flags {:x} size {} {} lines {} margin {} {} {} {}", got[2], got[3], got[4], got[5], got[6], got[7], got[8], got[9])
}

/// An LVTILEINFO for item `item` with `count` columns at `array`.
pub(super) fn tile_item(program: &mut Program, ptr_size: u32, item: u32, count: u32, array: u32) -> u32 {
    let at = 0x5_4100;
    program.write_bytes(at, &[0; 40]).unwrap();
    for (offset, value) in [(0, if ptr_size == 8 { 32 } else { 20 }), (4, item), (8, count), (if ptr_size == 8 { 16 } else { 12 }, array)] {
        program.write_bytes(at + offset, &value.to_le_bytes()).unwrap();
    }
    at
}

pub(super) fn words(program: &mut Program, at: u32, values: &[u32]) {
    program.write_bytes(at, &values.iter().flat_map(|word| word.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
}

/// LVM_SETTILEINFO of item `item` with the first `count` of the
/// subitems 1, 2, 1, 2.
fn set_columns(ctx: &ApiContext, program: &mut Program, ptr_size: u32, list: u32, item: u32, count: u32) -> u32 {
    let array = 0x5_5000;
    words(program, array, &[1, 2, 1, 2]);
    let at = tile_item(program, ptr_size, item, count, array);
    listview_proc(ctx, program, list, LVM_SETTILEINFO, 0, at)
}

/// The probe's `item_columns` line: LVM_SETTILEINFO, then what
/// LVM_GETTILEINFO and LVM_GETITEM's LVIF_COLUMNS give into arrays of
/// eight 99s.
fn item_columns(ctx: &ApiContext, program: &mut Program, ptr_size: u32, list: u32, item: u32, count: u32) -> String {
    let set = set_columns(ctx, program, ptr_size, list, item, count);
    let got = 0x5_5100;
    words(program, got, &[99; 8]);
    let at = tile_item(program, ptr_size, item, 8, got);
    let answer = listview_proc(ctx, program, list, LVM_GETTILEINFO, 0, at);
    let three = |program: &mut Program| (0..3).map(|index| program.read_u32(got + index * 4).unwrap().to_string()).collect::<Vec<_>>().join(" ");
    let mut line = format!("LVM_SETTILEINFO item {item} columns {count} -> {set}; LVM_GETTILEINFO -> {answer} columns {}: {};", program.read_u32(at + 8).unwrap(), three(program));
    words(program, got, &[99; 8]);
    let lvi = 0x5_1000;
    program.write_bytes(lvi, &[0; 96]).unwrap();
    let view = crate::win32::x64::View::new(program, &crate::win32::x64::LVITEM, lvi);
    for (field, value) in [(0, 0x200), (1, item), (11, 8), (12, got)] {
        view.set(program, field, value);
    }
    let answer = listview_proc(ctx, program, list, 0x104B, 0, lvi);
    line.push_str(&format!(" LVM_GETITEM LVIF_COLUMNS -> {answer} columns {}: {}", view.get(program, 11), three(program)));
    line
}

/// The window's style given other view bits, as SetWindowLong does it.
fn restyle(ctx: &ApiContext, program: &mut Program, list: u32, view: u32) {
    let old = ctx.shared.borrow().gui.window(list).unwrap().style;
    let new = old & !3 | view;
    ctx.shared.borrow_mut().gui.window_mut(list).unwrap().style = new;
    let at = 0x5_4200;
    words(program, at, &[old, new]);
    listview_proc(ctx, program, list, 0x007D, -16i32 as u32, at);
    paint(ctx, program, list);
}

/// "LVM_GETVIEW g style s; item 1 l t r b" of the probe's "views".
fn view_line(ctx: &ApiContext, program: &mut Program, list: u32) -> String {
    let view = listview_proc(ctx, program, list, LVM_GETVIEW, 0, 0) as i32;
    let style = ctx.shared.borrow().gui.window(list).unwrap().style & 3;
    let (left, top, right, bottom) = lv_rect(ctx, program, list, 1, 0);
    format!("LVM_GETVIEW {view} style {style:x}; item 1 {left} {top} {right} {bottom}")
}

/// "a-b" of two numbers either of which may be negative.
fn range(text: &str) -> (i32, i32) {
    let dash = text[1..].find('-').unwrap() + 1;
    (text[..dash].parse().unwrap(), text[dash + 1..].parse().unwrap())
}

/// A line "y a-b: x0-x1 flags/item ..." of the probe's `hits`: the
/// corners of each run asked of LVM_HITTEST; what differs.
fn hits(ctx: &ApiContext, program: &mut Program, list: u32, line: &str) -> Vec<String> {
    let (rows, runs) = line.strip_prefix("y ").unwrap().split_once(": ").unwrap();
    let (top, bottom) = range(rows);
    let runs: Vec<&str> = runs.split(' ').collect();
    let mut wrong = Vec::new();
    for run in runs.chunks(2) {
        let (left, right) = range(run[0]);
        for (x, y) in [(left, top), (right, top), (left, bottom), (right, bottom)] {
            let at = 0x5_3000;
            words(program, at, &[x as u32, y as u32, 0, -5i32 as u32]);
            listview_proc(ctx, program, list, 0x1012, 0, at);
            let ours = format!("{:x}/{}", program.read_u32(at + 8).unwrap(), program.read_u32(at + 12).unwrap() as i32);
            if ours != run[1] {
                wrong.push(format!("hit {x},{y}: Windows {}, OTW {ours}", run[1]));
            }
        }
    }
    wrong
}

/// The box "l t r b" after the class letter `class` in a "drawn" line.
fn class_box(line: &str, classes: &[char]) -> Option<[i32; 4]> {
    let (_, boxes) = line.split_once(": ")?;
    boxes.split(';').map(str::trim).find(|part| part.chars().next().is_some_and(|letter| classes.contains(&letter)) && part.as_bytes().get(1) == Some(&b' ')).map(|part| {
        let numbers: Vec<i32> = part[2..].split(' ').map(|n| n.parse().unwrap()).collect();
        [numbers[0], numbers[1], numbers[2], numbers[3]]
    })
}

/// A "drawn item" line and its "ink" line under a picture of `kind`
/// (the plain one, "selected", "focused" or both), against the layout
/// the list paints with: the image's box, the highlight's, the focus
/// rectangle's (the text colour's box of a focused, unselected item),
/// and for a plain picture each run of rows with ink in it inside a
/// line of text, the label's with the text colour in it and a subitem's
/// without.
fn drawn(ctx: &ApiContext, list: u32, kind: &str, line: &str, ink: &str) -> Vec<String> {
    let index: usize = line.split(' ').nth(2).unwrap().parse().unwrap();
    let count = with_list(ctx, list, |l| l.items.len());
    let font = ListFont::of(ctx, list).drawn();
    let layout = IconLayout::of(ctx, list, 0, &font, &vec![0; count]);
    let rects = layout.item(index, 0);
    let as_box = |r: crate::win32::gfx::Rect| [r.left, r.top, r.right, r.bottom];
    let mut wrong = Vec::new();
    let mut differ = |what: &str, windows: Option<[i32; 4]>, ours: [i32; 4]| {
        if windows != Some(ours) {
            wrong.push(format!("{what}: Windows {windows:?}, OTW {ours:?}"));
        }
    };
    let (x, y) = layout.image_at(&rects);
    differ("image", class_box(line, &['r', 'g', 'b']), [x, y, x + 32, y + 32]);
    let block = layout.tile_block(index, &rects).unwrap();
    if kind.contains("selected") {
        differ("highlight", class_box(line, &['H']), as_box(layout.tile_highlight(index, &rects).unwrap()));
    } else if kind.contains("focused") {
        differ("focus rectangle", class_box(line, &['T']), as_box(block));
    } else {
        let texts = layout.tile_texts(index, &rects, 1, 2).unwrap();
        let runs: Vec<&str> = ink.trim().split(';').map(str::trim).filter(|run| !run.is_empty()).collect();
        if runs.len() != texts.len() {
            wrong.push(format!("lines: Windows {}, OTW {}", runs.len(), texts.len()));
        }
        for (run, text) in runs.iter().zip(&texts) {
            // "ink y a-b x c-d CLASSES"
            let parts: Vec<&str> = run.split(' ').collect();
            let ((top, bottom), (left, right)) = (range(parts[2]), range(parts[4]));
            let inside = top >= text.y && bottom <= text.y + font.text_height() && (text.x..text.x + 3).contains(&left) && right <= block.right;
            if !inside || parts[5].contains('T') != (text.color == 1) {
                wrong.push(format!("line: Windows {run}, OTW at {},{} {}", text.x, text.y, if text.color == 1 { "label" } else { "subitem" }));
            }
        }
    }
    wrong
}

/// "-> R focus F top T origin x y v ... h ..." of the probe's `step`.
fn step_line(ctx: &ApiContext, program: &mut Program, list: u32, answer: u32) -> String {
    let focused = listview_proc(ctx, program, list, 0x100C, u32::MAX, 1) as i32;
    let top = listview_proc(ctx, program, list, 0x1027, 0, 0) as i32;
    let at = 0x5_3000;
    words(program, at, &[0; 2]);
    let mut line = format!("-> {} focus {focused} top {top}", answer as i32);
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

/// A kept file replayed in a program of `ptr_size` bytes to a pointer:
/// what differs from Windows' lines.
fn replay(ptr_size: u32, v6: bool, oracle: &str) -> Vec<String> {
    let mut wrong = Vec::new();
    let mut made_list: Option<(ApiContext, Program, u32)> = None;
    let (mut heading, mut name) = (String::new(), "");
    let (mut fixed, mut picture, mut answer, mut keyed) = (0, "", 0, false);
    let number = |word: &str| word.trim_end_matches([',', ':', ';']).parse::<i32>().unwrap();
    let lines: Vec<&str> = oracle.lines().filter(|line| line.starts_with("  ")).collect();
    let mut at = 0;
    while at < lines.len() {
        let whole = lines[at];
        at += 1;
        let line = whole.trim();
        let said = whole.starts_with("    ");
        let word: Vec<&str> = line.split(' ').collect();
        if !said {
            heading = line.to_string();
        }
        if word[0] == "create" {
            name = word[1].trim_end_matches(':');
            keyed = false;
            let (ctx, mut program, list) = match name {
                // "create views style S: LVM_GETVIEW n"
                "views" => made(ptr_size, v6, number(word[3]) as u32, (320, 200), 8, (32, 16)),
                // "create NAME W x 300 style S, tiles CX wide, N items"
                "grid" | "grid-150-auto" => {
                    fixed = number(word[8]);
                    made(ptr_size, v6, number(word[6]) as u32, (number(word[2]), number(word[4])), number(word[10]) as u32, (32, 16))
                }
                // "create NAME W x H images L and S, N items[, tiles CX wide of L lines]"
                _ => made(ptr_size, v6, 0, (number(word[2]), number(word[4])), number(word[9]) as u32, (number(word[6]), number(word[8]))),
            };
            let program_ref = &mut program;
            if name == "views" {
                let ours = format!("create views style {}: LVM_GETVIEW {}", word[3].trim_end_matches(':'), listview_proc(&ctx, program_ref, list, LVM_GETVIEW, 0, 0));
                if ours != line {
                    wrong.push(format!("{ptr_size}:\n  Windows: {line}\n  OTW:     {ours}"));
                }
            }
            if word.contains(&"lines") {
                // The probe's keys and scroll lists: the tiles set,
                // then the view.
                let (cx, tile_lines) = (number(word[12]), number(word[15]));
                assert_eq!(set_tiles(&ctx, program_ref, list, 40, [if cx != 0 { 3 } else { 2 }, i32::from(cx != 0), cx, 0, tile_lines, 0]), 1);
                assert_eq!(listview_proc(&ctx, program_ref, list, LVM_SETVIEW, 4, 0), 1);
                paint(&ctx, program_ref, list);
            }
            made_list = Some((ctx, program, list));
            continue;
        }
        let (ctx, program, list) = made_list.as_mut().unwrap();
        let (ctx, list) = (&*ctx, *list);
        let count = with_list(ctx, list, |l| l.items.len()) as u32;
        let nth = at;
        let mut differs = |ours: String, theirs: &str| {
            if ours != theirs {
                wrong.push(format!("{ptr_size} {name}, line {nth}, {heading}:\n  Windows: {theirs}\n  OTW:     {ours}"));
            }
        };
        match word[..] {
            // What Windows answered.
            ["tile", "info", ..] => differs(tile_info(ctx, program, list), line),
            ["client", ..] => differs(geometry(ctx, program, list), line),
            ["item", index, "at", ..] => differs(item_line(ctx, program, list, number(index) as u32), line),
            ["places:", ..] => {
                let places: Vec<String> = (0..word.len() as u32 - 1).map(|i| lv_position(ctx, program, list, i).1).map(|(x, y)| format!("{x},{y}")).collect();
                differs(format!("places: {}", places.join(" ")), line);
            }
            ["hits", ..] => {}
            ["y", ..] => hits(ctx, program, list, line).into_iter().for_each(|ours| differs(ours, line)),
            ["drawn", ..] => {
                let ink = lines[at];
                at += 1;
                drawn(ctx, list, picture, line, ink).into_iter().for_each(|ours| differs(ours, line));
            }
            ["from", start, ..] => {
                let spots: Vec<String> = VKS
                    .iter()
                    .map(|vk| {
                        go(ctx, program, list, number(start) as u32);
                        key(ctx, program, list, *vk);
                        spot(ctx, program, list)
                    })
                    .collect();
                differs(format!("from {}: {}", number(start), spots.join(" ")), line);
            }
            ["chain", which, ..] => {
                go(ctx, program, list, if which == "prior:" { count - 1 } else { 0 });
                let spots: Vec<String> = (0..6)
                    .map(|_| {
                        key(ctx, program, list, if which == "prior:" { 0x21 } else { 0x22 });
                        spot(ctx, program, list)
                    })
                    .collect();
                differs(format!("chain {which} {}", spots.join(" ")), line);
            }
            ["->", ..] => differs(step_line(ctx, program, list, answer), line),
            // What the probe did.
            ["LVM_SETVIEW", view, "->", _] => differs(format!("LVM_SETVIEW {view} -> {}", listview_proc(ctx, program, list, LVM_SETVIEW, number(view) as u32, 0) as i32), line),
            ["LVM_SETVIEW", view, "->", ..] => {
                let set = listview_proc(ctx, program, list, LVM_SETVIEW, number(view) as u32, 0) as i32;
                paint(ctx, program, list);
                let ours = format!("LVM_SETVIEW {view} -> {set}: {}", view_line(ctx, program, list));
                // (Version 6's small icons after tiles, large icons and
                // a report are at 112,38 where OTW has them at 85,2: the
                // small icon view's places, not the tiles' (#2448). The
                // answer and the view are compared.)
                let upto = |text: &str| text.split("; item").next().unwrap().to_string();
                match view {
                    "2" if v6 => differs(upto(&ours), &upto(line)),
                    _ => differs(ours, line),
                }
            }
            ["LVM_SETVIEW", "4,", "the", "style", "LVS_LIST:", ..] => {
                listview_proc(ctx, program, list, LVM_SETVIEW, 4, 0);
                restyle(ctx, program, list, 3);
                differs(format!("LVM_SETVIEW 4, the style LVS_LIST: {}", view_line(ctx, program, list)), line);
            }
            ["LVM_SETVIEW", "4", "again:", ..] => {
                listview_proc(ctx, program, list, LVM_SETVIEW, 4, 0);
                paint(ctx, program, list);
                differs(format!("LVM_SETVIEW 4 again: {}", view_line(ctx, program, list)), line);
            }
            ["in", "tiles,", ..] => {
                restyle(ctx, program, list, 1);
                differs(format!("in tiles, the style LVS_REPORT: {}", view_line(ctx, program, list)), line);
            }
            ["LVM_SETTILEVIEWINFO", "two", "lines", "->", _] => differs(format!("LVM_SETTILEVIEWINFO two lines -> {}", set_tiles(ctx, program, list, 40, [2, 0, 0, 0, 2, 0])), line),
            ["LVM_SETTILEVIEWINFO", "before", ..] => differs(format!("LVM_SETTILEVIEWINFO before the view -> {}", set_tiles(ctx, program, list, 40, [1, 1, fixed, 0, 0, 0])), line),
            ["LVM_SETTILEVIEWINFO", "cbSize", "0", ..] => differs(format!("LVM_SETTILEVIEWINFO cbSize 0 -> {}", set_tiles(ctx, program, list, 0, [2, 0, 0, 0, 1, 0])), line),
            ["LVM_SETTILEINFO", "item", item, "columns", columns, ..] => differs(item_columns(ctx, program, ptr_size, list, number(item) as u32, number(columns) as u32), line),
            ["every", ..] => (1..count).for_each(|item| assert_eq!(set_columns(ctx, program, ptr_size, list, item, if item == 3 { 1 } else { 2 }), 1)),
            ["tiles", ..] => {
                // "tiles WHAT: mask M flags F size CX CY lines L margin M -> R"
                let (what, rest) = line.split_once(": ").unwrap();
                let fields: Vec<i32> = rest.split(' ').filter_map(|w| w.parse().ok()).collect();
                let set = set_tiles(ctx, program, list, 40, [fields[0], fields[1], fields[2], fields[3], fields[4], fields[5]]);
                differs(format!("{what}: mask {} flags {} size {} {} lines {} margin {} -> {set}", fields[0], fields[1], fields[2], fields[3], fields[4], fields[5]), line);
            }
            ["LVM_ARRANGE", ..] => differs(format!("LVM_ARRANGE LVA_DEFAULT -> {}", listview_proc(ctx, program, list, 0x1016, 0, 0)), line),
            ["resize", width, "x", height] => drop(user::set_window_pos(ctx, program, list, 0, 0, 0, number(width), number(height), 0x2 | 0x4)),
            ["item", index, "added"] => add_item(ctx, program, list, number(index) as u32),
            ["item", "1", "a", "long", "name"] => set_text(ctx, program, list, 1, 0, "A very long name for a tile that goes on and on"),
            ["item", "1", "a", "long", "type"] => set_text(ctx, program, list, 1, 1, "A very long type of a tile that goes on too"),
            ["LVM_DELETEITEM", index, "->", _] => differs(format!("LVM_DELETEITEM {index} -> {}", listview_proc(ctx, program, list, 0x1008, number(index) as u32, 0)), line),
            ["image", "lists", "of", large, ..] => {
                listview_proc(ctx, program, list, 0x1003, 0, images(ctx, 0x00A1_0040, number(large), 0x18));
                listview_proc(ctx, program, list, 0x1003, 1, images(ctx, 0x00A1_0050, 16, 0x18));
            }
            ["picture", ..] => {
                picture = line;
                set_item_state(ctx, program, list, u32::MAX, 0, 3);
                let state = u32::from(line.contains("focused")) | u32::from(line.contains("selected")) << 1;
                if state != 0 {
                    set_item_state(ctx, program, list, 1, state, 3);
                }
            }
            // The probe's `step`s, each answered in the line under it.
            [bar @ ("WM_VSCROLL" | "WM_HSCROLL"), code, pos] => {
                let code = CODES.iter().position(|c| *c == code).unwrap() as u32;
                answer = listview_proc(ctx, program, list, if bar == "WM_VSCROLL" { 0x0115 } else { 0x0114 }, code | (number(pos) as u32) << 16, 0);
            }
            [wheel @ ("WM_MOUSEWHEEL" | "WM_MOUSEHWHEEL"), delta] => {
                answer = listview_proc(ctx, program, list, if wheel == "WM_MOUSEWHEEL" { 0x020A } else { 0x020E }, (number(delta) as u32 & 0xFFFF) << 16, 0);
            }
            ["LVM_SCROLL", dx, dy] => answer = listview_proc(ctx, program, list, 0x1014, number(dx) as u32, number(dy) as u32),
            ["LVM_ENSUREVISIBLE", item] => answer = listview_proc(ctx, program, list, 0x1013, number(item) as u32, 0),
            ["LVM_DELETEITEM", index] => answer = listview_proc(ctx, program, list, 0x1008, number(index) as u32, 0),
            ["key", vk] => {
                // (The probe focuses and selects item 0 before its keys.)
                if !keyed {
                    keyed = true;
                    set_item_state(ctx, program, list, 0, 3, 3);
                }
                key(ctx, program, list, number(vk) as u32);
                answer = 0;
                continue;
            }
            _ => panic!("{name}: {line}"),
        }
        if !said {
            // (The probe's messages are flushed before it reports.)
            paint(ctx, program, list);
            if !line.starts_with("picture") {
                picture = "";
            }
        }
    }
    assert!(made_list.is_some());
    wrong
}

fn report(wrong: Vec<String>) {
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
}

/// #2433: version 5 has no LVM_SETVIEW, LVM_GETVIEW or tile messages:
/// each answers 0 and nothing changes.
#[test]
fn version_5_answers_the_view_and_tile_messages_0_and_changes_nothing() {
    report([4, 8].into_iter().flat_map(|ptr_size| replay(ptr_size, false, VIEWS5)).collect());
}

#[test]
fn version_6_sets_each_view_and_the_style_takes_it_back() {
    report([4, 8].into_iter().flat_map(|ptr_size| replay(ptr_size, true, VIEWS6)).collect());
}

#[test]
fn tiles_are_placed_arranged_and_wrapped_as_windows_does() {
    report([4, 8].into_iter().flat_map(|ptr_size| replay(ptr_size, true, GRID)).collect());
}

#[test]
fn a_tiles_size_rectangles_hits_and_drawing_are_windows() {
    report([4, 8].into_iter().flat_map(|ptr_size| replay(ptr_size, true, TILE)).collect());
}

#[test]
fn tiles_keys_scrolling_and_late_images_go_as_windows_does() {
    report([4, 8].into_iter().flat_map(|ptr_size| replay(ptr_size, true, KEYS)).collect());
}

/// A tile's own size follows the images and the lines (lv2407.c "tile":
/// 228 x 34 with no images, 260 x 36 with images of 32, 276 x 52 of 48,
/// 324 x 100 of 96; no line 19 high with no images; three lines 64).
#[test]
fn a_tiles_own_size_is_its_images_and_its_lines() {
    for (large, lines, size) in [(0, 1, "228 34"), (0, 0, "228 19"), (32, 1, "260 36"), (32, 3, "260 64"), (48, 1, "276 52"), (96, 1, "324 100")] {
        let (ctx, mut program, list) = made(8, true, 0, (500, 300), 3, (large, 0));
        assert_eq!(listview_proc(&ctx, &mut program, list, LVM_SETVIEW, 4, 0), 1);
        assert_eq!(set_tiles(&ctx, &mut program, list, 40, [2, 0, 0, 0, lines, 0]), 1);
        assert_eq!(tile_info(&ctx, &mut program, list), format!("tile info -> 1 flags 0 size {size} lines {lines} margin 0 0 0 0"), "{large} {lines}");
    }
}

/// LVM_SETITEM's LVIF_COLUMNS sets what LVM_GETTILEINFO reads.
#[test]
fn lvm_setitem_takes_an_items_columns() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = made(ptr_size, true, 0, (320, 200), 3, (32, 16));
        let (lvi, array) = (0x5_1000, 0x5_5000);
        words(&mut program, array, &[2, 1]);
        program.write_bytes(lvi, &[0; 96]).unwrap();
        let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVITEM, lvi);
        for (field, value) in [(0, 0x200), (1, 2), (11, 2), (12, array)] {
            view.set(&mut program, field, value);
        }
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x104C, 0, lvi), 1);
        let got = 0x5_5100;
        words(&mut program, got, &[99; 8]);
        let at = tile_item(&mut program, ptr_size, 2, 8, got);
        assert_eq!(listview_proc(&ctx, &mut program, list, LVM_GETTILEINFO, 0, at), 1);
        assert_eq!((program.read_u32(at + 8).unwrap(), program.read_u32(got).unwrap(), program.read_u32(got + 4).unwrap(), program.read_u32(got + 8).unwrap()), (2, 2, 1, 99), "{ptr_size}");
    }
}
