//! The frame's sizes (#883, #896): what GetSystemMetrics answers is what
//! the frame draws, what AdjustWindowRectEx and the client area take and
//! what WM_NCHITTEST goes by, and all of it is Windows' (Server 2022 and
//! 2025): windows-oracle run 50393678413 of scripts/windows-oracle/
//! frame883.c, kept as testdata/frame883-windows.txt, and run
//! 50521084241 of frame896.c, kept as testdata/frame896-windows.txt
//! (every pixel's WM_NCHITTEST of 37 kinds of frame, what of each shows
//! on the screen, dialogs, maximized windows). Both files are replayed
//! here line by line.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

mod user_test_env {
    #![allow(unused_imports)]
    pub use crate::kernel::pe::ImportName;
    pub use crate::win32::gdi::{read_rect, sys_color, DcTarget, SYSBRUSH_BASE};
    pub use crate::win32::gfx::{Rect, Region, Rgb, Surface, Target};
    pub use crate::win32::user::*;
    pub use crate::win32::{caret, read_cstr, ApiContext, ApiOutcome, GuestClass, GuestHook, GuestMemory, GuestMessage, GuestTimer, GuestWindow, GuiState, RawInput, SharedState};
}
#[allow(unused_imports)]
use user_test_env::*;
use crate::{
    kernel::pe::ImportName,
    win32::{nt6::testing::Sparse, ApiContext},
};

const ORACLE: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/frame883-windows.txt");
const ORACLE896: &str = include_str!("../testdata/frame896-windows.txt");
const HWND: u32 = 0x1_0010;
const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const OBJID_MENU: u32 = 0xFFFF_FFFD;
const OBJID_SYSMENU: u32 = 0xFFFF_FFFF;
/// The menu bars' labels of frame883.c's and frame896.c's windows.
const BAR_LABELS: [&str; 9] = ["&File", "&Edit", "&View", "&Window", "&Help", "&Tools", "&Options", "&Language", "&Settings"];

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

fn hex(text: &str) -> u32 {
    u32::from_str_radix(text.trim(), 16).unwrap_or_else(|_| panic!("{text:?}"))
}

/// The numbers of a text, signed.
fn numbers(text: &str) -> Vec<i32> {
    text.split(|c: char| !c.is_ascii_digit() && c != '-').filter_map(|word| word.parse().ok()).collect()
}

/// " a..b=c" runs of `hit` from `from` to `to` (exclusive), as the
/// probes print them.
fn runs(from: i32, to: i32, hit: impl Fn(i32) -> i32) -> String {
    let mut out = String::new();
    let mut start = from;
    let mut last = None;
    for at in from..=to {
        let value = (at < to).then(|| hit(at));
        if value != last {
            if let Some(last) = last {
                out += &format!(" {start}..{at}={last}");
            }
            (last, start) = (value, at);
        }
    }
    out
}

/// A window of the probes' as OTW keeps it: `style` and `ex_style` as
/// Windows reported them, at 300,200, with a menu bar of `items` labels.
fn probe_window(style: u32, ex_style: u32, width: i32, height: i32, items: usize) -> ApiContext {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.screen = (1024, 768);
        let mut w = GuestWindow { hwnd: HWND, title: "Frame".into(), x: 300, y: 200, width, height, style, ex_style, visible: true, ..Default::default() };
        if items > 0 {
            let item = |label: &&str| crate::win32::MenuItem { id: 1, text: label.encode_utf16().collect(), ..Default::default() };
            shared.gui.menus.insert(0x500, crate::win32::GuestMenu { items: BAR_LABELS[..items].iter().map(item).collect(), popup: false });
            w.menu = 0x500;
        }
        shared.gui.windows.push(w);
        crate::win32::menu::sync_bar_rows(&mut shared, HWND);
    }
    crate::win32::menu::ensure_sys_menu(&ctx, HWND);
    ctx
}

/// A section's heading: what, style, ex style, and the numbers after
/// the colon (window and client area).
fn heading(line: &str) -> Option<(&str, u32, u32, Vec<i32>)> {
    let line = line.strip_prefix(" a window ")?;
    let (what, rest) = line.rsplit_once(" (style ")?;
    let (style, rest) = rest.split_once(", ex style ")?;
    let (ex_style, rest) = rest.split_once("): ")?;
    Some((what, hex(style), hex(ex_style), numbers(rest)))
}

/// The lines of each section of a probe's output that starts with
/// " a window", up to the next line that does not start with two spaces.
fn sections(oracle: &'static str) -> Vec<(&'static str, Vec<&'static str>)> {
    let lines: Vec<&str> = oracle.lines().collect();
    let mut out = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if line.starts_with(" a window ") {
            let body = lines[index + 1..].iter().copied().take_while(|l| l.starts_with("  ")).collect();
            out.push((*line, body));
        }
    }
    out
}

/// AdjustWindowRectEx as a program calls it, for every such line of a
/// probe's output: how many.
fn replay_adjust(oracle: &str) -> usize {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let mut count = 0;
    for line in oracle.lines().filter_map(|l| l.strip_prefix(" AdjustWindowRectEx ")) {
        let (_, rest) = line.rsplit_once("(style ").unwrap();
        let (style, rest) = rest.split_once(", ex style ").unwrap();
        let (ex_style, rest) = rest.split_once(", menu ").unwrap();
        let (menu, rest) = rest.split_once("): ").unwrap();
        for (at, value) in [(0x100, 0), (0x104, 0), (0x108, 100), (0x10C, 100)] {
            memory.write_u32(at, value).unwrap();
        }
        assert_eq!(call(&ctx, &mut memory, "AdjustWindowRectEx", &[0x100, hex(style), menu.parse().unwrap(), hex(ex_style)]), 1);
        let read = |memory: &mut Sparse, at: u32| memory.read_u32(at).unwrap() as i32;
        let got = [-read(&mut memory, 0x100), -read(&mut memory, 0x104), read(&mut memory, 0x108) - 100, read(&mut memory, 0x10C) - 100];
        assert_eq!(got.to_vec(), numbers(rest), "AdjustWindowRectEx {line}");
        count += 1;
    }
    count
}

#[test]
fn the_frames_metrics_are_windows() {
    // Every metric frame883.c measured, but those of the taskbar's
    // height (SM_CYFULLSCREEN, SM_CYMAXIMIZED: Windows' is 48 high
    // there, OTW's TASKBAR_HEIGHT, the same since #1816).
    let taskbar = |index: u32| matches!(index, 17 | 62);
    for (index, value) in windows_metrics() {
        if taskbar(index) {
            continue;
        }
        assert_eq!(system_metric(index, 1024, 768), value, "GetSystemMetrics({index})");
    }
    assert_eq!(windows_metric(17), 768 - 48 - windows_metric(4));
    assert_eq!(system_metric(17, 1024, 768), 768 - TASKBAR_HEIGHT - system_metric(4, 1024, 768));
    assert_eq!(windows_metric(62), 768 - 48 + 16);
    assert_eq!(system_metric(62, 1024, 768), 768 - TASKBAR_HEIGHT + 16);
    // The numbers themselves, so that a change of the file is seen too:
    // SM_CXFRAME 4 and SM_CXPADDEDBORDER 4, a captioned window's frame 8.
    let got: Vec<i32> = [4, 15, 30, 31, 32, 51, 52, 53, 54, 55, 71, 72, 92].iter().map(|&i| system_metric(i, 1024, 768)).collect();
    assert_eq!(got, [23, 20, 36, 22, 4, 23, 22, 22, 19, 19, 15, 15, 4]);
    let line = ORACLE896.lines().find_map(|l| l.strip_prefix("the frame's metrics (#896): ")).unwrap();
    for pair in line.split(" SM_") {
        let (name, value) = pair.trim_start_matches("SM_").split_once(' ').unwrap();
        let index = match name {
            "CXFRAME" => 32,
            "CYFRAME" => 33,
            "CXPADDEDBORDER" => 92,
            "CXDLGFRAME" => 7,
            "CXBORDER" => 5,
            "CXEDGE" => 45,
            "CYCAPTION" => 4,
            "CYSMCAPTION" => 51,
            "CYMENU" => 15,
            _ => panic!("{name}"),
        };
        assert_eq!(system_metric(index, 1024, 768), value.parse::<i32>().unwrap(), "SM_{name}");
    }
    // GetMenuCheckMarkDimensions is SM_CXMENUCHECK x SM_CYMENUCHECK.
    assert!(ORACLE.contains(" GetMenuCheckMarkDimensions: 15 x 15\n"));
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    assert_eq!(call(&ctx, &mut memory, "GetMenuCheckMarkDimensions", &[]), 15 << 16 | 15);
    // SPI_GETNONCLIENTMETRICS: "border 1, scroll 17 x 17, caption 36 x
    // 22 (…), small caption 22 x 22 (…), menu 19 x 19 (…), …, padded
    // border 4", NONCLIENTMETRICSW with iPaddedBorderWidth.
    let line = ORACLE.lines().find_map(|l| l.strip_prefix(" NONCLIENTMETRICS: ")).unwrap();
    let windows: Vec<i32> = numbers(line);
    memory.write_u32(0x2000, 504).unwrap();
    assert_eq!(call(&ctx, &mut memory, "SystemParametersInfoW", &[0x29, 504, 0x2000, 0]), 1);
    let field = |memory: &mut Sparse, at: u32| memory.read_u32(0x2000 + at).unwrap() as i32;
    let ours = [field(&mut memory, 4), field(&mut memory, 8), field(&mut memory, 12), field(&mut memory, 16), field(&mut memory, 20), field(&mut memory, 116), field(&mut memory, 120), field(&mut memory, 216), field(&mut memory, 220), field(&mut memory, 500)];
    // (Windows' line: border, scroll, caption, its font's height, its
    // face; small caption, font; menu, font, face; status font, message
    // font; padded border.)
    let windows = [windows[0], windows[1], windows[2], windows[3], windows[4], windows[6], windows[7], windows[9], windows[10], windows[14]];
    assert_eq!(ours, windows, "{line}");
}

/// Every AdjustWindowRectEx frame883.c and frame896.c asked (52 kinds
/// of frame, children's and dialogs' too).
#[test]
fn adjust_window_rect_ex_is_windows() {
    assert_eq!(replay_adjust(ORACLE), 20);
    assert_eq!(replay_adjust(ORACLE896), 49);
}

/// frame883.c's windows, line by line: the client area, WM_NCHITTEST
/// along the lines it measured, the menu bar's items (GetMenuBarInfo)
/// and the system menu's icon. Its "title bar" and button lines are
/// WM_GETTITLEBARINFOEX's, which OTW does not answer (they are DWM's
/// buttons, 46 x 30, not where the hit test finds them): those alone
/// are left out, five a window.
#[test]
fn frame_883s_windows_are_windows() {
    let mut checked = 0;
    let mut left_out = 0;
    for (head, body) in sections(ORACLE) {
        let (what, style, ex_style, size) = heading(head).unwrap();
        let items = what.split_once("with a menu bar of ").map_or(0, |(_, rest)| numbers(rest)[0] as usize);
        let ctx = probe_window(style, ex_style, size[0], size[1], items);
        let shared = ctx.shared.borrow();
        let w = shared.gui.window(HWND).unwrap();
        let (l, t, ..) = nc_insets(w);
        assert_eq!([w.width, w.height, client_size(w).0, client_size(w).1, l, t], size[..6], "{head}");
        for line in body {
            let line = line.trim();
            if ["title bar ", "minimize button ", "maximize button ", "help button ", "close button "].iter().any(|start| line.starts_with(start)) {
                left_out += 1;
                continue;
            }
            if let Some(rest) = line.strip_prefix("WM_NCHITTEST along ") {
                let (at, windows) = rest.split_once(':').unwrap();
                let along = numbers(at)[0];
                let ours = if at.starts_with("y =") { runs(0, w.width, |x| nc_hit_test(w, x, along)) } else { runs(0, w.height, |y| nc_hit_test(w, along, y)) };
                assert_eq!(ours, windows, "{head}: {line}");
            } else if let Some(rest) = line.strip_prefix("menu bar item ") {
                // The bar (item 0) as Windows has it; each item in its
                // row, from the frame or the item before, its label and
                // 14 wide (OTW's menu font's labels are not Segoe UI's:
                // "File" 16 against 18).
                let (item, rect) = rest.split_once(": ").unwrap();
                let item: u32 = item.parse().unwrap();
                let got = crate::win32::menu::bar_info(&shared, HWND, OBJID_MENU, item).unwrap().rect.offset(-300, -200);
                let n = numbers(rect);
                if item == 0 {
                    assert_eq!([got.left, got.top, got.right, got.bottom].to_vec(), n, "{head}: {line}");
                } else {
                    assert_eq!((got.top, got.bottom), (n[1], n[3]), "{head}: {line}");
                    let label = BAR_LABELS[item as usize - 1].replace('&', "");
                    assert_eq!(got.width(), crate::win32::menu::menu_face().text_width(label.as_bytes()) + 14, "{head}: {line}");
                    if n[0] == l {
                        assert_eq!(got.left, l, "{head}: {line}: a row's first");
                    }
                }
            } else if let Some(rect) = line.strip_prefix("system menu: ") {
                let got = crate::win32::menu::bar_info(&shared, HWND, OBJID_SYSMENU, 0).unwrap().rect.offset(-300, -200);
                assert_eq!([got.left, got.top, got.right, got.bottom].to_vec(), numbers(rect), "{head}: {line}");
            } else {
                panic!("{head}: not replayed: {line}");
            }
            checked += 1;
        }
    }
    assert_eq!((checked, left_out), (21 * 5 + 2 * 4 + 11, 21 * 5));
}

/// frame896.c's windows, every pixel: the client area, DefWindowProc's
/// WM_NCCALCSIZE, WM_NCHITTEST at each pixel of the window and one
/// round it, what of a top-level window shows (DWM's bounds), and,
/// across each edge of a top-level window over a backdrop, which pixels
/// are the backdrop's: those outside what shows. Top-level windows,
/// children, MDI children and dialogs made from templates (the client
/// area is the template's in pixels; the frame round it as any other).
/// OTW has no MDI client window: the MDI children's maximized lines are
/// left out.
#[test]
fn frame_896s_windows_are_windows_at_every_pixel() {
    let mut rows = 0;
    let mut kinds = 0;
    let mut samples = 0;
    let mut left_out = 0;
    let ends = ORACLE896.find("maximized windows (#896):").unwrap();
    let mdi = ORACLE896.find("an MDI frame").unwrap();
    for (head, body) in sections(&ORACLE896[..ends]).into_iter().chain(sections(&ORACLE896[mdi..])) {
        let (what, style, ex_style, size) = heading(head).unwrap();
        let items = if what.contains("with a menu bar") { 2 } else { 0 };
        let ctx = probe_window(style, ex_style, size[0], size[1], items);
        let shared = ctx.shared.borrow();
        let w = shared.gui.window(HWND).unwrap();
        let (l, t, r, b) = standard_insets(w);
        assert_eq!([w.width, w.height, client_size(w).0, client_size(w).1, l, t], size[..6], "{head}");
        for line in body {
            let line = line.trim();
            if let Some(rect) = line.strip_prefix("shown by DWM: ") {
                let shown = shown_bounds(w);
                assert_eq!([shown.left, shown.top, shown.right, shown.bottom].to_vec(), numbers(rect), "{head}");
            } else if let Some(rect) = line.strip_prefix("WM_NCCALCSIZE: ") {
                assert_eq!(vec![l, t, w.width - r, w.height - b], numbers(rect), "{head}");
            } else if let Some(rest) = line.strip_prefix("hits ") {
                let (span, windows) = rest.split_once(':').unwrap();
                let (from, to) = span.split_once("..").unwrap();
                for y in from.parse::<i32>().unwrap()..to.parse().unwrap() {
                    assert_eq!(runs(-1, w.width + 1, |x| nc_hit_test(w, x, y)), windows, "{head}: row {y}");
                    rows += 1;
                }
            } else if let Some(rest) = line.strip_prefix("screen ") {
                // "active, left edge at y = 50, x -3..12: colours".
                let (place, colours) = rest.split_once(": ").unwrap();
                let colours: Vec<u32> = colours.split(' ').map(hex).collect();
                let (width, height) = (w.width, w.height);
                let points: Vec<(i32, i32)> = if place.contains("left edge") {
                    (-3..13).map(|x| (x, height / 2)).collect()
                } else if place.contains("right edge") {
                    (width - 12..width + 3).map(|x| (x, height / 2)).collect()
                } else if place.contains("top edge") {
                    (-3..13).map(|y| (width / 3, y)).collect()
                } else {
                    (height - 12..height + 3).map(|y| (width / 3, y)).collect()
                };
                assert_eq!(points.len(), colours.len(), "{line}");
                let shown = shown_bounds(w);
                for (&(x, y), &colour) in points.iter().zip(&colours) {
                    assert_eq!(!shown.contains(x, y), colour == 0xFF8000, "{head}: {line}: the backdrop at {x},{y}");
                    samples += 1;
                }
            } else if line.starts_with("maximized: ") || line.starts_with("WM_GETMINMAXINFO given: ") {
                left_out += 1;
            } else {
                panic!("{head}: not replayed: {line}");
            }
        }
        kinds += 1;
    }
    assert_eq!((kinds, left_out), (39 + 10 + 6 + 3, 6));
    assert!(rows > 5000 && samples > 39 * 8 * 14, "{rows} rows, {samples} pixels");
}

/// frame896.c's maximized windows: where maximizing puts them (the work
/// area with the frame outside it: -8,-8 to 1032,728 over Windows' work
/// area of 1024 x 720; a WS_POPUP one over the screen, its own frame
/// outside), the client area, WM_GETMINMAXINFO's given numbers, what
/// shows (the work area), DefWindowProc's WM_NCCALCSIZE and WM_NCHITTEST
/// along its caption, its sides, and from the screen's corner. OTW's
/// taskbar is TASKBAR_HEIGHT high, Windows' 48 (the same since #1816, so
/// `lower` is 0 and the numbers are Windows' own): a window that fills
/// the work area is that much higher here.
#[test]
fn maximized_windows_hang_their_frame_over_the_work_area_as_on_windows() {
    let ends = ORACLE896.find("maximized windows (#896):").unwrap();
    let mdi = ORACLE896.find("an MDI frame").unwrap();
    let lines: Vec<&str> = ORACLE896[ends..mdi].lines().collect();
    let mut kinds = 0;
    for (index, head) in lines.iter().enumerate().filter(|(_, l)| l.starts_with(" a window ")) {
        let (what, style, ex_style, place) = heading(head).unwrap();
        let ctx = probe_window(style & !(WS_MAXIMIZE | WS_VISIBLE), ex_style, 200, 100, if what.contains("with a menu bar") { 2 } else { 0 });
        let mut memory = Sparse::new(4);
        call(&ctx, &mut memory, "ShowWindow", &[HWND, 3]);
        // (Lower by OTW's taskbar's difference, a window over the work
        // area.)
        let lower = if style & WS_POPUP == 0 { 48 - TASKBAR_HEIGHT } else { 0 };
        let w = ctx.shared.borrow().gui.window(HWND).unwrap().clone();
        let w = &w;
        assert!(w.maximized, "{head}");
        let (l, t, r, b) = standard_insets(w);
        let (cw, ch) = client_size(w);
        assert_eq!([w.x, w.y, w.x + w.width, w.y + w.height - lower, cw, ch - lower, w.x + l, w.y + t], place[..8], "{head}");
        for line in lines[index + 1..].iter().take_while(|l| l.starts_with("  ")) {
            let line = line.trim();
            if let Some(rect) = line.strip_prefix("shown by DWM: ") {
                let shown = shown_bounds(w).offset(w.x, w.y);
                let n = numbers(rect);
                assert_eq!([shown.left, shown.top, shown.right, shown.bottom - lower], n[..4], "{head}");
            } else if let Some(rect) = line.strip_prefix("WM_NCCALCSIZE: ") {
                let n = numbers(rect);
                assert_eq!([w.x + l, w.y + t, w.x + w.width - r, w.y + w.height - b - lower], n[..4], "{head}");
            } else if let Some(told) = line.strip_prefix("WM_GETMINMAXINFO given: ") {
                let info = min_max_info(&ctx, &mut memory, HWND).unwrap();
                let ours = [info.max_size.0, info.max_size.1, info.max_position.0, info.max_position.1, info.min_track.0, info.min_track.1, info.max_track.0, info.max_track.1];
                assert_eq!(ours.to_vec(), numbers(told), "{head}");
            } else if let Some(rest) = line.strip_prefix("WM_NCHITTEST along ") {
                let (at, windows) = rest.split_once(':').unwrap();
                let along = numbers(at)[0];
                if at.contains("from the screen's corner") {
                    let ours = if at.starts_with("y =") { runs(0, 60, |x| nc_hit_test(w, x - w.x, -w.y)) } else { runs(0, 60, |y| nc_hit_test(w, -w.x, y - w.y)) };
                    assert_eq!(ours, windows, "{head}: {line}");
                } else if at.starts_with("y =") {
                    assert_eq!(runs(0, w.width, |x| nc_hit_test(w, x, along)), windows, "{head}: {line}");
                } else {
                    // Down a column: Windows' rows from the top, and its
                    // last 12 from the bottom (the frame under the work
                    // area).
                    let mut windows_hits = Vec::new();
                    for run in windows.split(' ').filter(|r| !r.is_empty()) {
                        let n = numbers(run);
                        windows_hits.extend((n[0]..n[1]).map(|_| n[2]));
                    }
                    let height = windows_hits.len();
                    assert_eq!(height as i32, w.height - lower, "{head}");
                    for (y, &hit) in windows_hits.iter().enumerate() {
                        let y = y as i32;
                        let ours_y = if y >= height as i32 - 12 { y + lower } else { y };
                        assert_eq!(nc_hit_test(w, along, ours_y), hit, "{head}: {line}: row {y}");
                    }
                }
            } else {
                panic!("{head}: not replayed: {line}");
            }
        }
        kinds += 1;
    }
    assert_eq!(kinds, 8);
}

/// The frame as it is drawn and shown (#896): a top-level window's
/// outline goes round what shows, the pixel next to its client area at
/// the left, right and bottom and its top row; the caption's colour fills
/// the frame's top under it and the caption; the compositor shows the
/// desktop through the invisible border, and the hit test still finds
/// the border there. The caption's buttons are drawn where the hit test
/// finds them.
#[test]
fn the_frame_shows_one_pixel_and_the_desktop_through_the_rest() {
    let ctx = probe_window(WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 200, 100, 0);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.active_hwnd = HWND;
        ensure_surface(&mut shared, HWND);
        paint_nc(&mut shared, HWND);
    }
    let shared = ctx.shared.borrow();
    let w = shared.gui.window(HWND).unwrap();
    let surface = shared.gdi.surfaces.get(&HWND).unwrap();
    let outline = crate::win32::theme::frame_outline(true);
    assert_eq!(shown_bounds(w), Rect::new(7, 0, 193, 93));
    for (x, y) in [(7, 50), (192, 50), (100, 92), (100, 0)] {
        assert_eq!(surface.get(x, y), Some(outline), "the outline at {x},{y}");
    }
    let bar = sys_color(2);
    assert!((1..31).all(|y| surface.get(60, y) == Some(bar)), "the frame's top and the caption, in the caption's colour");
    // On the screen: the desktop at the invisible border, the outline
    // next to it.
    assert_eq!(shown_rects(w, 200, 100), [Rect::new(307, 200, 493, 293)]);
    let mut screen = Surface::new(1024, 768, 24);
    crate::win32::gdi::screen::compose_area(&shared, Rect::new(290, 190, 510, 310), &mut screen, true);
    let desktop = crate::win32::gdi::screen::DESKTOP;
    for (x, y, want) in [(300, 250, desktop), (306, 250, desktop), (307, 250, outline), (492, 250, outline), (493, 250, desktop), (400, 299, desktop), (400, 292, outline), (400, 200, outline), (400, 210, bar)] {
        assert_eq!(screen.get(x, y), Some(want), "{x},{y}");
    }
    // The invisible border still sizes the window.
    assert_eq!((nc_hit_test(w, 1, 50), nc_hit_test(w, 198, 50), nc_hit_test(w, 100, 98)), (HTLEFT, HTRIGHT, HTBOTTOM));
    assert_eq!(top_level_at(&shared.gui, 301, 250), Some(HWND));
    // The buttons: drawn where the hit test finds them, the cross in the
    // close button's middle.
    let (close, max, min) = caption_buttons(w);
    let ink = crate::win32::theme::caption_text(true);
    for (rect, hit) in [(close.unwrap(), HTCLOSE), (max.unwrap(), HTMAXBUTTON), (min.unwrap(), HTMINBUTTON)] {
        assert!((rect.left..rect.right).all(|x| nc_hit_test(w, x, rect.top) == hit && nc_hit_test(w, x, rect.bottom - 1) == hit), "{rect:?}");
    }
    let close = close.unwrap();
    assert_eq!((close.left, close.top, close.right, close.bottom), (157, 8, 192, 30));
    assert_eq!(surface.get(close.left + close.width() / 2, close.top + close.height() / 2), Some(ink));
    // A child's frame shows whole: the outline at its edge.
    drop(shared);
    let child = probe_window(WS_CHILD | WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 200, 100, 0);
    assert_eq!(shown_bounds(child.shared.borrow().gui.window(HWND).unwrap()), Rect::new(0, 0, 200, 100));
}

/// #1070: a program that places its window by its window rectangle, as
/// WPF does with Window.Left/Top/Width/Height (ILSpy's first start: 10,10,
/// 750 by 550), has its client area 8 right and 31 down of it, and shows
/// from 17,10 to 753,553: the desktop shows through the frame's invisible
/// 7 at the left, right and bottom (frame896-windows.txt's 8,31 client
/// origin and 7 0 193 93 shown part of a WS_OVERLAPPEDWINDOW). Before
/// #896 the client area was at 14,37 and the window showed whole.
#[test]
fn a_window_placed_by_its_rectangle_has_its_client_area_inside_windows_frame() {
    let ctx = ApiContext::default();
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.screen = (1024, 768);
    shared.gui.windows.push(GuestWindow { x: 10, y: 10, width: 750, height: 550, ..window(WS_OVERLAPPEDWINDOW, 0) });
    assert_eq!(client_screen_origin(&shared.gui, HWND), (18, 41));
    let w = shared.gui.window(HWND).unwrap();
    assert_eq!(client_size(w), (734, 511));
    assert_eq!(shown_rects(w, 750, 550), [Rect::new(17, 10, 753, 553)]);
}

/// The help button (WS_EX_CONTEXTHELP), and a dialog frame's caption
/// without an icon unless it was given one (#896).
#[test]
fn a_help_button_and_a_dialogs_caption_without_an_icon() {
    let ctx = probe_window(WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_VISIBLE, WS_EX_DLGMODALFRAME | 0x400, 200, 100, 0);
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.active_hwnd = HWND;
    ensure_surface(&mut shared, HWND);
    paint_nc(&mut shared, HWND);
    let w = shared.gui.window(HWND).unwrap().clone();
    assert_eq!(help_button(&w), Some(Rect::new(123, 8, 157, 30)));
    assert!(!shows_caption_icon(&w));
    assert_eq!(nc_hit_test(&w, 130, 15), HTHELP);
    let surface = shared.gdi.surfaces.get(&HWND).unwrap();
    let ink = crate::win32::theme::caption_text(true);
    assert!((123..157).any(|x| (8..30).any(|y| surface.get(x, y) == Some(ink))), "the question mark");
    // With an icon of its own, the icon shows.
    let given = GuestWindow { icon_small: 0x99, ..w };
    assert!(shows_caption_icon(&given));
    assert_eq!(nc_hit_test(&given, 10, 15), HTSYSMENU);
}

/// A menu bar's items (GetMenuBarInfo, GetMenuItemRect): from the
/// caption's bottom, a row of the bar less its bottom line high (31..50
/// on Windows), each its label and 14 wide ("File" 18 and 32, "Window"
/// 44 and 58), from the frame: Windows' places.
#[test]
fn a_menu_bars_items_are_a_row_high_and_their_labels_and_fourteen_wide() {
    assert!(ORACLE.contains(" a 400-wide window's menu bar item 0: 8 31 40 50, its text 18 x 15\n"));
    assert!(ORACLE.contains(" a 400-wide window's menu bar item 3: 113 31 171 50, its text 44 x 15\n"));
    let ctx = probe_window(WS_OVERLAPPEDWINDOW, 0, 400, 200, 5);
    let shared = ctx.shared.borrow();
    let rects = crate::win32::menu::bar_rects(&shared, HWND);
    let face = crate::win32::menu::menu_face();
    assert_eq!((rects[0].left - 300, rects[0].top - 200, rects[0].bottom - 200), (8, 31, 50));
    assert_eq!(rects[0].width(), face.text_width(b"File") + 14);
    assert_eq!((rects[3].left, rects[3].width()), (rects[2].right, face.text_width(b"Window") + 14));
    assert_eq!(rects[0].height(), system_metric(55, 1024, 768), "SM_CYMENUSIZE");
}

fn window(style: u32, ex_style: u32) -> GuestWindow {
    GuestWindow { hwnd: HWND, title: String::new(), x: 300, y: 200, width: 200, height: 100, style: style | WS_VISIBLE, ex_style, visible: true, ..Default::default() }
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
/// everything else the same. WS_EX_LEFTSCROLLBAR's bar is at the left
/// (#1038).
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

/// #1038: WS_EX_LEFTSCROLLBAR puts the vertical scroll bar at the left,
/// replayed from Windows Server 2025 (`scripts/windows-oracle/nc1038.c`,
/// run 50546922838, kept as testdata/nc1038-windows.txt; Server 2022 the
/// same): child windows of four styles with WS_EX_LEFTSCROLLBAR alone and
/// with WS_EX_LAYOUTRTL (the bar back at the right), WS_EX_RIGHT,
/// WS_EX_RTLREADING and WS_EX_CLIENTEDGE, top-level windows, the style
/// set and taken with SetWindowLong, and an EDIT and a LISTBOX in a
/// mirrored parent. For each: where the client area starts and its size
/// (WM_NCCALCSIZE), where GetScrollBarInfo has the bars, and WM_NCHITTEST
/// across the window and at its bottom corners (the size box: HTSIZE, or
/// HTBOTTOMLEFT / HTBOTTOMRIGHT on the bar's side in a sizing frame).
/// Where OTW's thick frame is narrower than Windows' (4 against 7) the
/// window is that much smaller here and the points that much further in;
/// points on Windows' frame are not compared.
#[test]
fn ws_ex_leftscrollbar_puts_the_vertical_bar_at_the_left_as_on_windows() {
    const NC: &str = include_str!("../testdata/nc1038-windows.txt");
    let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !(c.is_ascii_digit() || c == '-')).filter(|n| !n.is_empty() && *n != "-").map(|n| n.parse().unwrap()).collect() };
    let hit = |name: &str| match name {
        "CLIENT" => HTCLIENT,
        "VSCROLL" => HTVSCROLL,
        "HSCROLL" => HTHSCROLL,
        "BORDER" => HTBORDER,
        "LEFT" => HTLEFT,
        "RIGHT" => HTRIGHT,
        "BOTTOM" => HTBOTTOM,
        "BOTTOMLEFT" => HTBOTTOMLEFT,
        "BOTTOMRIGHT" => HTBOTTOMRIGHT,
        "SIZE" => HTSIZE,
        other => panic!("{other}"),
    };
    let lines: Vec<&str> = NC.lines().collect();
    let mut failed = Vec::new();
    let mut checked = 0;
    let mut sides = (0, 0);
    for (i, line) in lines.iter().enumerate() {
        let Some(head) = line.strip_prefix("    style ") else { continue };
        let name = lines[i - 1].trim();
        let n = numbers(head.split_once(';').unwrap().0.split_once(" window ").unwrap().1);
        let (style, ex) = (u32::from_str_radix(&head[..8], 16).unwrap(), u32::from_str_radix(&head[12..20], 16).unwrap());
        let (ww, wh) = (n[0], n[1]);
        // client CW x CH, ClientToScreen(0,0) at OX,OY; WM_NCCALCSIZE l t r b
        let rest = numbers(head.split_once(';').unwrap().1);
        let (cw, ch, ox, oy, calc) = (rest[0], rest[1], rest[4], rest[5], &rest[6..10]);
        // Windows' frame against OTW's.
        let wf = if style & WS_THICKFRAME != 0 && style & WS_CHILD != 0 { 7 } else { frame_width(style, ex) };
        let d = wf - frame_width(style, ex);
        let window = GuestWindow { width: ww - 2 * d, height: wh - 2 * d, style, ex_style: ex, ..window(0, 0) };
        let (l, t, r, b) = nc_insets(&window);
        let ours = (client_size(&window), (l, t, window.width - r, window.height - b));
        let want = ((cw, ch), (calc[0] - d, calc[1] - d, calc[2] - d, calc[3] - d));
        if ours != want {
            failed.push(format!("{name}: client {ours:?}, Windows {want:?}"));
        }
        // ClientToScreen(0,0): a mirrored window's client x starts at its right.
        let origin = if rtl::mirrored(&window) { window.width - r } else { l };
        if (origin, t) != (ox - d, oy - d) {
            failed.push(format!("{name}: client origin {:?}, Windows {:?}", (origin, t), (ox - d, oy - d)));
        }
        let (vertical, horizontal, _) = rtl::scroll_bar_rects(&window, window.style);
        for (k, ours) in [vertical, horizontal].into_iter().enumerate() {
            let bar = numbers(lines[i + 1 + k].split_once(" bar ").unwrap().1);
            if bar[4] == 8000 {
                // (No such bar: the EDIT and LISTBOX have no WS_HSCROLL.)
                continue;
            }
            let want = Rect::new(bar[0] - d, bar[1] - d, bar[2] - d, bar[3] - d);
            if ours != Some(want) {
                failed.push(format!("{name}: bar {k} {ours:?}, Windows {want:?}"));
            }
        }
        if let Some(v) = vertical {
            if v.left < window.width / 2 { sides.0 += 1 } else { sides.1 += 1 }
        }
        let across = lines[i + 3].trim();
        let y = numbers(across.split_once(':').unwrap().0)[0];
        let mut points: Vec<(i32, i32, &str)> = across.split_once(": ").unwrap().1.split(';').filter(|p| !p.trim().is_empty()).map(|p| {
            let w: Vec<&str> = p.split_whitespace().collect();
            (w[0].parse().unwrap(), y, w[1])
        }).collect();
        for p in lines[i + 4].trim().strip_prefix("bottom: ").unwrap().split(';').filter(|p| !p.trim().is_empty()) {
            let w: Vec<&str> = p.split_whitespace().collect();
            let (x, y) = w[0].split_once(',').unwrap();
            points.push((x.parse().unwrap(), y.parse().unwrap(), w[1]));
        }
        for (x, y, answer) in points {
            if x < wf || x >= ww - wf || y >= wh - wf {
                continue;
            }
            let ours = nc_hit_test(&window, x - d, y - d);
            if ours != hit(answer) {
                failed.push(format!("{name}: WM_NCHITTEST {x},{y} {ours}, Windows {answer}"));
            }
            checked += 1;
        }
    }
    assert!(failed.is_empty(), "{} failed:\n{}", failed.len(), failed.join("\n"));
    assert!(checked > 300, "{checked}");
    assert!(sides.0 > 15 && sides.1 > 15, "{sides:?}");
    // An EDIT in a mirrored parent is not mirrored, WS_EX_LEFTSCROLLBAR
    // given instead: its bar at the left as Windows has it.
    let (_, ex) = rtl::edit_styles(0x5020_0004, WS_EX_CLIENTEDGE | rtl::WS_EX_LAYOUTRTL);
    assert_eq!(ex, 0x7200);
    assert!(NC.contains("  EDIT, WS_EX_CLIENTEDGE, WS_VSCROLL | ES_MULTILINE:\n    style 50200006 ex 00007200"));
}
