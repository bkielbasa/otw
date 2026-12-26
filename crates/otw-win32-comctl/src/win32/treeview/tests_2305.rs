//! #2305: the tree view against what Windows printed of it
//! (`scripts/windows-oracle/tv2305.c`, run 51865895353; kept as
//! `testdata/tv2305-windows.txt` and `tv2305v6-windows.txt`): where a
//! row's parts lie in comctl32 versions 5 and 6, what the parent is asked
//! (TVN_GETDISPINFO, WM_CTLCOLOREDIT, WM_NOTIFYFORMAT) and when, how far
//! an expanded item scrolls the tree, and the classic picture's places.
//! The lines and buttons of a tree without an image list, in rows of any
//! height, against `scripts/windows-oracle/tv2305b.c` (run 51919657869;
//! `testdata/tv2305b-windows.txt` and `tv2305bv6-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::test_support::*;
use super::*;

const V5: &str = include_str!("../testdata/tv2305-windows.txt");
const V6: &str = include_str!("../testdata/tv2305v6-windows.txt");
const IMAGES: u32 = 0x00A1_0001;

/// The lines of the probe's section `name`.
fn section<'a>(data: &'a str, name: &str) -> Vec<&'a str> {
    data.lines().skip_while(|line| *line != name).skip(1).take_while(|line| line.starts_with(' ')).collect()
}

/// A tree 216 x 196 inside, as the probe's, of a version 5 or 6 program,
/// with an image list of 16 x 16 to give it.
fn tree(ctx: &ApiContext, v6: bool, style: u32) -> Program<'_> {
    ctx.shared.borrow_mut().uxtheme.themed = v6;
    let mut program = Program::new(ctx, 4);
    program.parented(false);
    {
        let mut shared = ctx.shared.borrow_mut();
        let window = shared.gui.window_mut(program.hwnd).unwrap();
        (window.style, window.width, window.height, window.visible) = (0x4000_0000 | style, 216, 196, true);
        shared.gui.window_mut(PARENT).unwrap().visible = true;
        shared.ext.get_mut::<crate::win32::commctrl::ImageLists>().insert(IMAGES, crate::win32::commctrl::ImageList { width: 16, height: 16, ..Default::default() });
    }
    // (WM_CREATE: the tree's own font, rows 18 high as Windows'.)
    program.send(0x0001, 0, 0);
    program
}

/// A label `width` pixels wide in the tree's font.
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
fn hits(program: &mut Program, y: u32) -> String {
    let (mut found, mut last) = (Vec::new(), u32::MAX);
    for x in 0..216 {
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

/// Every tree of the probe's "layout" kept, in both versions: a top
/// item and its child, their labels' rectangles and what TVM_HITTEST
/// says along each row. Version 6 has everything 3 further right, its
/// own check boxes 13 wide for version 5's 16, and its button's zone an
/// image wide.
#[test]
fn a_rows_parts_lie_where_versions_5_and_6_have_them() {
    for (v6, data) in [(false, V5), (true, V6)] {
        let lines = section(data, "layout:");
        assert_eq!(lines.len(), 35, "seven trees");
        for block in lines.chunks(5) {
            let name = block[0].trim();
            let number = |after: &str, radix: u32| i32::from_str_radix(name.split_once(after).unwrap().1.split([' ', ':']).next().unwrap(), radix).unwrap();
            let (style, images, set_indent) = (number("style ", 16) as u32, number("images ", 10), number(" states 0 indent ", 10));
            let ctx = ApiContext::default();
            let mut program = tree(&ctx, v6, style);
            if images != 0 {
                program.send(0x1109, 0, IMAGES);
            }
            if set_indent != 0 {
                program.send(0x1107, set_indent as u32, 0);
            }
            assert_eq!(program.send(0x1106, 0, 0) as i32, number(": height 18 indent ", 10), "{v6} {name}: the indent");
            let (root_text, child_text) = (label(&ctx, program.hwnd, 25), label(&ctx, program.hwnd, 28));
            let root = program.insert(TVI_ROOT, TVI_LAST, &root_text, 0);
            let child = program.insert(root, TVI_LAST, &child_text, 0);
            program.send(0x1102, 2, root);
            let mut ours = Vec::new();
            for (what, item, y) in [("root", root, 5), ("child", child, 23)] {
                program.write_ptr(0x3_0000, u64::from(item));
                assert_eq!(program.send(0x1104, 1, 0x3_0000), 1);
                let rect = crate::win32::gdi::read_rect(&mut program, 0x3_0000).unwrap();
                ours.push((format!("    {what} text {} {} {} {}", rect.left, rect.top, rect.right, rect.bottom), hits(&mut program, y)));
            }
            assert_eq!([ours[0].0.as_str(), ours[1].0.as_str(), ours[0].1.as_str(), ours[1].1.as_str()], block[1..], "version 6 {v6}, {name}");
        }
    }
}

/// TVM_INSERTITEMA of an item whose text (None), image, selected image
/// (-1) or cChildren (Some(-1)) may be the parent's to give.
fn insert_asking(program: &mut Program, parent: u32, text: Option<&str>, images: (i32, i32), children: Option<i32>) -> u32 {
    let (block, at) = (0x1_0000, 0x2_0000);
    let size = program.ptr_size;
    program.write_ptr(block, u64::from(parent));
    program.write_ptr(block + size, u64::from(TVI_LAST));
    let item = View::new(program, &TVITEM, block + 2 * size);
    item.set(program, 0, TVIF_TEXT | TVIF_IMAGE | TVIF_SELECTEDIMAGE | if children.is_some() { TVIF_CHILDREN } else { 0 });
    match text {
        Some(text) => {
            program.write_bytes(at, &[text.as_bytes(), b"\0"].concat());
            item.set(program, 4, at);
        }
        None => item.set_wide(program, 4, u64::MAX >> (64 - 8 * size)),
    }
    item.set(program, 6, images.0 as u32);
    item.set(program, 7, images.1 as u32);
    item.set(program, 8, children.unwrap_or(0) as u32);
    program.send(0x1100, 0, block)
}

/// What the parent was asked since the last call, as the probe prints
/// TVN_GETDISPINFO.
fn asked(program: &mut Program, names: &[(u32, &str)]) -> Vec<String> {
    let lines = program.asked.iter().map(|&(_, handle, mask)| format!("    notify tree TVN_GETDISPINFOA item {} mask {mask:x}", names.iter().find(|n| n.0 == handle).unwrap().1)).collect();
    program.asked.clear();
    lines
}

/// The probe's "display info" tree painted and its item "kids" expanded,
/// the parent answering nothing: a row is asked for everything it left
/// to the parent at once as it is drawn, and for its text once more;
/// an inserted row for its text alone; an item whose cChildren is the
/// parent's is asked before it expands and stays as it is when the
/// answer is none. Version 5 asks WM_CTLCOLOREDIT as it erases and as it
/// paints, version 6 never.
#[test]
fn the_parent_is_asked_what_windows_asks_and_when() {
    for (v6, data) in [(false, V5), (true, V6)] {
        let lines = section(data, "display info:");
        let ctx = ApiContext::default();
        let mut program = tree(&ctx, v6, TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS | TVS_SHOWSELALWAYS);
        program.send(0x1109, 0, IMAGES);
        let cb = insert_asking(&mut program, TVI_ROOT, None, (0, 0), None);
        let names = [(cb, "cb")];
        assert_eq!(asked(&mut program, &names), ["    notify tree TVN_GETDISPINFOA item cb mask 1"], "{v6}: asked as it is inserted");
        program.write_ptr(0x3_0000, u64::from(cb));
        assert_eq!(program.send(0x1104, 1, 0x3_0000), 1);
        assert!(program.asked.is_empty(), "{v6}: TVM_GETITEMRECT asks nothing");
        let img = insert_asking(&mut program, TVI_ROOT, Some("Image"), (-1, 1), None);
        let sel = insert_asking(&mut program, TVI_ROOT, Some("Selected"), (1, -1), None);
        let kids = insert_asking(&mut program, TVI_ROOT, Some("Children"), (0, 0), Some(-1));
        let all = insert_asking(&mut program, TVI_ROOT, None, (-1, -1), Some(-1));
        let names = [(cb, "cb"), (img, "img"), (sel, "sel"), (kids, "kids"), (all, "all")];
        assert_eq!(asked(&mut program, &names), ["    notify tree TVN_GETDISPINFOA item all mask 1"], "{v6}: the texts of the rows inserted");
        // The paint.
        program.send(user::WM_ERASEBKGND, 0, 0);
        program.send(user::WM_PAINT, 0, 0);
        let windows: Vec<&str> = lines.iter().copied().take_while(|line| !line.starts_with("  expand kids")).filter(|line| line.contains("TVN_GETDISPINFOA")).collect();
        assert_eq!(asked(&mut program, &names), windows, "{v6}: a paint");
        assert_eq!(program.colour_asks as usize, lines.iter().filter(|line| line.contains("WM_CTLCOLOREDIT")).count(), "{v6}: WM_CTLCOLOREDIT");
        // A hit test asks whether the row's item has children, no more.
        let _ = program.write_u32(0x3_0000, 100);
        let _ = program.write_u32(0x3_0004, 5);
        program.send(0x1111, 0, 0x3_0000);
        assert!(program.asked.is_empty(), "{v6}: a hit on cb's row");
        let _ = program.write_u32(0x3_0004, 59);
        program.send(0x1111, 0, 0x3_0000);
        assert_eq!(asked(&mut program, &names), ["    notify tree TVN_GETDISPINFOA item kids mask 40"], "{v6}: a hit on kids' row");
        // TVM_EXPAND of kids, with a child under it.
        insert_asking(&mut program, kids, Some("Under"), (0, 0), None);
        let answer = program.send(0x1102, 2, kids);
        let windows = &lines[lines.iter().position(|line| line.starts_with("  expand kids")).unwrap() + 1..];
        assert_eq!([asked(&mut program, &names)[0].as_str(), &format!("  tree TVM_EXPAND 2 ptr -> {answer} le=0")], windows, "{v6}: expanding kids");
        assert!(program.fields.is_empty(), "{v6}: and nothing told");
        // Answered one child, it expands.
        program.answers.insert(kids, ("", 0, 1, false));
        assert_eq!(program.send(0x1102, 2, kids), 1, "{v6}");
        assert_eq!(program.fields.iter().map(|f| f.0).collect::<Vec<_>>(), [-405, -406], "{v6}: TVN_ITEMEXPANDING, TVN_ITEMEXPANDED");
    }
}

/// The probe's "expand": twelve top items, the third with four children,
/// the ninth with three, the eleventh with twenty, in a tree ten rows
/// high. An item expanded scrolls the tree up to show what it brought,
/// as far as the item stays on the first row; the tree asks its parent
/// WM_NOTIFYFORMAT as it is made.
#[test]
fn an_expanded_item_scrolls_the_tree_as_on_windows() {
    for (v6, data) in [(false, V5), (true, V6)] {
        let lines = section(data, "expand:");
        let ctx = ApiContext::default();
        let mut program = tree(&ctx, v6, TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS);
        let mut ours = core::mem::take(&mut program.log);
        let mut names = Vec::new();
        let mut tops = Vec::new();
        for i in 0..12 {
            let top = program.insert(TVI_ROOT, TVI_LAST, &format!("r{i}"), 0);
            names.push((top, format!("r{i}")));
            tops.push(top);
            for k in 0..[0, 0, 4, 0, 0, 0, 0, 0, 3, 0, 20, 0][i] {
                names.push((program.insert(top, TVI_LAST, &format!("r{i}.{k}"), 0), format!("r{i}.{k}")));
            }
        }
        let state = |program: &mut Program, what: &str| {
            let (top, first, selected) = with_tree(&ctx, program.hwnd, |tree| (tree.top, rows(tree)[tree.top].0, tree.selected));
            let name = |handle: u32| names.iter().find(|n| n.0 == handle).map_or("0".to_string(), |n| n.1.clone());
            format!("    {what}: scroll {top} first {} selection {} count {} visible {}", name(first), name(selected), program.send(0x1105, 0, 0), program.send(0x1110, 0, 0))
        };
        ours.push(state(&mut program, "twelve"));
        for (how, item, what) in [(2, 8, "r8 expanded"), (1, 8, "r8 collapsed"), (2, 10, "r10 expanded"), (1, 10, "r10 collapsed"), (2, 2, "r2 expanded"), (2, 8, "r8 expanded again")] {
            let answer = program.send(0x1102, how, tops[item]);
            ours.push(format!("  tree TVM_EXPAND {how} ptr -> {answer} le=0"));
            ours.push(state(&mut program, what));
        }
        assert_eq!(ours, lines, "version 6 {v6}");
    }
    // (The rule alone: the first row, the item's row, the rows it
    // brought, the rows that fit.)
    assert_eq!((expanded_top(0, 8, 3, 10), expanded_top(2, 10, 20, 10), expanded_top(2, 2, 4, 10), expanded_top(4, 13, 20, 10), expanded_top(5, 1, 30, 10)), (2, 10, 2, 13, 5));
}

/// What a version 5 tree fills with the brush its parent answers
/// WM_CTLCOLOREDIT: what its rows leave free; the rows, to their labels'
/// end, stay the window colour (tv2305, "colours", "the parent answering
/// a green brush": the row of "a", its label ending at 58, is "W" to 58
/// and "g" from there, and "g" under the last row; after TVM_SETBKCOLOR
/// the parent is not asked). A version 6 tree does not ask.
#[test]
fn the_parents_brush_fills_what_the_rows_leave_free() {
    let green = 0x00_FF00;
    for v6 in [false, true] {
        let ctx = ApiContext::default();
        let mut program = tree(&ctx, v6, 0);
        program.colour_brush = 0x00B0_0001;
        ctx.shared.borrow_mut().gdi.objects.insert(program.colour_brush, crate::win32::gdi::GdiObject::Brush(crate::win32::gdi::Brush::Solid(green)));
        let item = program.insert(TVI_ROOT, TVI_LAST, "a", 0);
        program.write_ptr(0x3_0000, u64::from(item));
        program.send(0x1104, 1, 0x3_0000);
        let label = crate::win32::gdi::read_rect(&mut program, 0x3_0000).unwrap();
        let s = paint_of(&mut program);
        let free = if v6 { 0xFF_FFFF } else { green };
        assert_eq!((at(&s, 0, 5), at(&s, label.right - 1, 1), at(&s, label.right, 5), at(&s, 5, label.bottom + 5)), (0xFF_FFFF, 0xFF_FFFF, free, free), "version 6 {v6}");
        assert_eq!(program.colour_asks, u32::from(!v6), "version 6 {v6}: asked by the paint");
        // TVM_SETBKCOLOR: the tree's own colour, the parent not asked.
        program.send(0x111D, 0, 0x00_0080);
        let s = paint_of(&mut program);
        assert_eq!((at(&s, label.right, 5), program.colour_asks), (0x80_0000, u32::from(!v6)), "version 6 {v6}: its own colour");
    }
}

/// The classic picture's places (tv2305, "pictures"; rows 18 high there,
/// 16 here, whose middle is 8 down, tv2305b's "heights"): the button and
/// the lines' column half an image in with an image list ("lines and
/// buttons", images of 16: the first row's box 4..12 across), the middle
/// of the indent without ("buttons without lines": 5..13); the line from
/// the column's middle to short of the row's parts; version 5's first of
/// several top items upside down ("lines and buttons": its box 4..12
/// down, rows of 18, where its child's is 24..32 and version 6's first
/// 6..14); the selected label of a tree with the focus has a focus
/// rectangle, every other pixel ("kid2 selected with the focus":
/// "TxTxTx" over "xHHH...HT").
#[test]
fn the_classic_buttons_and_lines_are_where_windows_draws_them() {
    let ctx = ApiContext::default();
    let mut program = Program::new(&ctx, 4);
    lines_tree(&mut program);
    let line = crate::win32::gdi::sys_color(17);
    let style = TVS_HASLINES | TVS_HASBUTTONS | TVS_LINESATROOT;
    // Without images: A's box 5..13 across, 4..12 down (rows of 16).
    let s = drawn(&program, style, false);
    assert_eq!((at(&s, 5, 4), at(&s, 13, 12), at(&s, 4, 4), at(&s, 5, 3)), (line, line, 0xFF_FFFF, 0xFF_FFFF), "no images");
    // Images of 16: one further left.
    ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().insert(IMAGES, crate::win32::commctrl::ImageList { width: 16, height: 16, ..Default::default() });
    program.send(0x1109, 0, IMAGES);
    let s = drawn(&program, style, false);
    assert_eq!((at(&s, 4, 4), at(&s, 12, 12), at(&s, 3, 4), at(&s, 4, 3)), (line, line, 0xFF_FFFF, 0xFF_FFFF), "images: A's box");
    assert_eq!((at(&s, 6, 8), at(&s, 10, 8), at(&s, 8, 6)), (0, 0, 0xFF_FFFF), "a minus in its middle");
    assert_eq!((at(&s, 14, 8), at(&s, 16, 8), at(&s, 18, 8), at(&s, 15, 8)), (line, line, line, 0xFF_FFFF), "the line on to the row's parts");
    // A1, its child on the second row: the middle 8 down its row.
    assert_eq!((at(&s, 27, 24), at(&s, 29, 24), at(&s, 28, 24)), (line, line, 0xFF_FFFF), "A1's line at its row's middle");
    // Version 6: 3 further right.
    ctx.shared.borrow_mut().uxtheme.themed = true;
    let tree = with_tree(&ctx, program.hwnd, |tree| tree.clone());
    let mut surface = crate::win32::gfx::Surface::new(120, 100, 32);
    let mut p = user::Painter { surface: &mut surface, clip: crate::win32::gfx::Region::from_rect(Rect::new(0, 0, 120, 100)), ox: 0, oy: 0, mirror: None, zoom: Default::default() };
    p.fill(Rect::new(0, 0, 120, 100), 0xFF_FFFF);
    draw_lines(&mut p, &tree, style, rows(&tree)[0], 0, 16, false);
    assert_eq!((at(&surface, 7, 4), at(&surface, 15, 12)), (line, line), "version 6: 3 further right");
}

const B5: &str = include_str!("../testdata/tv2305b-windows.txt");
const B6: &str = include_str!("../testdata/tv2305bv6-windows.txt");

/// tv2305b's tree, as a WinForms TreeView with ShowLines and
/// ShowRootLines has it: no image list, the top items "Fruit" (expanded,
/// with two children) and "Vegetables"; its rows drawn `height` high on
/// a white surface 60 wide.
fn fruit(v6: bool, height: i32, themed: bool) -> crate::win32::gfx::Surface {
    let ctx = ApiContext::default();
    let style = TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS;
    let mut program = tree(&ctx, v6, style);
    let top = program.insert(TVI_ROOT, TVI_LAST, "Fruit", 0);
    program.insert(top, TVI_LAST, "Apple", 0);
    program.insert(top, TVI_LAST, "Mmm wide pear", 0);
    program.insert(TVI_ROOT, TVI_LAST, "Vegetables", 0);
    program.send(0x1102, 2, top);
    let tree = with_tree(&ctx, program.hwnd, |tree| tree.clone());
    let shown = rows(&tree);
    assert_eq!(shown.len(), 4);
    let size = Rect::new(0, 0, 60, 4 * height);
    let mut surface = crate::win32::gfx::Surface::new(60, 4 * height, 32);
    let mut p = user::Painter { surface: &mut surface, clip: crate::win32::gfx::Region::from_rect(size), ox: 0, oy: 0, mirror: None, zoom: Default::default() };
    p.fill(size, 0xFF_FFFF);
    for (row, &item) in shown.iter().enumerate() {
        draw_lines(&mut p, &tree, style, item, row as i32 * height, height, themed);
    }
    surface
}

/// tv2305b's "heights", every line kept, in both versions: the same tree
/// in rows 15 to 31 high, and where the line colour is down the top
/// items' column, 8 right of it and in the children's lines. A row's
/// middle is half the row and one more, on a dot counted from the row's
/// top; the dots are every other pixel from each row's top; version 5
/// draws the first top item upside down, and version 6's line under it
/// is half a row long.
#[test]
fn the_lines_of_rows_of_any_height_are_where_windows_draws_them() {
    let line = crate::win32::gdi::sys_color(17);
    for (v6, data) in [(false, B5), (true, B6)] {
        let lines = section(data, "heights:");
        assert_eq!(lines.len(), 48, "twelve heights");
        for block in lines.chunks(4) {
            let height: i32 = block[0].trim().strip_prefix("rows of ").unwrap().split(':').next().unwrap().parse().unwrap();
            let s = fruit(v6, height, false);
            for windows in &block[1..] {
                let (what, _) = windows.rsplit_once(':').unwrap();
                let x: i32 = what.rsplit_once(' ').unwrap().1.parse().unwrap();
                let dots: Vec<String> = (0..4 * height).filter(|&y| at(&s, x, y) == line).map(|y| y.to_string()).collect();
                assert_eq!(format!("{what}: {}", dots.join(" ")), *windows, "version 6 {v6}, rows of {height}");
            }
        }
    }
    assert_eq!([15, 16, 17, 18, 21, 22, 30, 31].map(row_middle), [8, 8, 8, 10, 10, 12, 16, 16]);
}

/// tv2305b's "winforms" picture, left of the first label (19 across in
/// version 5, 22 in version 6): the line colour where Windows has it and
/// nowhere else, and in version 5 the box's minus sign too. The top
/// items' column is 9 across in version 5 and 12 in version 6, dotted on
/// the even rows from under the first button down to "Vegetables"; this
/// is the tree of tests/dotnet_winforms.rs, whose program has version 6.
/// (Version 6's themed button, 8..16 by 6..14, is the theme's picture:
/// only its place is compared.)
#[test]
fn a_winforms_trees_lines_are_where_windows_draws_them() {
    let line = crate::win32::gdi::sys_color(17);
    for (v6, data) in [(false, B5), (true, B6)] {
        let grid: Vec<&str> = section(data, "case winforms:").into_iter().filter_map(|l| l.split_once(" |")).map(|l| l.1).collect();
        assert_eq!(grid.len(), 67, "rows 0 to 66");
        let s = fruit(v6, 18, v6);
        for (y, windows) in grid.iter().enumerate() {
            for x in 0..if v6 { 22 } else { 19 } {
                let (letter, ours) = (windows.as_bytes()[x as usize] as char, at(&s, x, y as i32));
                if v6 && (8..17).contains(&x) && (6..15).contains(&y) {
                    assert_ne!(letter, 'W', "the button's place at {x}, {y}");
                    continue;
                }
                assert_eq!(ours == line, letter == 'G', "version 6 {v6}: the line colour at {x}, {y}");
                if !v6 {
                    assert_eq!(ours == 0, letter == 'T', "the minus sign at {x}, {y}");
                }
            }
        }
        // (The column the program test reads: rows 18 to 54.)
        let x = if v6 { 12 } else { 9 };
        assert!((18..54).all(|y| at(&s, x, y) == if y % 2 == 0 { line } else { 0xFF_FFFF }), "version 6 {v6}");
    }
}
