//! Tests of the EDIT control.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::tests::*;

/// #821: ES_RIGHT and ES_CENTER place a line narrower than the
/// formatting rectangle at its right edge or in its middle; so an
/// edit in a mirrored window, which Windows makes ES_RIGHT instead
/// of mirroring it, has its text at its right in left-to-right client
/// coordinates. Windows Server 2022 and 2025 (run 50310332519 of the
/// MIRROR guest): "abcdef" in the System font, client width 146,
/// EM_GETRECT 1..145, EM_POSFROMCHAR 0, 3, 5 at x 102, 125, 141.
#[test]
fn es_right_and_es_center_place_a_line_in_the_formatting_rectangle() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let x_of = |memory: &mut Sparse, hwnd: u32, index: u32| edit_proc(&ctx, memory, hwnd, 0x00D6, index, 0) as u16 as i16 as i32;
    let left = edit_with_font(&ctx, &mut memory, 0x80, 146, 20, 0, b"abcdef");
    assert_eq!([0, 3, 5].map(|i| x_of(&mut memory, left, i)), [1, 24, 40]);
    let right = edit_with_font(&ctx, &mut memory, 0x82, 146, 20, 0, b"abcdef");
    assert_eq!([0, 3, 5].map(|i| x_of(&mut memory, right, i)), [102, 125, 141], "as Windows");
    // EM_CHARFROMPOS finds them there, and the end right of them.
    let hit = |memory: &mut Sparse, hwnd: u32, x: i32| edit_proc(&ctx, memory, hwnd, 0x00D7, 0, make_long(x, 8)) & 0xFFFF;
    assert_eq!(hit(&mut memory, right, 126), 3);
    assert_eq!(hit(&mut memory, right, 10), 0);
    assert_eq!(hit(&mut memory, right, 144), 6);
    let centre = edit_with_font(&ctx, &mut memory, 0x81, 146, 20, 0, b"abcdef");
    assert_eq!(x_of(&mut memory, centre, 0), 1 + (144 - 43) / 2);
    // A line wider than the field: scrolled to its caret as before.
    let narrow = edit_with_font(&ctx, &mut memory, 0x82, 30, 20, 0, b"abcdef");
    assert_eq!(x_of(&mut memory, narrow, 0), 1);
}

/// #843 (Windows Server 2022 and 2025, run 50324295889): an edit
/// whose reading order is right to left (WS_EX_RTLREADING, what an
/// edit in a mirrored window is) takes a point left of its text for
/// the text's end and one past its right for its start: "abcdef" in
/// the System font from 102 answers 6 at x 0, 0 at 102, then 1
/// to 6 from 106, 114, 122, 129, 137 and 143. A left-to-right one
/// answers 0 at 0, and 3 from 21 (c, 7 wide, is at 17).
#[test]
fn an_rtl_reading_edit_takes_the_left_of_its_text_for_the_end() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let hit = |memory: &mut Sparse, hwnd: u32, x: i32| edit_proc(&ctx, memory, hwnd, 0x00D7, 0, make_long(x, 8)) & 0xFFFF;
    // (ES_LEFT: WS_EX_RIGHT alone puts the text at the right.)
    let rtl = edit_with_font(&ctx, &mut memory, 0x80, 146, 20, 0, b"abcdef");
    ctx.shared.borrow_mut().gui.window_mut(rtl).unwrap().ex_style |= 0x3000;
    assert_eq!((edit_align(0, 0x1000), edit_align(1, 0x1000), edit_align(0, 0x2000), edit_align(2, 0)), (2, 1, 0, 2));
    let firsts = |memory: &mut Sparse, hwnd: u32| {
        let mut seen = vec![(0, hit(memory, hwnd, 0))];
        for x in 1..146 {
            let c = hit(memory, hwnd, x);
            if c != seen.last().unwrap().1 {
                seen.push((x, c));
            }
        }
        seen
    };
    assert_eq!(firsts(&mut memory, rtl), [(0, 6), (102, 0), (106, 1), (114, 2), (122, 3), (129, 4), (137, 5), (143, 6)]);
    let ltr = edit_with_font(&ctx, &mut memory, 0x80, 146, 20, 0, b"abcdef");
    assert_eq!(firsts(&mut memory, ltr), [(0, 0), (5, 1), (13, 2), (21, 3), (28, 4), (36, 5), (42, 6)]);
    // Past the text's right: its start. (ES_LEFT, the text at 1..44;
    // in Arial at 93..141 Windows answers 6 at 141 and 0 at 142.)
    let alone = edit_with_font(&ctx, &mut memory, 0x80, 146, 20, 0, b"abcdef");
    ctx.shared.borrow_mut().gui.window_mut(alone).unwrap().ex_style |= 0x2000;
    assert_eq!((hit(&mut memory, alone, 0), hit(&mut memory, alone, 1), hit(&mut memory, alone, 44), hit(&mut memory, alone, 45)), (6, 0, 6, 0));
}

/// #621: a focused EDIT owns the system caret at its insertion point
/// (EM_POSFROMCHAR's place, its font's height), as Windows' does, so
/// GetCaretPos and GetGUIThreadInfo answer for Notepad: it follows
/// typing, the arrows, clicks and scrolling, hides while text is
/// selected, and goes with the focus.
#[test]
fn a_focused_edit_owns_the_system_caret_at_its_insertion_point() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let text: Vec<u8> = (0..20).flat_map(|i| format!("line {i}\r\n").into_bytes()).collect();
    // Multiline, a vertical scroll bar's room for a few lines.
    let hwnd = edit_with_font(&ctx, &mut memory, 0x4 | 0x0020_0000, 200, 60, 0, &text);
    let send = |memory: &mut Sparse, msg: u32, wparam: u32, lparam: u32| edit_proc(&ctx, memory, hwnd, msg, wparam, lparam);
    let pos = |memory: &mut Sparse, index: u32| {
        let at = send(memory, 0x00D6, index, 0);
        (at as u16 as i16 as i32, (at >> 16) as u16 as i16 as i32)
    };
    let caret = || ctx.shared.borrow().gui.caret;
    let height = {
        let shared = ctx.shared.borrow();
        edit_font(&shared, shared.gui.window(hwnd).unwrap()).height
    };
    assert_eq!(caret().0, 0, "no caret before it has the focus");
    ctx.shared.borrow_mut().gui.focus_hwnd = hwnd;
    send(&mut memory, WM_SETFOCUS, 0, 0);
    let (x, y) = pos(&mut memory, 0);
    assert_eq!(caret(), (hwnd, x, y, 1, height, true), "at the start, shown");
    // Typing moves it on.
    send(&mut memory, WM_CHAR, 'x' as u32, 0);
    assert_eq!((caret().1, caret().2), pos(&mut memory, 1));
    // End and Down.
    send(&mut memory, WM_KEYDOWN, 0x23, 0);
    let end = b"xline 0".len() as u32;
    assert_eq!((caret().1, caret().2), pos(&mut memory, end));
    send(&mut memory, WM_KEYDOWN, 0x28, 0);
    assert_eq!(caret().2, y + height, "a line down");
    // A click.
    let (cx, cy) = pos(&mut memory, end + 2 + 3);
    send(&mut memory, WM_LBUTTONDOWN, 0, make_long(cx + 1, cy + 1));
    send(&mut memory, WM_LBUTTONUP, 0, make_long(cx + 1, cy + 1));
    assert_eq!((caret().1, caret().2), (cx, cy));
    // Scrolled a line: the caret moves up with its text.
    send(&mut memory, user::WM_VSCROLL, 1, 0);
    assert_eq!((caret().1, caret().2), (cx, cy - height));
    // GetCaretPos and GetGUIThreadInfo's rcCaret say so.
    let call = |memory: &mut Sparse, name: &str, args: &[u32]| crate::win32::user::dispatch(&ctx, memory, &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).unwrap().value;
    assert_eq!(call(&mut memory, "GetCaretPos", &[0x5000]), 1);
    assert_eq!((memory.read_u32(0x5000), memory.read_u32(0x5004)), (Some(cx as u32), Some((cy - height) as u32)));
    // A selection keeps it shown at its moving end, as Windows' EDIT
    // (#630: it is the only caret the control shows).
    send(&mut memory, 0x00B1, 0, 4);
    assert!(caret().5, "shown while text is selected");
    assert_eq!((caret().1, caret().2), pos(&mut memory, 4));
    // The focus going takes it.
    ctx.shared.borrow_mut().gui.focus_hwnd = 0;
    send(&mut memory, WM_KILLFOCUS, 0, 0);
    assert_eq!(caret().0, 0);
    // Another window's caret is not taken by an edit losing the focus.
    crate::win32::user::create_caret(&ctx, 0x999, 0, 2, 10);
    send(&mut memory, WM_KILLFOCUS, 0, 0);
    assert_eq!(caret().0, 0x999);
}

/// WM_PASTE takes the clipboard's text up to its terminating zero: in
/// the VM, Notepad's Ctrl+V of a path put a blank after it (the zero,
/// drawn as a character).
#[test]
fn an_edit_pastes_the_text_without_its_terminating_zero() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let hwnd = edit_with_font(&ctx, &mut memory, 0x4, 200, 60, 0, b"a");
    crate::win32::clipboard::set_text(&ctx, &mut memory, 0, b"C:\\OTW\\CLIPWATCH.EXE\0\0\0\0");
    edit_proc(&ctx, &mut memory, hwnd, 0x00B1, 1, 1);
    edit_proc(&ctx, &mut memory, hwnd, 0x0302, 0, 0);
    assert_eq!(ctx.shared.borrow().gui.window(hwnd).unwrap().text, b"aC:\\OTW\\CLIPWATCH.EXE");
}

/// #844: where Windows' edit starts its text down its client area
/// (EM_GETRECT's top, the caret's y), in the System font, 16 high:
/// Server 2022 and 2025, run 50324295889.
#[test]
fn an_edits_text_starts_at_the_top_a_pixel_down_inside_a_border_with_room() {
    let edit = |style: u32, ex_style: u32| crate::win32::GuestWindow { style, ex_style, ..Default::default() };
    // (A WS_BORDER edit dropped the style and draws the line in its
    // client area: #862.)
    let (edge, mut border) = (edit(0, 0x200), edit(0, 0));
    border.control.border = true;
    // WS_EX_CLIENTEDGE: client areas 20 and 36 high, then 14, 17, 18.
    assert_eq!(edit_text_top(&edge, 20, 16), 1);
    assert_eq!(edit_text_top(&edge, 36, 16), 1, "not centred in a tall field");
    assert_eq!(edit_text_top(&edge, 14, 16), 0);
    assert_eq!(edit_text_top(&edge, 17, 16), 0);
    assert_eq!(edit_text_top(&edge, 18, 16), 1);
    // WS_BORDER 24, 20, 19 and 17 high (its client area includes the
    // border): 2, 2, 0 and 0 (#862: run 50366315121).
    assert_eq!(edit_text_top(&border, 24, 16), 2);
    assert_eq!(edit_text_top(&border, 20, 16), 2);
    assert_eq!(edit_text_top(&border, 19, 16), 0);
    assert_eq!(edit_text_top(&border, 17, 16), 0);
    // With WS_EX_CLIENTEDGE too the border is the window's: 1.
    let mut both = edit(0x0080_0000, 0x200);
    assert_eq!(edit_text_top(&both, 18, 16), 1);
    both.control.border = true;
    assert_eq!((edit_inset(&both), edit_inset(&border), edit_inset(&edge), edit_inset(&edit(0, 0x0002_0000))), (1, 2, 1, 0), "the client edge first; WS_EX_STATICEDGE none");
    // No border.
    assert_eq!(edit_text_top(&edit(0, 0), 24, 16), 0);
    // Multiline alike: 1 inside the edge, 0 with no border.
    assert_eq!(edit_text_top(&edit(0x4, 0x200), 56, 16), 1);
    assert_eq!(edit_text_top(&edit(0x4, 0), 60, 16), 0);
}

/// #481: an edit control given a TrueType font with WM_SETFONT places
/// its characters (EM_POSFROMCHAR), finds them (EM_CHARFROMPOS) and
/// spaces its lines by that font's advances and cell, as
/// GetTextExtentPoint32 measures them, inside the margins the font
/// gives it (half its average character width either side).
#[test]
fn an_edit_in_a_truetype_font_places_characters_by_its_advances() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let Some((handle, font)) = dejavu(&ctx) else { return };
    let hwnd = edit_with_font(&ctx, &mut memory, 0x4, 300, 200, handle, b"Wil\r\nmm");
    no_border(&ctx, hwnd);
    let send = |memory: &mut Sparse, msg: u32, wparam: u32, lparam: u32| edit_proc(&ctx, memory, hwnd, msg, wparam, lparam);
    // DejaVu Sans at 16 pixels, as Windows hints it (#888): W 17,
    // i 3, l 3, m 15; a-z A-Z average 10.
    let advance = |c: char| font.char_advance(c as u32);
    assert_eq!((advance('W'), advance('i'), advance('l'), advance('m')), (17, 3, 3, 15));
    let average = ((b'a'..=b'z').chain(b'A'..=b'Z').map(|b| advance(b as char)).sum::<i32>() + 26) / 52;
    let margin = average / 2;
    assert_eq!(send(&mut memory, 0x00D4, 0, 0), make_long(margin, margin), "EM_GETMARGINS");
    let pos = |memory: &mut Sparse, index: u32| {
        let at = send(memory, 0x00D6, index, 0);
        (at as u16 as i16 as i32, (at >> 16) as u16 as i16 as i32)
    };
    let height = font.text_metrics().height;
    assert_eq!(height, 19);
    // (At the top of an edit with no border, #844.)
    assert_eq!(pos(&mut memory, 0), (margin, 0));
    assert_eq!(pos(&mut memory, 1), (margin + 17, 0));
    assert_eq!(pos(&mut memory, 2), (margin + 20, 0));
    // The second line, a cell lower; past the text: -1.
    assert_eq!(pos(&mut memory, 5), (margin, height));
    assert_eq!(pos(&mut memory, 6), (margin + 15, height));
    assert_eq!(send(&mut memory, 0x00D6, 7, 0), u32::MAX);
    // EM_CHARFROMPOS: the nearest character's boundary and its line.
    let hit = |memory: &mut Sparse, x: i32, y: i32| send(memory, 0x00D7, 0, make_long(x, y));
    assert_eq!(hit(&mut memory, margin + 7, 5), make_long(0, 0), "the left half of W");
    assert_eq!(hit(&mut memory, margin + 9, 5), make_long(1, 0), "its right half");
    assert_eq!(hit(&mut memory, margin + 17, 5), make_long(1, 0));
    assert_eq!(hit(&mut memory, margin + 19, 5), make_long(2, 0));
    assert_eq!(hit(&mut memory, margin + 22, 1 + height + 2), make_long(6, 1));
    assert_eq!(hit(&mut memory, margin + 25, 1 + height + 2), make_long(7, 1));
    assert_eq!(hit(&mut memory, 290, 1 + height + 2), make_long(7, 1), "past the end of the line");
    // The caret after a click goes where EM_CHARFROMPOS says.
    assert_eq!(edit_hit(&ctx, hwnd, margin + 19, 5), 2);
}

/// #481: a multiline edit wraps its lines where the TrueType font's
/// words stop fitting between its margins, not where the bitmap
/// face's would.
#[test]
fn an_edit_in_a_truetype_font_wraps_by_its_advances() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let Some((handle, font)) = dejavu(&ctx) else { return };
    let text = b"mmm mmm mmm mmm";
    let word = font.ansi_width(b"mmm");
    let margin = edit_font(&ctx.shared.borrow(), &crate::win32::GuestWindow { font: handle, ..Default::default() }).average / 2;
    // Room for two words and a space, not three.
    let width = 2 * margin + 2 * word + font.char_advance(' ' as u32) + 4;
    let hwnd = edit_with_font(&ctx, &mut memory, 0x4, width, 200, handle, text);
    let lines = |ctx: &ApiContext| window_edit_lines(&ctx.shared.borrow(), ctx.shared.borrow().gui.window(hwnd).unwrap());
    // (The space it breaks at is the first line's, as on Windows: #2261,
    // run 52499234189.)
    assert_eq!(lines(&ctx), [(0, 8), (8, 15)]);
    assert_eq!(edit_proc(&ctx, &mut memory, hwnd, 0x00BA, 0, 0), 2, "EM_GETLINECOUNT");
    // Scrolling: the lines a page shows are as many cells as fit.
    let tall = edit_with_font(&ctx, &mut memory, 0x4, 300, 3 * font.text_metrics().height + 5, handle, b"1\r\n2\r\n3\r\n4\r\n5\r\n6");
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(tall) {
        w.control.caret = 12;
    }
    edit_scroll_to_caret(&ctx, tall);
    assert_eq!(ctx.shared.borrow().gui.window(tall).unwrap().control.scroll_line, 2, "line 5 at the bottom of three");
}

/// The formatting rectangle (EM_GETRECT) of an edit 150 wide in the
/// System font, 16 high, by its border, and where its characters 0
/// and 3 of "abcdef" are, as Windows' (#862: Server 2022 and 2025,
/// run 50366315121).
#[test]
fn an_edits_formatting_rectangle_is_inside_its_border() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    // (style, ex style, its own WS_BORDER line, window height) and
    // Windows' EM_GETRECT and x of characters 0 and 3.
    let cases: [((u32, u32, bool, i32), [i32; 4], (i32, i32)); 9] = [
        ((0x80, 0, false, 24), [0, 0, 150, 16], (0, 23)),
        ((0x4, 0, false, 60), [0, 0, 150, 48], (0, 23)),
        ((0x80, 0, true, 24), [2, 2, 148, 18], (2, 25)),
        ((0x80, 0, true, 20), [2, 2, 148, 18], (2, 25)),
        ((0x80, 0, true, 19), [2, 0, 148, 16], (2, 25)),
        ((0x80, 0, true, 17), [2, 0, 148, 16], (2, 25)),
        ((0x4, 0, true, 60), [2, 2, 148, 50], (2, 25)),
        // WS_EX_CLIENTEDGE, made 154 x 24: a client area 150 x 20.
        ((0x80, 0x200, false, 24), [1, 1, 149, 17], (1, 24)),
        // WS_EX_STATICEDGE, made 152 x 24: 150 x 22.
        ((0x80, 0x0002_0000, false, 24), [0, 0, 150, 16], (0, 23)),
    ];
    for (index, ((style, ex_style, border, height), rect, (first, fourth))) in cases.into_iter().enumerate() {
        let hwnd = 0x400 + 4 * index as u32;
        let edge = match ex_style {
            0x200 => 4,
            0 => 0,
            _ => 2,
        };
        let mut window = crate::win32::GuestWindow { hwnd, class: "Edit".into(), style, ex_style, width: 150 + edge, height, ..Default::default() };
        window.control.border = border;
        ctx.shared.borrow_mut().gui.windows.push(window);
        assert_eq!(client_size(ctx.shared.borrow().gui.window(hwnd).unwrap()).0, 150, "case {index}");
        let _ = memory.write_bytes(0x3000, b"abcdef\0");
        edit_proc(&ctx, &mut memory, hwnd, WM_SETTEXT, 0, 0x3000);
        edit_proc(&ctx, &mut memory, hwnd, 0x00B2, 0, 0x5000);
        let bytes = memory.read_bytes(0x5000, 16).unwrap();
        let got: Vec<i32> = bytes.chunks(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        assert_eq!(got, rect, "case {index}");
        let x = |memory: &mut Sparse, at: u32| edit_proc(&ctx, memory, hwnd, 0x00D6, at, 0) as u16 as i16 as i32;
        assert_eq!((x(&mut memory, 0), x(&mut memory, 3)), (first, fourth), "case {index}");
        assert_eq!(edit_proc(&ctx, &mut memory, hwnd, 0x00D4, 0, 0), 0, "case {index}: no margins");
    }
}

/// #862 (Windows Server 2022 and 2025, run 50367855888): a TrueType
/// font's margins are its least side bearings (when negative), half
/// the average character width at most; a raster font gives none; a
/// control narrower than the margins and two average characters
/// keeps what it has (#986).
#[test]
fn a_truetype_fonts_margins_are_its_side_bearings_up_to_half_a_character() {
    let ctx = ApiContext::default();
    let system = || EditFont::of(&ctx.shared.borrow(), 0);
    assert_eq!(font_margins(&system(), None, (5, 9)), None, "a raster font");
    let font = |average: i32, bearings: (i32, i32)| EditFont { truetype: true, average, bearings, ..system() };
    // Arial -16, -12, -24, -40; Courier New -13, -24; Consolas -13;
    // Verdana -11; Georgia -16; Microsoft Sans Serif -11.
    for (average, bearings, margins) in [
        (9, (-11, -11), (4, 4)),
        (7, (-8, -8), (3, 3)),
        (14, (-16, -17), (7, 7)),
        (23, (-27, -28), (11, 11)),
        (8, (-2, -1), (2, 1)),
        (14, (-3, -2), (3, 2)),
        (7, (-6, -3), (3, 3)),
        (7, (-6, -4), (3, 3)),
        (9, (-3, -3), (3, 3)),
        (6, (0, 0), (0, 0)),
    ] {
        assert_eq!(font_margins(&font(average, bearings), None, (0, 0)), Some(margins), "average {average}, bearings {bearings:?}");
    }
    // Arial -16 (average 9): 26 between the borders is room for 4
    // and 4, 25 is not (#986).
    let arial = font(9, (-11, -11));
    assert_eq!(font_margins(&arial, Some(26), (0, 0)), Some((4, 4)));
    assert_eq!(font_margins(&arial, Some(25), (0, 0)), Some((0, 0)), "too narrow: the margins it had");
    assert_eq!(font_margins(&arial, Some(25), (4, 4)), Some((4, 4)));
    assert_eq!(font_margins(&arial, Some(-1), (0, 0)), Some((0, 0)));
}

/// #986 (run 50504227192, `testdata/margin987-windows.txt`): Windows'
/// edits 2 to 90 wide with no border, WS_BORDER and WS_EX_CLIENTEDGE,
/// nine fonts at six sizes, given the font by WM_SETFONT, then
/// EC_USEFONTINFO, and EC_USEFONTINFO after being shrunk: the margins
/// `font_margins` gives each from the font's measured metrics (its
/// least side bearings, the width of a-z and A-Z) and the room
/// between the borders, against EM_GETMARGINS at every width.
#[test]
fn a_narrow_edit_keeps_its_fonts_margins_as_on_windows() {
    let ctx = ApiContext::default();
    let mut fonts = std::collections::HashMap::new();
    let (mut checked, mut failures) = (0, Vec::new());
    let pair = |text: &str| -> (i32, i32) {
        let (a, b) = text.split_once(',').unwrap();
        (a.parse().unwrap(), b.parse().unwrap())
    };
    for line in include_str!("../testdata/margin987-windows.txt").lines() {
        let words: Vec<&str> = line.split('"').collect();
        if line.starts_with("font ") {
            // font "FACE" SIZE "GOT" tm H AVG PF cwi LSB RSB quoted Q
            // apos A star S letters L margins L,R
            let fields: Vec<&str> = words[4].split_whitespace().collect();
            let field = |name: &str| fields[fields.iter().position(|f| *f == name).unwrap() + 1];
            let bearings = (field("cwi").parse().unwrap(), fields[fields.iter().position(|f| *f == "cwi").unwrap() + 2].parse().unwrap());
            let letters: i32 = field("letters").parse().unwrap();
            let font = EditFont { truetype: true, average: (letters + 26) / 52, bearings, ..EditFont::of(&ctx.shared.borrow(), 0) };
            let size: i32 = words[2].trim().parse().unwrap();
            checked += 1;
            if font_margins(&font, None, (0, 0)) != Some(pair(field("margins"))) {
                failures.push(format!("{line}\n    OTW: {:?}", font_margins(&font, None, (0, 0))));
            }
            fonts.insert((words[1].to_string(), size), font);
            continue;
        }
        let Some((way, kind)) = words[0].split_once(' ') else { continue };
        if !matches!(way, "set" | "use" | "shrunk") {
            continue;
        }
        let inset = match kind.trim() {
            "plain" => 0,
            "border" => 2,
            _ => 1,
        };
        let mut numbers = words[2].split_whitespace();
        let size: i32 = numbers.next().unwrap().parse().unwrap();
        let font = &fonts[&(words[1].to_string(), size)];
        let own = font_margins(font, None, (0, 0)).unwrap();
        let rest: Vec<&str> = numbers.skip(1).collect();
        for cell in rest.chunks(2) {
            // W: C,L,R,ML,MR
            let width = cell[0].trim_end_matches(':');
            let values: Vec<i32> = cell[1].split(',').map(|v| v.parse().unwrap()).collect();
            let room = (values[0] > 0).then(|| values[0] - 2 * inset);
            // Shrunk, it had the font's margins; made at that width,
            // none.
            let current = if way == "shrunk" { own } else { (0, 0) };
            checked += 1;
            let got = font_margins(font, room, current);
            if got != Some((values[3], values[4])) {
                failures.push(format!("{way} {kind} {} {size} width {width}: Windows {:?}, OTW {got:?}", words[1], (values[3], values[4])));
            }
        }
    }
    assert!(failures.is_empty(), "{} of {checked} differ:\n{}", failures.len(), failures.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
    assert_eq!(checked, 54 + 54 * 9 * 89);
}

/// #1000 (run 50504227192, `testdata/margin987-windows.txt`): EM_GETRECT's
/// left and right of Windows' single-line edits 2 to 90 wide with no
/// border, WS_BORDER and WS_EX_CLIENTEDGE in nine fonts at six sizes,
/// made at that width or made 300 wide and shrunk to it, given each
/// row's client area and margins: all 43254 places, the 1661 where
/// the margins do not fit the client area (the client area inside
/// the inset) or it is empty (the width it had, or 80) among them.
#[test]
fn a_narrow_edits_formatting_rectangle_is_windows() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let (mut checked, mut failures) = (0, Vec::new());
    let mut hwnd = 0x400;
    for line in include_str!("../testdata/margin987-windows.txt").lines() {
        let words: Vec<&str> = line.split('"').collect();
        let Some((way, kind)) = words[0].split_once(' ') else { continue };
        if !matches!(way, "set" | "use" | "shrunk") {
            continue;
        }
        let (ex_style, border, edges) = match kind.trim() {
            "plain" => (0, false, 0),
            "border" => (0, true, 0),
            _ => (0x200, false, 4),
        };
        let numbers: Vec<&str> = words[2].split_whitespace().collect();
        for cell in numbers[2..].chunks(2) {
            // W: C,L,R,ML,MR
            let v: Vec<i32> = cell[1].split(',').map(|v| v.parse().unwrap()).collect();
            hwnd += 4;
            let made = if way == "shrunk" { 300 } else { v[0] + edges };
            let mut window = crate::win32::GuestWindow { hwnd, class: "Edit".into(), style: 0x80, ex_style, width: made, height: 26, ..Default::default() };
            window.control.border = border;
            ctx.shared.borrow_mut().gui.windows.push(window);
            let size = |memory: &mut Sparse, width: i32| {
                ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().width = width;
                let client = client_size(ctx.shared.borrow().gui.window(hwnd).unwrap()).0;
                edit_proc(&ctx, memory, hwnd, user::WM_SIZE, 0, make_long(client, 20));
            };
            size(&mut memory, made);
            ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().control.margins = Some((v[3], v[4]));
            size(&mut memory, v[0] + edges);
            assert_eq!(client_size(ctx.shared.borrow().gui.window(hwnd).unwrap()).0, v[0], "{line}");
            edit_proc(&ctx, &mut memory, hwnd, 0x00B2, 0, 0x5000);
            let bytes = memory.read_bytes(0x5000, 16).unwrap();
            let got = (i32::from_le_bytes(bytes[0..4].try_into().unwrap()), i32::from_le_bytes(bytes[8..12].try_into().unwrap()));
            checked += 1;
            if got != (v[1], v[2]) {
                failures.push(format!("{way} {kind} {} {} {}: Windows {:?}, OTW {got:?}", words[1], numbers[0], cell[0], (v[1], v[2])));
            }
            ctx.shared.borrow_mut().gui.windows.pop();
        }
    }
    assert!(failures.is_empty(), "{} of {checked} differ:\n{}", failures.len(), failures.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
    assert_eq!(checked, 54 * 9 * 89);
}

/// #862 (run 50366315121): EM_SETMARGINS in the System font: one side
/// alone; EC_USEFONTINFO gives a raster font's, none; WM_SETFONT of a
/// raster font leaves the margins as they are.
#[test]
fn a_raster_fonts_edit_has_the_margins_it_is_given() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let hwnd = edit_with_font(&ctx, &mut memory, 0x80, 146, 20, 0, b"abcdef");
    let state = |memory: &mut Sparse| {
        edit_proc(&ctx, memory, hwnd, 0x00B2, 0, 0x5000);
        let bytes = memory.read_bytes(0x5000, 16).unwrap();
        let rect: Vec<i32> = bytes.chunks(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        let margins = edit_proc(&ctx, memory, hwnd, 0x00D4, 0, 0);
        ((margins & 0xFFFF, margins >> 16), (rect[0], rect[1], rect[2], rect[3]))
    };
    assert_eq!(state(&mut memory), ((0, 0), (1, 1, 145, 17)));
    edit_proc(&ctx, &mut memory, hwnd, 0x00D3, 1, make_long(5, 9));
    assert_eq!(state(&mut memory), ((5, 0), (6, 1, 145, 17)));
    edit_proc(&ctx, &mut memory, hwnd, 0x00D3, 3, make_long(0xFFFF, 0xFFFF));
    assert_eq!(state(&mut memory), ((0, 0), (1, 1, 145, 17)));
    edit_proc(&ctx, &mut memory, hwnd, 0x00D3, 3, make_long(5, 9));
    assert_eq!(state(&mut memory), ((5, 9), (6, 1, 136, 17)));
    edit_proc(&ctx, &mut memory, hwnd, 0x00D3, 2, make_long(7, 3));
    assert_eq!(state(&mut memory), ((5, 3), (6, 1, 142, 17)));
    let raster = font_handle(&ctx, "MS Sans Serif", -11);
    edit_proc(&ctx, &mut memory, hwnd, WM_SETFONT, raster, 0);
    assert_eq!(state(&mut memory).0, (5, 3), "a raster font leaves them");
}

/// #862 (run 50366315121): a right-to-left reading edit's line is
/// laid out as a right-to-left paragraph. Windows, the System font,
/// WS_EX_CLIENTEDGE | WS_EX_RTLREADING, "abcde.": the full stop is
/// at the line's left, 1..5, and the letters after it, so
/// EM_POSFROMCHAR 0..5 says 5, 13, 21, 28, 36, 44 and
/// EM_CHARFROMPOS 6 at x 0, 5 at 4, 0 at 6, 1 at 9, 2 at 17, 3 at
/// 25, 4 at 32, 5 at 40 and 0 at 45. "(abc)" shows ")abc(" (Arial:
/// its characters at 41, 36, 19, 28, 36 from x 5): character 0 at
/// the line's right end, 1 and 4 a bracket's width left of it.
#[test]
fn an_rtl_reading_edit_orders_its_line_as_a_right_to_left_paragraph() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let rtl_edit = |memory: &mut Sparse, text: &[u8]| {
        let hwnd = edit_with_font(&ctx, memory, 0x80, 146, 20, 0, text);
        ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().ex_style |= 0x2000;
        hwnd
    };
    let x = |memory: &mut Sparse, hwnd: u32, at: u32| edit_proc(&ctx, memory, hwnd, 0x00D6, at, 0) as u16 as i16 as i32;
    let hit = |memory: &mut Sparse, hwnd: u32, x: i32| edit_proc(&ctx, memory, hwnd, 0x00D7, 0, make_long(x, 8)) & 0xFFFF;
    let stop = rtl_edit(&mut memory, b"abcde.");
    assert_eq!((0..6).map(|at| x(&mut memory, stop, at)).collect::<Vec<_>>(), [5, 13, 21, 28, 36, 44]);
    assert_eq!([0, 4, 6, 9, 17, 25, 32, 40, 45].map(|at| hit(&mut memory, stop, at)), [6, 5, 0, 1, 2, 3, 4, 5, 0]);
    // (The full stop has the pixels after 1 up to 5: Windows turns
    // to 5 at 4 and to 0 at 6.)
    assert_eq!([1, 3, 5, 44].map(|at| hit(&mut memory, stop, at)), [6, 6, 5, 5]);
    let font = EditFont::of(&ctx.shared.borrow(), 0);
    let (bracket, letters) = (font.advance(b'('), font.width(b"abc"));
    let brackets = rtl_edit(&mut memory, b"(abc)");
    let end = 1 + 2 * bracket + letters;
    assert_eq!((0..5).map(|at| x(&mut memory, brackets, at)).collect::<Vec<_>>(), [end, end - bracket, 1 + bracket + font.advance(b'a'), 1 + bracket + font.width(b"ab"), end - bracket]);
    // (The pixel between "c" and the bracket after it is c's end, 4,
    // as Windows' 36; the line's right edge is the bracket's, 0.)
    assert_eq!((hit(&mut memory, brackets, 0), hit(&mut memory, brackets, end), hit(&mut memory, brackets, end - bracket), hit(&mut memory, brackets, end - bracket + 1), hit(&mut memory, brackets, bracket)), (5, 0, 4, 1, 4));
    // A line break's characters are at their line's end, the left:
    // Windows' "ab.\r\ncd!" has 3 and 4 at x 5 of the first line.
    let lines = rtl_edit(&mut memory, b"");
    ctx.shared.borrow_mut().gui.window_mut(lines).unwrap().style |= 0x4;
    let _ = memory.write_bytes(0x3000, b"ab.\r\ncd!\0");
    edit_proc(&ctx, &mut memory, lines, WM_SETTEXT, 0, 0x3000);
    let place = |memory: &mut Sparse, at: u32| {
        let at = edit_proc(&ctx, memory, lines, 0x00D6, at, 0);
        (at as u16 as i16 as i32, (at >> 16) as u16 as i16 as i32)
    };
    let stop_width = font.advance(b'.');
    assert_eq!([0, 2, 3, 4].map(|at| place(&mut memory, at)), [(1 + stop_width, 1), (1 + stop_width + font.width(b"ab"), 1), (1, 1), (1, 1)]);
    assert_eq!(place(&mut memory, 5), (1 + font.advance(b'!'), 1 + font.height));
    // Numbers before letters swap: "12 abc" shows "abc 12".
    let numbers = rtl_edit(&mut memory, b"12 abc");
    assert_eq!(x(&mut memory, numbers, 0), 1 + letters + font.advance(b' '));
    assert_eq!(x(&mut memory, numbers, 4), 1 + font.advance(b'a'));
    // Letters and what is between them stay: "ab, cd".
    let plain = rtl_edit(&mut memory, b"ab, cd");
    assert_eq!((0..6).map(|at| x(&mut memory, plain, at)).collect::<Vec<_>>(), (0..6).map(|at| 1 + font.width(&b"ab, cd"[..at])).collect::<Vec<_>>());
}

/// #481: EM_SETMARGINS sets either margin or both (EC_USEFONTINFO:
/// the font's); a raster font (MS Sans Serif) or none keeps OTW's
/// bitmap face and its pixel either side.
#[test]
fn edit_margins_and_raster_fonts_keep_the_bitmap_face() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let raster = font_handle(&ctx, "MS Sans Serif", -11);
    let hwnd = edit_with_font(&ctx, &mut memory, 0, 200, 21, raster, b"Wil");
    let face = ctx.shared.borrow().gdi.font(raster).face();
    let font = EditFont::of(&ctx.shared.borrow(), raster);
    assert!(!font.truetype);
    assert_eq!((font.width(b"Wil"), font.height), (face.text_width(b"Wil"), face.height));
    // (No margins of its own: the pixel is the client edge's, #862.)
    assert_eq!(edit_proc(&ctx, &mut memory, hwnd, 0x00D4, 0, 0), make_long(0, 0));
    let x = |memory: &mut Sparse| edit_proc(&ctx, memory, hwnd, 0x00D6, 2, 0) as u16 as i32;
    assert_eq!(x(&mut memory), 1 + face.text_width(b"Wi"));
    // EC_LEFTMARGIN alone.
    edit_proc(&ctx, &mut memory, hwnd, 0x00D3, 1, make_long(6, 9));
    assert_eq!(edit_proc(&ctx, &mut memory, hwnd, 0x00D4, 0, 0), make_long(6, 0));
    assert_eq!(x(&mut memory), 1 + 6 + face.text_width(b"Wi"));
    edit_proc(&ctx, &mut memory, hwnd, 0x00D3, 3, make_long(4, 9));
    assert_eq!(edit_proc(&ctx, &mut memory, hwnd, 0x00D4, 0, 0), make_long(4, 9));
    // EM_GETRECT: inside the margins.
    edit_proc(&ctx, &mut memory, hwnd, 0x00B2, 0, 0x5000);
    let rect = memory.read_bytes(0x5000, 16).unwrap();
    let rect: Vec<i32> = rect.chunks(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    assert_eq!((rect[0], rect[2]), (1 + 4, 200 - 1 - 9));
    if let Some((handle, font)) = dejavu(&ctx) {
        // EC_USEFONTINFO for both: the font's margins (which
        // WM_SETFONT gave it too).
        edit_proc(&ctx, &mut memory, hwnd, WM_SETFONT, handle, 0);
        let edit_font = EditFont::of(&ctx.shared.borrow(), handle);
        let sides = font_margins(&edit_font, None, (0, 0)).unwrap();
        assert_eq!(edit_proc(&ctx, &mut memory, hwnd, 0x00D4, 0, 0), make_long(sides.0, sides.1));
        edit_proc(&ctx, &mut memory, hwnd, 0x00D3, 3, make_long(0, 0));
        edit_proc(&ctx, &mut memory, hwnd, 0x00D3, 3, make_long(0xFFFF, 0xFFFF));
        assert_eq!(edit_proc(&ctx, &mut memory, hwnd, 0x00D4, 0, 0), make_long(sides.0, sides.1));
        assert_eq!(x(&mut memory), 1 + sides.0 + font.ansi_width(b"Wi"));
        // EC_USEFONTINFO as wParam: both flags, lParam's widths.
        edit_proc(&ctx, &mut memory, hwnd, 0x00D3, 0xFFFF, 0);
        assert_eq!(edit_proc(&ctx, &mut memory, hwnd, 0x00D4, 0, 0), make_long(0, 0));
    }
    // No font: the System font, a bitmap face too (#549).
    assert!(!EditFont::of(&ctx.shared.borrow(), 0).truetype);
}

/// #696: an edit in a bitmap face (Windows 95 Notepad's System font)
/// holding a character its code page lacks (Polish typed under the
/// Polish layout) measures and draws it in the TrueType font standing
/// in for the face, not as '?'.
#[test]
fn a_bitmap_face_edit_draws_what_its_code_page_lacks_in_truetype() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let font = EditFont::of(&ctx.shared.borrow(), 0);
    assert!(!font.truetype);
    let Some(stand_in) = font.font.clone() else {
        eprintln!("skipping: no TrueType font in the fonts folder");
        return;
    };
    assert!(font.lacks(0x0105), "a with ogonek is not in Windows-1252");
    assert!(!font.lacks(u16::from(b'a')) && !font.lacks(u16::from(b'?')) && !font.lacks(0x20AC));
    assert_eq!(font.unit_advance(&[0x0105], 0), stand_in.char_advance(0x0105));
    let paint = |memory: &mut Sparse, units: &[u16]| {
        let hwnd = edit_with_font(&ctx, memory, 0x4, 60, 30, 0, b"x");
        edit_set_text(&ctx, hwnd, units.to_vec());
        let target = ctx.shared.borrow_mut().gdi.insert(GdiObject::Bitmap(gdi::Bitmap { surface: gfx::Surface::new(60, 30, 24), dib: None }));
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| gdi::dispatch(&ctx, memory, &crate::kernel::pe::ImportName::ByName(name.into()), args).unwrap().value;
        let hdc = call(memory, "CreateCompatibleDC", &[0]);
        call(memory, "SelectObject", &[hdc, target]);
        edit_paint(&ctx, memory, hwnd, hdc);
        let shared = ctx.shared.borrow();
        let s = shared.gdi.bitmap_surface(target).unwrap();
        (0..30).flat_map(|y| (0..60).map(move |x| (x, y))).map(|(x, y)| s.get(x, y).unwrap()).collect::<Vec<_>>()
    };
    let ogonek = paint(&mut memory, &[0x0105]);
    let question = paint(&mut memory, &[u16::from(b'?')]);
    let background = ogonek[ogonek.len() - 1];
    assert!(ogonek.iter().any(|&p| p != background), "the a with ogonek is drawn");
    assert_ne!(ogonek, question, "the a with ogonek is not drawn as '?'");
}

/// #1227: an edit in a raster font with no height has the 16 pixel face's
/// lines (the cell of 16 Windows gives it), and measures what the face
/// lacks in the TrueType font GDI draws it with (`mixed::fallback_logfont`,
/// that cell), not at another size.
#[test]
fn a_raster_font_without_a_height_measures_what_it_lacks_at_the_cell_it_draws() {
    let ctx = ApiContext::default();
    let lf = gdi::LogFont { height: 0, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: b"MS Sans Serif".to_vec() };
    let handle = ctx.shared.borrow_mut().gdi.insert(GdiObject::Font(lf.clone()));
    let font = EditFont::of(&ctx.shared.borrow(), handle);
    assert!(!font.truetype);
    assert_eq!((font.height, font.face.height), (16, 16));
    let Some(stand_in) = font.font.clone() else {
        eprintln!("skipping: no TrueType font in the fonts folder");
        return;
    };
    let drawn = crate::win32::ttfont::Font::realize(&ctx.shared.borrow().ttfont, &crate::win32::gdi::mixed::fallback_logfont(font.face, &lf)).unwrap();
    assert_eq!((stand_in.ppem, stand_in.text_metrics().height), (drawn.ppem, drawn.text_metrics().height));
    assert_eq!(stand_in.text_metrics().height, 16, "the face's cell, not the 16 pixel em's");
    assert_eq!(font.unit_advance(&[0x0105], 0), drawn.char_advance(0x0105));
}

/// #811: an edit in a bitmap face on a mirrored DC (a mirrored
/// window's) draws its line where ExtTextOut draws it: the
/// unmirrored picture moved to the mirrored place, its selected "a"
/// still before "b", not run off its right edge.
#[test]
fn a_mirrored_edit_draws_its_line_at_the_mirrored_place_in_order() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let (w, h) = (60, 20);
    let paint = |memory: &mut Sparse, layout: u32| {
        let hwnd = edit_with_font(&ctx, memory, 0, w, h, 0, b"ab");
        ctx.shared.borrow_mut().gui.focus_hwnd = hwnd;
        if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
            window.control.anchor = 0;
            window.control.caret = 1;
        }
        let target = ctx.shared.borrow_mut().gdi.insert(GdiObject::Bitmap(gdi::Bitmap { surface: gfx::Surface::new(w, h, 24), dib: None }));
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| gdi::dispatch(&ctx, memory, &crate::kernel::pe::ImportName::ByName(name.into()), args).unwrap().value;
        let hdc = call(memory, "CreateCompatibleDC", &[0]);
        call(memory, "SelectObject", &[hdc, target]);
        call(memory, "SetLayout", &[hdc, layout]);
        edit_paint(&ctx, memory, hwnd, hdc);
        let shared = ctx.shared.borrow();
        let s = shared.gdi.bitmap_surface(target).unwrap();
        (0..h).map(|y| (0..w).map(|x| s.get(x, y).unwrap()).collect::<Vec<_>>()).collect::<Vec<_>>()
    };
    let plain = paint(&mut memory, 0);
    let mirrored = paint(&mut memory, 1);
    let background = plain[h as usize - 1][w as usize - 1];
    let columns = |picture: &[Vec<gfx::Rgb>]| -> Vec<i32> { (0..w).filter(|&x| picture.iter().any(|row| row[x as usize] != background)).collect() };
    let (ink, mirrored_ink) = (columns(&plain), columns(&mirrored));
    let (first, last) = (ink[0], *ink.last().unwrap());
    assert!(last < w / 2, "unmirrored at the left: {ink:?}");
    // The run [m, m + width) is the device's [w - m - width, w - m).
    let margin = first;
    let shift = mirrored_ink[0] - first;
    assert!(mirrored_ink[0] > w / 2, "mirrored at the right: {mirrored_ink:?}");
    assert_eq!(*mirrored_ink.last().unwrap(), last + shift);
    for (y, row) in plain.iter().enumerate() {
        for x in first..=last {
            assert_eq!(row[x as usize], mirrored[y][(x + shift) as usize], "the same picture moved ({x}, {y}), margin {margin}");
        }
    }
}

/// #481: an edit control in a TrueType font draws its text with that
/// face where it measures it: the ink of "W" spans its advance after
/// the margin, and the caret stands at the end of the text.
#[test]
fn an_edit_in_a_truetype_font_draws_where_it_measures() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let Some((handle, font)) = dejavu(&ctx) else { return };
    let hwnd = edit_with_font(&ctx, &mut memory, 0x4, 80, 30, handle, b"W");
    no_border(&ctx, hwnd);
    ctx.shared.borrow_mut().gui.focus_hwnd = hwnd;
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        w.control.caret = 1;
        w.control.anchor = 1;
    }
    let target = ctx.shared.borrow_mut().gdi.insert(GdiObject::Bitmap(gdi::Bitmap { surface: gfx::Surface::new(80, 30, 24), dib: None }));
    let call = |memory: &mut Sparse, name: &str, args: &[u32]| gdi::dispatch(&ctx, memory, &crate::kernel::pe::ImportName::ByName(name.into()), args).unwrap().value;
    let hdc = call(&mut memory, "CreateCompatibleDC", &[0]);
    call(&mut memory, "SelectObject", &[hdc, target]);
    edit_paint(&ctx, &mut memory, hwnd, hdc);
    let shared = ctx.shared.borrow();
    let s = shared.gdi.bitmap_surface(target).unwrap();
    let background = s.get(79, 29).unwrap();
    let margin = EditFont::of(&shared, handle).average / 2;
    let advance = font.char_advance('W' as u32);
    let inked: Vec<i32> = (0..80).filter(|&x| (0..30).any(|y| s.get(x, y) != Some(background))).collect();
    let caret = margin + advance;
    let ink: Vec<i32> = inked.iter().copied().filter(|&x| x != caret).collect();
    assert!(ink.first().is_some_and(|&x| x >= margin - 1), "{ink:?} starts at the margin {margin}");
    assert!(ink.last().is_some_and(|&x| x < margin + advance), "{ink:?} ends within W's advance {advance}");
    assert!(ink.last().unwrap() - ink.first().unwrap() >= advance - 3, "W is TrueType wide: {ink:?}");
    // The caret, a line of the font's cell after the W: the system
    // caret, which the desktop draws (#630), none drawn here.
    let column = (0..30).filter(|&y| s.get(caret, y) == Some(0)).count() as i32;
    assert_eq!(column, 0, "no caret of its own");
    drop(shared);
    edit_place_caret(&ctx, hwnd);
    let (owner, x, _, width, height, shown) = ctx.shared.borrow().gui.caret;
    assert_eq!((owner, x, width, height, shown), (hwnd, caret, 1, font.text_metrics().height, true));
}

/// Win95 Notepad hands a whole loaded file to its edit control
/// (EM_SETHANDLE); WM_SETTEXT and EM_REPLACESEL take long text as well.
#[test]
fn edit_controls_take_text_longer_than_a_page() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let hwnd = 0x200;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
        hwnd,
        class: "Edit".into(),
        style: 0x0000_0004, // ES_MULTILINE
        width: 400,
        height: 300,
        ..Default::default()
    });
    let length = |ctx: &ApiContext| ctx.shared.borrow().gui.window(hwnd).map(|w| w.text.len()).unwrap();
    let text = vec![b'x'; 10452];
    let _ = memory.write_bytes(0x0080_2010, &[&text[..], b"\0"].concat());
    edit_proc(&ctx, &mut memory, hwnd, 0x00BC, 0x0080_2010, 0); // EM_SETHANDLE
    assert_eq!(length(&ctx), 10452);
    edit_proc(&ctx, &mut memory, hwnd, WM_SETTEXT, 0, 0x0080_2010);
    assert_eq!(length(&ctx), 10452);
    edit_proc(&ctx, &mut memory, hwnd, 0x00C2, 0, 0x0080_2010); // EM_REPLACESEL
    assert!(length(&ctx) >= 10452);
}

/// #661: EM_SETHANDLE's buffer is an HLOCAL, often LMEM_MOVEABLE (its
/// text where the handle says); EM_GETHANDLE gives a moveable one,
/// its text read with LocalLock.
#[test]
fn an_edit_controls_buffer_is_a_moveable_local_block() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let hwnd = 0x200;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
        hwnd,
        class: "Edit".into(),
        style: 0x0000_0004, // ES_MULTILINE
        width: 400,
        height: 300,
        ..Default::default()
    });
    let local = crate::win32::kernel32::global_alloc(&ctx, &mut memory, false, 0x2, 16);
    let (data, _) = ctx.shared.borrow().heap.global_data(local).unwrap();
    let _ = memory.write_bytes(data, b"from a handle\0");
    edit_proc(&ctx, &mut memory, hwnd, 0x00BC, local, 0); // EM_SETHANDLE
    assert_eq!(ctx.shared.borrow().gui.window(hwnd).unwrap().text, b"from a handle".to_vec());
    let got = edit_proc(&ctx, &mut memory, hwnd, 0x00BD, 0, 0); // EM_GETHANDLE
    let heap = ctx.shared.borrow().heap.same();
    assert!(heap.moveable(got).is_some(), "LMEM_MOVEABLE");
    let (text, _) = heap.global_data(got).unwrap();
    assert_eq!(crate::kernel::memory::read_long_cstr(&mut memory, text), b"from a handle".to_vec());
}

/// #1117: an edit measures its font once, when it is given it, not on
/// every message: typing, painting, moving the caret and asking where
/// characters are reuse the font measured, which places and draws its
/// text as the font measured afresh does. A font is measured again when
/// its handle names another (WM_SETFONT, a handle deleted and handed out
/// again, #1466) or the program adds or removes a font.
#[test]
fn an_edit_measures_its_font_once_not_on_every_message() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let Some((handle, _)) = dejavu(&ctx) else { return };
    let hwnd = edit_with_font(&ctx, &mut memory, 0x4, 300, 60, handle, b"");
    ctx.shared.borrow_mut().gui.focus_hwnd = hwnd;
    let send = |memory: &mut Sparse, msg: u32, wparam: u32, lparam: u32| edit_proc(&ctx, memory, hwnd, msg, wparam, lparam);
    let measured = || ctx.shared.borrow().edit_fonts.measured();
    let call = |memory: &mut Sparse, name: &str, args: &[u32]| gdi::dispatch(&ctx, memory, &crate::kernel::pe::ImportName::ByName(name.into()), args).unwrap().value;
    let painted = |memory: &mut Sparse| {
        let target = ctx.shared.borrow_mut().gdi.insert(GdiObject::Bitmap(gdi::Bitmap { surface: gfx::Surface::new(304, 64, 24), dib: None }));
        let hdc = call(memory, "CreateCompatibleDC", &[0]);
        call(memory, "SelectObject", &[hdc, target]);
        edit_paint(&ctx, memory, hwnd, hdc);
        let shared = ctx.shared.borrow();
        let s = shared.gdi.bitmap_surface(target).unwrap();
        (0..64).flat_map(|y| (0..304).map(move |x| (x, y))).map(|(x, y)| s.get(x, y)).collect::<Vec<_>>()
    };
    let positions = |memory: &mut Sparse| (0..=24).map(|index| send(memory, 0x00D6, index, 0)).collect::<Vec<u32>>();
    let start = measured();
    // Typed: letters, a tab, digits, punctuation and a code page letter.
    for &byte in b"Wil\tmm AVA 1/2, \xE9t\xE9!" {
        send(&mut memory, 0x0100, 0x41, 1);
        send(&mut memory, 0x0102, u32::from(byte), 1);
        send(&mut memory, 0x0101, 0x41, 0xC000_0001);
    }
    send(&mut memory, 0x0100, 0x25, 1); // VK_LEFT
    send(&mut memory, 0x00B0, 0, 0); // EM_GETSEL
    send(&mut memory, 0x00B1, 1, 4); // EM_SETSEL
    let at = positions(&mut memory);
    let pixels = painted(&mut memory);
    edit_place_caret(&ctx, hwnd);
    assert_eq!(measured(), start, "nothing measured the font again");
    // The font measured afresh places and draws the text the same.
    {
        let shared = ctx.shared.borrow();
        let (kept, fresh) = (EditFont::of(&shared, handle), EditFont::measure(&shared, handle));
        assert_eq!((kept.advances, kept.height, kept.average, kept.bearings), (fresh.advances, fresh.height, fresh.average, fresh.bearings));
    }
    ctx.shared.borrow_mut().edit_fonts = Default::default();
    assert_eq!(positions(&mut memory), at);
    assert!(painted(&mut memory) == pixels, "drawn as by the font measured afresh");
    assert_eq!(measured(), 1, "measured once more, after it was forgotten");
    // Another font: measured once, however many messages follow; the
    // first one again is measured no more.
    let mono = font_handle(&ctx, "DejaVu Sans Mono", -16);
    send(&mut memory, WM_SETFONT, mono, 0);
    let mono_at = positions(&mut memory);
    painted(&mut memory);
    assert_eq!(measured(), 2, "WM_SETFONT measures the new font once");
    assert_ne!(mono_at, at, "in the new font's advances");
    send(&mut memory, WM_SETFONT, handle, 0);
    assert_eq!(positions(&mut memory), at);
    assert_eq!(measured(), 2);
    // The handle names another font (deleted and handed out again):
    // measured afresh, at its size.
    let small = crate::win32::gdi::LogFont { height: -10, ..ctx.shared.borrow().gdi.font(handle) };
    ctx.shared.borrow_mut().gdi.objects.insert(handle, GdiObject::Font(small));
    let small_at = positions(&mut memory);
    assert_eq!(measured(), 3);
    assert_ne!(small_at, at);
    // A font the program adds may be the one a LOGFONT selects.
    ctx.shared.borrow_mut().ttfont.add_file_faces("added.ttf", false, Vec::new());
    assert_eq!(positions(&mut memory), small_at);
    assert_eq!(measured(), 4);
}

/// #1539: a notch of the wheel over a multiline edit scrolls the lines
/// SPI_GETWHEELSCROLLLINES says (three), a page for WHEEL_PAGESCROLL,
/// none for 0, never more than a page; turns of less than a notch add up.
#[test]
fn the_wheel_scrolls_an_edit_the_lines_the_setting_says() {
    let lines: Vec<String> = (0..60).map(|i| format!("line {i}")).collect();
    let text = lines.join("\r\n");
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let height = edit_font(&ctx.shared.borrow(), &crate::win32::GuestWindow::default()).height;
    let hwnd = edit_with_font(&ctx, &mut memory, 0x4, 300, 5 * height, 0, text.as_bytes());
    let top = |ctx: &ApiContext| ctx.shared.borrow().gui.window(hwnd).unwrap().control.scroll_line;
    let wheel = |ctx: &ApiContext, memory: &mut Sparse, delta: i16| {
        edit_proc(ctx, memory, hwnd, 0x020A, u32::from(delta as u16) << 16, 0);
    };
    let from = |ctx: &ApiContext, line: i32| {
        ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().control.scroll_line = line;
    };
    let set = |ctx: &ApiContext, value: Option<u32>| {
        ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::user::KeptParameters>().wheel_lines = value;
    };
    for (setting, down, up) in [(None, 33, 27), (Some(1), 31, 29), (Some(5), 35, 25), (Some(1000), 35, 25), (Some(u32::MAX), 35, 25), (Some(0), 30, 30)] {
        set(&ctx, setting);
        from(&ctx, 30);
        wheel(&ctx, &mut memory, -120);
        assert_eq!(top(&ctx), down, "{setting:?} a notch down");
        from(&ctx, 30);
        wheel(&ctx, &mut memory, 120);
        assert_eq!(top(&ctx), up, "{setting:?} a notch up");
    }
    // Half notches add up to a line's worth (3 lines: 40 a line).
    set(&ctx, None);
    from(&ctx, 30);
    for expect in [30, 31, 31, 32, 32, 33] {
        wheel(&ctx, &mut memory, -20);
        assert_eq!(top(&ctx), expect);
    }
    // The other direction starts again.
    wheel(&ctx, &mut memory, -20);
    wheel(&ctx, &mut memory, 20);
    assert_eq!(top(&ctx), 33);
    wheel(&ctx, &mut memory, 20);
    assert_eq!(top(&ctx), 32);
}

/// #1606: what EM_SETSEL selects and answers, measured on Windows
/// Server 2025 and 2022 alike (edit1606.c, run 51319473936): after a
/// selection set before, the one asked; then where a further
/// EM_SETSEL(-1, 0) leaves the caret, and the first line shown after
/// EM_SETSEL (a multiline edit does not scroll) and after EM_SCROLLCARET
/// (one without ES_AUTOVSCROLL does not either). Windows had 3 lines
/// showing.
#[test]
fn em_setsel_selects_answers_and_leaves_the_caret_as_on_windows() {
    const ROUND: &str = include_str!("../testdata/edit1606-windows.txt");
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let height = edit_font(&ctx.shared.borrow(), &crate::win32::GuestWindow::default()).height;
    let single: String = "abcdefghijklmnopqrstuvwxyz0123456789".repeat(2);
    let multi = (0..30).map(|i| format!("line {i:02}")).collect::<Vec<_>>().join("\r\n");
    let kinds = [("single", 0x80, single), ("multi", 0xC4, multi.clone()), ("multinoscroll", 0x4, multi)];
    let edits: Vec<(&str, u32)> = kinds.iter().map(|(kind, style, text)| (*kind, edit_with_font(&ctx, &mut memory, *style, 116, 3 * height, 0, text.as_bytes()))).collect();
    let number = |text: &str| text.parse::<i64>().unwrap() as u32;
    let pair = |text: &str, by: char| {
        let (a, b) = text.split_once(by).unwrap();
        (number(a), number(b))
    };
    let field = |line: &str, key: &str| line.split_whitespace().find_map(|w| w.strip_prefix(key)).unwrap().to_owned();
    let mut replayed = 0;
    for line in ROUND.lines().filter(|l| l.contains(" f=1 ")) {
        let words: Vec<&str> = line.split_whitespace().collect();
        let hwnd = edits.iter().find(|e| e.0 == words[0]).unwrap().1;
        let (before, asked) = (pair(&field(line, "pre="), ','), pair(words[3].trim_end_matches(':'), ','));
        let send = |memory: &mut Sparse, message: u32, (wparam, lparam): (u32, u32)| edit_proc(&ctx, memory, hwnd, message, wparam, lparam);
        let top = || ctx.shared.borrow().gui.window(hwnd).unwrap().control.scroll_line;
        let selection = |memory: &mut Sparse| {
            let got = send(memory, 0x00B0, (0, 0));
            format!("{}..{}", got & 0xFFFF, got >> 16)
        };
        send(&mut memory, 0x00B1, (0, 0));
        send(&mut memory, 0x00B7, (0, 0));
        send(&mut memory, 0x00B1, before);
        let first = top();
        let res = send(&mut memory, 0x00B1, asked);
        assert_eq!(format!("res={res}"), words[4], "{line}");
        assert_eq!(selection(&mut memory), field(line, "sel="), "{line}");
        let (f0, f1, f2) = {
            let shown = field(line, "first=");
            let v: Vec<i32> = shown.split('>').map(|n| n.parse().unwrap()).collect();
            (v[0], v[1], v[2])
        };
        if words[0] != "single" {
            // (A single-line edit's first visible line is always 0.)
            assert_eq!(f0, f1, "{line}");
            assert_eq!(top(), first, "EM_SETSEL does not scroll: {line}");
            send(&mut memory, 0x00B7, (0, 0));
            assert_eq!(top(), f2, "after EM_SCROLLCARET: {line}");
        }
        send(&mut memory, 0x00B1, (u32::MAX, 0));
        assert_eq!(selection(&mut memory), field(line, "dsel="), "the caret: {line}");
        replayed += 1;
    }
    assert_eq!(replayed, 3 * 6 * 18);
}

/// EM_GETSEL of a selection past 65535 (edit1606.c rounds g1608 and
/// h1608, Windows Server 2025 and 2022, runs 51329378021 and 51331665017,
/// #1608): the DWORDs get the positions whole, the answer is MAKELONG of
/// the two cut to 16 bits each (10..70000 as 0x1170000A, 65535..65536 as
/// 0xFFFF), and a 64-bit program gets it as a LONG sign-extended
/// (2..40000 as 0xFFFFFFFF9C400002; 2..32767 as 0x7FFF0002).
#[test]
fn em_getsel_answers_makelong_of_the_positions_cut_to_16_bits_as_on_windows() {
    const ROUND: &str = include_str!("../testdata/edit1606-windows.txt");
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut memory = Sparse::default();
    let hwnd = edit_with_font(&ctx, &mut memory, 0x80, 116, 20, 0, b"");
    edit_proc(&ctx, &mut memory, hwnd, 0x00C5, 0, 0); // EM_SETLIMITTEXT
    let text: Vec<u8> = (0..70_000).map(|i| b'a' + (i % 26) as u8).collect();
    let _ = memory.write_bytes(0x10_0000, &[&text[..], b"\0"].concat());
    edit_proc(&ctx, &mut memory, hwnd, WM_SETTEXT, 0, 0x10_0000);
    assert_eq!(edit_proc(&ctx, &mut memory, hwnd, WM_GETTEXTLENGTH, 0, 0), 70_000);
    let (start_at, end_at) = (0x2000, 0x2004);
    let mut replayed = 0;
    for line in ROUND.lines().filter(|l| l.starts_with("big W edit ") || l.starts_with("sign ")) {
        let words: Vec<&str> = line.split_whitespace().collect();
        let asked = if words[0] == "sign" { words[1] } else { words[4] };
        let (a, b) = asked.trim_end_matches(':').split_once(',').unwrap();
        edit_proc(&ctx, &mut memory, hwnd, 0x00B1, a.parse().unwrap(), b.parse().unwrap());
        let field = |key: &str| line.split_whitespace().find_map(|w| w.strip_prefix(key)).unwrap().to_owned();
        let _ = crate::win32::x64::result_whole(&ctx, 0);
        let low = edit_proc(&ctx, &mut memory, hwnd, 0x00B0, start_at, end_at);
        // (What a 64-bit program's call gets: `result_whole`.)
        let whole = crate::win32::x64::result_whole(&ctx, low);
        assert_eq!(format!("{whole:x}"), field("res="), "{line}");
        if words[0] != "sign" {
            let (s, e) = (memory.read_u32(start_at).unwrap(), memory.read_u32(end_at).unwrap());
            assert_eq!((s.to_string(), e.to_string()), (field("s="), field("e=")), "{line}");
        }
        replayed += 1;
    }
    assert_eq!(replayed, 11 + 5);
}

/// #1878: WM_PAINT with a DC in wParam draws the edit into that DC and
/// leaves the window invalid, as Windows' edit does (winscp1878.c's
/// `wmpaint-dc` lines, Server 2025 and 2022: "22" inked in the DC, the
/// update region still there). The Delphi VCL paints a double-buffered
/// control so: WinSCP's Port number field was drawn into its window,
/// which the VCL had validated, and its memory DC copied over it empty.
#[test]
fn wm_paint_with_a_dc_draws_into_it_and_leaves_the_window_invalid() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    for style in [0x4 | 0x80 | 0x2, 0x80] {
        let hwnd = edit_with_font(&ctx, &mut memory, style, 66, 17, 0, b"22");
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
            w.update = gfx::Region::from_rect(Rect::new(0, 0, 66, 17));
        }
        let target = ctx.shared.borrow_mut().gdi.insert(GdiObject::Bitmap(gdi::Bitmap { surface: gfx::Surface::new(66, 17, 24), dib: None }));
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| gdi::dispatch(&ctx, memory, &crate::kernel::pe::ImportName::ByName(name.into()), args).unwrap().value;
        let hdc = call(&mut memory, "CreateCompatibleDC", &[0]);
        call(&mut memory, "SelectObject", &[hdc, target]);
        call(&mut memory, "PatBlt", &[hdc, 0, 0, 66, 17, 0x0000_0042]);
        assert_eq!(edit_proc(&ctx, &mut memory, hwnd, user::WM_PAINT, hdc, 0), 0);
        let shared = ctx.shared.borrow();
        let s = shared.gdi.bitmap_surface(target).unwrap();
        // (The DC was black: the edit's white background, and its black
        // text in it, columns of both.)
        let pixel = |x: i32, y: i32| s.get(x, y).map_or(0, |p| p & 0xFF_FFFF);
        let glyphs = (0..66).filter(|&x| (1..16).any(|y| pixel(x, y) == 0xFF_FFFF) && (1..16).any(|y| pixel(x, y) == 0)).count();
        assert!(pixel(33, 1) == 0xFF_FFFF && glyphs >= 2, "style {style:#x}: drawn into the DC ({glyphs} glyph columns)");
        assert!(!shared.gui.window(hwnd).unwrap().update.is_empty(), "style {style:#x}: still invalid");
    }
}

/// #1878: EM_SETRECT and EM_SETRECTNP set a multiline edit's formatting
/// rectangle, as Windows (Server 2025 and 2022, x86 and x64,
/// scripts/windows-oracle/winscp1878.c): the rectangle given, the
/// border's inset in from its sides, and from its top and bottom when it
/// is a line and the two insets high; not the margins, though a later
/// EM_SETMARGINS moves it in by what they grow; NULL and WM_SIZE give back
/// the client area's; a relative one (wParam 1) changes nothing; a
/// single-line edit ignores both. Delphi's TUpDownEdit, WinSCP's Port
/// number field, sends EM_SETRECTNP (0, 0, ClientWidth - 19, ClientHeight
/// + 1) to its right-aligned multiline edit: its text ends there, left of
/// the arrows over the edit's right (it drew under them, unseen).
#[test]
fn em_setrect_gives_a_multiline_edit_its_formatting_rectangle_as_on_windows() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let get_rect = |memory: &mut Sparse, hwnd: u32| {
        edit_proc(&ctx, memory, hwnd, 0x00B2, 0, 0x5000);
        let bytes = memory.read_bytes(0x5000, 16).unwrap();
        let got: Vec<i32> = bytes.chunks(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        [got[0], got[1], got[2], got[3]]
    };
    let set_rect = |memory: &mut Sparse, hwnd: u32, msg: u32, relative: u32, rect: Option<[i32; 4]>| {
        let at = rect.map_or(0, |r| {
            let bytes: Vec<u8> = r.iter().flat_map(|v| v.to_le_bytes()).collect();
            memory.write_bytes(0x5100, &bytes).unwrap();
            0x5100
        });
        edit_proc(&ctx, memory, hwnd, msg, relative, at);
    };
    let x_of = |memory: &mut Sparse, hwnd: u32, index: u32| edit_proc(&ctx, memory, hwnd, 0x00D6, index, 0) as u16 as i16 as i32;
    let y_of = |memory: &mut Sparse, hwnd: u32, index: u32| (edit_proc(&ctx, memory, hwnd, 0x00D6, index, 0) >> 16) as u16 as i16 as i32;
    // (ES_MULTILINE | ES_AUTOHSCROLL | ES_RIGHT; the System font, 16 high.)
    const MULTI_RIGHT: u32 = 0x4 | 0x80 | 0x2;
    let edit = |memory: &mut Sparse, hwnd: u32, style: u32, ex_style: u32, border: bool| {
        let edge = if ex_style & 0x200 != 0 { 4 } else { 0 };
        let mut window = crate::win32::GuestWindow { hwnd, class: "Edit".into(), style, ex_style, width: 70 + edge, height: 21 + edge, ..Default::default() };
        window.control.border = border;
        ctx.shared.borrow_mut().gui.windows.push(window);
        memory.write_bytes(0x3000, b"22\0").unwrap();
        edit_proc(&ctx, memory, hwnd, WM_SETTEXT, 0, 0x3000);
    };

    // No edge: the rectangle as given; the line ends at its right.
    edit(&mut memory, 0x400, MULTI_RIGHT, 0, false);
    let default = get_rect(&mut memory, 0x400);
    let advance = x_of(&mut memory, 0x400, 1) - x_of(&mut memory, 0x400, 0);
    assert_eq!(x_of(&mut memory, 0x400, 0), 70 - 2 * advance, "at the client area's right first");
    set_rect(&mut memory, 0x400, 0x00B4, 0, Some([0, 0, 51, 22]));
    assert_eq!(get_rect(&mut memory, 0x400), [0, 0, 51, 22]);
    assert_eq!(x_of(&mut memory, 0x400, 0), 51 - 2 * advance, "ends at the rectangle's right");
    set_rect(&mut memory, 0x400, 0x00B3, 0, Some([5, 3, 40, 18]));
    assert_eq!(get_rect(&mut memory, 0x400), [5, 3, 40, 18]);
    assert_eq!((x_of(&mut memory, 0x400, 0), y_of(&mut memory, 0x400, 0)), (40 - 2 * advance, 3));
    set_rect(&mut memory, 0x400, 0x00B3, 1, Some([2, 1, -3, 0]));
    assert_eq!(get_rect(&mut memory, 0x400), [5, 3, 40, 18], "a relative one changes nothing");
    edit_proc(&ctx, &mut memory, 0x400, 0x00D3, 3, make_long(4, 6));
    assert_eq!(get_rect(&mut memory, 0x400), [9, 3, 34, 18], "margins move it in");
    set_rect(&mut memory, 0x400, 0x00B4, 0, Some([5, 3, 40, 18]));
    assert_eq!(get_rect(&mut memory, 0x400), [5, 3, 40, 18], "and are not applied to a new one");
    assert_eq!(edit_proc(&ctx, &mut memory, 0x400, 0x00D4, 0, 0), make_long(4, 6));
    edit_proc(&ctx, &mut memory, 0x400, 0x00D3, 3, 0);
    edit_proc(&ctx, &mut memory, 0x400, user::WM_SIZE, 0, make_long(70, 21));
    assert_eq!(get_rect(&mut memory, 0x400), default, "a WM_SIZE gives back the client area's");
    set_rect(&mut memory, 0x400, 0x00B4, 0, Some([-5, -4, 200, 100]));
    assert_eq!(get_rect(&mut memory, 0x400), [-5, -4, 200, 100]);
    set_rect(&mut memory, 0x400, 0x00B4, 0, None);
    assert_eq!(get_rect(&mut memory, 0x400), default, "so does NULL");

    // WS_EX_CLIENTEDGE (client area 70 x 21 here): a pixel in, from the
    // top and bottom too when there is room for a line and two pixels.
    edit(&mut memory, 0x500, MULTI_RIGHT, 0x200, false);
    set_rect(&mut memory, 0x500, 0x00B4, 0, Some([0, 0, 51, 22]));
    assert_eq!(get_rect(&mut memory, 0x500), [1, 1, 50, 21]);
    set_rect(&mut memory, 0x500, 0x00B4, 0, Some([5, 3, 40, 18]));
    assert_eq!(get_rect(&mut memory, 0x500), [6, 3, 39, 18], "15 high: no room for 16 and 2");
    set_rect(&mut memory, 0x500, 0x00B4, 0, Some([-5, -4, 200, 100]));
    assert_eq!(get_rect(&mut memory, 0x500), [-4, -3, 199, 99]);
    // Its own WS_BORDER line: two pixels in.
    edit(&mut memory, 0x600, MULTI_RIGHT, 0, true);
    set_rect(&mut memory, 0x600, 0x00B4, 0, Some([0, 0, 51, 22]));
    assert_eq!(get_rect(&mut memory, 0x600), [2, 2, 49, 20]);
    set_rect(&mut memory, 0x600, 0x00B4, 0, Some([5, 3, 40, 18]));
    assert_eq!(get_rect(&mut memory, 0x600), [7, 3, 38, 18]);
    // A single-line edit keeps its own.
    edit(&mut memory, 0x700, 0x80 | 0x2, 0x200, false);
    let single = get_rect(&mut memory, 0x700);
    set_rect(&mut memory, 0x700, 0x00B4, 0, Some([0, 0, 47, 18]));
    set_rect(&mut memory, 0x700, 0x00B3, 0, Some([0, 0, 47, 18]));
    assert_eq!(get_rect(&mut memory, 0x700), single);

    // WinSCP's Port number field: 98 x 19 inside its edge, its arrows 15
    // wide at its right; the text drawn inside the rectangle, ending at
    // its right.
    let port = edit_with_font(&ctx, &mut memory, 0x4600_00C6 | 0x0001_0100, 98, 19, 0, b"22");
    edit_proc(&ctx, &mut memory, port, user::WM_SIZE, 0, make_long(98, 19));
    set_rect(&mut memory, port, 0x00B4, 0, Some([0, 0, 98 - 15 - 2, 20]));
    edit_proc(&ctx, &mut memory, port, 0x00B1, 2, 2);
    edit_proc(&ctx, &mut memory, port, 0x00B7, 0, 0);
    let advance = x_of(&mut memory, port, 1) - x_of(&mut memory, port, 0);
    assert_eq!(x_of(&mut memory, port, 0), 80 - 2 * advance);
    let target = ctx.shared.borrow_mut().gdi.insert(GdiObject::Bitmap(gdi::Bitmap { surface: gfx::Surface::new(98, 19, 24), dib: None }));
    let call = |memory: &mut Sparse, name: &str, args: &[u32]| gdi::dispatch(&ctx, memory, &crate::kernel::pe::ImportName::ByName(name.into()), args).unwrap().value;
    let hdc = call(&mut memory, "CreateCompatibleDC", &[0]);
    call(&mut memory, "SelectObject", &[hdc, target]);
    edit_paint(&ctx, &mut memory, port, hdc);
    let shared = ctx.shared.borrow();
    let s = shared.gdi.bitmap_surface(target).unwrap();
    let background = s.get(0, 18).unwrap();
    let ink: Vec<i32> = (0..98).filter(|&x| (0..19).any(|y| s.get(x, y) != Some(background))).collect();
    assert!(!ink.is_empty() && ink[0] >= 80 - 2 * advance - 1 && *ink.last().unwrap() < 80, "{ink:?}");
}
