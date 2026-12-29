//! What a program draws on its window's frame through GetWindowDC
//! (#2602), replayed against what `nc2602.c` printed on Windows
//! (`testdata/nc2602-windows.txt`): the pixels outside the client area
//! that show, in 32- and 64-bit programs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::windowpos_tests::PROGRAM_PROC;
use crate::win32::nt6::testing::Sparse;
use crate::win32::see_through::Layering;

const WINDOWS: &str = include_str!("testdata/nc2602-windows.txt");
/// (Not 0x10, the desktop's handle: its DC would be the screen's.)
const WINDOW: u32 = 0x1_0010;
const MAGENTA: u32 = 0xFF_00FF;
const FRAMED: u32 = 0x00CF_0000;
/// Audacity 4's dialogs.
const AUDACITY: u32 = 0x86CC_0000;
const DIALOG: u32 = 0x80C8_0000;

/// What the program does with its messages.
#[derive(Clone, Copy, PartialEq)]
enum Does {
    /// DefWindowProc has them all.
    Nothing,
    /// WM_ERASEBKGND: a rectangle of the client area's size, filled at
    /// GetWindowDC's origin (Audacity 4).
    Erases,
    /// WM_NCACTIVATE and WM_NCPAINT kept.
    Keeps,
    /// The same, its frame filled in them.
    FillsFrame,
    /// Its frame filled after DefWindowProc had them.
    FillsFrameAfter,
}

struct Program<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    does: Does,
}

impl GuestMemory for Program<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        assert_eq!(func, PROGRAM_PROC);
        let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
        let ctx = self.ctx;
        let frame = matches!(msg, WM_NCACTIVATE | WM_NCPAINT);
        match self.does {
            Does::Erases if msg == WM_ERASEBKGND => {
                let (w, h) = ctx.shared.borrow().gui.window(hwnd).map(client_size).unwrap();
                self.fill(hwnd, w, h);
                return Some(1);
            }
            Does::Keeps if frame => return Some(1),
            Does::FillsFrame if frame => {
                self.fill(hwnd, 400, 240);
                return Some(1);
            }
            Does::FillsFrameAfter if frame => {
                let result = def_window_proc(ctx, self, hwnd, msg, wparam, lparam);
                self.fill(hwnd, 400, 240);
                return Some(result);
            }
            _ => {}
        }
        Some(def_window_proc(ctx, self, hwnd, msg, wparam, lparam))
    }
}

impl Program<'_> {
    fn api(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        let ctx = self.ctx;
        crate::win32::dispatch_with_memory(ctx, self, dll, &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
    }

    /// FillRect(GetWindowDC(hwnd), 0 0 w h, magenta).
    fn fill(&mut self, hwnd: u32, w: i32, h: i32) {
        const RECT: u32 = 0x7000;
        let dc = self.api("USER32.dll", "GetWindowDC", &[hwnd]);
        let brush = self.api("GDI32.dll", "CreateSolidBrush", &[MAGENTA]);
        let _ = crate::win32::gdi::write_rect_at(self, u64::from(RECT), Rect::new(0, 0, w, h));
        self.api("USER32.dll", "FillRect", &[dc, RECT, brush]);
        self.api("GDI32.dll", "DeleteObject", &[brush]);
        self.api("USER32.dll", "ReleaseDC", &[hwnd, dc]);
    }

    fn change(&mut self, change: impl FnOnce(&mut GuestWindow)) {
        change(self.ctx.shared.borrow_mut().gui.window_mut(WINDOW).unwrap());
    }

    /// What shows of the magenta outside the client area: how many pixels
    /// and the rectangle around them, in the window's coordinates.
    fn outside(&self) -> (i32, [i32; 4]) {
        let shared = self.ctx.shared.borrow();
        let window = shared.gui.window(WINDOW).unwrap();
        let (top, ox, oy) = origin_in_top(&shared.gui, WINDOW).unwrap();
        let surface = &shared.gdi.surfaces[&top];
        let (l, t, r, b) = nc_insets(window);
        let client = Rect::new(l, t, window.width - r, window.height - b);
        let (mut count, mut seen) = (0, [i32::MAX, i32::MAX, 0, 0]);
        for y in 0..window.height {
            for x in 0..window.width {
                if !client.contains(x, y) && surface.get(x + ox, y + oy) == Some(MAGENTA) {
                    count += 1;
                    seen = [seen[0].min(x), seen[1].min(y), seen[2].max(x + 1), seen[3].max(y + 1)];
                }
            }
        }
        (count, if count == 0 { [0; 4] } else { seen })
    }

    /// The client area's, from `insets`, as the probe printed it.
    fn client(&self) -> [i32; 4] {
        let shared = self.ctx.shared.borrow();
        let window = shared.gui.window(WINDOW).unwrap();
        let (l, t, r, b) = nc_insets(window);
        [l, t, window.width - r, window.height - b]
    }
}

/// The line of `name`: its client rectangle, and what showed outside it.
fn on_windows(name: &str) -> ([i32; 4], (i32, [i32; 4])) {
    let line = WINDOWS.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix(": client ")).unwrap_or_else(|| panic!("no line {name:?}"));
    let numbers: Vec<i32> = line.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect();
    ([numbers[0], numbers[1], numbers[2], numbers[3]], (numbers[4], [numbers[5], numbers[6], numbers[7], numbers[8]]))
}

/// A hidden window 400 x 240 of `style` and `ex_style`.
fn program(ctx: &ApiContext, x64: bool, style: u32, ex_style: u32, does: Does) -> Program<'_> {
    let mut shared = ctx.shared.borrow_mut();
    shared.x64 = x64;
    shared.gui.screen = (1024, 768);
    shared.gui.windows.push(GuestWindow { hwnd: WINDOW, class: "Nc2602".into(), style, ex_style, wndproc: PROGRAM_PROC, x: 100, y: 100, width: 400, height: 240, ..Default::default() });
    ensure_surface(&mut shared, WINDOW);
    Program { ctx, memory: Sparse::new(if x64 { 8 } else { 4 }), does }
}

/// `name`'s line: the window made and shown, `change`d, filled, and what
/// shows compared (Windows leaves 16 of the pixels in the corners of a
/// frame the program draws).
fn replay(name: &str, style: u32, ex_style: u32, does: Does, change: impl Fn(&mut Program<'_>)) {
    for x64 in [false, true] {
        let ctx = ApiContext::default();
        let mut p = program(&ctx, x64, style, ex_style, does);
        show_window(&ctx, &mut p, WINDOW, 5);
        change(&mut p);
        match does {
            // (Its WM_PAINT's BeginPaint, which erases.)
            Does::Erases => {
                begin_paint(&ctx, &mut p, WINDOW, 0);
            }
            Does::FillsFrame | Does::FillsFrameAfter => {}
            Does::Nothing | Does::Keeps => p.fill(WINDOW, 400, 240),
        }
        let (client, (count, bounds)) = on_windows(name);
        assert_eq!(p.client(), client, "{name}, x64 {x64}");
        let shown = p.outside();
        assert_eq!(shown.1, bounds, "{name}, x64 {x64}");
        assert!((shown.0 - count).abs() <= 16, "{name}, x64 {x64}: {} for {count}", shown.0);
        // (The drawing did take place: it shows in the client area.)
        let shared = ctx.shared.borrow();
        assert_eq!(shared.gdi.surfaces[&WINDOW].get(200, 120), Some(MAGENTA), "{name}, x64 {x64}");
    }
}

fn as_it_is(_: &mut Program<'_>) {}

#[test]
fn a_dialog_that_fills_its_window_dc_as_it_is_erased_keeps_its_caption() {
    replay("own erase, the client's size", AUDACITY, 0, Does::Erases, as_it_is);
}

#[test]
fn the_dwms_frame_shows_nothing_of_the_programs_drawing() {
    for (name, style, ex_style) in [
        ("overlappedwindow", FRAMED, 0),
        ("audacity popup", AUDACITY, 0),
        ("popup caption sysmenu", DIALOG, 0),
        ("popup caption", 0x80C0_0000, 0),
        ("popup thickframe", 0x8004_0000, 0),
        ("toolwindow", DIALOG, WS_EX_TOOLWINDOW),
        ("client edge", FRAMED, WS_EX_CLIENTEDGE),
        ("own ncpaint after DefWindowProc", FRAMED, 0),
    ] {
        replay(name, style, ex_style, if name.starts_with("own") { Does::FillsFrameAfter } else { Does::Nothing }, as_it_is);
    }
}

#[test]
fn scroll_bars_a_menu_bar_and_a_static_edge_take_the_drawing() {
    replay("scroll bars", FRAMED | WS_VSCROLL | WS_HSCROLL, 0, Does::Nothing, as_it_is);
    replay("static edge", FRAMED, WS_EX_STATICEDGE, Does::Nothing, as_it_is);
    replay("menu", FRAMED, 0, Does::Nothing, |p| p.change(|w| w.menu = 0x77));
}

#[test]
fn frames_the_dwm_does_not_draw_take_the_drawing() {
    for (name, style, ex_style) in [
        ("popup", 0x8000_0000, 0),
        ("popup border", 0x8080_0000, 0),
        ("popup dlgframe", 0x8040_0000, 0),
        ("popup dlgmodalframe", 0x8000_0000, 1),
        ("popup client edge", 0x8000_0000, WS_EX_CLIENTEDGE),
        ("popup border scroll bars", 0x8080_0000 | WS_VSCROLL | WS_HSCROLL, 0),
    ] {
        replay(name, style, ex_style, Does::Nothing, as_it_is);
    }
}

#[test]
fn a_childs_frame_takes_the_drawing() {
    for x64 in [false, true] {
        let ctx = ApiContext::default();
        let mut p = program(&ctx, x64, WS_CHILD | FRAMED, 0, Does::Nothing);
        p.change(|w| (w.parent, w.x, w.y, w.width, w.height, w.visible, w.frame_by_dwm) = (0x20, 20, 20, 300, 180, true, true));
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.insert(0, GuestWindow { hwnd: 0x20, style: 0x8000_0000, width: 400, height: 240, visible: true, ..Default::default() });
            ensure_surface(&mut shared, 0x20);
        }
        p.fill(WINDOW, 400, 240);
        let (client, (count, bounds)) = on_windows("child overlappedwindow");
        let shown = p.outside();
        assert_eq!((p.client(), shown.1), (client, bounds), "x64 {x64}");
        assert!((shown.0 - count).abs() <= 16, "x64 {x64}: {} for {count}", shown.0);
    }
}

#[test]
fn a_window_region_gives_the_program_its_frame() {
    let region = |p: &mut Program<'_>| {
        let region = p.api("GDI32.dll", "CreateRectRgn", &[0, 0, 400, 240]);
        p.api("USER32.dll", "SetWindowRgn", &[WINDOW, region, 1]);
    };
    replay("region", FRAMED, 0, Does::Nothing, region);
    // (Audacity 4 takes one off its dialogs that have none.)
    replay("region taken off", FRAMED, 0, Does::Nothing, |p| {
        region(p);
        p.api("USER32.dll", "SetWindowRgn", &[WINDOW, 0, 1]);
    });
}

#[test]
fn nc_rendering_turned_off_gives_the_program_its_frame() {
    fn policy(p: &mut Program<'_>, value: u32) {
        let _ = p.write_u32(0x7100, value);
        assert_eq!(p.api("dwmapi.dll", "DwmSetWindowAttribute", &[WINDOW, 2, 0x7100, 4]), 0);
    }
    replay("(0) ncrendering disabled", FRAMED, 0, Does::Nothing, |p| policy(p, 1));
    replay("(0) ncrendering enabled", FRAMED, 0, Does::Nothing, |p| {
        policy(p, 1);
        policy(p, 2);
    });
}

#[test]
fn a_program_that_keeps_the_frames_messages_draws_its_own() {
    replay("kept both", FRAMED, 0, Does::Keeps, as_it_is);
    replay("own ncpaint, no DefWindowProc", FRAMED, 0, Does::FillsFrame, as_it_is);
    replay("own ncpaint, popup caption", DIALOG, 0, Does::FillsFrame, as_it_is);
    // Kept only from its next activation on.
    replay("kept none, then both", FRAMED, 0, Does::Nothing, |p| {
        p.does = Does::Keeps;
        let ctx = p.ctx;
        deactivate_program(ctx, p);
    });
}

#[test]
fn a_layered_windows_frame_is_the_dwms_and_a_picture_covers_it() {
    replay("layered", FRAMED, 0x8_0000, Does::Nothing, |p| p.change(|w| w.layering = Some(Layering::attributes(0, 255, 2))));
    // UpdateLayeredWindow's picture is the whole window.
    let picture = GuestWindow { style: FRAMED, ex_style: 0x8_0000, width: 400, height: 240, frame_by_dwm: true, layering: Some(Layering::picture(0, 255, 1, 2)), ..Default::default() };
    assert_eq!(dwm_drawn::drawable(&picture), None);
}

#[test]
fn a_frame_taken_in_nccalcsize_is_left_to_the_program() {
    // Firefox's and Chromium's windows: the client area over the caption.
    replay("nccalcsize all client", FRAMED, 0, Does::Nothing, |p| p.change(|w| w.nc_override = Some((0, 0, 0, 0))));
    let partly = GuestWindow { style: FRAMED, width: 400, height: 240, frame_by_dwm: true, nc_override: Some((8, 0, 8, 8)), ..Default::default() };
    assert_eq!(dwm_drawn::drawable(&partly), None);
}

#[test]
fn the_frame_can_be_read_through_the_window_dc_and_not_blitted_on() {
    for x64 in [false, true] {
        let ctx = ApiContext::default();
        let mut p = program(&ctx, x64, FRAMED, 0, Does::Nothing);
        show_window(&ctx, &mut p, WINDOW, 5);
        p.fill(WINDOW, 400, 240);
        let dc = p.api("USER32.dll", "GetWindowDC", &[WINDOW]);
        let caption = p.api("GDI32.dll", "GetPixel", &[dc, 200, 4]);
        assert!(caption != 0xFFFF_FFFF && caption != MAGENTA, "{caption:#x}, x64 {x64}");
        p.api("GDI32.dll", "BitBlt", &[dc, 0, 0, 400, 31, dc, 0, 100, 0x00CC_0020]);
        assert_eq!(p.api("GDI32.dll", "GetPixel", &[dc, 200, 4]), caption, "x64 {x64}");
    }
}
