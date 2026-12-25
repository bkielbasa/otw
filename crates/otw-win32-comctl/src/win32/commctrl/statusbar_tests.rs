//! Tests of the status bar.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{NAME, font, has_selawik};

/// #845, the MIRROR guest's "leftovers" (run 50497192720, comctl32
/// 5): a status bar 404 wide with SBARS_SIZEGRIP answers
/// WM_NCHITTEST with HTBOTTOMRIGHT along its last 17 columns, top to
/// bottom; a mirrored one with HTBOTTOMLEFT along the screen's first
/// 18; one without the style nothing of its own.
#[test]
fn a_status_bars_size_grip_is_at_its_screen_corner() {
    let ctx = ApiContext::default();
    let at = |x: i32, y: i32| (x as u32 & 0xFFFF) | ((y as u32) << 16);
    for (hwnd, style, ex_style) in [(0x1010u32, SBARS_SIZEGRIP, 0u32), (0x1020, SBARS_SIZEGRIP, 0x0040_0000), (0x1030, 0, 0)] {
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, style, ex_style, x: 108, y: 400, width: 404, height: 22, visible: true, ..Default::default() });
    }
    let sweep = |ctx: &ApiContext, hwnd: u32, y: i32| -> Vec<(i32, Option<u32>)> {
        let mut changes = Vec::new();
        for x in 0..404 {
            let hit = status_grip_hit(ctx, hwnd, at(108 + x, y));
            if changes.last().map(|&(_, h)| h) != Some(hit) {
                changes.push((x, hit));
            }
        }
        changes
    };
    for y in [421, 410, 400] {
        assert_eq!(sweep(&ctx, 0x1010, y), [(0, None), (387, Some(17))], "row {y}");
        assert_eq!(sweep(&ctx, 0x1020, y), [(0, Some(16)), (18, None)], "row {y}");
        assert_eq!(sweep(&ctx, 0x1030, y), [(0, None)]);
    }
    // Only the column counts (sb1303.c round 1316: rows 23 and -1 of a bar
    // 23 high answer as its own rows do).
    assert_eq!(status_grip_hit(&ctx, 0x1010, at(500, 422)), Some(17), "below it");
    assert_eq!(status_grip_hit(&ctx, 0x1010, at(500, 399)), Some(17), "above it");
}

/// #717: a status bar keeps a W program's text whole (Notepad++'s
/// SB_SETTEXTW, WM_SETTEXT from SetWindowTextW): SB_GETTEXTW gives it
/// back with its length in UTF-16 units, SB_GETTEXTA and
/// SB_GETTEXTLENGTHA the code page's form and its bytes; an A
/// program's text goes through the code page. Both layouts.
#[test]
fn a_status_bar_keeps_w_text_whole() {
    for ptr in [4u32, 8] {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(ptr);
        let hwnd = 0x400;
        let units: Vec<u16> = NAME.encode_utf16().collect();
        let ansi = unicode::wide_to_ansi(&units);
        unicode::write_wide(&mut memory, 0x2_1000, &units, true);
        assert_eq!(status_proc(&ctx, &mut memory, hwnd, 0x40B, 1 | 0x100, 0x2_1000), 1, "SB_SETTEXTW");
        let got = status_proc(&ctx, &mut memory, hwnd, 0x40D, 1, 0x2_2000);
        assert_eq!(got, units.len() as u32 | 0x100 << 16, "{ptr}: the length in units, SBT_NOBORDERS");
        assert_eq!(unicode::read_wstr(&mut memory, 0x2_2000), units);
        assert_eq!(status_proc(&ctx, &mut memory, hwnd, 0x40C, 1, 0) & 0xFFFF, units.len() as u32, "SB_GETTEXTLENGTHW");
        assert_eq!(status_proc(&ctx, &mut memory, hwnd, 0x402, 1, 0x2_3000) & 0xFFFF, ansi.len() as u32, "SB_GETTEXTA");
        assert_eq!(crate::win32::read_cstr(&mut memory, 0x2_3000), ansi);
        assert_eq!(status_proc(&ctx, &mut memory, hwnd, 0x403, 1, 0) & 0xFFFF, ansi.len() as u32, "SB_GETTEXTLENGTHA");
        // An A program's text through the code page.
        let _ = memory.write_bytes(0x2_1100, b"Caf\xe9\0");
        status_proc(&ctx, &mut memory, hwnd, 0x401, 0, 0x2_1100);
        status_proc(&ctx, &mut memory, hwnd, 0x40D, 0, 0x2_2000);
        assert_eq!(unicode::read_wstr(&mut memory, 0x2_2000), unicode::ansi_to_wide(b"Caf\xe9"));
        // WM_SETTEXT from a W caller: part 0 whole.
        let _ = memory.write_bytes(0x2_1200, &[&ansi[..], b"\0"].concat());
        ctx.shared.borrow_mut().gui.wide_arg = Some((ansi.clone(), units.clone()));
        status_proc(&ctx, &mut memory, hwnd, 0x000C, 0, 0x2_1200);
        ctx.shared.borrow_mut().gui.wide_arg = None;
        status_proc(&ctx, &mut memory, hwnd, 0x40D, 0, 0x2_2000);
        assert_eq!(unicode::read_wstr(&mut memory, 0x2_2000), units, "{ptr}: WM_SETTEXTW's text whole");
    }
}

/// A status bar made with a name shows it in its first part (found
/// with the MIRROR guest, #845: Windows shows "Ready" for
/// CreateWindowEx(STATUSCLASSNAME, "Ready", ...), run 50470740686).
#[test]
fn a_status_bars_name_is_its_first_parts_text() {
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    let hwnd = 0x400;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "msctls_statusbar32".into(), title: "Ready".into(), ..Default::default() });
    status_proc(&ctx, &mut memory, hwnd, 0x0001, 0, 0);
    status_proc(&ctx, &mut memory, hwnd, 0x40D, 0, 0x2_2000); // SB_GETTEXTW
    assert_eq!(unicode::read_wstr(&mut memory, 0x2_2000), "Ready".encode_utf16().collect::<Vec<_>>());
}

/// #717: a status bar's part is drawn whole: its text laid out in the
/// face with what the face lacks linked (`ttfont::FaceLine`), not
/// through the code page, and centred by that width after a tab.
#[test]
fn a_status_bars_parts_are_laid_out_past_the_code_page() {
    let ctx = ApiContext::default();
    let face = crate::win32::gfx::pick_face(13, false);
    let units: Vec<u16> = NAME.encode_utf16().collect();
    let line = crate::win32::ttfont::FaceLine::new(&ctx, face, &units);
    assert!(matches!(line, crate::win32::ttfont::FaceLine::Mixed(_)), "laid out past the code page");
    let plain = crate::win32::ttfont::FaceLine::new(&ctx, face, &unicode::ansi_to_wide(b"Ready"));
    assert_eq!(plain.width(face), face.text_width(b"Ready"));
}

/// #885, as Windows (LABELS and LABELS6 guests, run 50394543470,
/// DejaVu Sans 16): a status bar draws and measures its text in the
/// font WM_SETFONT gave it, as TextOut in comctl32 version 5 ("AVATAR
/// To office" 136 wide) and as DrawText, kerned, in version 6 (128);
/// it is a line and 7 high in version 5 (26) and a line and 4 in
/// version 6 (23), 20 in the GUI face. A centred or right-aligned
/// part is placed by that width.
#[test]
fn a_status_bar_draws_in_the_font_wm_setfont_gives() {
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(8);
    let (parent, hwnd) = (0x300, 0x400);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: parent, width: 400, height: 300, visible: true, ..Default::default() });
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd, parent, style: user::WS_CHILD, class: "msctls_statusbar32".into(), width: 400, height: 20, visible: true, ..Default::default() });
    }
    let units: Vec<u16> = "AVATAR To office".encode_utf16().collect();
    assert!(matches!(status_font(&ctx, hwnd), LabelFont::Face(_)), "the GUI face without a font");
    assert_eq!(status_height(&ctx, hwnd), STATUS_HEIGHT);
    let dejavu = font(&ctx, "DejaVu Sans", -16);
    if !crate::win32::ttfont::handle_font(&ctx.shared.borrow(), dejavu).is_some_and(|f| f.face.win_family == "DejaVu Sans") {
        eprintln!("skipping: DejaVu Sans is not in the fonts folder");
        return;
    }
    assert_eq!(status_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, dejavu, 1), 0);
    assert_eq!(status_proc(&ctx, &mut memory, hwnd, 0x0031, 0, 0), dejavu, "WM_GETFONT");
    let tabbed: Vec<u16> = "\t\t".encode_utf16().chain(units.iter().copied()).collect();
    with_status(&ctx, hwnd, |s| {
        s.parts = vec![200, -1];
        s.texts.insert(0, (units.clone(), 0));
        s.texts.insert(1, (tabbed.clone(), 0));
    });
    for (themed, width, height) in [(false, 136, 26), (true, 128, 23)] {
        ctx.shared.borrow_mut().uxtheme.themed = themed;
        let font = status_font(&ctx, hwnd);
        assert!(matches!(font, LabelFont::TrueType { handle, lines, .. } if handle == dejavu && lines == themed), "version 6: {themed}");
        assert_eq!(font.width(&ctx, &units), width, "version 6: {themed}");
        assert_eq!(status_height(&ctx, hwnd), height, "version 6: {themed}");
        // (The bar measures itself at WM_SETFONT, #1342.)
        status_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, dejavu, 1);
        status_proc(&ctx, &mut memory, hwnd, 0x0005, 0, 0);
        let placed = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.y, w.height)).unwrap();
        assert_eq!(placed.1, height, "WM_SIZE: along the parent's bottom, as high as its font needs");
        let rects = status_rects(&ctx, hwnd);
        let status = with_status(&ctx, hwnd, |s| s.clone());
        let texts = status_texts(&ctx, &status, &font, &rects);
        assert_eq!(texts[0].units, units);
        assert!(texts[0].line.is_none(), "drawn on the DC");
        assert_eq!(texts[0].at, (rects[0].left + 4, rects[0].top + 2));
        assert_eq!(texts[1].units, units, "the tabs taken off");
        assert_eq!(texts[1].at.0, rects[1].right - 4 - width, "right-aligned by its width as drawn");
    }
    // WM_SETFONT(0): the GUI face again.
    status_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, 0, 1);
    assert!(matches!(status_font(&ctx, hwnd), LabelFont::Face(_)));
    // (Themed still, as the loop left it: 23 at any font, #1342.)
    assert_eq!(status_height(&ctx, hwnd), STATUS_THEMED_HEIGHT);
    ctx.shared.borrow_mut().uxtheme.themed = false;
    assert_eq!(status_height(&ctx, hwnd), STATUS_HEIGHT);
}

/// #985: a status bar's own font is Segoe UI 9 too, and in it the bar
/// is a line of 15 and 7 high: 22, with or without SBARS_SIZEGRIP.
/// Windows Server 2022 and 2025, comctl32 version 5 (the MIRROR
/// guest's "leftovers", run 50497192720: "a status bar with
/// SBARS_SIZEGRIP: ... 22 high"; bars985.c, run 50504366329: 22 in a
/// WS_OVERLAPPEDWINDOW and in a WS_POPUP, 20 in DEFAULT_GUI_FONT).
#[test]
fn a_status_bar_is_in_segoe_ui_9_and_22_high() {
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(8);
    let (parent, hwnd) = (0x300, 0x400);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: parent, width: 404, height: 301, visible: true, ..Default::default() });
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd, parent, style: user::WS_CHILD | SBARS_SIZEGRIP, class: "msctls_statusbar32".into(), title: "Ready".into(), visible: true, ..Default::default() });
    }
    assert_eq!(status_proc(&ctx, &mut memory, hwnd, 0x0001, 0, 0), 0);
    let segoe = crate::win32::controls::command_link_fonts(&ctx).1;
    assert_eq!(status_proc(&ctx, &mut memory, hwnd, 0x0031, 0, 0), segoe, "WM_GETFONT");
    if !has_selawik(&ctx, segoe) {
        eprintln!("skipping: Segoe UI is not Selawik here");
        return;
    }
    // A line and 7: Segoe UI's 15 (Selawik's too, standing in for it:
    // #1083) make 22.
    assert_eq!(LabelFont::of(&ctx, segoe).height(), 15, "Segoe UI -12");
    assert_eq!(ctx.shared.borrow().gui.window(hwnd).map(|w| (w.y, w.width, w.height)), Some((301 - 22, 404, 22)));
    status_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, font(&ctx, "MS Shell Dlg", -11), 1);
    assert_eq!(ctx.shared.borrow().gui.window(hwnd).map(|w| w.height), Some(20), "DEFAULT_GUI_FONT");
}

/// #1008: where a status bar's last part ends, replayed from Windows
/// Server 2025, comctl32 version 5 (`scripts/windows-oracle/bars1008.c`,
/// run 50509578644, kept as `testdata/bars1008-windows.txt`; Server
/// 2022 the same): 18 short of the bar's right with SBARS_SIZEGRIP or
/// in a parent that was sizable when it was made, not under CCS_TOP;
/// part 1 of two (100, -1) from 102.
#[test]
fn a_status_bar_leaves_room_for_a_grip_as_windows_does() {
    const ORACLE: &str = include_str!("../testdata/bars1008-windows.txt");
    const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
    let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect() };
    let cases: [(&str, u32, u32, i32); 6] = [
        ("no grip in a WS_OVERLAPPEDWINDOW", WS_OVERLAPPEDWINDOW, 0, 404),
        ("SBARS_SIZEGRIP in a WS_OVERLAPPEDWINDOW", WS_OVERLAPPEDWINDOW, SBARS_SIZEGRIP, 404),
        ("no grip, CCS_TOP, in a WS_OVERLAPPEDWINDOW", WS_OVERLAPPEDWINDOW, CCS_TOP, 404),
        ("no grip in a WS_POPUP | WS_THICKFRAME", user::WS_POPUP | user::WS_THICKFRAME, 0, 286),
        ("no grip in a WS_POPUP | WS_CAPTION", user::WS_POPUP | 0x00C0_0000, 0, 284),
        ("no grip in a WS_CHILD of a WS_OVERLAPPEDWINDOW", user::WS_CHILD, 0, 300),
    ];
    for (name, parent_style, style, width) in cases {
        let line = ORACLE.lines().find_map(|l| l.strip_prefix(&format!("  status bar, {name}: "))).unwrap();
        let windows = numbers(line.split_once("SB_GETRECT 0").unwrap().1);
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(8);
        let (parent, hwnd) = (0x300, 0x400);
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: parent, style: parent_style, width, height: 200, visible: true, nc_override: Some((0, 0, 0, 0)), ..Default::default() });
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd, parent, style: user::WS_CHILD | style, class: "msctls_statusbar32".into(), title: "Ready".into(), visible: true, ..Default::default() });
        }
        status_proc(&ctx, &mut memory, hwnd, 0x0001, 0, 0);
        let height = ctx.shared.borrow().gui.window(hwnd).unwrap().height;
        assert_eq!(status_proc(&ctx, &mut memory, hwnd, 0x40A, 0, 0x2_0000), 1, "{name}: SB_GETRECT");
        let rect = gdi::read_rect(&mut memory, 0x2_0000).unwrap();
        assert_eq!(rect, Rect::new(windows[0], windows[1], windows[2], height), "{name}");
        for (at, value) in [(0x2_1000, 100u32), (0x2_1004, u32::MAX)] {
            memory.write_u32(at, value).unwrap();
        }
        status_proc(&ctx, &mut memory, hwnd, 0x404, 2, 0x2_1000); // SB_SETPARTS
        status_proc(&ctx, &mut memory, hwnd, 0x40A, 1, 0x2_0000);
        assert_eq!(gdi::read_rect(&mut memory, 0x2_0000).unwrap(), Rect::new(windows[5], windows[6], windows[7], height), "{name}: part 1");
    }
    // Made before the parent was sizable: no room.
    let line = ORACLE.lines().find(|l| l.contains("made without WS_THICKFRAME, the parent sizable afterwards")).unwrap();
    assert!(line.ends_with("SB_GETRECT 0 0 2 404 22"), "{line}");
    assert_eq!((grip_room(0, false, false, false), grip_room(SBARS_SIZEGRIP, false, false, false), grip_room(0, true, false, false)), (0, 18, 18));
}

/// #2031 (7-Zip File Manager sets its four parts one after another with
/// SB_SETTEXTW): each SB_SETTEXT paints only its part, and the other
/// parts' text stays on the screen. The bar's fill of its whole client
/// was not clipped to the update region while a TrueType font's text,
/// drawn on the paint DC, was: the last part's text was all that was left.
#[test]
fn sb_settext_leaves_the_other_parts_text_on_the_screen() {
    for themed in [false, true] {
        // (UpdateWindow's WM_PAINT reaches status_proc.)
        const PROC: u32 = 0x7000_0410;
        let ctx = ApiContext {
            builtin: std::rc::Rc::new([("OTW_StatusProc".to_string(), PROC)].into_iter().collect()),
            procs: std::rc::Rc::new([(PROC, "OTW_StatusProc".to_string())].into_iter().collect()),
            ..ApiContext::default()
        };
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().uxtheme.themed = themed;
        let mut memory = crate::win32::nt6::testing::Sparse::new(8);
        let (parent, hwnd) = (0x300, 0x400);
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: parent, width: 752, height: 300, visible: true, nc_override: Some((0, 0, 0, 0)), ..Default::default() });
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd, parent, wndproc: PROC, style: user::WS_CHILD, class: "msctls_statusbar32".into(), width: 752, height: 23, visible: true, ..Default::default() });
        }
        let dejavu = font(&ctx, "DejaVu Sans", -12);
        if !crate::win32::ttfont::handle_font(&ctx.shared.borrow(), dejavu).is_some_and(|f| f.face.win_family == "DejaVu Sans") {
            eprintln!("skipping: DejaVu Sans is not in the fonts folder");
            return;
        }
        status_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, dejavu, 0);
        for (i, edge) in [220i32, 320, 420, -1].iter().enumerate() {
            memory.write_u32(0x2_1000 + i as u32 * 4, *edge as u32).unwrap();
        }
        status_proc(&ctx, &mut memory, hwnd, 0x404, 4, 0x2_1000);
        let set = |memory: &mut crate::win32::nt6::testing::Sparse, part: u32, text: &str| {
            unicode::write_wide(memory, 0x2_2000, &text.encode_utf16().collect::<Vec<_>>(), true);
            assert_eq!(status_proc(&ctx, memory, hwnd, 0x40B, part, 0x2_2000), 1);
        };
        // (The bar draws in its parent's surface, where WM_SIZE put it.)
        status_proc(&ctx, &mut memory, hwnd, 0x0005, 0, 0);
        let ink = |part: Rect| {
            let surface = ctx.shared.borrow().gdi.surfaces[&parent].clone();
            let (x, y) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.x, w.y)).unwrap();
            let part = part.offset(x, y);
            (part.left..part.right).flat_map(|x| (part.top..part.bottom).map(move |y| (x, y))).filter(|&(x, y)| surface.get(x, y).unwrap() & 0xFF_FFFF != surface.get(part.right - 3, part.top + 3).unwrap() & 0xFF_FFFF).count()
        };
        let rects = status_rects(&ctx, hwnd);
        let first = Rect::new(rects[0].left + 2, rects[0].top + 2, rects[0].right - 4, rects[0].bottom - 2);
        let second = Rect::new(rects[1].left + 2, rects[1].top + 2, rects[1].right - 4, rects[1].bottom - 2);
        let mut steps = Vec::new();
        for (part, text) in ["3 / 3 object(s) selected", "70 012", "", "2026-12-25 05:39:03"].iter().enumerate() {
            set(&mut memory, part as u32, text);
            steps.push((ink(first), ink(second)));
        }
        assert!(ink(first) > 50, "themed {themed}: part 0's text is there: {steps:?} {rects:?}");
        assert!(ink(second) > 10, "themed {themed}: part 1's text is there: {steps:?} {rects:?}");
        // The date again: only part 3 is painted.
        let before = (ink(first), ink(second));
        set(&mut memory, 3, "2026-12-25 05:39:04");
        assert_eq!((ink(first), ink(second)), before, "themed {themed}: the other parts' text is left as it was");
        // A paint of all of it draws every part.
        user::invalidate(&mut ctx.shared.borrow_mut().gui, hwnd, None, true, false);
        user::update_window(&ctx, &mut memory, hwnd);
        assert_eq!((ink(first), ink(second)), before, "themed {themed}: painted whole");
    }
}

/// #488: a themed program's status bar is the theme's: the STATUS
/// class's face with its line along the top, the panes framed by
/// nothing (SP_PANE), the size grip SP_GRIPPER's 16 x 16 in the
/// bottom-right corner; unthemed the classic sunken panes.
#[test]
fn a_themed_status_bar_draws_the_themes_bar_and_grip() {
    use crate::win32::uxtheme::look::{self, Class};
    let paint_with = |themed: bool| {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().uxtheme.themed = themed;
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let hwnd = 0x400;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "msctls_statusbar32".into(), style: SBARS_SIZEGRIP, width: 200, height: 22, visible: true, ..Default::default() });
        paint_status(&ctx, &mut memory, hwnd);
        let surface = ctx.shared.borrow().gdi.surfaces[&hwnd].clone();
        surface
    };
    let at = |s: &crate::win32::gfx::Surface, x: i32, y: i32| s.get(x, y).unwrap() & 0xFF_FFFF;
    let s = paint_with(true);
    let bar = look::look(Class::Status, 0, 1).unwrap();
    assert_eq!(at(&s, 50, 0), bar.border.unwrap(), "the line along the top");
    assert_eq!(at(&s, 0, 10), bar.fill.unwrap(), "no pane frame");
    let grip = look::look(Class::Status, 3, 1).unwrap();
    assert_eq!(at(&s, 200 - 3, 22 - 3), grip.glyph_color, "the grip's corner dot");
    let s = paint_with(false);
    assert_eq!(at(&s, 0, 10), sys_color(16), "unthemed: the pane's sunken side");
    assert_eq!(at(&s, 50, 0), sys_color(15));
}

/// #2134 (7-Zip File Manager's left panel's status bar blank right after
/// View > 2 Panels), as Windows Server 2022 and 2025 (sb2134.c round 2,
/// run 51768803317, comctl32 5 and 6): a panel without WS_CLIPCHILDREN,
/// wholly invalid with its bar, has its bar given its texts before it
/// paints. Each SB_SETTEXT paints the bar at once; the bar is then out of
/// the panel's update region ("update texts, A: 0 0 388 407"), so the
/// panel's own paint, its background, does not wipe the bar, and every
/// part with a text in the bar shows ink ("two panels, A": parts 0, 1, 2).
#[test]
fn a_bar_painted_before_its_panel_keeps_its_text() {
    const ORACLE: &str = include_str!("../testdata/sb2134-windows.txt");
    let numbers = |s: &str| -> Vec<i32> { s.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect() };
    let case = ORACLE.split("case ").find(|c| c.starts_with("f9 then texts, panels CS_HREDRAW")).unwrap();
    let left = numbers(case.lines().find_map(|l| l.strip_prefix("  update texts, A: ")).unwrap());
    let shown = case.lines().find_map(|l| l.strip_prefix("  two panels, A bar ")).unwrap();
    let inked: Vec<bool> = shown.split("ink ").skip(1).map(|s| numbers(s)[0] > 0).collect();
    assert_eq!((left.as_slice(), inked.as_slice()), (&[0, 0, 388, 407][..], &[true, true, true, false][..]));
    // (UpdateWindow's WM_PAINT reaches status_proc.)
    const PROC: u32 = 0x7000_0410;
    let ctx = ApiContext {
        builtin: std::rc::Rc::new([("OTW_StatusProc".to_string(), PROC)].into_iter().collect()),
        procs: std::rc::Rc::new([(PROC, "OTW_StatusProc".to_string())].into_iter().collect()),
        ..ApiContext::default()
    };
    // (Themed, comctl32 6, as the kept run: a bar 23 high.)
    ctx.shared.borrow_mut().uxtheme.themed = true;
    let mut memory = crate::win32::nt6::testing::Sparse::new(8);
    let (main, panel, bar) = (0x300, 0x310, 0x400);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: main, width: 780, height: 460, visible: true, nc_override: Some((0, 0, 0, 0)), ..Default::default() });
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: panel, parent: main, style: user::WS_CHILD, x: 0, y: 30, width: 388, height: 430, visible: true, nc_override: Some((0, 0, 0, 0)), ..Default::default() });
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: bar, parent: panel, wndproc: PROC, style: user::WS_CHILD, class: "msctls_statusbar32".into(), width: 388, height: 23, visible: true, ..Default::default() });
    }
    for (i, edge) in [220i32, 320, 420, -1].iter().enumerate() {
        memory.write_u32(0x2_1000 + i as u32 * 4, *edge as u32).unwrap();
    }
    status_proc(&ctx, &mut memory, bar, 0x404, 4, 0x2_1000);
    // Along the panel's bottom (WM_SIZE), then all of it invalid.
    status_proc(&ctx, &mut memory, bar, 0x0005, 0, 0);
    {
        let mut shared = ctx.shared.borrow_mut();
        user::invalidate(&mut shared.gui, main, None, true, false);
        shared.gui.window_mut(bar).unwrap().erase = false;
    }
    for (part, text) in ["0 / 3 object(s) selected", "70 012", "9 999", "2026-12-25 05:39"].iter().enumerate() {
        unicode::write_wide(&mut memory, 0x2_2000, &text.encode_utf16().collect::<Vec<_>>(), true);
        assert_eq!(status_proc(&ctx, &mut memory, bar, 0x40B, part as u32, 0x2_2000), 1);
    }
    let update = ctx.shared.borrow().gui.window(panel).unwrap().update.clone();
    let bounds = update.bounds();
    assert_eq!((bounds.left, bounds.top, bounds.right, bounds.bottom), (left[0], left[1], left[2], left[3]), "the bar taken out of the panel's update: {update:?}");
    // The panel paints its update region white (COLOR_WINDOW).
    {
        let mut shared = ctx.shared.borrow_mut();
        user::with_painter(&mut shared, panel, true, |p| {
            for rect in &update.rects {
                p.fill(*rect, 0xFF_FFFF);
            }
        });
    }
    let rects = status_rects(&ctx, bar);
    let (bx, by) = { let shared = ctx.shared.borrow(); let w = shared.gui.window(bar).unwrap(); (w.x, w.y + 30) };
    let surface = ctx.shared.borrow().gdi.surfaces[&main].clone();
    let ink = |part: Rect| {
        let part = part.offset(bx, by);
        let back = surface.get(part.right - 3, part.top + 3).unwrap() & 0xFF_FFFF;
        (part.left + 2..part.right - 2).flat_map(|x| (part.top + 2..part.bottom - 2).map(move |y| (x, y))).filter(|&(x, y)| surface.get(x, y).unwrap() & 0xFF_FFFF != back).count()
    };
    for (part, want) in inked.iter().enumerate().take(3) {
        assert_eq!(ink(rects[part]) > 0, *want, "part {part}'s text on the screen after the panel painted");
    }
}
