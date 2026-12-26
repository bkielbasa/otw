//! Tests of what a tree paints: lines, colours, custom draw, the selection and the insertion mark.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::test_support::*;

/// #734, as Windows draws them (Wine's TREEVIEW_DrawItemLines, its
/// pixels checked against native): TVS_HASLINES joins the rows with
/// dotted lines, every other pixel, in COLOR_GRAYTEXT, at the middle
/// of each row rounded to a dot (row 0..16: y 10) from the label's
/// column (x 19 at the top) left to the button's middle (x 9); the
/// column of a parent whose sibling follows runs on through its
/// children's rows; the first item has no line above it, the last
/// none below. TVS_HASBUTTONS: a 9 x 9 box over them in the line
/// colour, white inside, a black minus (expanded) or plus.
#[test]
fn lines_join_the_rows_dotted_as_on_windows() {
    let ctx = ApiContext::default();
    let mut program = Program::new(&ctx, 4);
    lines_tree(&mut program);
    let style = TVS_HASLINES | TVS_HASBUTTONS | TVS_LINESATROOT;
    let s = drawn(&program, style, false);
    let (line, white, black) = (sys_color(17), 0xFFFFFF, 0x000000);
    // A's column from A1's row down to B's: dots on even rows.
    for y in 16..58 {
        assert_eq!(at(&s, 9, y), if y % 2 == 0 { line } else { white }, "x 9, y {y}");
    }
    // B's line in: from x 9 to short of 19, on odd x, at y 58 (#2305:
    // tv2305's "check boxes", a column 28..38, dots at 28 to 36 and none
    // at 38); nothing below.
    for x in 8..22 {
        assert_eq!(at(&s, x, 58), if (9..19).contains(&x) && x % 2 == 1 { line } else { white }, "B's row, x {x}");
    }
    assert_eq!((at(&s, 9, 60), at(&s, 9, 62)), (white, white), "B is the last");
    // A1's: its own column (x 28) from its row's top down to A2's.
    for y in 16..=32 {
        assert_eq!(at(&s, 28, y), if y % 2 == 0 { line } else { white }, "x 28, y {y}");
    }
    for x in 28..=38 {
        assert_eq!(at(&s, x, 26), if x % 2 == 0 && x < 38 { line } else { white }, "A1's row, x {x}");
    }
    // A's button over its lines: 9 x 9 at (5, 6), a minus; nothing
    // above it (the first item).
    for i in 0..9 {
        for (x, y) in [(5 + i, 6), (5 + i, 14), (5, 6 + i), (13, 6 + i)] {
            assert_eq!(at(&s, x, y), line, "A's box at {x}, {y}");
        }
    }
    assert_eq!((at(&s, 7, 10), at(&s, 11, 10), at(&s, 6, 10), at(&s, 9, 8)), (black, black, white, white), "a minus");
    assert_eq!((at(&s, 9, 4), at(&s, 9, 2)), (white, white), "nothing above the first item");
    // A2's: a plus at (24, 38), its sign's middle at (28, 42).
    assert_eq!((at(&s, 24, 38), at(&s, 32, 46), at(&s, 28, 40), at(&s, 28, 44), at(&s, 26, 42)), (line, line, black, black, black), "a plus");
    // A2's child is not shown (collapsed): no row 5.
    assert_eq!(at(&s, 9, 66), white);
}

/// #734: TVM_SETLINECOLOR colours the lines and the boxes and returns
/// the old colour (CLR_DEFAULT at first, again after CLR_DEFAULT);
/// TVM_SETINDENT moves each column (indent 30: A1's at x 45); without
/// TVS_LINESATROOT the top items have neither lines nor buttons (A1's
/// column is then x 9), without TVS_HASLINES only the buttons, at the
/// rows' middles (row 0..16: y 8).
#[test]
fn the_line_colour_the_indent_and_the_styles_shape_the_lines() {
    let ctx = ApiContext::default();
    let mut program = Program::new(&ctx, 4);
    lines_tree(&mut program);
    let all = TVS_HASLINES | TVS_HASBUTTONS | TVS_LINESATROOT;
    assert_eq!(program.send(0x1129, 0, 0), CLR_DEFAULT);
    assert_eq!(program.send(0x1128, 0, 0x0000FF), CLR_DEFAULT, "TVM_SETLINECOLOR: red");
    assert_eq!(program.send(0x1129, 0, 0), 0x0000FF);
    let s = drawn(&program, all, false);
    assert_eq!((at(&s, 9, 16), at(&s, 5, 6)), (0xFF0000, 0xFF0000), "red lines and boxes");
    assert_eq!(program.send(0x1128, 0, CLR_DEFAULT), 0x0000FF);
    assert_eq!(program.send(0x1129, 0, 0), CLR_DEFAULT);
    program.send(0x1107, 30, 0);
    let s = drawn(&program, all, false);
    assert_eq!((at(&s, 15, 16), at(&s, 45, 16), at(&s, 9, 16)), (sys_color(17), sys_color(17), 0xFFFFFF), "indent 30");
    let s = drawn(&program, TVS_HASLINES | TVS_HASBUTTONS, false);
    program.send(0x1107, 19, 0);
    let s19 = drawn(&program, TVS_HASLINES | TVS_HASBUTTONS, false);
    assert_eq!(at(&s19, 9, 16), sys_color(17), "A1's column at the left");
    assert_eq!((at(&s19, 5, 6), at(&s19, 9, 10)), (0xFFFFFF, 0xFFFFFF), "no box, no line for A");
    assert_eq!(at(&s, 15, 16), sys_color(17), "indent 30 without TVS_LINESATROOT");
    let s = drawn(&program, TVS_HASBUTTONS | TVS_LINESATROOT, false);
    assert_eq!((at(&s, 9, 16), at(&s, 9, 20)), (0xFFFFFF, 0xFFFFFF), "no lines");
    // (Where it is with lines, #2305: tv2305's "buttons without lines".)
    assert_eq!((at(&s, 5, 6), at(&s, 13, 14), at(&s, 7, 10)), (sys_color(17), sys_color(17), 0x000000), "A's box at the row's middle");
}

/// #746: TVM_SETBKCOLOR and TVM_SETTEXTCOLOR keep their colours,
/// TVM_GETBKCOLOR and TVM_GETTEXTCOLOR return them (-1 while the
/// system's), each SET the old one, -1 back to the system's; so does
/// TVM_SETINSERTMARKCOLOR (black until set).
#[test]
fn the_colour_messages_keep_and_return_the_colours() {
    let ctx = ApiContext::default();
    let mut program = Program::new(&ctx, 4);
    for (set, get) in [(0x111D, 0x111F), (0x111E, 0x1120)] {
        assert_eq!(program.send(get, 0, 0), CLR_NONE, "{set:x}: the system's at first");
        assert_eq!(program.send(set, 0, 0x0040_2010), CLR_NONE, "{set:x}");
        assert_eq!(program.send(get, 0, 0), 0x0040_2010, "{set:x}");
        assert_eq!(program.send(set, 0, 0x00FF_FFFF), 0x0040_2010, "{set:x}: the old one");
        assert_eq!(program.send(set, 0, CLR_NONE), 0x00FF_FFFF, "{set:x}");
        assert_eq!(program.send(get, 0, 0), CLR_NONE, "{set:x}: the system's again");
    }
    assert_eq!(program.send(0x1126, 0, 0), 0, "TVM_GETINSERTMARKCOLOR: black");
    assert_eq!(program.send(0x1125, 0, 0x0000_00FF), 0);
    assert_eq!(program.send(0x1126, 0, 0), 0x0000_00FF);
    assert_eq!(program.send(0x1125, 0, CLR_NONE), 0x0000_00FF);
    assert_eq!(program.send(0x1126, 0, 0), 0);
}

/// #746, as Wine's treeview.c draws a coloured tree: TVM_SETBKCOLOR's
/// colour behind the rows and inside the buttons, TVM_SETTEXTCOLOR's
/// for the labels and the +/- signs, the dotted lines and the boxes'
/// edges in the line colour still; a selected item, focused, in the
/// system's COLOR_HIGHLIGHT and COLOR_HIGHLIGHTTEXT whatever the
/// tree's, else (TVS_SHOWSELALWAYS) on COLOR_BTNFACE in the tree's
/// text colour (#754); -1 brings the system's back.
#[test]
fn a_tree_paints_in_the_colours_it_was_given() {
    let ctx = ApiContext::default();
    let mut program = Program::new(&ctx, 4);
    program.parented(false);
    {
        let gui = &mut ctx.shared.borrow_mut().gui;
        let tree = gui.window_mut(program.hwnd).unwrap();
        (tree.style, tree.visible) = (0x4000_0000 | TVS_HASLINES | TVS_HASBUTTONS | TVS_LINESATROOT | TVS_SHOWSELALWAYS, true);
        gui.window_mut(PARENT).unwrap().visible = true;
    }
    let (_, a1, _, _) = lines_tree(&mut program);
    let (back, text) = (0x102040, 0xFFFF00);
    program.send(0x111D, 0, crate::win32::gfx::rgb_to_colorref(back));
    program.send(0x111E, 0, crate::win32::gfx::rgb_to_colorref(text));
    let painted = |program: &mut Program| {
        program.send(user::WM_PAINT, 0, 0);
        ctx.shared.borrow().gdi.surfaces[&PARENT].clone()
    };
    let in_rect = |s: &crate::win32::gfx::Surface, (x0, y0, x1, y1): (i32, i32, i32, i32), color: u32| {
        (x0..x1).flat_map(|x| (y0..y1).map(move |y| (x, y))).filter(|&(x, y)| at(s, x, y) == color).count()
    };
    let s = painted(&mut program);
    assert_eq!((at(&s, 150, 200), at(&s, 199, 299)), (back, back), "behind the rows");
    assert!(in_rect(&s, (19, 0, 40, 16), text) > 5, "A's label in the text colour");
    assert_eq!(in_rect(&s, (19, 0, 40, 16), 0x000000), 0, "no black text");
    // A's box at (5, 6), a minus; A2's at (24, 38), a plus.
    assert_eq!((at(&s, 5, 6), at(&s, 6, 7), at(&s, 6, 10), at(&s, 7, 10), at(&s, 9, 8)), (sys_color(17), back, back, text, back), "A's button");
    assert_eq!((at(&s, 24, 38), at(&s, 28, 40), at(&s, 26, 42), at(&s, 25, 39)), (sys_color(17), text, text, back), "A2's button");
    assert_eq!((at(&s, 9, 16), at(&s, 9, 17)), (sys_color(17), back), "the dotted lines in the line colour");
    // A1 selected: unfocused, then focused.
    program.send(0x110B, 9, a1);
    let s = painted(&mut program);
    assert!(in_rect(&s, (38, 16, 50, 32), sys_color(15)) > 20, "unfocused: COLOR_BTNFACE");
    assert!(in_rect(&s, (38, 16, 50, 32), text) > 5, "in the tree's text colour");
    ctx.shared.borrow_mut().gui.focus_hwnd = program.hwnd;
    let s = painted(&mut program);
    assert!(in_rect(&s, (38, 16, 50, 32), sys_color(13)) > 20, "focused: COLOR_HIGHLIGHT");
    assert!(in_rect(&s, (38, 16, 50, 32), sys_color(14)) > 5, "COLOR_HIGHLIGHTTEXT");
    assert_eq!(in_rect(&s, (38, 16, 50, 32), text), 0, "not the tree's text colour");
    // Back to the system's.
    program.send(0x111D, 0, CLR_NONE);
    program.send(0x111E, 0, CLR_NONE);
    let s = painted(&mut program);
    assert_eq!((at(&s, 150, 200), at(&s, 6, 7), at(&s, 7, 10)), (sys_color(5), sys_color(5), sys_color(8)), "the system's again");
    assert!(in_rect(&s, (19, 0, 40, 16), sys_color(8)) > 5, "A's label in COLOR_WINDOWTEXT");
}

/// #734: in a themed program (comctl32 6) the buttons are the theme's
/// TVP_GLYPH, closed or opened, over the same dotted lines.
#[test]
fn a_themed_tree_wears_the_themes_glyphs() {
    use crate::win32::uxtheme::look;
    let ctx = ApiContext::default();
    let mut program = Program::new(&ctx, 4);
    lines_tree(&mut program);
    let s = drawn(&program, TVS_HASLINES | TVS_HASBUTTONS | TVS_LINESATROOT, true);
    for (state, (x, y)) in [(2, (5, 6)), (1, (24, 38))] {
        let mut glyph = crate::win32::gfx::Surface::new(9, 9, 32);
        let mut p = user::Painter { surface: &mut glyph, clip: crate::win32::gfx::Region::from_rect(Rect::new(0, 0, 9, 9)), ox: 0, oy: 0, mirror: None, zoom: Default::default() };
        p.fill(Rect::new(0, 0, 9, 9), 0xFFFFFF);
        crate::win32::uxtheme::draw::draw(&mut p, &look::look(look::Class::TreeView, 2, state).unwrap(), Rect::new(0, 0, 9, 9));
        for (i, j) in (0..9).flat_map(|i| (0..9).map(move |j| (i, j))) {
            assert_eq!(at(&s, x + i, y + j), at(&glyph, i, j), "state {state} at {i}, {j}");
        }
    }
    assert_eq!(at(&s, 9, 16), sys_color(17), "the lines");
}

/// #1007: NM_CUSTOMDRAW as `tips1003.c` saw comctl32 5 send it on
/// Windows (Server 2025, run 50510467198), its tree view's eleven
/// cases replayed: 150 x 60, rows 18 high, "Item" alone or with
/// "Second" and its child "Child" (lParams 100, 101, 102), the
/// answers, selection, focus and styles the probe gave. The whole
/// tree painted, then the second row alone (its update rectangle):
/// CDDS_PREPAINT with the part to paint; with CDRF_NOTIFYITEMDRAW a
/// CDDS_ITEMPREPAINT for each row that touches that part
/// (its rectangle the row's, CDIS_SELECTED | CDIS_FOCUS for a
/// selection shown in a focused tree, CDIS_SELECTED unfocused with
/// TVS_SHOWSELALWAYS, the label's colours, its depth);
/// CDRF_SKIPDEFAULT leaves the row (or at CDDS_PREPAINT everything)
/// out, CDRF_NOTIFYPOSTPAINT asks after; the colours the parent gives
/// are the label's. (The stages' other fields hold what Windows
/// left there, and are not compared.)
#[test]
fn a_tree_sends_nm_customdraw_as_windows() {
    use crate::win32::header::CDDS_ITEM;
    const TVS_FULLROWSELECT: u32 = 0x1000;
    let oracle = include_str!("../testdata/tips1003-windows.txt");
    let section: Vec<&str> = oracle.lines().skip_while(|l| !l.starts_with("tree custom draw")).skip(1).take_while(|l| !l.starts_with("hover")).collect();
    // A line as `custom_draw` writes it, Windows' colours as OTW's
    // system colours have them.
    let colour = |c: u32| match c {
        0xd4_7800 => gfx::rgb_to_colorref(sys_color(13)),
        0xf0_f0f0 => gfx::rgb_to_colorref(sys_color(15)),
        c => c,
    };
    let normal = |line: &str| -> String {
        let line = line.trim_start().strip_prefix("NM_CUSTOMDRAW ").unwrap();
        let (head, answer) = line.split_once(" -> ").unwrap();
        let words: Vec<&str> = head.split(' ').collect();
        let stage = u32::from_str_radix(words[1].trim_start_matches("0x"), 16).unwrap();
        let mut out = format!("stage {stage:#x} rc {} {} {} {}", words[3], words[4], words[5], words[6]);
        if stage & CDDS_ITEM != 0 {
            let hex = |w: &str| u32::from_str_radix(w.trim_start_matches("0x"), 16).unwrap();
            out += &format!(" item {} state {:#x} lParam {} text {:#x} back {:#x}", words[8], hex(words[13]), words[15], colour(hex(words[17])), colour(hex(words[19])));
            if stage == CDDS_ITEMPREPAINT {
                out += &format!(" level {}", words[21]);
            }
        }
        format!("{out} -> {answer}")
    };
    let mut checked = 0;
    let mut pos = 0;
    while pos < section.len() {
        let Some(case) = section[pos].strip_prefix("    ").and_then(|l| l.strip_suffix(':')).filter(|l| !l.starts_with(' ')) else {
            pos += 1;
            continue;
        };
        pos += 1;
        let mut whole = Vec::new();
        let mut part = Vec::new();
        let mut in_part = false;
        while pos < section.len() && section[pos].starts_with("     ") {
            let l = section[pos];
            if l.contains("text changed") {
                in_part = true;
            } else if l.trim_start().starts_with("NM_CUSTOMDRAW") {
                if in_part { &mut part } else { &mut whole }.push(normal(l));
            }
            pos += 1;
        }
        let three = case.starts_with("three");
        let base = if case.contains("TVS_FULLROWSELECT") { TVS_HASBUTTONS | TVS_FULLROWSELECT } else { TVS_HASBUTTONS | TVS_HASLINES | TVS_LINESATROOT };
        let style = base | if case.contains("TVS_SHOWSELALWAYS") { TVS_SHOWSELALWAYS } else { 0 };
        let answers = match case {
            c if c.contains("CDRF_SKIPDEFAULT") && c.starts_with("one") => (CDRF_SKIPDEFAULT | CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT, 0),
            c if c.contains("CDRF_NOTIFYPOSTPAINT") || c.contains("all notified") || c.contains("skipped") || c.contains("TVS_FULLROWSELECT") => (CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT, CDRF_NOTIFYPOSTPAINT),
            c if c.contains("CDRF_NEWFONT") => (CDRF_NOTIFYITEMDRAW, 0x2),
            c if c.contains("CDRF_DODEFAULT") => (0, 0),
            _ => (CDRF_NOTIFYITEMDRAW, 0),
        };
        let ctx = ApiContext::default();
        let mut program = Program::new(&ctx, 4);
        program.parented(false);
        {
            let gui = &mut ctx.shared.borrow_mut().gui;
            let tree = gui.window_mut(program.hwnd).unwrap();
            (tree.style, tree.visible, tree.width, tree.height) = (0x4000_0000 | style, true, 150, 60);
            gui.window_mut(PARENT).unwrap().visible = true;
        }
        program.send(0x111B, 18, 0);
        let first = program.insert(TVI_ROOT, TVI_LAST, "Item", 100);
        program.order = vec![first];
        if three {
            let second = program.insert(TVI_ROOT, TVI_LAST, "Second", 101);
            let child = program.insert(second, TVI_LAST, "Child", 102);
            program.send(0x1102, 2, second);
            program.order.extend([second, child]);
        }
        if case.contains("the second selected") || case.contains("colours set (") {
            let second = program.order[1];
            program.send(0x110B, 9, second);
        }
        if case.contains(", focused") || case.contains("colours set (") {
            ctx.shared.borrow_mut().gui.focus_hwnd = program.hwnd;
        }
        program.draw_answers = answers;
        program.draw_skip = if case.contains("first skipped") { program.order[0] } else { 0 };
        program.draw_colours = case.contains("colours set").then_some((0xFF, 0xFF00));
        let hwnd = program.hwnd;
        for (update, expected) in [(None, &whole), (Some(Rect::new(0, 18, 150, 36)), &part)] {
            if update.is_some() && !three {
                continue;
            }
            program.send(user::WM_PAINT, 0, 0);
            program.drawn.clear();
            user::invalidate(&mut ctx.shared.borrow_mut().gui, hwnd, update, true, false);
            program.send(user::WM_PAINT, 0, 0);
            assert_eq!(&program.drawn, expected, "{case}: {update:?}");
            checked += 1;
        }
        if case.contains("colours set") {
            // The labels on the parent's green.
            let s = program.ctx.shared.borrow().gdi.surfaces[&PARENT].clone();
            for handle in program.order.clone() {
                let rect = 0x1_1000;
                program.write_u32(rect, handle);
                program.send(0x1104, 1, rect);
                let r = crate::win32::gdi::read_rect(&mut program, rect).unwrap();
                assert_eq!(at(&s, r.left + 1, r.top + 1), 0x00FF00, "{case}: label {handle:x}");
            }
        }
    }
    assert_eq!(checked, 4 + 2 * 7);
}

/// #1020: what TVM_SETITEM invalidates and notifies, as `draw1013.c`
/// ("tree") saw comctl32 5 and 6 do on Windows Server 2025 (run
/// 50516098386; Server 2022 the same), its seven cases replayed: a
/// 150 x 60 tree (rows of 18, a vertical bar, the client 133 wide) of
/// "Item" (with "Hidden" collapsed under it), "Second" (with "Child"
/// expanded under it) and "Third", and fifteen TVM_SETITEMWs of
/// texts, states, an image, an lParam, cChildren. For each: what
/// NM_CUSTOMDRAW the parent gets during it (version 6 measures the
/// label first), the update region it leaves (the item's row alone,
/// or nothing) and NM_CUSTOMDRAW of the paint that follows (the rows
/// that touch the part to paint). (A stage of the whole tree is
/// compared by its stage and rectangle when Windows left its other
/// fields as they were; Windows' colours as OTW's system colours
/// have them.)
#[test]
fn a_changed_item_repaints_its_row_and_version_6_measures_it_as_windows() {
    const TVS_FULLROWSELECT: u32 = 0x1000;
    const TVIS_CUT: u32 = 0x4;
    let colour = |c: &str| -> String {
        match u32::from_str_radix(c.trim_start_matches("0x"), 16).unwrap() {
            0xd4_7800 => format!("{:#x}", gfx::rgb_to_colorref(sys_color(13))),
            c => format!("{c:#x}"),
        }
    };
    // A line of the oracle or of the program, as compared.
    let normal = |line: &str| -> String {
        let line = line.trim_start();
        let (head, answer) = line.split_once(" -> ").unwrap();
        let head = head.split(" hdc ").next().unwrap();
        let w: Vec<&str> = head.split(' ').collect();
        // NM_CUSTOMDRAW STAGE rc l t r b item N state S lParam P text T back B level L
        let (stage, item) = (w[1], w[8]);
        let answer = u32::from_str_radix(answer.trim_start_matches("0x"), 16).unwrap();
        let mut out = format!("{stage} rc {} {} {} {} item {item}", w[3], w[4], w[5], w[6]);
        if stage.starts_with("ITEM") || item != "-1" {
            out += &format!(" state {} lParam {} text {} back {}", colour(w[10]), w[12], colour(w[14]), colour(w[16]));
        }
        if stage == "ITEMPREPAINT" || (stage == "ITEMPOSTPAINT" && w[3..7] == ["0", "0", "0", "0"]) {
            out += &format!(" level {}", w[18]);
        }
        format!("{out} -> {answer:#x}")
    };
    // The fifteen changes: item, mask, text, state and its mask,
    // image, lParam, cChildren.
    let steps: [(&str, usize, u32, Option<&str>, (u32, u32), i32, u32, u32); 15] = [
        ("the second item's text, longer", 2, TVIF_TEXT, Some("Second, longer"), (0, 0), 0, 0, 0),
        ("the second item's text, the same", 2, TVIF_TEXT, Some("Second, longer"), (0, 0), 0, 0, 0),
        ("the second item's text, shorter", 2, TVIF_TEXT, Some("Two"), (0, 0), 0, 0, 0),
        ("the first item's text", 0, TVIF_TEXT, Some("First"), (0, 0), 0, 0, 0),
        ("the child's text (level 1)", 3, TVIF_TEXT, Some("Child!"), (0, 0), 0, 0, 0),
        ("the hidden item's text", 1, TVIF_TEXT, Some("Hidden!"), (0, 0), 0, 0, 0),
        ("the item below the window's text", 4, TVIF_TEXT, Some("Third!"), (0, 0), 0, 0, 0),
        ("the second item TVIS_BOLD", 2, TVIF_STATE, None, (TVIS_BOLD, TVIS_BOLD), 0, 0, 0),
        ("the second item TVIS_BOLD again", 2, TVIF_STATE, None, (TVIS_BOLD, TVIS_BOLD), 0, 0, 0),
        ("the second item TVIS_CUT", 2, TVIF_STATE, None, (TVIS_CUT, TVIS_CUT), 0, 0, 0),
        ("the second item's image", 2, TVIF_IMAGE | TVIF_SELECTEDIMAGE, None, (0, 0), 3, 0, 0),
        ("the second item's lParam", 2, TVIF_PARAM, None, (0, 0), 0, 555, 0),
        ("the third item's cChildren 1", 4, TVIF_CHILDREN, None, (0, 0), 0, 0, 1),
        ("the second item's text and state", 2, TVIF_TEXT | TVIF_STATE, Some("Both"), (0, TVIS_BOLD), 0, 0, 0),
        ("the second item's text by callback", 2, TVIF_TEXT, None, (0, 0), 0, 0, 0),
    ];
    let mut checked = 0;
    for (oracle, v6) in [(include_str!("../testdata/draw1013-windows.txt"), false), (include_str!("../testdata/draw1013v6-windows.txt"), true)] {
        let section: Vec<&str> = oracle.lines().skip_while(|l| !l.starts_with("tree (#1020)")).skip(1).take_while(|l| !l.starts_with("done")).collect();
        let cases: Vec<usize> = (0..section.len()).filter(|&i| section[i].starts_with("    ") && !section[i].starts_with("     ")).collect();
        assert_eq!(cases.len(), 7, "v6 {v6}");
        for (n, &start) in cases.iter().enumerate() {
            let case = section[start].trim().trim_end_matches(':');
            let lines = &section[start + 1..cases.get(n + 1).copied().unwrap_or(section.len())];
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().uxtheme.themed = v6;
            let mut program = Program::new(&ctx, 4);
            program.parented(false);
            let style = if case.starts_with("TVS_FULLROWSELECT") { TVS_HASBUTTONS | TVS_FULLROWSELECT } else { TVS_HASBUTTONS | TVS_HASLINES | TVS_LINESATROOT };
            {
                let gui = &mut ctx.shared.borrow_mut().gui;
                let tree = gui.window_mut(program.hwnd).unwrap();
                (tree.style, tree.visible, tree.width, tree.height) = (0x4000_0000 | style, true, 150, 60);
                gui.window_mut(PARENT).unwrap().visible = true;
            }
            program.send(0x111B, 18, 0);
            let item = program.insert(TVI_ROOT, TVI_LAST, "Item", 100);
            let hidden = program.insert(item, TVI_LAST, "Hidden", 101);
            let second = program.insert(TVI_ROOT, TVI_LAST, "Second", 102);
            let child = program.insert(second, TVI_LAST, "Child", 103);
            let third = program.insert(TVI_ROOT, TVI_LAST, "Third", 104);
            program.send(0x1102, 2, second);
            program.order = vec![item, hidden, second, child, third];
            if case.starts_with("TVS_FULLROWSELECT") {
                program.send(0x110B, 9, second);
                ctx.shared.borrow_mut().gui.focus_hwnd = program.hwnd;
            }
            program.draw_answers = match case {
                "answered 0" => (0, 0),
                "CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT, items 0" => (CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT, 0),
                c if c.contains("items CDRF_NEWFONT") => (CDRF_NOTIFYITEMDRAW, CDRF_NEWFONT),
                c if c.contains("items CDRF_SKIPDEFAULT") => (CDRF_NOTIFYITEMDRAW, CDRF_SKIPDEFAULT),
                "CDRF_SKIPDEFAULT" => (CDRF_SKIPDEFAULT | CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT, CDRF_NOTIFYPOSTPAINT),
                _ => (CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT, CDRF_NOTIFYPOSTPAINT),
            };
            if case.contains("CDRF_NEWFONT") {
                let lf = crate::win32::gdi::LogFont { height: -30, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: b"Arial".to_vec() };
                program.draw_font = Some(ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf)));
            }
            let hwnd = program.hwnd;
            assert_eq!(ctx.shared.borrow().gui.window(hwnd).map(|w| user::client_size(w)), Some((133, 60)), "{case}: the vertical bar");
            let steps_at: Vec<usize> = (0..lines.len()).filter(|&i| lines[i].starts_with("     ") && !lines[i].starts_with("      ")).collect();
            assert_eq!(steps_at.len(), steps.len(), "v6 {v6} {case}");
            for (k, &at) in steps_at.iter().enumerate() {
                let (name, index, mask, text, (state, state_mask), image, lparam, children) = steps[k];
                assert_eq!(lines[at].trim().trim_end_matches(':'), name);
                let body = &lines[at + 1..steps_at.get(k + 1).copied().unwrap_or(lines.len())];
                let set_at = body.iter().position(|l| l.trim() == "TVM_SETITEMW -> 1").unwrap();
                let paint_at = body.iter().position(|l| l.trim() == "the paint:").unwrap();
                let during: Vec<String> = body[..set_at].iter().map(|l| normal(l)).collect();
                let invalid = body[set_at + 1].trim().strip_prefix("invalid:").unwrap().trim();
                let painted: Vec<String> = body[paint_at + 1..].iter().filter(|l| l.trim_start().starts_with("NM_CUSTOMDRAW")).map(|l| normal(l)).collect();
                // Painted, then changed.
                program.send(user::WM_PAINT, 0, 0);
                program.drawn1020.clear();
                let (block, label) = (0x1_4000, 0x1_5000);
                program.write_bytes(block, &[0; 64]);
                if let Some(text) = text {
                    program.write_bytes(label, &crate::win32::nt6::testing::wide(text));
                }
                let view = View::new(&program, &TVITEM, block);
                let pointer = match text {
                    Some(_) => label,
                    None if mask & TVIF_TEXT != 0 => LPSTR_TEXTCALLBACK,
                    None => 0,
                };
                let handle = program.order[index];
                for (field, value) in [(0, mask), (1, handle), (2, state), (3, state_mask), (4, pointer), (6, image as u32), (7, image as u32), (8, children), (9, lparam)] {
                    view.set(&mut program, field, value);
                }
                assert_eq!(program.send(0x113F, 0, block), 1);
                let ours: Vec<String> = program.drawn1020.drain(..).map(|l| normal(&l)).collect();
                assert_eq!(ours, during, "v6 {v6}, {case}, {name}: during TVM_SETITEMW");
                let update = ctx.shared.borrow().gui.window(hwnd).unwrap().update.clone();
                let region = if update.rects.is_empty() { "nothing".to_string() } else { update.rects.iter().map(|r| format!("{},{}..{},{}", r.left, r.top, r.right, r.bottom)).collect::<Vec<_>>().join(" ") };
                assert_eq!(region, invalid, "v6 {v6}, {case}, {name}: invalid");
                if !update.rects.is_empty() {
                    program.send(user::WM_PAINT, 0, 0);
                }
                let ours: Vec<String> = program.drawn1020.drain(..).map(|l| normal(&l)).collect();
                assert_eq!(ours, painted, "v6 {v6}, {case}, {name}: the paint");
                checked += 1;
            }
            // Version 6's label measured in the font the parent put
            // in the DC.
            if case.contains("CDRF_NEWFONT") {
                let rect = 0x1_6000;
                program.write_u32(rect, item);
                program.send(0x1104, 1, rect);
                let r = crate::win32::gdi::read_rect(&mut program, rect).unwrap();
                let first: Vec<u16> = "First".encode_utf16().collect();
                let width = if v6 { ListFont::of_handle(&ctx, program.draw_font.unwrap()).width(&first) } else { ListFont::of(&ctx, hwnd).width(&first) };
                assert_eq!(r.right - r.left, width + 4, "v6 {v6}: the label of \"First\"");
            }
        }
    }
    assert_eq!(checked, 2 * 7 * 15);
}

/// #754, as Wine's TREEVIEW_DrawItem: without TVS_SHOWSELALWAYS an
/// unfocused tree draws its selected item like the others (WinForms'
/// HideSelection, the default); focused, in COLOR_HIGHLIGHT. The drop
/// target (TVM_SELECTITEM TVGN_DROPHILITE, given back by
/// TVM_GETNEXTITEM TVGN_DROPHILITE) is highlighted focused or not;
/// TVGN_DROPHILITE with 0 takes it away.
#[test]
fn an_unfocused_tree_hides_its_selection_without_tvs_showselalways() {
    let ctx = ApiContext::default();
    let (mut program, (_, a1, a2, _)) = painted_tree(&ctx, TVS_HASLINES | TVS_HASBUTTONS | TVS_LINESATROOT);
    program.send(0x110B, 9, a1);
    let s = paint_of(&mut program);
    let a1_row = (38, 16, 60, 32);
    let (face, highlight) = (sys_color(15), sys_color(13));
    assert_eq!((count_in(&s, a1_row, face), count_in(&s, a1_row, highlight)), (0, 0), "unfocused: not shown");
    assert!(count_in(&s, a1_row, sys_color(8)) > 5, "A1's label in COLOR_WINDOWTEXT");
    assert_eq!(at(&s, 43, 17), sys_color(5), "on the window's colour");
    ctx.shared.borrow_mut().gui.focus_hwnd = program.hwnd;
    let s = paint_of(&mut program);
    assert!(count_in(&s, a1_row, highlight) > 20, "focused: COLOR_HIGHLIGHT");
    // The drop target, unfocused.
    ctx.shared.borrow_mut().gui.focus_hwnd = 0;
    assert_eq!(program.send(0x110B, 8, a2), 1);
    assert_eq!(program.send(0x110A, 8, 0), a2, "TVGN_DROPHILITE");
    assert_eq!(program.send(0x1127, a2, TVIS_DROPHILITED), TVIS_DROPHILITED);
    let s = paint_of(&mut program);
    let a2_row = (38, 32, 60, 48);
    assert!(count_in(&s, a2_row, highlight) > 20, "the drop target: COLOR_HIGHLIGHT");
    assert!(count_in(&s, a2_row, sys_color(14)) > 5, "in COLOR_HIGHLIGHTTEXT");
    assert_eq!(count_in(&s, a1_row, highlight), 0, "the selection still hidden");
    program.send(0x110B, 8, 0);
    assert_eq!((program.send(0x110A, 8, 0), program.send(0x1127, a2, TVIS_DROPHILITED)), (0, 0));
    let s = paint_of(&mut program);
    assert_eq!(count_in(&s, a2_row, highlight), 0, "no drop target");
}

/// #755: TVM_SETINSERTMARK draws the insertion mark as Wine's
/// TREEVIEW_DrawItem: in TVM_SETINSERTMARKCOLOR's colour (black until
/// set), 2 pixels thick, across the item's label from 2 left of it at
/// its row's top + 1 (fAfter FALSE: y 16 and 17 of A1's row 16..32)
/// or its bottom - 1 (TRUE: 30 and 31), with a tick 7 high at each
/// end. lParam 0 takes it away; an item that is not there is FALSE;
/// a deleted item takes its mark along.
#[test]
fn the_insertion_mark_is_drawn_before_or_after_its_item() {
    let ctx = ApiContext::default();
    let (mut program, (_, a1, a2, _)) = painted_tree(&ctx, TVS_HASLINES | TVS_HASBUTTONS | TVS_LINESATROOT);
    let (red, window) = (0xFF0000, sys_color(5));
    // A1's label from x 38 (its text at 40): the mark from x 36.
    assert_eq!(program.send(0x111A, 0, a1), 1, "before A1");
    let s = paint_of(&mut program);
    assert_eq!((at(&s, 45, 16), at(&s, 45, 17), at(&s, 45, 15)), (0, 0, window), "a black line at A1's top");
    assert_eq!((at(&s, 36, 14), at(&s, 36, 20), at(&s, 35, 17), at(&s, 36, 21), at(&s, 36, 13)), (0, 0, 0, window, window), "the left tick");
    program.send(0x1125, 0, crate::win32::gfx::rgb_to_colorref(red));
    assert_eq!(program.send(0x111A, 1, a1), 1, "after A1");
    let s = paint_of(&mut program);
    assert_eq!((at(&s, 45, 30), at(&s, 45, 31), at(&s, 45, 32)), (red, red, window), "a red line at A1's bottom");
    assert_eq!(count_in(&s, (30, 14, 120, 22), red), 0, "none at its top");
    // The right tick: 2 right of A1's text.
    let right = (42..120).rev().find(|&x| at(&s, x, 28) == red).expect("the right tick");
    assert!((50..80).contains(&right), "the right tick at {right}");
    assert_eq!((at(&s, right, 34), at(&s, right, 35), at(&s, right + 1, 31)), (red, window, window));
    assert_eq!(program.send(0x111A, 0, 0x7777), 0, "no such item");
    assert_eq!(program.send(0x111A, 0, 0), 1, "away");
    assert_eq!(count_in(&paint_of(&mut program), (0, 0, 200, 100), red), 0, "no mark");
    program.send(0x111A, 1, a2);
    assert!(count_in(&paint_of(&mut program), (0, 0, 200, 100), red) > 20, "after A2");
    program.send(0x1101, 0, a2);
    assert_eq!(count_in(&paint_of(&mut program), (0, 0, 200, 100), red), 0, "gone with A2");
}

/// TVSORT's third tree (tvsort.c until #1048, #746, #754, #755):
/// "Night" (expanded: "owl", "moon") and "Day" ("sun"). "colors -1
/// -1 4202512 4202512 -1 -1 -1 65535 65535 -1 0 0 255": the
/// background's and the text's GET, SET (the old one back), GET, SET
/// -1, GET, then the insertion mark's GET, SET, GET; "marks 1 1":
/// TVM_SETINSERTMARK before Day, and moon the drop target. Painted
/// unfocused without TVS_SHOWSELALWAYS: dark blue behind the rows,
/// the labels yellow, owl's selection hidden, moon highlighted, the
/// red mark at the top of Day's row. Both layouts.
#[test]
fn tvsorts_coloured_tree_answers_and_paints_as_on_windows() {
    for ptr_size in [4u32, 8] {
        let ctx = ApiContext::default();
        let mut program = Program::new(&ctx, ptr_size);
        program.parented(false);
        {
            let gui = &mut ctx.shared.borrow_mut().gui;
            let tree = gui.window_mut(program.hwnd).unwrap();
            // WS_CHILD | TVS_HASBUTTONS | TVS_HASLINES | TVS_LINESATROOT.
            (tree.style, tree.visible) = (0x4000_0000 | 0x7, true);
            gui.window_mut(PARENT).unwrap().visible = true;
        }
        let night = program.insert(TVI_ROOT, TVI_LAST, "Night", 0);
        let owl = program.insert(night, TVI_LAST, "owl", 0);
        let moon = program.insert(night, TVI_LAST, "moon", 0);
        let day = program.insert(TVI_ROOT, TVI_LAST, "Day", 0);
        program.insert(day, TVI_LAST, "sun", 0);
        program.send(0x1102, 2, night);
        let mut seen = Vec::new();
        for (get, set, colour) in [(0x111F, 0x111D, 0x40_2010), (0x1120, 0x111E, 0x00_FFFF)] {
            for (msg, lparam) in [(get, 0), (set, colour), (get, 0), (set, u32::MAX), (get, 0)] {
                seen.push(program.send(msg, 0, lparam) as i32);
            }
        }
        for (msg, lparam) in [(0x1126, 0), (0x1125, 0xFF), (0x1126, 0)] {
            seen.push(program.send(msg, 0, lparam) as i32);
        }
        assert_eq!(seen, [-1, -1, 4202512, 4202512, -1, -1, -1, 65535, 65535, -1, 0, 0, 255], "{ptr_size}: colors");
        program.send(0x111D, 0, 0x40_2010);
        program.send(0x111E, 0, 0x00_FFFF);
        program.send(0x110B, 9, owl);
        program.send(0x110B, 8, moon);
        assert_eq!((program.send(0x111A, 0, day), program.send(0x110A, 8, 0) == moon), (1, true), "{ptr_size}: marks 1 1");
        // As the screenshot showed it (0xRRGGBB: COLORREF 0x402010 is
        // the dark blue 0x102040, 0x00FFFF the yellow 0xFFFF00).
        let s = paint_of(&mut program);
        let (back, text, line, red) = (0x10_2040, 0xFF_FF00, crate::win32::gdi::sys_color(17), 0xFF_0000);
        assert_eq!((at(&s, 150, 70), at(&s, 190, 199)), (back, back), "{ptr_size}: the background");
        assert_eq!((at(&s, 5, 6), at(&s, 6, 7), at(&s, 7, 10), at(&s, 11, 10), at(&s, 9, 8)), (line, back, text, text, back), "{ptr_size}: Night's button, a yellow minus");
        assert_eq!((at(&s, 5, 54), at(&s, 9, 56), at(&s, 7, 58), at(&s, 6, 55)), (line, text, text, back), "{ptr_size}: Day's button, a yellow plus");
        assert_eq!((at(&s, 9, 16), at(&s, 9, 17)), (line, back), "{ptr_size}: the dotted line");
        for (name, x, y) in [("Night", 19, 0), ("owl", 38, 16), ("Day", 19, 48)] {
            assert!(count_in(&s, (x, y, x + 40, y + 16), text) > 10, "{ptr_size}: {name}'s label in yellow");
            assert_eq!(count_in(&s, (x, y, x + 40, y + 16), 0), 0, "{ptr_size}: {name}'s label not black");
        }
        let (face, highlight) = (crate::win32::gdi::sys_color(15), crate::win32::gdi::sys_color(13));
        assert_eq!(count_in(&s, (38, 16, 78, 32), face) + count_in(&s, (38, 16, 78, 32), highlight), 0, "{ptr_size}: owl's selection hidden");
        assert!(count_in(&s, (38, 32, 68, 48), highlight) > 100, "{ptr_size}: moon highlighted");
        assert!(count_in(&s, (15, 48, 60, 50), red) > 40, "{ptr_size}: the insertion mark before Day");
        assert_eq!(count_in(&s, (30, 53, 60, 64), red), 0, "{ptr_size}: only there");
    }
}
