//! #2354: the tree view against what Windows printed of it
//! (`scripts/windows-oracle/tv2354.c`, runs 51931677757 and 51932768481;
//! kept as `testdata/tv2354-windows.txt` and `tv2354v6-windows.txt`,
//! comctl32 versions 5 and 6): the check boxes a TVS_CHECKBOXES tree
//! makes as it is given image lists, where the rows' parts lie with
//! every indent, and what the parent is told as items with the
//! selection are deleted and as the tree is destroyed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::test_support::*;
use super::*;

const V5: &str = include_str!("../testdata/tv2354-windows.txt");
const V6: &str = include_str!("../testdata/tv2354v6-windows.txt");
/// An image list `size` x `size` is `LISTS + size`.
const LISTS: u32 = 0x00A2_0000;

/// The trees of the probe's section `name`: each one's line and the
/// lines under it.
fn blocks<'a>(data: &'a str, name: &str) -> Vec<(&'a str, Vec<&'a str>)> {
    let mut all: Vec<(&str, Vec<&str>)> = Vec::new();
    for line in data.lines().skip_while(|line| *line != name).skip(1).take_while(|line| line.starts_with(' ')) {
        match line.starts_with("    ") {
            true => all.last_mut().expect("a tree").1.push(line),
            false => all.push((line.trim(), Vec::new())),
        }
    }
    all
}

/// A tree `width` x 196 inside, as the probe's, of a version 5 or 6
/// program, which has image lists of every size to give it.
fn tree(ctx: &ApiContext, v6: bool, style: u32, width: i32) -> Program<'_> {
    ctx.shared.borrow_mut().uxtheme.themed = v6;
    let mut program = Program::new(ctx, 4);
    program.parented(false);
    {
        let mut shared = ctx.shared.borrow_mut();
        let window = shared.gui.window_mut(program.hwnd).unwrap();
        (window.style, window.width, window.height, window.visible) = (0x4000_0000 | style, width, 196, true);
        shared.gui.window_mut(PARENT).unwrap().visible = true;
        for size in [13, 16, 24, 32, 48] {
            shared.ext.get_mut::<crate::win32::commctrl::ImageLists>().insert(LISTS + size, crate::win32::commctrl::ImageList { width: size as i32, height: size as i32, ..Default::default() });
        }
    }
    // (WM_CREATE: the tree's own font, rows 18 high as Windows'.)
    program.send(0x0001, 0, 0);
    program
}

/// A label `width` pixels wide in the tree's font ("Root" is 25 wide on
/// Windows, "Child" 28, "Leaf" 22; a label's rectangle 4 more).
fn label(ctx: &ApiContext, hwnd: u32, width: usize) -> String {
    let font = ListFont::of(ctx, hwnd);
    let letters: Vec<(char, usize)> = ('a'..='z').map(|c| (c, font.width(&[c as u16]) as usize)).filter(|l| l.1 > 0).collect();
    let mut made: Vec<Option<String>> = vec![None; width + 1];
    made[0] = Some(String::new());
    for total in 1..=width {
        made[total] = letters.iter().filter(|l| l.1 <= total).find_map(|&(c, w)| made[total - w].clone().map(|text| format!("{text}{c}")));
    }
    made[width].clone().expect("a label that wide")
}

/// The probe's "hits y N" line: TVM_HITTEST's flags along the row,
/// where they change.
fn hits(program: &mut Program, y: u32, width: u32) -> String {
    let (mut found, mut last) = (Vec::new(), u32::MAX);
    for x in 0..width {
        let _ = program.write_u32(0x3_0000, x);
        let _ = program.write_u32(0x3_0004, y);
        program.send(0x1111, 0, 0x3_0000);
        let flags = program.read_u32(0x3_0008).unwrap();
        if flags != last {
            found.push(format!("{x}:{flags:x}"));
            last = flags;
        }
    }
    format!("    hits y {y}: {}", found.join(" "))
}

/// The probe's "NAME text L T R B" line: TVM_GETITEMRECT of the label.
fn text_rect(program: &mut Program, name: &str, item: u32) -> String {
    program.write_ptr(0x3_0000, u64::from(item));
    assert_eq!(program.send(0x1104, 1, 0x3_0000), 1);
    let rect = crate::win32::gdi::read_rect(program, 0x3_0000).unwrap();
    format!("    {name} text {} {} {} {}", rect.left, rect.top, rect.right, rect.bottom)
}

/// What the parent was told since the last time, as the probe prints
/// it: TVN_SELCHANGING, TVN_SELCHANGED, TVN_DELETEITEM and version 6's
/// TVN_ITEMCHANGING and TVN_ITEMCHANGED (the items by `names`, "h?" one
/// that is none of them).
fn told(program: &mut Program, names: &[(u32, &str)]) -> Vec<String> {
    let name = |handle: u32| names.iter().find(|n| n.0 == handle).map_or(if handle == 0 { "0" } else { "h?" }, |n| n.1).to_string();
    let (log, fields) = (core::mem::take(&mut program.log), core::mem::take(&mut program.fields));
    program.told.clear();
    let mut lines = Vec::new();
    for (line, (code, action, old, new, old_param, new_param)) in log.iter().filter(|line| !line.contains("WM_NOTIFYFORMAT")).zip(fields) {
        match code {
            -401 | -402 => {
                let what = if code == -401 { "TVN_SELCHANGINGA" } else { "TVN_SELCHANGEDA" };
                lines.push(format!("    notify tree {what} action {action} old {} mask {:x} state {:x} new {} mask {:x} state {:x} lparam {new_param}", name(old[0]), old[1], old[2], name(new[0]), new[1], new[2]));
            }
            -409 => lines.push(format!("    notify tree TVN_DELETEITEMA old {} mask {:x} lparam {old_param}", name(old[0]), old[1])),
            -417 | -419 => {
                // (`Program::logged`: "WM_NOTIFY -417 item 2 changed 8 new 2 old 0".)
                let words: Vec<&str> = line.split(' ').collect();
                let item = words[3].parse::<i32>().unwrap();
                let (item, lparam) = usize::try_from(item).ok().and_then(|at| program.order.get(at)).map_or(("h?".to_string(), 0), |&handle| (name(handle), 7));
                let what = if code == -417 { "TVN_ITEMCHANGINGW" } else { "TVN_ITEMCHANGEDW" };
                lines.push(format!("    notify tree {what} changed {} item {item} new {} old {} lparam {lparam}", words[5], words[7], words[9]));
            }
            _ => {}
        }
    }
    lines
}

/// The probe's `state_list`: the size of the tree's state images.
fn state_list(program: &mut Program, when: &str) -> String {
    let list = program.send(0x1108, 2, 0);
    let size = program.ctx.shared.borrow().ext.get::<crate::win32::commctrl::ImageLists>().get(&list).map(|l| (l.width, l.height));
    match size {
        // (Three of them in the probe's lists too.)
        Some((width, height)) => format!("    {when}: state images {width} x {height}, 3 of them"),
        None => format!("    {when}: state images none"),
    }
}

/// "boxes steps": a TVS_CHECKBOXES tree given image lists and state
/// image lists of several sizes, taken away and painted in between, in
/// thirteen orders: the size of its state images after each step (the
/// tree's own check boxes: version 5's as large as the images it is
/// first given, version 6's 13 x 13), what version 6 tells of its
/// hidden item the first time it makes them, and where a top item's
/// and its child's parts then lie.
#[test]
fn a_check_box_trees_own_boxes_are_made_when_and_as_large_as_on_windows() {
    for (v6, data, trees) in [(false, V5, 13), (true, V6, 9)] {
        let all = blocks(data, "check boxes:");
        assert_eq!(all.len(), trees);
        for (name, lines) in all {
            let ctx = ApiContext::default();
            let mut program = tree(&ctx, v6, TVS_CHECKBOXES, 216);
            let mut ours = Vec::new();
            for step in name.strip_prefix("boxes steps ").unwrap().trim_end_matches(':').split(',') {
                program.log.clear();
                program.fields.clear();
                if step == "p" {
                    paint_of(&mut program);
                    ours.push(state_list(&mut program, "after a paint"));
                    continue;
                }
                let (state, size) = (step.starts_with('s'), step[1..].parse::<u32>().unwrap());
                program.send(0x1109, if state { 2 } else { 0 }, if size == 0 { 0 } else { LISTS + size });
                ours.extend(told(&mut program, &[]));
                ours.push(state_list(&mut program, &format!("after {} of {size}", if state { "a state list" } else { "images" })));
            }
            let (root_text, child_text) = (label(&ctx, program.hwnd, 25), label(&ctx, program.hwnd, 28));
            let root = program.insert(TVI_ROOT, TVI_LAST, &root_text, 7);
            let child = program.insert(root, TVI_LAST, &child_text, 7);
            program.send(0x1102, 2, root);
            paint_of(&mut program);
            ours.push(state_list(&mut program, "after the items and a paint"));
            let height = program.send(0x111C, 0, 0);
            ours.push(format!("    height {height} indent {}", program.send(0x1106, 0, 0)));
            ours.push(text_rect(&mut program, "root", root));
            ours.push(text_rect(&mut program, "child", child));
            ours.push(hits(&mut program, 5, 216));
            ours.push(hits(&mut program, height + 5, 216));
            assert_eq!(ours, lines, "version 6 {v6}, {name}");
        }
    }
}

/// "indents": a top item, its child and the child's child in trees
/// with images of 16 and 32, with and without lines at the root, and
/// TVM_SETINDENT 5 to 50: the indent TVM_GETINDENT answers (version 5
/// keeps it at the images' width and 3, version 6 takes what it is
/// given), the labels' rectangles and TVM_HITTEST along each row.
/// Version 6 with an indent narrower than its images starts every row
/// as much further right.
#[test]
fn the_rows_lie_where_windows_has_them_with_every_indent() {
    for (v6, data) in [(false, V5), (true, V6)] {
        let all = blocks(data, "indents:");
        assert_eq!(all.len(), 10);
        for (name, lines) in all {
            let number = |after: &str, radix: u32| u32::from_str_radix(name.split_once(after).unwrap().1.split([' ', ':']).next().unwrap(), radix).unwrap();
            let (style, images, set) = (number("style ", 16), number("images ", 10), number(" indent ", 10));
            let ctx = ApiContext::default();
            let mut program = tree(&ctx, v6, style, 316);
            program.send(0x1109, 0, LISTS + images);
            if set != 0 {
                program.send(0x1107, set, 0);
            }
            let texts = [25, 28, 22].map(|width| label(&ctx, program.hwnd, width));
            let root = program.insert(TVI_ROOT, TVI_LAST, &texts[0], 7);
            let child = program.insert(root, TVI_LAST, &texts[1], 7);
            let leaf = program.insert(child, TVI_LAST, &texts[2], 7);
            program.send(0x1102, 2, root);
            program.send(0x1102, 2, child);
            let height = program.send(0x111C, 0, 0);
            assert_eq!(format!("style {style:x} images {images} indent {set}: height {height} indent {}", program.send(0x1106, 0, 0)), name, "version 6 {v6}");
            let mut ours = Vec::new();
            for (what, item) in [("root", root), ("child", child), ("leaf", leaf)] {
                ours.push(text_rect(&mut program, what, item));
            }
            for row in 0..3 {
                ours.push(hits(&mut program, row * height + 5, 316));
            }
            assert_eq!(ours, lines, "version 6 {v6}, {name}");
        }
    }
}

/// A tree of the probe's with lines and buttons at the root: its items
/// by name, each under the one named (None: a top item), and those
/// with children expanded.
fn filled<'a>(ctx: &'a ApiContext, v6: bool, items: &[(&'static str, Option<&str>)]) -> (Program<'a>, Vec<(u32, &'static str)>) {
    let mut program = tree(ctx, v6, TVS_HASLINES | TVS_HASBUTTONS | TVS_LINESATROOT, 216);
    let mut names: Vec<(u32, &str)> = Vec::new();
    for &(name, parent) in items {
        let parent = parent.map_or(TVI_ROOT, |parent| names.iter().find(|n| n.1 == parent).unwrap().0);
        names.push((program.insert(parent, TVI_LAST, name, 7), name));
    }
    for &(name, parent) in items {
        if let Some(parent) = parent.filter(|_| name != "leaf") {
            program.send(0x1102, 2, names.iter().find(|n| n.1 == parent).unwrap().0);
        }
    }
    program.order = names.iter().map(|n| n.0).collect();
    (program, names)
}

/// What a block of "destroyed" or "successor" does, replayed: the item
/// selected, the one deleted (None: none; TVI_ROOT: all), and the tree
/// destroyed; what the parent is told and the probe's "count" line.
fn deleting(program: &mut Program, names: &[(u32, &'static str)], select: &str, delete: Option<&str>) -> Vec<String> {
    let handle = |name: &str| if name == "TVI_ROOT" { TVI_ROOT } else { names.iter().find(|n| n.1 == name).unwrap().0 };
    told(program, names);
    program.send(0x110B, 9, handle(select));
    let mut ours = told(program, names);
    if let Some(delete) = delete {
        assert_eq!(program.send(0x1101, 0, handle(delete)), 1);
        ours.extend(told(program, names));
        let selected = program.send(0x110A, 9, 0);
        let selection = names.iter().find(|n| n.0 == selected).map_or("0", |n| n.1);
        ours.push(format!("    count {} selection {selection}", program.send(0x1105, 0, 0)));
    }
    program.send(0x0002, 0, 0);
    ours.extend(told(program, names));
    ours
}

/// The lines of a block the parent was told and the "count" line: not
/// the probe's own ("kid2 selected", "deleting").
fn heard<'a>(lines: &[&'a str]) -> Vec<&'a str> {
    lines.iter().copied().filter(|line| line.contains("notify tree") || line.contains("count ")).collect()
}

/// "destroyed": a tree with the selection on a child, destroyed, all
/// its items deleted with TVI_ROOT, and the selected item, its parent
/// and the item before it deleted. TVN_DELETEITEM comes for an item's
/// children before it; the selection moves on with TVN_SELCHANGING and
/// TVN_SELCHANGED after them (not as the window is destroyed); version
/// 6 tells of the states round it, the deleted item's as no longer
/// expanded.
#[test]
fn the_parent_hears_what_windows_tells_as_items_are_deleted_and_the_tree_destroyed() {
    for (v6, data, trees) in [(false, V5, 5), (true, V6, 4)] {
        let all = blocks(data, "destroyed:");
        assert_eq!(all.len(), trees);
        for (name, lines) in all {
            let ctx = ApiContext::default();
            let with_leaf = name.starts_with("destroyed");
            let mut items = vec![("root", None), ("kid1", Some("root"))];
            if with_leaf {
                items.push(("leaf", Some("kid1")));
            }
            items.extend([("kid2", Some("root")), ("last", None)]);
            let (mut program, names) = filled(&ctx, v6, &items);
            if with_leaf {
                program.send(0x1102, 2, names[1].0);
            }
            let delete = match name {
                "destroyed style 0, the window:" => None,
                "destroyed style 0, TVI_ROOT deleted:" => Some("TVI_ROOT"),
                "deleted the selected item:" => Some("kid2"),
                "deleted the selected item's parent:" => Some("root"),
                "deleted the item before the selected one:" => Some("kid1"),
                _ => panic!("{name}"),
            };
            assert_eq!(deleting(&mut program, &names, "kid2", delete), heard(&lines), "version 6 {v6}, {name}");
        }
    }
}

/// "successor": top items A (a1, a2, a3), B (b1) and C, one selected
/// and one deleted. The selection goes to the item after the deleted
/// one; without one, in version 5 to its parent and then to the item
/// before it, in version 6 to the item before it and then to its
/// parent; an item beside the selection deleted leaves it.
#[test]
fn the_selection_moves_on_as_on_windows_when_its_item_is_deleted() {
    for (v6, data, trees) in [(false, V5, 9), (true, V6, 4)] {
        let all = blocks(data, "successor:");
        assert_eq!(all.len(), trees);
        for (name, lines) in all {
            let ctx = ApiContext::default();
            let words: Vec<&str> = name.split(' ').collect();
            let (select, delete) = (words[0], words[2]);
            let seven = [("A", None), ("a1", Some("A")), ("a2", Some("A")), ("a3", Some("A")), ("B", None), ("b1", Some("B")), ("C", None)];
            let (mut program, names) = filled(&ctx, v6, if name.contains("the only item") { &seven[..1] } else { &seven });
            assert_eq!(deleting(&mut program, &names, select, Some(delete)), heard(&lines), "version 6 {v6}, {name}");
        }
    }
    // (The rule alone.)
    let ctx = ApiContext::default();
    let (program, names) = filled(&ctx, false, &[("A", None), ("a1", Some("A")), ("a2", Some("A")), ("B", None)]);
    let next = |v6: bool, of: usize| {
        with_tree(&ctx, program.hwnd, |tree| {
            tree.v6 = v6;
            successor(tree, names[of].0)
        })
    };
    assert_eq!((next(false, 1), next(false, 2), next(true, 2), next(false, 3), next(true, 0)), (names[2].0, names[0].0, names[1].0, names[0].0, names[3].0));
}

/// Version 5's check boxes in images other than 16 x 16: the box from 2
/// to one short of the image's end, its frame 2 thick, 4 in images of
/// 32, as the probe's pictures of the first row have it.
#[test]
fn version_5s_larger_check_boxes_fill_their_images() {
    let ctx = ApiContext::default();
    let mut program = tree(&ctx, false, TVS_CHECKBOXES, 216);
    program.send(0x1109, 0, LISTS + 32);
    let list = program.send(0x1108, 2, 0);
    let shared = ctx.shared.borrow();
    let images = &shared.ext.get::<crate::win32::commctrl::ImageLists>().get(&list).unwrap().images;
    assert_eq!(images.len(), 3);
    let row = |image: usize, y: usize| -> String { (0..32).map(|x| if images[image].image.pixels[y * 32 + x].is_some_and(|c| c != 0xFFFFFF) { 'x' } else { 'W' }).collect() };
    // ("2 |WWxxxxxxxxxxxxxxxxxxxxxxxxxxxxxW", "6 |WWxxxxWWW...WWWxxxxW".)
    assert_eq!(row(1, 1), "W".repeat(32));
    assert_eq!(row(1, 2), format!("WW{}W", "x".repeat(29)));
    assert_eq!(row(1, 6), format!("WWxxxx{}xxxxW", "W".repeat(21)));
    assert_eq!(row(1, 30), format!("WW{}W", "x".repeat(29)));
    assert_eq!(row(1, 31), "W".repeat(32));
    // (The checked one has a mark inside; its shape is OTW's, not measured.)
    assert_eq!(row(2, 6), row(1, 6));
    assert_ne!(images[2].image.pixels, images[1].image.pixels);
}
