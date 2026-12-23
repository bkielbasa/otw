//! Tests of a tree's row heights, label widths, scroll bars and hit testing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::test_support::*;

/// #525: a tree view given a TrueType font with WM_SETFONT measures
/// its labels in it: an item's text rectangle (TVM_GETITEMRECT) is
/// its text's width (GetTextExtentPoint32) and 4, and a hit test finds
/// the label to its end and the row's right past it; a raster font
/// keeps the bitmap face's widths.
#[test]
fn a_tree_in_a_truetype_font_measures_its_labels_with_it() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let font = |face: &str, height: i32| {
        let lf = crate::win32::gdi::LogFont { height, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: face.as_bytes().to_vec() };
        ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf))
    };
    let (dejavu, raster) = (font("DejaVu Sans", -16), font("MS Sans Serif", -11));
    let Some(truetype) = crate::win32::ttfont::handle_font(&ctx.shared.borrow(), dejavu).filter(|f| f.face.win_family == "DejaVu Sans") else {
        eprintln!("skipping: DejaVu Sans is not in the fonts folder");
        return;
    };
    let hwnd = 0x300;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "SysTreeView32".into(), width: 200, height: 100, font: dejavu, ..Default::default() });
    memory.write_bytes(0x2_0000, b"Mmm\0");
    // TVINSERTSTRUCT: the root, last, a TVITEM with TVIF_TEXT.
    let insert = 0x1_0000;
    for (offset, value) in [(0, TVI_ROOT), (4, TVI_LAST), (8, TVIF_TEXT), (8 + 16, 0x2_0000)] {
        memory.write_u32(insert + offset, value);
    }
    let item = treeview_proc(&ctx, &mut memory, hwnd, 0x1100, 0, insert);
    assert_ne!(item, 0);
    let text_rect = |memory: &mut Sparse| {
        let rect = 0x1_1000;
        memory.write_u32(rect, item);
        assert_eq!(treeview_proc(&ctx, memory, hwnd, 0x1104, 1, rect), 1, "TVM_GETITEMRECT");
        (memory.read_u32(rect).unwrap() as i32, memory.read_u32(rect + 8).unwrap() as i32)
    };
    let (left, right) = text_rect(&mut memory);
    assert_eq!(right - left, truetype.ansi_width(b"Mmm") + 4);
    assert_eq!(hit_test(&ctx, &mut memory, hwnd, right - 2, 5), (item, 0x4), "TVHT_ONITEMLABEL");
    assert_eq!(hit_test(&ctx, &mut memory, hwnd, right + 1, 5), (item, 0x20), "TVHT_ONITEMRIGHT");
    ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().font = raster;
    let (left, right) = text_rect(&mut memory);
    assert_eq!(right - left, user::text_width(b"Mmm") + 4);
}

/// #533: a tree's rows are as high as Windows makes them from its
/// font: a TrueType font's cell height, its external leading and 3,
/// rounded down to even (DejaVu Sans -16: 19 + 3 = 22; -15: 18 + 3,
/// 20; TVS_NONEVENHEIGHT 21); the bitmap face 16; taller images
/// win. TVM_SETITEMHEIGHT sets it (odd rounded down, -1 back to the
/// font's) and returns the old one; hit tests, TVM_GETITEMRECT and
/// TVM_GETVISIBLECOUNT go by it.
#[test]
fn a_trees_rows_are_as_high_as_its_font() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let font = |face: &str, height: i32| {
        let lf = crate::win32::gdi::LogFont { height, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: face.as_bytes().to_vec() };
        ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf))
    };
    let (dejavu, smaller, raster) = (font("DejaVu Sans", -16), font("DejaVu Sans", -15), font("MS Sans Serif", -11));
    let Some(truetype) = crate::win32::ttfont::handle_font(&ctx.shared.borrow(), dejavu).filter(|f| f.face.win_family == "DejaVu Sans") else {
        eprintln!("skipping: DejaVu Sans is not in the fonts folder");
        return;
    };
    assert_eq!(truetype.text_metrics().height, 19);
    let hwnd = 0x300;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "SysTreeView32".into(), width: 200, height: 100, font: dejavu, ..Default::default() });
    let set_font = |font: u32, style: u32| {
        let mut shared = ctx.shared.borrow_mut();
        let window = shared.gui.window_mut(hwnd).unwrap();
        (window.font, window.style) = (font, style);
    };
    let height = |memory: &mut Sparse| treeview_proc(&ctx, memory, hwnd, 0x111C, 0, 0);
    assert_eq!(height(&mut memory), 22, "DejaVu Sans -16");
    assert_eq!(treeview_proc(&ctx, &mut memory, hwnd, 0x1110, 0, 0), 100 / 22, "TVM_GETVISIBLECOUNT");
    set_font(smaller, 0);
    let tm = crate::win32::ttfont::handle_font(&ctx.shared.borrow(), smaller).unwrap().text_metrics();
    let natural = tm.height + tm.external_leading + 3;
    assert_eq!(height(&mut memory) as i32, natural & !1, "rounded down to even");
    set_font(smaller, TVS_NONEVENHEIGHT);
    assert_eq!(height(&mut memory) as i32, natural, "TVS_NONEVENHEIGHT keeps it odd");
    set_font(raster, 0);
    assert_eq!(height(&mut memory), 16, "the bitmap face");
    // A state image list 20 high makes the rows 20.
    let list = 0x7777;
    ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().insert(list, crate::win32::commctrl::ImageList { width: 16, height: 20, ..Default::default() });
    treeview_proc(&ctx, &mut memory, hwnd, 0x1109, 2, list);
    assert_eq!(height(&mut memory), 20, "taller images");
    treeview_proc(&ctx, &mut memory, hwnd, 0x1109, 2, 0);
    set_font(dejavu, 0);
    // TVM_SETITEMHEIGHT: the old height back, an odd one rounded down.
    assert_eq!(treeview_proc(&ctx, &mut memory, hwnd, 0x111B, 31, 0), 22);
    assert_eq!(height(&mut memory), 30);
    // Rows of 30: the second item's rectangle starts at 30, and a hit
    // at y 35 finds it.
    memory.write_bytes(0x2_0000, b"One\0");
    let insert = 0x1_0000;
    for (offset, value) in [(0, TVI_ROOT), (4, TVI_LAST), (8, TVIF_TEXT), (8 + 16, 0x2_0000)] {
        memory.write_u32(insert + offset, value);
    }
    let _first = treeview_proc(&ctx, &mut memory, hwnd, 0x1100, 0, insert);
    let second = treeview_proc(&ctx, &mut memory, hwnd, 0x1100, 0, insert);
    let rect = 0x1_1000;
    memory.write_u32(rect, second);
    assert_eq!(treeview_proc(&ctx, &mut memory, hwnd, 0x1104, 0, rect), 1, "TVM_GETITEMRECT");
    assert_eq!((memory.read_u32(rect + 4).unwrap(), memory.read_u32(rect + 12).unwrap()), (30, 60));
    assert_eq!(hit_test(&ctx, &mut memory, hwnd, 30, 35).0, second);
    assert_eq!(treeview_proc(&ctx, &mut memory, hwnd, 0x1110, 0, 0), 100 / 30);
    // -1: the font's again.
    assert_eq!(treeview_proc(&ctx, &mut memory, hwnd, 0x111B, u32::MAX, 0), 30);
    assert_eq!(height(&mut memory), 22);
}

/// #1037 (Windows Server 2022 and 2025, `scripts/windows-oracle/
/// tree1037.c`, run 50547136013, kept as testdata/tree1037-windows.txt
/// and tree1037v6-windows.txt): when a tree takes its horizontal bar
/// away. A 150 x 60 tree (TVS_HASBUTTONS | TVS_HASLINES |
/// TVS_LINESATROOT) of "Item" ("Hidden" under it, collapsed),
/// "Second" ("Child" under it, expanded) and "Third": the second
/// label made wider than the tree, then "Two", then one of 25 more
/// steps, each in a tree of its own; a wide child collapsed away; a
/// wide item added and deleted. Compared at each step: the bars, the
/// client area, and whether SB_HORZ's range is still the wide label's
/// (the labels are not as wide in OTW's font as in Windows').
#[test]
fn a_trees_horizontal_bar_stays_for_the_widest_row_it_measured_as_on_windows() {
    let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect() };
    // A state line: (horizontal bar, vertical bar, client, SB_HORZ max
    // and pos when the horizontal bar is shown).
    let windows = |line: &str| -> (bool, bool, (i32, i32), Option<(i32, i32)>) {
        let (_, rest) = line.split_once(": ").unwrap();
        let h = rest.starts_with("WS_HSCROLL");
        let v = rest.contains("WS_VSCROLL");
        let n = numbers(rest.split_once("client ").unwrap().1);
        (h, v, (n[0], n[1]), h.then(|| (n[3], n[5])))
    };
    fn fresh(ctx: &ApiContext, v6: bool) -> Program<'_> {
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        let mut program = Program::new(ctx, 4);
        program.parented(false);
        {
            let gui = &mut ctx.shared.borrow_mut().gui;
            let tree = gui.window_mut(program.hwnd).unwrap();
            (tree.style, tree.visible, tree.width, tree.height) = (0x4000_0000 | TVS_HASBUTTONS | TVS_HASLINES | TVS_LINESATROOT, true, 150, 60);
            gui.window_mut(PARENT).unwrap().visible = true;
        }
        program.send(user::WM_SIZE, 0, 0);
        let item = program.insert(TVI_ROOT, TVI_LAST, "Item", 0);
        let hidden = program.insert(item, TVI_LAST, "Hidden", 0);
        let second = program.insert(TVI_ROOT, TVI_LAST, "Second", 0);
        let child = program.insert(second, TVI_LAST, "Child", 0);
        let third = program.insert(TVI_ROOT, TVI_LAST, "Third", 0);
        program.send(0x1102, 2, second);
        program.send(user::WM_PAINT, 0, 0);
        program.order = vec![item, hidden, second, child, third];
        program
    }
    const WIDE: &str = "Second, a label wider than the tree";
    let mut checked = 0;
    for (oracle, v6) in [(include_str!("../testdata/tree1037-windows.txt"), false), (include_str!("../testdata/tree1037v6-windows.txt"), true)] {
        let set_text = |program: &mut Program, index: usize, text: &str| {
            let (block, label) = (0x1_4000, 0x1_5000);
            program.write_bytes(block, &[0; 64]);
            program.write_bytes(label, &[text.as_bytes(), b"\0"].concat());
            let handle = program.order[index];
            let view = View::new(&*program, &TVITEM, block);
            view.set(program, 0, TVIF_TEXT);
            view.set(program, 1, handle);
            view.set(program, 4, label);
            assert_eq!(program.send(0x110D, 0, block), 1);
        };
        let ours = |program: &mut Program| -> (bool, bool, (i32, i32), Option<(i32, i32)>) {
            program.send(user::WM_PAINT, 0, 0);
            let shared = program.ctx.shared.borrow();
            let w = shared.gui.window(program.hwnd).unwrap();
            let h = w.style & user::WS_HSCROLL != 0;
            (h, w.style & user::WS_VSCROLL != 0, user::client_size(w), h.then(|| (w.scroll[0].1, w.scroll[0].2)))
        };
        let restyle = |program: &mut Program, new: u32| {
            let hwnd = program.hwnd;
            let old = program.ctx.shared.borrow().gui.window(hwnd).unwrap().style;
            program.ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().style = new;
            let _ = program.write_u32(0x5_0000, old);
            let _ = program.write_u32(0x5_0004, new);
            program.send(user::WM_STYLECHANGED, (-16i32) as u32, 0x5_0000);
        };
        let resize = |program: &mut Program, width: i32| {
            let hwnd = program.hwnd;
            program.ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().width = width;
            program.send(user::WM_SIZE, 0, 0);
        };
        // Each case: its name and the lines after it.
        let section: Vec<&str> = oracle.lines().skip_while(|l| *l != "1037 the tree's own font").skip(1).take_while(|l| !l.starts_with("1037 the parent")).collect();
        let starts: Vec<usize> = (0..section.len()).filter(|&i| !section[i].starts_with("    ")).collect();
        assert_eq!(starts.len(), 25, "v6 {v6}");
        for (n, &start) in starts.iter().enumerate() {
            let case = section[start].trim();
            let lines = &section[start + 1..starts.get(n + 1).copied().unwrap_or(section.len())];
            let ctx = ApiContext::default();
            let mut program = fresh(&ctx, v6);
            let mut compare = |program: &mut Program, line: &str, wide_max: Option<i32>, our_wide: Option<i32>| {
                let (want, got) = (windows(line), ours(program));
                // The range: the wide label's (as it was) or not.
                let kept = |range: Option<(i32, i32)>, wide: Option<i32>| range.map(|(max, pos)| (Some(max) == wide, pos));
                assert_eq!((got.0, got.1, got.2, kept(got.3, our_wide)), (want.0, want.1, want.2, kept(want.3, wide_max)), "v6 {v6}, {case}: {line}");
                checked += 1;
                got.3.map(|r| r.0)
            };
            compare(&mut program, lines[0], None, None);
            set_text(&mut program, 2, WIDE);
            let wide_max = windows(lines[1]).3.map(|r| r.0);
            // (Version 5 shows no bar for it yet: its range is the
            // one WM_SIZE shows later.)
            let our_wide = {
                let got = ours(&mut program);
                assert_eq!((got.0, got.2), (windows(lines[1]).0, windows(lines[1]).2), "v6 {v6}, {case}: wide");
                with_tree(&ctx, program.hwnd, |tree| tree.widest - 1)
            };
            let wide_max = wide_max.or_else(|| lines.iter().find_map(|l| windows(l).3.map(|r| r.0)));
            set_text(&mut program, 2, "Two");
            compare(&mut program, lines[2], wide_max, Some(our_wide));
            let mut next = 3;
            let hwnd = program.hwnd;
            match n {
                0 => {}
                1 => set_text(&mut program, 0, "First"),
                // (The same size: no WM_SIZE, nothing for the tree.)
                2 => {}
                3 => {
                    resize(&mut program, 300);
                    compare(&mut program, lines[3], wide_max, Some(our_wide));
                    next = 4;
                    resize(&mut program, 150);
                }
                4 => {
                    program.send(0x111B, 20, 0);
                }
                5 | 6 => {
                    let font = program.ctx.shared.borrow().gui.window(hwnd).unwrap().font;
                    program.send(user::WM_SETFONT, font, 1);
                }
                7 => {
                    program.send(0x1107, 25, 0);
                }
                8 => {
                    program.send(0x1102, 1, program.order[2]);
                    compare(&mut program, lines[3], wide_max, Some(our_wide));
                    next = 4;
                    program.send(0x1102, 2, program.order[2]);
                }
                9 => {
                    program.send(0x1102, 2, program.order[0]);
                }
                10 => {
                    program.insert(TVI_ROOT, TVI_LAST, "Fourth", 0);
                }
                11 => {
                    program.send(0x1101, 0, program.order[4]);
                }
                12 => {
                    program.send(0x1101, 0, program.order[2]);
                }
                13 => {
                    program.send(0x1113, 0, TVI_ROOT);
                }
                14 => {
                    program.send(0x1114, 0, program.order[4]);
                }
                15 => {
                    let list = 0x00A1_1037;
                    ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().insert(list, crate::win32::commctrl::ImageList { width: 16, height: 16, ..Default::default() });
                    program.send(0x1109, 0, list);
                }
                16 => {
                    invalidate(&ctx, hwnd);
                }
                17 => {
                    program.send(0x110B, 9, program.order[4]);
                }
                18 => {
                    program.send(0x0115, 1, 0);
                }
                19 => {
                    program.send(0x0114, 1, 0);
                }
                20 => {
                    set_text(&mut program, 2, WIDE);
                    let got = ours(&mut program);
                    assert_eq!((got.0, got.2), (windows(lines[3]).0, windows(lines[3]).2), "v6 {v6}, {case}: wide again");
                    next = 4;
                    set_text(&mut program, 2, "Two");
                }
                21 => {
                    program.send(0x111B, u32::MAX, 0);
                }
                22 => {
                    let style = program.ctx.shared.borrow().gui.window(hwnd).unwrap().style;
                    restyle(&mut program, style | TVS_NOHSCROLL);
                    compare(&mut program, lines[3], wide_max, Some(our_wide));
                    next = 4;
                    restyle(&mut program, style);
                }
                23 => {
                    program.send(0x1101, 0, program.order[3]);
                }
                24 => {
                    let indent = program.send(0x1106, 0, 0);
                    program.send(0x1107, indent, 0);
                }
                _ => unreachable!(),
            }
            compare(&mut program, lines[next], wide_max, Some(our_wide));
        }
        // A wide child, its parent collapsed, expanded, the child short,
        // collapsed again; a wide item added and deleted.
        let rest: Vec<&str> = oracle.lines().skip_while(|l| *l != "1037 the child's label wide").collect();
        let ctx = ApiContext::default();
        let mut program = fresh(&ctx, v6);
        let second = program.order[2];
        set_text(&mut program, 3, WIDE);
        let got = ours(&mut program);
        assert_eq!((got.0, got.2), (windows(rest[1]).0, windows(rest[1]).2), "v6 {v6}: wide child");
        for (line, step) in [(rest[2], 1), (rest[3], 2), (rest[4], 0), (rest[5], 1)] {
            match step {
                0 => set_text(&mut program, 3, "C"),
                how => {
                    program.send(0x1102, how, second);
                }
            }
            let (want, got) = (windows(line), ours(&mut program));
            assert_eq!((got.0, got.1, got.2), (want.0, want.1, want.2), "v6 {v6}: {line}");
            checked += 1;
        }
        let ctx = ApiContext::default();
        let mut program = fresh(&ctx, v6);
        let wide = program.insert(TVI_ROOT, TVI_LAST, WIDE, 0);
        for (line, delete) in [(rest[7], false), (rest[8], true)] {
            if delete {
                program.send(0x1101, 0, wide);
            }
            let (want, got) = (windows(line), ours(&mut program));
            assert_eq!((got.0, got.1, got.2), (want.0, want.1, want.2), "v6 {v6}: {line}");
            checked += 1;
        }
    }
    assert!(checked >= 2 * (25 * 3 + 6), "{checked}");
}

/// #881 (windows-oracle run 50393678413): a tree view 150 x 100 with
/// WS_EX_CLIENTEDGE fits 5 rows of 18 on Windows: 5 items leave the
/// style 50000007 and the client 146 x 96, 6 make it 50200007 and 129
/// x 96 with SB_VERT 0..5 page 5 (the position the first row shown);
/// TVS_NOSCROLL never has a bar, and WS_VSCROLL | WS_HSCROLL the tree
/// was made with go while nothing needs them.
#[test]
fn a_trees_scroll_bar_is_its_windows_own_and_no_bar_is_kept_unneeded() {
    const ORACLE: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/frame883-windows.txt");
    for line in [
        "  5 items: style 50000007, client 146 x 96 at 2,2;",
        "  6 items: style 50200007, client 129 x 96 at 2,2; SB_HORZ 1: 0..100 page 0 pos 0, bar 0 x 0 thumb 0..0 state 8000; SB_VERT 1: 0..5 page 5 pos 0, bar 17 x 96 thumb 17..69 state 0\n",
        "  after SB_LINEDOWN: style 50200007, client 129 x 96 at 2,2; SB_HORZ 1: 0..100 page 0 pos 0, bar 0 x 0 thumb 0..0 state 8000; SB_VERT 1: 0..29 page 5 pos 1,",
        "  after SB_THUMBTRACK 10: style 50200007, client 129 x 96 at 2,2; SB_HORZ 1: 0..100 page 0 pos 0, bar 0 x 0 thumb 0..0 state 8000; SB_VERT 1: 0..29 page 5 pos 10,",
        "  after SB_BOTTOM: style 50200007, client 129 x 96 at 2,2; SB_HORZ 1: 0..100 page 0 pos 0, bar 0 x 0 thumb 0..0 state 8000; SB_VERT 1: 0..29 page 5 pos 25,",
        "  TVS_NOSCROLL, 30 items: style 50002000, client 146 x 96 at 2,2;",
        "  made with WS_VSCROLL | WS_HSCROLL, 2 items: style 50000000, client 146 x 96 at 2,2;",
    ] {
        assert!(ORACLE.contains(line), "{line}");
    }
    let tree_of = |ctx: &ApiContext, style: u32| {
        let window = ctx.shared.borrow_mut().gui.window_mut(0x300).map(|w| {
            (w.width, w.height, w.style, w.ex_style) = (150, 100, style, user::WS_EX_CLIENTEDGE);
        });
        assert!(window.is_some());
    };
    let state = |ctx: &ApiContext| {
        let shared = ctx.shared.borrow();
        let w = shared.gui.window(0x300).unwrap();
        (w.style & (user::WS_VSCROLL | user::WS_HSCROLL), w.scroll[1])
    };
    let ctx = ApiContext::default();
    let mut program = Program::new(&ctx, 4);
    tree_of(&ctx, 0);
    let fit = 96 / program.send(0x111C, 0, 0) as i32;
    for _ in 0..fit {
        program.insert(TVI_ROOT, TVI_LAST, "node", 0);
    }
    assert_eq!((state(&ctx).0, client_size(&ctx, 0x300)), (0, (146, 96)));
    program.insert(TVI_ROOT, TVI_LAST, "node", 0);
    assert_eq!((state(&ctx), client_size(&ctx, 0x300)), ((user::WS_VSCROLL, (0, fit, 0, fit as u32)), (129, 96)));
    for _ in fit + 1..30 {
        program.insert(TVI_ROOT, TVI_LAST, "node", 0);
    }
    program.send(0x0115, 1, 0);
    assert_eq!(state(&ctx).1, (0, 29, 1, fit as u32), "SB_LINEDOWN");
    program.send(0x0115, 5 | 10 << 16, 0);
    assert_eq!(state(&ctx).1, (0, 29, 10, fit as u32), "SB_THUMBTRACK 10");
    program.send(0x0115, 7, 0);
    assert_eq!(state(&ctx).1, (0, 29, 30 - fit, fit as u32), "SB_BOTTOM");
    // TVS_NOSCROLL.
    let ctx = ApiContext::default();
    let mut program = Program::new(&ctx, 4);
    tree_of(&ctx, 0x2000);
    for _ in 0..30 {
        program.insert(TVI_ROOT, TVI_LAST, "node", 0);
    }
    assert_eq!((state(&ctx).0, client_size(&ctx, 0x300)), (0, (146, 96)));
    // Made with both bars, two items.
    let ctx = ApiContext::default();
    let mut program = Program::new(&ctx, 4);
    tree_of(&ctx, user::WS_VSCROLL | user::WS_HSCROLL);
    for _ in 0..2 {
        program.insert(TVI_ROOT, TVI_LAST, "node", 0);
    }
    assert_eq!((state(&ctx).0, client_size(&ctx, 0x300)), (0, (146, 96)));
}

/// #899 (Windows Server 2022 and 2025, windows-oracle run
/// 50468784227 of scripts/windows-oracle/wrap897.c): a tree view
/// with a row wider than its client area has its window's horizontal
/// scroll bar. 150 x 100 with WS_EX_CLIENTEDGE and 30 items, the
/// 21st's label ending at 288: the style is 50300000 with that row
/// far out of sight, the client 129 x 79 and SB_HORZ 0..287 page
/// 129. A line is 5 pixels and a page the client's width less 5; the
/// thumb goes where the message says (50, then 60); SB_RIGHT is 159,
/// the last page; scrolling down keeps the place across;
/// TVM_ENSUREVISIBLE of the wide row brings its label's start back
/// into the client area; the tree keeps its own place, whatever a
/// program's SetScrollInfo said (40, then SB_LINERIGHT: 5); wide
/// enough for the row, the bar goes and the tree is back at its
/// left. TVS_NOHSCROLL: no bar (WS_HSCROLL it was made with goes)
/// and no scrolling sideways; TVS_NOSCROLL: neither bar.
#[test]
fn a_tree_with_a_row_wider_than_it_scrolls_under_its_windows_own_horizontal_bar() {
    const ORACLE: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/wrap897-windows.txt");
    for line in [
        "  as made: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..287 page 129 pos 0; SB_VERT 1: 0..29 page 4 pos 0\n",
        "  as made: count 30, visible count 4, first visible is row 0, the root (1) at 0 0 129 18 (its text 0..31), row 20's text (1) at 0 360 288 378\n",
        "   WM_HSCROLL code 1, the message's position 0; the bar's pos 0, track pos 0; after it pos 5, track pos 5\n",
        "   WM_HSCROLL code 3, the message's position 0; the bar's pos 5, track pos 5; after it pos 129, track pos 129\n",
        "   WM_HSCROLL code 5, the message's position 50; the bar's pos 129, track pos 129; after it pos 50, track pos 50\n",
        "   WM_HSCROLL code 4, the message's position 60; the bar's pos 50, track pos 50; after it pos 60, track pos 60\n",
        "  after SB_THUMBPOSITION 60: count 30, visible count 4, first visible is row 18, the root (1) at 0 -324 129 -306 (its text -60..-29), row 20's text (1) at -60 36 228 54\n",
        "   WM_HSCROLL code 7, the message's position 0; the bar's pos 60, track pos 60; after it pos 159, track pos 159\n",
        "   WM_HSCROLL code 1, the message's position 0; the bar's pos 159, track pos 159; after it pos 159, track pos 159\n",
        "   WM_HSCROLL code 0, the message's position 0; the bar's pos 159, track pos 159; after it pos 154, track pos 154\n",
        "   WM_HSCROLL code 2, the message's position 0; the bar's pos 154, track pos 154; after it pos 30, track pos 30\n",
        "  scrolled up to row 0 (the wide item out of sight), the horizontal position kept?: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..287 page 129 pos 30; SB_VERT 1: 0..29 page 4 pos 0\n",
        "  scrolled right, then TVM_ENSUREVISIBLE of the wide item: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..287 page 129 pos 0; SB_VERT 1: 0..29 page 4 pos 17\n",
        "  after SetScrollInfo(SB_HORZ, pos 40) by the program: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..287 page 129 pos 40;",
        "  then SB_LINERIGHT: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..287 page 129 pos 5;",
        "  400 x 100: style 50200000, client 379 x 96 at 2,2; SB_HORZ 1: 0..0 page 1 pos 0; SB_VERT 1: 0..29 page 5 pos 0\n",
        "  150 x 100 again: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..287 page 129 pos 0; SB_VERT 1: 0..29 page 4 pos 0\n",
        " TVS_NOHSCROLL, 3 wide items and 3 \"node\":\n  as made: style 50208000, client 129 x 96 at 2,2;",
        " TVS_NOHSCROLL, made with WS_HSCROLL, 3 wide items and 3 \"node\":\n  as made: style 50208000, client 129 x 96 at 2,2;",
        " TVS_NOSCROLL, 3 wide items and 3 \"node\":\n  as made: style 50002000, client 146 x 96 at 2,2;",
        "  as made: style 50300007, client 129 x 79 at 2,2; SB_HORZ 1: 0..306 page 129 pos 0; SB_VERT 1: 0..5 page 4 pos 0\n",
        "  as made: count 6, visible count 4, first visible is row 0, the root (1) at 0 0 129 18 (its text 19..307), row 3's text (1) at 19 54 50 72\n",
    ] {
        assert!(ORACLE.contains(line), "{line}");
    }
    const WIDE: &str = "a label a good deal wider than the tree view that it is in, to scroll to and fro";
    // A tree 150 wide and `height` high with WS_EX_CLIENTEDGE.
    let sized = |ctx: &ApiContext, program: &mut Program, style: Option<u32>, (width, height): (i32, i32)| {
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(0x300) {
            (w.width, w.height, w.ex_style) = (width, height, user::WS_EX_CLIENTEDGE);
            if let Some(style) = style {
                w.style = style;
            }
        }
        program.send(0x0005, 0, 0);
    };
    let bars = |ctx: &ApiContext| ctx.shared.borrow().gui.window(0x300).unwrap().style & (user::WS_VSCROLL | user::WS_HSCROLL);
    let bar = |ctx: &ApiContext, index: usize| ctx.shared.borrow().gui.window(0x300).unwrap().scroll[index];
    let label = |program: &mut Program, item: u32| {
        let rect = 0x1_6000;
        program.write_ptr(rect, u64::from(item));
        assert_eq!(program.send(0x1104, 1, rect), 1);
        crate::win32::gdi::read_rect(program, rect).unwrap()
    };
    let ctx = ApiContext::default();
    let mut program = Program::new(&ctx, 4);
    sized(&ctx, &mut program, Some(0), (150, 100));
    let row = program.send(0x111C, 0, 0) as i32;
    let mut items = Vec::new();
    for index in 0..30 {
        items.push(program.insert(TVI_ROOT, TVI_LAST, if index == 20 { WIDE } else { "node" }, 0));
        // (Nothing wider than the tree yet: no horizontal bar.)
        if index == 19 {
            assert_eq!((bars(&ctx), client_size(&ctx, 0x300)), (user::WS_VSCROLL, (129, 96)));
        }
    }
    let (root, wide) = (items[0], items[20]);
    // The wide row, 20 rows down and out of sight, brings the bar,
    // which takes a row's room.
    let fit = 79 / row;
    let start = label(&mut program, root).left;
    let end = label(&mut program, wide).right;
    assert!(end > 300 && fit < 20, "{end}, {fit}");
    assert_eq!((bars(&ctx), client_size(&ctx, 0x300)), (user::WS_VSCROLL | user::WS_HSCROLL, (129, 79)));
    assert_eq!((bar(&ctx, 0), bar(&ctx, 1)), ((0, end - 1, 0, 129), (0, 29, 0, fit as u32)));
    let across = |ctx: &ApiContext, program: &mut Program| {
        let (root, wide) = (label(program, root), label(program, wide));
        assert_eq!((start - root.left, end - wide.right), (bar(ctx, 0).2, bar(ctx, 0).2), "the rows are as far left as the bar says");
        bar(ctx, 0).2
    };
    program.send(0x0114, 1, 0);
    assert_eq!(across(&ctx, &mut program), 5, "SB_LINERIGHT");
    program.send(0x0114, 3, 0);
    assert_eq!(across(&ctx, &mut program), 129, "SB_PAGERIGHT: the client's width less a line");
    program.send(0x0114, 5 | 50 << 16, 0);
    assert_eq!(across(&ctx, &mut program), 50, "SB_THUMBTRACK 50");
    program.send(0x0114, 4 | 60 << 16, 0);
    assert_eq!(across(&ctx, &mut program), 60, "SB_THUMBPOSITION 60");
    program.send(0x0114, 7, 0);
    assert_eq!(across(&ctx, &mut program), end - 129, "SB_RIGHT: the last page");
    assert_eq!(label(&mut program, wide).right, 129, "the widest row ends at the client's edge");
    program.send(0x0114, 1, 0);
    assert_eq!(across(&ctx, &mut program), end - 129, "at the end");
    program.send(0x0114, 0, 0);
    assert_eq!(across(&ctx, &mut program), end - 129 - 5, "SB_LINELEFT");
    program.send(0x0114, 2, 0);
    assert_eq!(across(&ctx, &mut program), end - 129 - 5 - 124, "SB_PAGELEFT");
    // Down and up: the place across stays.
    let kept = across(&ctx, &mut program);
    program.send(0x0115, 7, 0);
    program.send(0x0115, 6, 0);
    assert_eq!((across(&ctx, &mut program), bar(&ctx, 1).2), (kept, 0));
    // The hit test goes by the rows where they are.
    program.send(0x0114, 6, 0);
    let hit = |program: &mut Program, x: i32, y: i32| {
        let info = 0x1_7000;
        program.write_u32(info, x as u32).unwrap();
        program.write_u32(info + 4, y as u32).unwrap();
        (program.send(0x1111, 0, info), program.read_u32(info + 8).unwrap())
    };
    assert_eq!(hit(&mut program, start + 5, row / 2), (root, 0x4), "TVHT_ONITEMLABEL");
    program.send(0x0114, 5 | 100 << 16, 0);
    assert_eq!(hit(&mut program, start + 5, row / 2), (root, 0x20), "TVHT_ONITEMRIGHT: the root's label is 100 to the left");
    // TVM_ENSUREVISIBLE of the wide row: its label's start is back in
    // the client area.
    program.send(0x0114, 7, 0);
    program.send(0x1114, 0, wide);
    assert_eq!((label(&mut program, wide).left, across(&ctx, &mut program)), (0, start));
    assert_eq!(bar(&ctx, 1).2, 21 - fit, "and the row is the last in sight");
    // The tree's place is its own: a program's SetScrollInfo does
    // not move it, and the next line starts from the tree's.
    program.send(0x0114, 6, 0);
    ctx.shared.borrow_mut().gui.window_mut(0x300).unwrap().scroll[0].2 = 40;
    program.send(0x0114, 1, 0);
    assert_eq!(across(&ctx, &mut program), 5);
    // Wide enough: no bar, back at the left. Narrow again: the bar.
    sized(&ctx, &mut program, None, (end + 30, 100));
    assert_eq!((bars(&ctx), client_size(&ctx, 0x300), bar(&ctx, 0).2), (user::WS_VSCROLL, (end + 30 - 4 - 17, 96), 0));
    assert_eq!(label(&mut program, root).left, start);
    sized(&ctx, &mut program, None, (150, 100));
    assert_eq!((bars(&ctx), bar(&ctx, 0)), (user::WS_VSCROLL | user::WS_HSCROLL, (0, end - 1, 0, 129)));
    // Without the wide row: no bar.
    program.send(0x0114, 1, 0);
    program.send(0x1101, 0, wide);
    assert_eq!((bars(&ctx), client_size(&ctx, 0x300), bar(&ctx, 0).2), (user::WS_VSCROLL, (129, 96), 0));
    assert_eq!(label(&mut program, root).left, start);
    // A wide row inside a collapsed item is no row: the bar comes
    // when the item is expanded, and goes when it is collapsed.
    let child = program.insert(root, TVI_LAST, WIDE, 0);
    assert_eq!(bars(&ctx), user::WS_VSCROLL);
    program.send(0x1102, 2, root);
    assert_eq!((bars(&ctx), bar(&ctx, 0).1), (user::WS_VSCROLL | user::WS_HSCROLL, label(&mut program, child).right - 1));
    program.send(0x1102, 1, root);
    assert_eq!(bars(&ctx), user::WS_VSCROLL);
    // TVS_NOHSCROLL (also made with WS_HSCROLL): no horizontal bar,
    // and WM_HSCROLL moves nothing. TVS_NOSCROLL: no bar at all.
    for (style, left) in [(0x8000, user::WS_VSCROLL), (0x8000 | user::WS_HSCROLL, user::WS_VSCROLL), (0x2000, 0)] {
        let ctx = ApiContext::default();
        let mut program = Program::new(&ctx, 4);
        sized(&ctx, &mut program, Some(style), (150, 100));
        let first = program.insert(TVI_ROOT, TVI_LAST, WIDE, 0);
        for _ in 1..30 {
            program.insert(TVI_ROOT, TVI_LAST, "node", 0);
        }
        assert_eq!((bars(&ctx), client_size(&ctx, 0x300)), (left, (if left == 0 { 146 } else { 129 }, 96)), "style {style:#x}");
        let before = label(&mut program, first);
        program.send(0x0114, 1, 0);
        program.send(0x0114, 5 | 50 << 16, 0);
        assert_eq!((label(&mut program, first), bar(&ctx, 0).2), (before, 0), "style {style:#x}");
    }
    // With lines at the root the rows start an indent further right,
    // and the bar counts to their end all the same.
    let ctx = ApiContext::default();
    let mut program = Program::new(&ctx, 4);
    sized(&ctx, &mut program, Some(0x7), (150, 100));
    let first = program.insert(TVI_ROOT, TVI_LAST, WIDE, 0);
    let rect = label(&mut program, first);
    assert_eq!((rect.left - start, rect.right - end), (19, 19), "an indent of 19");
    assert_eq!((bars(&ctx), bar(&ctx, 0)), (user::WS_HSCROLL, (0, rect.right - 1, 0, 146)));
}

/// #759, as Wine's TREEVIEW_UpdateScrollBars: the vertical scroll bar
/// comes and goes as soon as the rows outgrow the window or fit it
/// again (an insert, an expand, a collapse, a delete, WM_SIZE), so the
/// client area (GetClientRect) leaves it out before any paint.
#[test]
fn the_scroll_bar_follows_the_rows_at_once() {
    let ctx = ApiContext::default();
    let mut program = Program::new(&ctx, 4);
    let hwnd = program.hwnd;
    let width = || client_size(&ctx, hwnd).0;
    let barred = || ctx.shared.borrow().gui.window(hwnd).unwrap().style & user::WS_VSCROLL != 0;
    let row = program.send(0x111C, 0, 0) as i32;
    let fit = 300 / row;
    let parent = program.insert(TVI_ROOT, TVI_LAST, "parent", 0);
    for i in 1..fit {
        program.insert(TVI_ROOT, TVI_LAST, &format!("item {i}"), 0);
    }
    assert_eq!((width(), barred()), (200, false), "{fit} rows fit");
    // Children of a collapsed item add no rows.
    let child = program.insert(parent, TVI_LAST, "child", 0);
    assert_eq!(width(), 200, "a hidden child");
    program.send(0x1102, 2, parent);
    assert_eq!((width(), barred()), (200 - user::SCROLL_SIZE, true), "expanded: one row too many");
    program.send(0x1102, 1, parent);
    assert_eq!(width(), 200, "collapsed");
    let last = program.insert(TVI_ROOT, TVI_LAST, "one more", 0);
    assert_eq!(width(), 200 - user::SCROLL_SIZE, "inserted");
    assert_eq!(ctx.shared.borrow().gui.window(hwnd).unwrap().scroll[1], (0, fit, 0, fit as u32), "range, position, page");
    program.send(0x1101, 0, last);
    assert_eq!(width(), 200, "deleted");
    program.send(0x1102, 2, parent);
    assert_eq!(width(), 200 - user::SCROLL_SIZE);
    // A taller window: the rows fit again.
    ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().height = 300 + row;
    program.send(user::WM_SIZE, 0, 0);
    assert_eq!(width(), 200, "resized");
    program.send(0x1101, 0, child);
    program.send(0x1101, 0, TVI_ROOT);
    assert_eq!(width(), 200, "emptied");
}

/// #918: where a row's parts lie and what TVM_HITTEST says along it:
/// every tree tabs917 made on Windows (Server 2022 and 2025,
/// comctl32 version 5, run 50482346371): eleven sets of styles,
/// TVS_CHECKBOXES (its check box 16 wide with no state image list
/// set, #970), image and state image lists of several
/// sizes, TVM_SETINDENT. "Root" (25 wide there) and under it "Leaf"
/// (22 wide): each row's label rectangle's left and right
/// (TVM_GETITEMRECT) and where the hit test's flags change. The
/// indent follows the images' width (19, 27 for 24, 35 for 32).
#[test]
fn a_rows_parts_lie_and_hit_test_as_on_windows() {
    const ORACLE: &str = include_str!("../testdata/tabs917-windows.txt");
    let start = ORACLE.find("  a tree view 300 x 80").unwrap();
    let end = start + ORACLE[start..].find("  a toolbar 300 x 60").unwrap();
    let mut lines = ORACLE[start..end].lines().skip(1);
    let mut trees = 0;
    while let Some(head) = lines.next() {
        let (name, rest) = head.trim_start().rsplit_once(": indent ").unwrap();
        let indent: u32 = rest.split(',').next().unwrap().parse().unwrap();
        let rows = [lines.next().unwrap(), lines.next().unwrap()];
        let style = [("TVS_HASBUTTONS", TVS_HASBUTTONS), ("TVS_CHECKBOXES", TVS_CHECKBOXES), ("TVS_HASLINES", TVS_HASLINES), ("TVS_LINESATROOT", TVS_LINESATROOT), ("TVS_FULLROWSELECT", 0x1000)].iter().filter(|(n, _)| name.contains(n)).fold(0, |all, (_, bit)| all | bit);
        let number = |after: &str| name.split_once(after).map_or(0, |(_, r)| r.split(|c: char| !c.is_ascii_digit()).next().unwrap().parse::<i32>().unwrap());
        let (images, state_images, set_indent) = (number(", images "), number("state images "), number("TVM_SETINDENT "));

        let ctx = ApiContext::default();
        let mut program = Program::new(&ctx, 4);
        {
            let mut shared = ctx.shared.borrow_mut();
            let window = shared.gui.window_mut(program.hwnd).unwrap();
            (window.style, window.width, window.height) = (style, 296, 76);
            for (handle, side) in [(0x00A1_0001, images), (0x00A1_0002, state_images)] {
                shared.ext.get_mut::<crate::win32::commctrl::ImageLists>().insert(handle, crate::win32::commctrl::ImageList { width: side, height: side, ..Default::default() });
            }
        }
        if images != 0 {
            program.send(0x1109, 0, 0x00A1_0001);
        }
        if state_images != 0 {
            program.send(0x1109, 2, 0x00A1_0002);
        }
        if set_indent != 0 {
            program.send(0x1107, set_indent as u32, 0);
        }
        assert_eq!(program.send(0x1106, 0, 0), indent, "{name}: the indent");
        // Labels as wide as Windows' "Root" and "Leaf".
        let font = ListFont::of(&ctx, program.hwnd);
        let label = |width: usize| {
            let letters: Vec<(char, usize)> = ('a'..='z').map(|c| (c, font.width(&[c as u16]) as usize)).filter(|l| l.1 > 0).collect();
            let mut made: Vec<Option<String>> = vec![None; width + 1];
            made[0] = Some(String::new());
            for total in 1..=width {
                made[total] = letters.iter().filter(|l| l.1 <= total).find_map(|&(c, w)| made[total - w].clone().map(|text| format!("{text}{c}")));
            }
            let text = made[width].clone().expect("a label that wide");
            assert_eq!(font.width(&text.encode_utf16().collect::<Vec<u16>>()), width as i32);
            text
        };
        let root = program.insert(TVI_ROOT, TVI_LAST, &label(25), 0);
        let leaf = program.insert(root, TVI_LAST, &label(22), 0);
        program.send(0x1102, 2, root);
        for (row, (item, windows)) in [root, leaf].into_iter().zip(rows).enumerate() {
            // "row 0: text rectangle 19 0 48 18, row ...; TVM_HITTEST along x (flags): 0:10 19:4 49:20"
            let windows = windows.trim_start().strip_prefix(&format!("row {row}: text rectangle ")).unwrap();
            let rect: Vec<i32> = windows.split(',').next().unwrap().split(' ').map(|n| n.parse().unwrap()).collect();
            let hits = windows.split_once("TVM_HITTEST along x (flags): ").unwrap().1;
            program.write_ptr(0x3_0000, u64::from(item));
            assert_eq!(program.send(0x1104, 1, 0x3_0000), 1);
            let ours = crate::win32::gdi::read_rect(&mut program, 0x3_0000).unwrap();
            assert_eq!((ours.left, ours.right), (rect[0], rect[2]), "{name}, row {row}: the label");
            let mut found = Vec::new();
            let mut last = u32::MAX;
            for x in 0..296 {
                let _ = program.write_u32(0x3_0000, x);
                let _ = program.write_u32(0x3_0004, ((ours.top + ours.bottom) / 2) as u32);
                assert_eq!(program.send(0x1111, 0, 0x3_0000), item, "{name}, row {row}, x {x}");
                let flags = program.read_u32(0x3_0008).unwrap();
                if flags != last {
                    found.push(format!("{x}:{flags:x}"));
                    last = flags;
                }
            }
            assert_eq!(found.join(" "), hits, "{name}, row {row}");
        }
        trees += 1;
    }
    assert_eq!(trees, 11 + 12 + 2);
}

/// #1539: a notch of the wheel over a tree scrolls the rows
/// SPI_GETWHEELSCROLLLINES says (three), a page for WHEEL_PAGESCROLL,
/// none for 0, never more than a page; half notches add up.
#[test]
fn the_wheel_scrolls_a_tree_the_rows_the_setting_says() {
    let ctx = ApiContext::default();
    let mut program = Program::new(&ctx, 4);
    let hwnd = program.hwnd;
    let fit = 300 / program.send(0x111C, 0, 0) as i32;
    for i in 0..200 {
        program.insert(TVI_ROOT, TVI_LAST, &format!("item {i}"), 0);
    }
    let top = || ctx.shared.borrow().gui.window(hwnd).unwrap().scroll[1].2;
    let set = |value: Option<u32>| ctx.shared.borrow_mut().gui.ext.get_mut::<user::KeptParameters>().wheel_lines = value;
    let wheel = |program: &mut Program, delta: i16| program.send(0x020A, u32::from(delta as u16) << 16, 0);
    for (setting, down, up) in [(None, 3, 3), (Some(1), 1, 1), (Some(5), 5, 5), (Some(u32::MAX), fit, fit), (Some(1000), fit, fit), (Some(0), 0, 0)] {
        set(setting);
        program.send(user::WM_VSCROLL, 6, 0); // SB_TOP
        wheel(&mut program, -120);
        assert_eq!(top(), down, "{setting:?} a notch down");
        program.send(user::WM_VSCROLL, 6, 0);
        program.send(user::WM_VSCROLL, 3, 0); // a page down
        let at = top();
        wheel(&mut program, 120);
        assert_eq!(at - top(), up, "{setting:?} a notch up");
    }
    set(None);
    program.send(user::WM_VSCROLL, 6, 0);
    for expect in [0, 1, 1, 2] {
        wheel(&mut program, -20);
        assert_eq!(top(), expect);
    }
}
