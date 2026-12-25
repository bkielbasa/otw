//! #2235: what the three-way comparison found a tree view tells its
//! parent and how it is measured, against Windows' lines
//! (`scripts/windows-oracle/tv2222.c`; `testdata/tv2222-windows.txt` and
//! `tv2222v6-windows.txt`, its section "lines"; its section "fonts" of
//! run 51851142525 in `tv2235-windows.txt` and `tv2235v6-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::test_support::*;
use super::*;

const V5: &str = include_str!("../testdata/tv2222-windows.txt");
const V6: &str = include_str!("../testdata/tv2222v6-windows.txt");
const FONTS5: &str = include_str!("../testdata/tv2235-windows.txt");
const FONTS6: &str = include_str!("../testdata/tv2235v6-windows.txt");

/// A tree with lines and buttons in the program's window.
fn tree(ctx: &ApiContext, ptr_size: u32, v6: bool) -> Program<'_> {
    ctx.shared.borrow_mut().uxtheme.themed = v6;
    ctx.shared.borrow_mut().x64 = ptr_size == 8;
    let mut program = Program::new(ctx, ptr_size);
    program.parented(false);
    ctx.shared.borrow_mut().gui.window_mut(program.hwnd).unwrap().style = 0x5000_0007;
    program
}

/// TVM_SETITEM of cChildren 1: an item that says it has children.
fn says_it_has_children(program: &mut Program, item: u32) {
    let block = 0x1_8000;
    let view = View::new(program, &TVITEM, block);
    view.set(program, 0, TVIF_CHILDREN | 0x10);
    view.set(program, 1, item);
    view.set(program, 8, 1);
    assert_eq!(program.send(0x110D, 0, block), 1);
}

/// TVM_GETITEMRECT of an item's text.
fn text_rect(program: &mut Program, item: u32) -> crate::win32::gfx::Rect {
    let rect = 0x1_6000;
    program.write_ptr(rect, u64::from(item));
    assert_eq!(program.send(0x1104, 1, rect), 1);
    crate::win32::gdi::read_rect(program, rect).unwrap()
}

/// What the parent was told of items since the last call, as tv2222
/// prints TVN_SELCHANGING, TVN_SELCHANGED, TVN_ITEMEXPANDING,
/// TVN_ITEMEXPANDED and TVN_DELETEITEM.
fn told(program: &mut Program, names: &[(u32, String)]) -> Vec<String> {
    let name = |handle: u32| names.iter().find(|n| n.0 == handle).map_or("0".to_string(), |n| n.1.clone());
    let lines = program
        .fields
        .iter()
        .filter_map(|&(code, action, old, new, old_param, new_param)| {
            let code = match code {
                -401 => "TVN_SELCHANGINGA",
                -402 => "TVN_SELCHANGEDA",
                -405 => "TVN_ITEMEXPANDINGA",
                -406 => "TVN_ITEMEXPANDEDA",
                -409 => return Some(format!("    notify tree TVN_DELETEITEMA old {} mask {:x} lparam {old_param}", name(old[0]), old[1])),
                _ => return None,
            };
            Some(format!("    notify tree {code} action {action} old {} mask {:x} state {:x} new {} mask {:x} state {:x} lparam {new_param}", name(old[0]), old[1], old[2], name(new[0]), new[1], new[2]))
        })
        .collect();
    program.fields.clear();
    lines
}

/// The probe's "lines" tree through what the probe does to it: every
/// TVN_SELCHANGING, TVN_SELCHANGED, TVN_ITEMEXPANDING, TVN_ITEMEXPANDED
/// and TVN_DELETEITEM Windows printed, in both versions and pointer
/// sizes, with each item's mask, state and lParam:
///
/// * the selection's two items have TVIF_HANDLE | TVIF_STATE |
///   TVIF_PARAM, also when there is no item; an expanded item its images
///   too, and its cChildren when it was given one;
/// * TVIS_EXPANDEDONCE is not yet there at the first TVN_ITEMEXPANDED;
/// * an item that says it has children and has none is not expanded:
///   TVN_ITEMEXPANDING alone, TVM_EXPAND 0, by its button too;
/// * TVM_EXPAND of an item expanded before tells nothing, the keys do;
/// * TVM_SELECTITEM answers 0 when the parent refuses;
/// * TVN_DELETEITEM for each item deleted, its children first.
#[test]
fn a_trees_item_notifications_are_windows() {
    for (oracle, v6, ptr_size) in [(V5, false, 4), (V5, false, 8), (V6, true, 4), (V6, true, 8)] {
        let windows: Vec<&str> = oracle
            .lines()
            .skip_while(|l| *l != "lines:")
            .take_while(|l| *l != "no lines:")
            .filter(|l| ["TVN_SELCHANG", "TVN_ITEMEXPAND", "TVN_DELETEITEM"].iter().any(|code| l.starts_with(&format!("    notify tree {code}"))))
            .collect();
        let ctx = ApiContext::default();
        let mut program = tree(&ctx, ptr_size, v6);
        let root = program.insert(TVI_ROOT, TVI_LAST, "Root", 300);
        let child1 = program.insert(root, TVI_LAST, "Child 1", 301);
        let child2 = program.insert(root, TVI_LAST, "Child 2", 302);
        let grandchild = program.insert(child1, TVI_LAST, "Grandchild", 303);
        let other = program.insert(TVI_ROOT, TVI_LAST, "Other root", 304);
        says_it_has_children(&mut program, other);
        let first = program.insert(TVI_ROOT, TVI_FIRST, "First", 305);
        let mut names: Vec<(u32, String)> = [(root, "root"), (child1, "child1"), (child2, "child2"), (grandchild, "grandchild"), (other, "other"), (first, "first")].iter().map(|n| (n.0, n.1.to_string())).collect();
        let mut ours = Vec::new();
        let state = |program: &mut Program, item: u32| with_tree(program.ctx, program.hwnd, |tree| tree.items[&item].state);
        // "tree TVM_EXPAND 2 ptr -> 1" of root and of child1, "-> 0" of
        // other: "states root 60/1 child1 60/1 ... other 0/1".
        assert_eq!(program.send(0x1102, 2, root), 1);
        assert_eq!(program.send(0x1102, 2, child1), 1);
        assert_eq!(program.send(0x1102, 2, other), 0);
        assert_eq!((state(&mut program, root), state(&mut program, child1), state(&mut program, other)), (0x60, 0x60, 0));
        ours.extend(told(&mut program, &names));
        // "select child2 code 9 ... -> 1"; Up, Left, Left, Right, Down.
        assert_eq!(program.send(0x110B, 9, child2), 1);
        for vk in [0x26, 0x25, 0x25, 0x27, 0x28] {
            program.send(user::WM_KEYDOWN, vk, 0);
        }
        ours.extend(told(&mut program, &names));
        // A click on other's label, then on its button.
        let label = text_rect(&mut program, other);
        let y = ((label.top + label.bottom) / 2) as u32;
        program.send(user::WM_LBUTTONDOWN, 1, (label.left + 3) as u32 | y << 16);
        program.send(user::WM_LBUTTONDOWN, 1, 9 | y << 16);
        assert_eq!(state(&mut program, other), 2, "selected, not expanded");
        // "select root code 9 ... (refused) ... -> 0".
        program.refuse = vec![-401];
        assert_eq!(program.send(0x110B, 9, root), 0);
        program.refuse.clear();
        ours.extend(told(&mut program, &names));
        // "tree TVM_EXPAND 1 ptr -> 1", "tree TVM_EXPAND 3 ptr -> 1" of
        // root: nothing told, "states root 40/1", then "root 60/1".
        assert_eq!(program.send(0x1102, 1, root), 1);
        assert_eq!(state(&mut program, root), 0x40);
        assert_eq!(program.send(0x1102, 3, root), 1);
        assert_eq!(state(&mut program, root), 0x60);
        assert_eq!(told(&mut program, &names), Vec::<String>::new(), "TVM_EXPAND of an item expanded before");
        // 24 items under other, which then expands.
        for more in 0..24 {
            let item = program.insert(other, TVI_LAST, &format!("More {more}"), 306 + more);
            names.push((item, format!("more{more}")));
        }
        assert_eq!(program.send(0x1102, 2, other), 1);
        // TVM_DELETEITEM of child1, then of every item.
        assert_eq!(program.send(0x1101, 0, child1), 1);
        assert_eq!(program.send(0x1101, 0, TVI_ROOT), 1);
        ours.extend(told(&mut program, &names));
        assert_eq!(ours.len(), windows.len(), "v6 {v6} x{ptr_size}\n{}", ours.join("\n"));
        for (ours, windows) in ours.iter().zip(&windows) {
            assert_eq!(ours, windows, "v6 {v6} x{ptr_size}");
        }
    }
}

/// A tree destroyed tells TVN_DELETEITEM of its items, a root's
/// children before it ("no lines": "destroy tree ... old b ..., old a
/// ..., old c ..."), and a click tells NM_CLICK before anything it
/// does ("tree left click 11 99: NM_CLICK, TVN_ITEMEXPANDINGA").
#[test]
fn a_tree_destroyed_tells_its_items_and_a_click_comes_before_the_focus() {
    for (oracle, v6) in [(V5, false), (V6, true)] {
        let windows: Vec<&str> = oracle.lines().skip_while(|l| *l != "no lines:").skip_while(|l| *l != "  destroy tree").skip(1).take_while(|l| l.starts_with("    ")).filter(|l| l.contains("TVN_DELETEITEM")).collect();
        let ctx = ApiContext::default();
        let mut program = tree(&ctx, 8, v6);
        let a = program.insert(TVI_ROOT, TVI_LAST, "Item A", 300);
        let b = program.insert(a, TVI_LAST, "Item B", 301);
        let c = program.insert(TVI_ROOT, TVI_LAST, "Item C", 302);
        let names: Vec<(u32, String)> = [(a, "a"), (b, "b"), (c, "c")].iter().map(|n| (n.0, n.1.to_string())).collect();
        // (The focus is given after NM_CLICK too; these tests' window
        // gets no WM_SETFOCUS, so it is the button's order that shows.)
        let label = text_rect(&mut program, a);
        program.told.clear();
        program.send(user::WM_LBUTTONDOWN, 1, 9 | (((label.top + label.bottom) / 2) as u32) << 16);
        let codes: Vec<i32> = program.told.iter().map(|t| t.0).filter(|code| [-2, -405].contains(code)).collect();
        assert_eq!(codes, [-2, -405], "NM_CLICK, TVN_ITEMEXPANDINGA");
        program.fields.clear();
        program.send(user::WM_DESTROY, 0, 0);
        assert_eq!(told(&mut program, &names), windows, "v6 {v6}");
        assert_eq!(windows.len(), 3);
    }
}

/// The rows of the "fonts" section for one font: the item height and
/// each label's text rectangle as (width, top, bottom).
fn font_rows(oracle: &str, font: &str) -> (i32, Vec<(i32, i32, i32)>) {
    let lines: Vec<&str> = oracle.lines().filter_map(|l| l.strip_prefix(&format!("    {font}: "))).collect();
    let height = lines.iter().find_map(|l| l.strip_prefix("height ")).unwrap().split(' ').next().unwrap().parse().unwrap();
    let rows = lines
        .iter()
        .filter_map(|l| l.split_once(" text ").map(|(_, rest)| rest.split(';').next().unwrap()))
        .map(|rect| {
            let r: Vec<i32> = rect.split(' ').map(|n| n.parse().unwrap()).collect();
            (r[2] - r[0], r[1], r[3])
        })
        .collect();
    (height, rows)
}

/// A tree has a font of its own, the icon title font (WM_GETFONT:
/// "as made: font 'Segoe UI' height -12 weight 400"), which it deletes
/// as it is given another and makes again at WM_SETFONT of 0 ("WM_SETFONT
/// 0: font 'Segoe UI' height -12 weight 400"). With the System font its
/// items are 18 high and a label's text rectangle is its extent and 4
/// wide, as Windows': "SYSTEM_FONT: height 18", "\"root\" text 19 0 48
/// 18; extent in its font 25".
#[test]
fn a_tree_has_its_own_font_and_measures_the_system_font_as_windows_does() {
    for (oracle, v6) in [(FONTS5, false), (FONTS6, true)] {
        assert!(oracle.contains("    as made: font 'Segoe UI' height -12 weight 400") && oracle.contains("    WM_SETFONT 0: font 'Segoe UI' height -12 weight 400"));
        let ctx = ApiContext::default();
        let mut program = tree(&ctx, 8, v6);
        program.send(0x0001, 0, 0);
        let items: Vec<u32> = ["root", "first", "A longer label", "Wide WAVE"].iter().map(|label| program.insert(TVI_ROOT, TVI_LAST, label, 0)).collect();
        let font_of = |program: &mut Program| {
            let font = program.send(0x0031, 0, 0);
            let lf = program.ctx.shared.borrow().gdi.font(font);
            (font, String::from_utf8_lossy(&lf.face).to_string(), lf.height, lf.weight)
        };
        let made = font_of(&mut program);
        assert_eq!((made.1.as_str(), made.2, made.3), ("Segoe UI", -12, 400), "as made");
        assert!(ctx.shared.borrow().gdi.objects.contains_key(&made.0));
        // SYSTEM_FONT: its own font deleted, rows of 18.
        let system = crate::win32::gdi::STOCK_BASE + 13 * 4;
        program.send(user::WM_SETFONT, system, 1);
        assert!(!ctx.shared.borrow().gdi.objects.contains_key(&made.0), "its own font deleted");
        assert_eq!(program.send(0x0031, 0, 0), system);
        let (height, rows) = font_rows(oracle, "SYSTEM_FONT");
        assert_eq!((height, rows.len()), (18, 4));
        assert_eq!(program.send(0x111C, 0, 0) as i32, height, "TVM_GETITEMHEIGHT v6 {v6}");
        let ours: Vec<(i32, i32, i32)> = items.iter().map(|&item| text_rect(&mut program, item)).map(|r| (r.width(), r.top, r.bottom)).collect();
        assert_eq!(ours, rows, "v6 {v6}");
        // WM_SETFONT of 0: a font of its own again.
        program.send(user::WM_SETFONT, 0, 1);
        let again = font_of(&mut program);
        assert_eq!((again.1.as_str(), again.2, again.3), ("Segoe UI", -12, 400), "WM_SETFONT 0");
        assert_ne!(again.0, 0);
        // Destroyed, it deletes it.
        program.send(user::WM_DESTROY, 0, 0);
        assert!(!ctx.shared.borrow().gdi.objects.contains_key(&again.0));
    }
}

/// TVM_GETBKCOLOR of a tree given no colour: -1 in version 5, the
/// window colour in version 6 ("bk ffffffff" and "bk ffffff").
#[test]
fn a_version_6_tree_answers_the_window_colour_for_its_background() {
    for (oracle, v6, bk) in [(V5, false, "bk ffffffff"), (V6, true, "bk ffffff ")] {
        let line = oracle.lines().find(|l| l.starts_with("    count 0 visible ")).unwrap();
        assert!(line.contains(bk), "{line}");
        let ctx = ApiContext::default();
        let mut program = tree(&ctx, 4, v6);
        assert_eq!(format!("bk {:x} ", program.send(0x111F, 0, 0)), format!("{} ", bk.trim_end()), "v6 {v6}");
    }
}
