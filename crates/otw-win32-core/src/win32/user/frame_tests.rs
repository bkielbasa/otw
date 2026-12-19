//! The frame's sizes (#883): what GetSystemMetrics answers is what the
//! frame draws, what AdjustWindowRectEx and the client area take and what
//! WM_NCHITTEST goes by; and the numbers are Windows' (Server 2022 and
//! 2025, windows-oracle run 50393678413 of scripts/windows-oracle/
//! frame883.c, kept as testdata/frame883-windows.txt), but for the
//! frame's width, which is OTW's own look.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::{
    kernel::pe::ImportName,
    win32::{nt6::testing::Sparse, ApiContext},
};

const ORACLE: &str = include_str!("../testdata/frame883-windows.txt");
const HWND: u32 = 0x1_0010;
const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;

fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
}

/// Windows' GetSystemMetrics answers, by index.
fn windows_metrics() -> Vec<(u32, i32)> {
    let line = ORACLE.lines().find_map(|l| l.strip_prefix(" system metrics: ")).expect("the metrics line");
    line.split(' ').map(|pair| pair.split_once('=').unwrap()).map(|(index, value)| (index.parse().unwrap(), value.parse().unwrap())).collect()
}

fn windows_metric(index: u32) -> i32 {
    windows_metrics().into_iter().find(|&(i, _)| i == index).unwrap_or_else(|| panic!("metric {index} not measured")).1
}

/// The four numbers of an "AdjustWindowRectEx WHAT (" line.
fn windows_adjust(what: &str) -> (i32, i32, i32, i32) {
    let line = ORACLE.lines().find(|l| l.starts_with(&format!(" AdjustWindowRectEx {what} ("))).unwrap_or_else(|| panic!("no line for {what}"));
    let numbers: Vec<i32> = line.rsplit_once(": ").unwrap().1.split(' ').filter_map(|word| word.parse().ok()).collect();
    (numbers[0], numbers[1], numbers[2], numbers[3])
}

fn window(style: u32, ex_style: u32) -> GuestWindow {
    GuestWindow { hwnd: HWND, title: String::new(), x: 300, y: 200, width: 200, height: 100, style: style | WS_VISIBLE, ex_style, visible: true, ..Default::default() }
}

#[test]
fn the_captions_menu_bars_and_icons_metrics_are_windows() {
    // SM_CYCAPTION, SM_CXBORDER, SM_CYBORDER, SM_CXFIXEDFRAME,
    // SM_CYFIXEDFRAME, SM_CYMENU, SM_CXSIZE, SM_CYSIZE, SM_CXSIZEFRAME,
    // SM_CYSIZEFRAME, SM_CXEDGE, SM_CYEDGE, SM_CXSMICON, SM_CYSMICON,
    // SM_CYSMCAPTION, SM_CXSMSIZE, SM_CYSMSIZE, SM_CXMENUSIZE,
    // SM_CYMENUSIZE, SM_CXMENUCHECK, SM_CYMENUCHECK, SM_CXICON, SM_CYICON.
    for index in [4, 5, 6, 7, 8, 15, 30, 31, 32, 33, 45, 46, 49, 50, 51, 52, 53, 54, 55, 71, 72, 11, 12] {
        assert_eq!(system_metric(index, 1024, 768), windows_metric(index), "GetSystemMetrics({index})");
    }
    // The numbers themselves, so that a change of the file is seen too.
    let got: Vec<i32> = [4, 15, 30, 31, 51, 52, 53, 54, 55, 71, 72].iter().map(|&i| system_metric(i, 1024, 768)).collect();
    assert_eq!(got, [23, 20, 36, 22, 23, 22, 22, 19, 19, 15, 15]);
    // SM_CYFULLSCREEN is the work area less a caption, on both.
    assert_eq!(windows_metric(17), 768 - 48 - windows_metric(4), "Windows' taskbar is 48 high there");
    assert_eq!(system_metric(17, 1024, 768), 768 - TASKBAR_HEIGHT - system_metric(4, 1024, 768));
    // GetMenuCheckMarkDimensions is SM_CXMENUCHECK x SM_CYMENUCHECK.
    assert!(ORACLE.contains(" GetMenuCheckMarkDimensions: 15 x 15\n"));
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    assert_eq!(call(&ctx, &mut memory, "GetMenuCheckMarkDimensions", &[]), 15 << 16 | 15);
}

/// OTW's frame is its own: Windows gives every captioned window a frame
/// of SM_CXSIZEFRAME + SM_CXPADDEDBORDER = 8 and draws one pixel of it;
/// OTW draws its whole frame, 4 (sizing) or 3 (dialog) wide, and answers
/// SM_CXPADDEDBORDER 0 so that the sum is still the frame it draws. The
/// caption and the menu bar inside the frame are as high as Windows'.
#[test]
fn the_frames_width_is_otws_own_and_the_metrics_say_it() {
    assert_eq!((windows_metric(32), windows_metric(92)), (4, 4));
    assert_eq!(windows_adjust("WS_OVERLAPPEDWINDOW"), (8, 31, 8, 8));
    assert_eq!(windows_adjust("WS_OVERLAPPEDWINDOW with a menu"), (8, 51, 8, 8));
    let metric = |index: u32| system_metric(index, 1024, 768);
    assert_eq!((metric(32), metric(33), metric(92)), (4, 4, 0));
    assert_eq!(frame_width(WS_OVERLAPPEDWINDOW, 0), metric(32) + metric(92));
    assert_eq!(frame_width(WS_CAPTION | WS_SYSMENU, 0), metric(7), "a dialog frame: SM_CXFIXEDFRAME");
    assert_eq!(frame_width(WS_POPUP | WS_BORDER, 0), metric(5));
    // What is inside the frame is Windows': 31 - 8 of caption, 20 of menu.
    let (windows_frame, windows_top, ..) = windows_adjust("WS_OVERLAPPEDWINDOW");
    let (frame, top, ..) = nc_insets_for(WS_OVERLAPPEDWINDOW, 0, false);
    assert_eq!(top - frame, windows_top - windows_frame);
    let (_, with_menu, ..) = nc_insets_for(WS_OVERLAPPEDWINDOW, 0, true);
    assert_eq!(with_menu - top, windows_adjust("WS_OVERLAPPEDWINDOW with a menu").1 - windows_top);
    // A tool window's caption is as high as any other (SM_CYSMCAPTION).
    assert_eq!(windows_adjust("WS_OVERLAPPEDWINDOW, WS_EX_TOOLWINDOW"), windows_adjust("WS_OVERLAPPEDWINDOW"));
    assert_eq!(nc_insets_for(WS_OVERLAPPEDWINDOW, WS_EX_TOOLWINDOW, false), nc_insets_for(WS_OVERLAPPEDWINDOW, 0, false));
    // Frames without a caption, and the edges, are Windows' as they are.
    for (what, style, ex_style) in [
        ("WS_POPUP | WS_BORDER", WS_POPUP | WS_BORDER, 0),
        ("WS_POPUP | WS_DLGFRAME", WS_POPUP | WS_DLGFRAME, 0),
        ("WS_POPUP, WS_EX_DLGMODALFRAME", WS_POPUP, WS_EX_DLGMODALFRAME),
        ("WS_POPUP, WS_EX_CLIENTEDGE", WS_POPUP, WS_EX_CLIENTEDGE),
        ("WS_POPUP, WS_EX_STATICEDGE", WS_POPUP, WS_EX_STATICEDGE),
        ("WS_POPUP | WS_BORDER, WS_EX_CLIENTEDGE", WS_POPUP | WS_BORDER, WS_EX_CLIENTEDGE),
        ("WS_POPUP", WS_POPUP, 0),
    ] {
        assert_eq!(nc_insets_for(style, ex_style, false), windows_adjust(what), "{what}");
    }
}

/// One number for all: for each kind of frame, AdjustWindowRectEx, the
/// client area, the hit test and the painted caption agree with the
/// metrics.
#[test]
fn the_metrics_the_client_area_the_hit_test_and_the_painted_frame_agree() {
    let metric = |index: u32| system_metric(index, 1024, 768);
    for (style, ex_style, menu) in [
        (WS_OVERLAPPEDWINDOW, 0, false),
        (WS_OVERLAPPEDWINDOW, 0, true),
        (WS_CAPTION | WS_SYSMENU, 0, false),
        (WS_POPUP | WS_CAPTION | WS_SYSMENU, WS_EX_DLGMODALFRAME, false),
        (WS_OVERLAPPEDWINDOW, WS_EX_TOOLWINDOW, false),
        (WS_POPUP | WS_CAPTION | WS_SYSMENU, WS_EX_TOOLWINDOW, false),
    ] {
        let what = format!("style {style:08x}, ex style {ex_style:08x}, menu {menu}");
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let tool = ex_style & WS_EX_TOOLWINDOW != 0;
        let frame = if style & WS_THICKFRAME != 0 { metric(32) + metric(92) } else { metric(7) };
        let caption = if tool { metric(51) } else { metric(4) };
        let top = frame + caption + if menu { metric(15) } else { 0 };
        // AdjustWindowRectEx.
        for (at, value) in [(0x100, 0), (0x104, 0), (0x108, 100), (0x10C, 100)] {
            memory.write_u32(at, value).unwrap();
        }
        assert_eq!(call(&ctx, &mut memory, "AdjustWindowRectEx", &[0x100, style, menu as u32, ex_style]), 1);
        let read = |memory: &mut Sparse, at: u32| memory.read_u32(at).unwrap() as i32;
        assert_eq!((read(&mut memory, 0x100), read(&mut memory, 0x104), read(&mut memory, 0x108), read(&mut memory, 0x10C)), (-frame, -top, 100 + frame, 100 + frame), "AdjustWindowRectEx, {what}");
        // The window's client area.
        {
            let mut shared = ctx.shared.borrow_mut();
            let mut w = window(style, ex_style);
            if menu {
                shared.gui.menus.insert(0x500, crate::win32::GuestMenu { items: vec![crate::win32::MenuItem { id: 1, text: "File".encode_utf16().collect(), ..Default::default() }], popup: false });
                w.menu = 0x500;
            }
            shared.gui.windows.push(w);
            ensure_surface(&mut shared, HWND);
            paint_nc(&mut shared, HWND);
        }
        let shared = ctx.shared.borrow();
        let w = shared.gui.window(HWND).unwrap();
        assert_eq!(nc_insets(w), (frame, top, frame, frame), "{what}");
        assert_eq!(client_size(w), (200 - 2 * frame, 100 - top - frame), "{what}");
        // The hit test: the frame, the caption, the menu bar, the client.
        let column: Vec<i32> = (0..100).map(|y| nc_hit_test(w, 60, y)).collect();
        let sized = style & WS_THICKFRAME != 0;
        for (y, &hit) in column.iter().enumerate() {
            let y = y as i32;
            let want = if y < frame {
                if sized { HTTOP } else { HTBORDER }
            } else if y < frame + caption {
                HTCAPTION
            } else if y < top {
                HTMENU
            } else if y < 100 - frame {
                HTCLIENT
            } else if sized {
                HTBOTTOM
            } else {
                HTBORDER
            };
            assert_eq!(hit, want, "the hit at 60,{y}, {what}");
        }
        // The painted caption: its colour for `caption` rows under the
        // frame's outline, at a column where no button and no text is.
        let surface = shared.gdi.surfaces.get(&HWND).unwrap();
        let bar = sys_color(3);
        let painted: Vec<bool> = (0..top).map(|y| surface.get(60, y) == Some(bar)).collect();
        assert!(painted[frame as usize..(frame + caption) as usize].iter().all(|&p| p), "the caption's rows, {what}: {painted:?}");
        if menu {
            assert!(!painted[(frame + caption) as usize], "the menu bar is not the caption's colour");
            let face = sys_color(4);
            assert!((frame + caption..top - 1).all(|y| surface.get(150, y) == Some(face)), "the menu bar's rows, {what}");
        }
        // The buttons: SM_CXSIZE x SM_CYSIZE (SM_CXSMSIZE x SM_CYSMSIZE
        // in a tool window) from the caption's top, at its end; the hit
        // test finds each all over its rectangle.
        let size = if tool { (metric(52), metric(53)) } else { (metric(30), metric(31)) };
        let (close, max, min) = caption_buttons(w);
        let close = close.unwrap();
        assert_eq!((close.left, close.top, close.right, close.bottom), (200 - frame - size.0, frame, 200 - frame, frame + size.1), "the close button, {what}");
        assert!(close.bottom <= frame + caption);
        for (rect, hit) in [(Some(close), HTCLOSE), (max, HTMAXBUTTON), (min, HTMINBUTTON)] {
            let Some(rect) = rect else { continue };
            assert_eq!((rect.width(), rect.height()), size, "{what}");
            for (x, y) in [(rect.left, rect.top), (rect.right - 1, rect.bottom - 1)] {
                assert_eq!(nc_hit_test(w, x, y), hit, "{what}");
            }
        }
        assert_eq!(max.is_some(), style & WS_MAXIMIZEBOX != 0 && !tool, "{what}");
        if let (Some(max), Some(min)) = (max, min) {
            assert_eq!((max.right, min.right), (close.left, max.left), "side by side");
        }
        // The cross is drawn in the middle of the close button.
        let ink = crate::win32::theme::caption_text(false);
        assert_eq!(surface.get(close.left + close.width() / 2, close.top + close.height() / 2), Some(ink), "{what}");
        // The icon opens the system menu: SM_CXSMICON and 3 beside it.
        if style & WS_SYSMENU != 0 && !tool {
            let row: Vec<i32> = (0..40).map(|x| nc_hit_test(w, x, frame + 10)).collect();
            assert!(row[frame as usize..(frame + metric(49) + 3) as usize].iter().all(|&hit| hit == HTSYSMENU), "{what}: {row:?}");
            assert_eq!(row[(frame + metric(49) + 3) as usize], HTCAPTION, "{what}");
        }
    }
}

/// Windows' hit test by the same rule, where the frames are the same
/// width: a WS_POPUP | WS_BORDER window, and the caption's parts in
/// order (the icon 19 wide, then the caption, the buttons at its end).
#[test]
fn the_hit_test_names_the_parts_windows_names() {
    let section = ORACLE.split(" a window WS_POPUP | WS_BORDER 200 x 100").nth(1).unwrap();
    assert!(section.contains("WM_NCHITTEST along x = 100: 0..1=18 1..99=1 99..100=18\n"));
    let w = window(WS_POPUP | WS_BORDER, 0);
    let column: Vec<i32> = (0..100).map(|y| nc_hit_test(&w, 100, y)).collect();
    assert_eq!(column[0], HTBORDER);
    assert!(column[1..99].iter().all(|&hit| hit == HTCLIENT));
    assert_eq!(column[99], HTBORDER);
    // Windows, a WS_OVERLAPPEDWINDOW 200 wide, through its caption: the
    // frame (10), the icon (3) for 19, the caption (2), minimize (8),
    // maximize (9), close (20), the frame (11).
    let section = ORACLE.split(" a window WS_OVERLAPPEDWINDOW 200 x 100").nth(1).unwrap();
    assert!(section.contains("WM_NCHITTEST along y = 15: 0..8=10 8..27=3 27..89=2 89..122=8 122..124=2 124..157=9 157..192=20 192..200=11\n"));
    let w = window(WS_OVERLAPPEDWINDOW, 0);
    let mut runs: Vec<(i32, i32)> = Vec::new();
    for x in 0..200 {
        let hit = nc_hit_test(&w, x, 4 + 11);
        match runs.last_mut() {
            Some((last, count)) if *last == hit => *count += 1,
            _ => runs.push((hit, 1)),
        }
    }
    // (The frame's corners reach further down OTW's narrower frame.)
    assert!(matches!(runs[0], (HTLEFT | HTTOPLEFT, 4)) && matches!(runs[6], (HTRIGHT | HTTOPRIGHT, 4)), "{runs:?}");
    assert_eq!(runs[1..6], [(HTSYSMENU, 19), (HTCAPTION, 200 - 8 - 19 - 3 * 36), (HTMINBUTTON, 36), (HTMAXBUTTON, 36), (HTCLOSE, 36)]);
}

/// A menu bar's items (GetMenuBarInfo, GetMenuItemRect): from the
/// caption's bottom, a row of the bar less its bottom line high (31..50
/// on Windows), each its label and 14 wide ("File" 18 and 32, "Window"
/// 44 and 58), from the frame.
#[test]
fn a_menu_bars_items_are_a_row_high_and_their_labels_and_fourteen_wide() {
    assert!(ORACLE.contains(" a 400-wide window's menu bar item 0: 8 31 40 50, its text 18 x 15\n"));
    assert!(ORACLE.contains(" a 400-wide window's menu bar item 3: 113 31 171 50, its text 44 x 15\n"));
    let ctx = ApiContext::default();
    let mut shared = ctx.shared.borrow_mut();
    let item = |label: &str| crate::win32::MenuItem { id: 1, text: label.encode_utf16().collect(), ..Default::default() };
    shared.gui.menus.insert(0x500, crate::win32::GuestMenu { items: vec![item("File"), item("Window")], popup: false });
    let mut w = window(WS_OVERLAPPEDWINDOW, 0);
    w.menu = 0x500;
    w.width = 400;
    shared.gui.windows.push(w);
    let rects = crate::win32::menu::bar_rects(&shared, HWND);
    let face = crate::win32::menu::menu_face();
    let (frame, top) = (4, 4 + 23);
    assert_eq!((rects[0].left - 300, rects[0].top - 200, rects[0].bottom - 200), (frame, top, top + 19));
    assert_eq!(rects[0].width(), face.text_width(b"File") + 14);
    assert_eq!((rects[1].left, rects[1].width()), (rects[0].right, face.text_width(b"Window") + 14));
    assert_eq!(rects[0].height(), system_metric(55, 1024, 768), "SM_CYMENUSIZE");
}

/// #1018: what WM_NCCALCSIZE leaves of a window narrower or lower than
/// its frame, replayed from Windows Server 2025 (`scripts/windows-oracle/
/// nc1018.c`, runs 50516106991 and 50516485587, kept as
/// testdata/nc1018-windows.txt; Server 2022 the same): child windows of
/// thirteen styles from 0 to 40 wide and high, their client areas,
/// where those start and what DefWindowProc's WM_NCCALCSIZE (wParam 0)
/// makes of their rectangles. The frame is taken always, the client edge
/// only with room for it, the scroll bars only with room for them. Where
/// OTW's frame is narrower than Windows' (a thick frame's 4 against 7, a
/// caption's 3 against 8) the window is that much smaller here and
/// everything else the same. WS_EX_LEFTSCROLLBAR's bar is left out (OTW
/// keeps it at the right: #1038).
#[test]
fn a_window_too_small_for_its_frame_is_fitted_as_on_windows() {
    const NC: &str = include_str!("../testdata/nc1018-windows.txt");
    let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !(c.is_ascii_digit() || c == '-')).filter(|n| !n.is_empty() && *n != "-").map(|n| n.parse().unwrap()).collect() };
    let flags = |name: &str| {
        let mut style = 0;
        let mut ex = 0;
        for part in name.split(" | ") {
            match part {
                "WS_EX_CLIENTEDGE" => ex |= WS_EX_CLIENTEDGE,
                "WS_EX_STATICEDGE" => ex |= WS_EX_STATICEDGE,
                "WS_EX_LEFTSCROLLBAR" => ex |= 0x4000,
                "WS_BORDER" => style |= WS_BORDER,
                "WS_DLGFRAME" => style |= WS_DLGFRAME,
                "WS_THICKFRAME" => style |= WS_THICKFRAME,
                "WS_CAPTION" => style |= WS_CAPTION,
                "WS_VSCROLL" => style |= WS_VSCROLL,
                "WS_HSCROLL" => style |= WS_HSCROLL,
                other => panic!("{other}"),
            }
        }
        (style, ex)
    };
    // Windows' frame of a child window of these styles.
    let windows_frame = |style: u32| {
        if style & WS_CAPTION == WS_CAPTION {
            8
        } else if style & WS_THICKFRAME != 0 {
            7
        } else if style & WS_DLGFRAME != 0 {
            3
        } else if style & WS_BORDER != 0 {
            1
        } else {
            0
        }
    };
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let mut checked = 0;
    let mut failed = Vec::new();
    let mut case: Option<(String, u32, u32)> = None;
    let mut sweep = "";
    let mut index = 0;
    for line in NC.lines() {
        if !line.starts_with(' ') {
            sweep = "";
            continue;
        }
        if let Some((name, _)) = line.strip_prefix("  ").filter(|l| !l.starts_with(' ')).and_then(|l| l.split_once(": style")) {
            let (style, ex) = flags(name);
            case = Some((name.to_string(), style, ex));
            continue;
        }
        if let Some(name) = line.strip_prefix("   ").filter(|l| !l.starts_with(' ')) {
            sweep = name;
            index = 0;
            continue;
        }
        let Some(row) = line.strip_prefix("    ") else { continue };
        let Some((name, style, ex)) = case.as_ref() else { continue };
        let n = numbers(row);
        // W x H: client CW x CH at OX,OY; WM_NCCALCSIZE l t r b
        let (asked_w, asked_h) = match sweep {
            s if s.starts_with("widths") => (index, 50),
            s if s.starts_with("heights") => (100, index),
            "both" => (index, index),
            _ => (n[0], n[1]),
        };
        index += 1;
        if ex & 0x4000 != 0 {
            continue;
        }
        let d = windows_frame(*style) - frame_width(*style, *ex);
        let (w, h) = (n[0] - 2 * d, n[1] - 2 * d);
        let window = GuestWindow { width: w, height: h, style: style | WS_CHILD | WS_VISIBLE, ..window(0, *ex) };
        if w >= 0 && h >= 0 {
            let (l, t, _, _) = nc_insets(&window);
            let ours = (client_size(&window), l, t);
            let want = ((n[2], n[3]), n[4] - d, n[5] - d);
            if ours != want {
                failed.push(format!("{name}, {} x {}: client {ours:?}, Windows {want:?}", n[0], n[1]));
            }
        }
        let (w, h) = (asked_w - 2 * d, asked_h - 2 * d);
        if w >= 0 && h >= 0 {
            {
                let mut shared = ctx.shared.borrow_mut();
                shared.gui.windows.retain(|w| w.hwnd != HWND);
                shared.gui.windows.push(window.clone());
            }
            let at = 0x2_0000;
            for (i, value) in [0, 0, w, h].into_iter().enumerate() {
                memory.write_u32(at + 4 * i as u32, value as u32).unwrap();
            }
            def_window_proc(&ctx, &mut memory, HWND, WM_NCCALCSIZE, 0, at);
            let ours: Vec<i32> = (0..4).map(|i| memory.read_u32(at + 4 * i).unwrap() as i32).collect();
            let want: Vec<i32> = n[6..10].iter().map(|v| v - d).collect();
            if ours != want {
                failed.push(format!("{name}, asked {asked_w} x {asked_h}: WM_NCCALCSIZE {ours:?}, Windows {want:?}"));
            }
        }
        checked += 1;
    }
    assert!(failed.is_empty(), "{} of {checked}:\n{}", failed.len(), failed[..failed.len().min(40)].join("\n"));
    assert!(checked > 1500, "{checked}");
}
