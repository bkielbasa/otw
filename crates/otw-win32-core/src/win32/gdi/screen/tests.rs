//! The screen DC: reading only what a call reads (#956), drawing on it
//! (#955), and the desktop's screen as a program reads it (#957).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::atomic::{AtomicI32, Ordering};

use super::*;
use crate::{
    kernel::pe::ImportName,
    win32::{gdi::DcTarget, nt6::testing::Sparse, ApiContext, GuestMemory},
};

fn call(ctx: &ApiContext, memory: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

fn gdi(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    call(ctx, memory, "GDI32.dll", name, args)
}

const TOP: u32 = 0x1_0010;
const GREY: u32 = 0x0012_3456;

/// A 320 x 200 screen with one 100 x 50 window at (30, 40), filled with
/// GREY, in the headless runner; and a screen DC.
fn screen(memory: &mut Sparse) -> (ApiContext, u32) {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.screen = (320, 200);
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: TOP, x: 30, y: 40, width: 100, height: 50, style: 0x8000_0000, visible: true, ..Default::default() });
        crate::win32::user::ensure_surface(&mut shared, TOP);
        shared.gdi.surfaces.get_mut(&TOP).unwrap().pixels.fill(GREY);
    }
    let hdc = call(&ctx, memory, "USER32.dll", "GetDC", &[0]);
    (ctx, hdc)
}

/// The screen as the runner's screenshot shows it, at (x, y).
fn shown(ctx: &ApiContext, x: i32, y: i32) -> u32 {
    let screen = crate::win32::user::screen_of(&ctx.shared.borrow());
    screen.pixels[(y * screen.width + x) as usize]
}

fn line(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, from: (i32, i32), to: (i32, i32)) {
    gdi(ctx, memory, "MoveToEx", &[hdc, from.0 as u32, from.1 as u32, 0]);
    gdi(ctx, memory, "LineTo", &[hdc, to.0 as u32, to.1 as u32]);
}

/// #955: a line drawn on the screen DC shows on the screen, over the
/// window and the desktop, the whole screen long (not clipped to the
/// screen DC's 1 x 1 surface before a first read).
#[test]
fn a_line_drawn_on_the_screen_dc_is_on_the_screen() {
    let mut memory = Sparse::new(4);
    let (ctx, hdc) = screen(&mut memory);
    let pen = gdi(&ctx, &mut memory, "CreatePen", &[0, 1, 0x0000_00FF]);
    gdi(&ctx, &mut memory, "SelectObject", &[hdc, pen]);
    line(&ctx, &mut memory, hdc, (0, 45), (300, 45));
    // (Red: COLORREF 0x0000FF is 0xFF0000 on the surface.)
    assert_eq!(shown(&ctx, 10, 45), 0xFF_0000, "over the desktop");
    assert_eq!(shown(&ctx, 50, 45), 0xFF_0000, "over the window");
    assert_eq!(shown(&ctx, 299, 45), 0xFF_0000, "to its end");
    assert_eq!(shown(&ctx, 300, 45), DESKTOP, "not its last point");
    assert_eq!(shown(&ctx, 50, 46), GREY, "nor elsewhere");
    // The window's own surface is not drawn on.
    assert_eq!(ctx.shared.borrow().gdi.surfaces[&TOP].pixels[5 * 100 + 20], GREY);
    // Read back from the screen DC.
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[hdc, 50, 45]), 0x0000_00FF);
}

/// #955: a rubber band drawn with R2_NOT (or XOR) twice takes itself
/// off: the second drawing starts from the screen as the first left it.
#[test]
fn an_xor_rectangle_drawn_twice_leaves_nothing() {
    let mut memory = Sparse::new(4);
    let (ctx, hdc) = screen(&mut memory);
    gdi(&ctx, &mut memory, "SetROP2", &[hdc, 6]); // R2_NOT
    let null_brush = gdi(&ctx, &mut memory, "GetStockObject", &[5]);
    gdi(&ctx, &mut memory, "SelectObject", &[hdc, null_brush]);
    gdi(&ctx, &mut memory, "Rectangle", &[hdc, 20, 30, 60, 70]);
    assert_eq!(shown(&ctx, 20, 50), !DESKTOP & 0xFF_FFFF, "the left side, over the desktop");
    assert_eq!(shown(&ctx, 40, 30), !DESKTOP & 0xFF_FFFF, "the top side");
    assert_eq!(shown(&ctx, 59, 50), !GREY & 0xFF_FFFF, "the right side, over the window");
    assert_eq!(shown(&ctx, 40, 50), GREY, "inside: as it was");
    assert!(!ctx.shared.borrow().gdi.ink.is_empty());
    gdi(&ctx, &mut memory, "Rectangle", &[hdc, 20, 30, 60, 70]);
    assert_eq!((shown(&ctx, 20, 50), shown(&ctx, 59, 50)), (DESKTOP, GREY));
    assert!(ctx.shared.borrow().gdi.ink.is_empty(), "nothing drawn is kept");
    // PatBlt(DSTINVERT) the same way.
    gdi(&ctx, &mut memory, "PatBlt", &[hdc, 25, 35, 10, 10, 0x0055_0009]);
    assert_eq!(shown(&ctx, 34, 44), !GREY & 0xFF_FFFF);
    gdi(&ctx, &mut memory, "PatBlt", &[hdc, 25, 35, 10, 10, 0x0055_0009]);
    assert_eq!(shown(&ctx, 34, 44), GREY);
    assert!(ctx.shared.borrow().gdi.ink.is_empty());
}

/// #955: what is drawn on the screen DC stays until what is under it
/// changes: a window painting there takes it away; elsewhere it stays.
#[test]
fn a_window_painting_under_the_drawing_takes_it_away() {
    let mut memory = Sparse::new(4);
    let (ctx, hdc) = screen(&mut memory);
    let pen = gdi(&ctx, &mut memory, "CreatePen", &[0, 1, 0x0000_FF00]);
    gdi(&ctx, &mut memory, "SelectObject", &[hdc, pen]);
    line(&ctx, &mut memory, hdc, (0, 50), (200, 50));
    // The window paints part of its row 10 (screen row 50).
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gdi.surfaces.get_mut(&TOP).unwrap().pixels[10 * 100..10 * 100 + 50].fill(0x0000_00AA);
    }
    assert_eq!(shown(&ctx, 40, 50), 0x0000_00AA, "painted over");
    assert_eq!(shown(&ctx, 100, 50), 0x00_FF00, "the window, not painted there");
    assert_eq!(shown(&ctx, 10, 50), 0x00_FF00, "the desktop");
    // The next drawing finds it gone and keeps it so.
    line(&ctx, &mut memory, hdc, (0, 60), (1, 60));
    ctx.shared.borrow_mut().gdi.surfaces.get_mut(&TOP).unwrap().pixels[10 * 100..10 * 100 + 50].fill(GREY);
    assert_eq!(shown(&ctx, 40, 50), GREY, "not drawn again when the window shows what it had");
}

/// #955: a window that repaints (BeginPaint) takes away what was drawn
/// over the part it repaints, though it paints what it had.
#[test]
fn a_window_that_repaints_takes_the_drawing_over_it_away() {
    let mut memory = Sparse::new(4);
    let (ctx, hdc) = screen(&mut memory);
    let pen = gdi(&ctx, &mut memory, "CreatePen", &[0, 1, 0x0000_FF00]);
    gdi(&ctx, &mut memory, "SelectObject", &[hdc, pen]);
    line(&ctx, &mut memory, hdc, (0, 50), (200, 50));
    line(&ctx, &mut memory, hdc, (0, 100), (200, 100));
    // Its left half repainted.
    let _ = memory.write_bytes(0x3000, &[0, 0, 0, 0, 0, 0, 0, 0, 50, 0, 0, 0, 50, 0, 0, 0]);
    call(&ctx, &mut memory, "USER32.dll", "InvalidateRect", &[TOP, 0x3000, 0]);
    let paint = call(&ctx, &mut memory, "USER32.dll", "BeginPaint", &[TOP, 0x3100]);
    assert_ne!(paint, 0);
    call(&ctx, &mut memory, "USER32.dll", "EndPaint", &[TOP, 0x3100]);
    assert_eq!(shown(&ctx, 40, 50), GREY, "repainted");
    assert_eq!(shown(&ctx, 90, 50), 0x00_FF00, "not repainted there");
    assert_eq!((shown(&ctx, 10, 50), shown(&ctx, 40, 100)), (0x00_FF00, 0x00_FF00), "the desktop, and below the window");
}

/// The host's screen for the test below: 64 x 48 of 0x00ABCDEF, the
/// rows it was last asked for.
static ASKED: [AtomicI32; 2] = [AtomicI32::new(-1), AtomicI32::new(-1)];

fn host_asked(surface: &mut Surface, rows: core::ops::Range<i32>) {
    ASKED[0].store(rows.start, Ordering::SeqCst);
    ASKED[1].store(rows.end.min(48), Ordering::SeqCst);
    host(surface, rows);
}

/// The host's screen (bare metal's desktop): 64 x 48 of 0x00ABCDEF.
fn host(surface: &mut Surface, rows: core::ops::Range<i32>) {
    let pixels = vec![0x00AB_CDEF; 64 * 48];
    shown_rows(surface, rows, (64, 48), true, &pixels);
}

/// A screen DC where the host gives the screen, and a 16 x 16 bitmap's DC.
fn hosted(memory: &mut Sparse, shown: fn(&mut Surface, core::ops::Range<i32>)) -> (ApiContext, u32, u32) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.screen = (64, 48);
    ctx.shared.borrow_mut().gdi.shown = Some(shown);
    let screen = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Screen);
    let target = gdi(&ctx, memory, "CreateCompatibleDC", &[screen]);
    let bitmap = gdi(&ctx, memory, "CreateCompatibleBitmap", &[screen, 16, 16]);
    gdi(&ctx, memory, "SelectObject", &[target, bitmap]);
    (ctx, screen, target)
}

/// #956: a blit from the screen DC asks the host for the rows it reads
/// (and two more each side), not the whole screen; GetPixel for its row.
#[test]
fn a_blit_from_the_screen_dc_asks_the_host_for_its_rows() {
    let mut memory = Sparse::new(4);
    let (ctx, screen, target) = hosted(&mut memory, host_asked);
    let asked = || (ASKED[0].load(Ordering::SeqCst), ASKED[1].load(Ordering::SeqCst));
    assert_eq!(gdi(&ctx, &mut memory, "BitBlt", &[target, 0, 0, 10, 10, screen, 5, 20, 0x00CC_0020]), 1);
    assert_eq!(asked(), (18, 32), "rows 20..30, and two more each side");
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[target, 9, 9]), 0x00EF_CDAB);
    // A StretchBlt's source upside down: its rows all the same.
    assert_eq!(gdi(&ctx, &mut memory, "StretchBlt", &[target, 0, 0, 16, 16, screen, 0, 40, 8, (-8i32) as u32, 0x00CC_0020]), 1);
    assert_eq!(asked(), (30, 42));
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[screen, 3, 7]), 0x00EF_CDAB);
    assert_eq!(asked(), (7, 8), "GetPixel: its row");
}

/// #955: what is drawn on the screen DC where the host composes the
/// screen (bare metal) is the program's ink: the whole screen is read
/// first (what it draws may read it), a read sees what it drew before the
/// desktop shows it, and the desktop shows it over its frame where that
/// is as it was drawn over.
#[test]
fn what_is_drawn_where_the_host_shows_the_screen_is_read_back_and_shown() {
    let mut memory = Sparse::new(4);
    let (ctx, screen, target) = hosted(&mut memory, host);
    let pen = gdi(&ctx, &mut memory, "CreatePen", &[0, 1, 0x0000_00FF]);
    gdi(&ctx, &mut memory, "SelectObject", &[screen, pen]);
    gdi(&ctx, &mut memory, "MoveToEx", &[screen, 0, 25, 0]);
    gdi(&ctx, &mut memory, "LineTo", &[screen, 64, 25]);
    assert_eq!(ctx.shared.borrow().gdi.ink.len(), 64);
    // (The host's screen does not have it: the desktop has not shown it.)
    assert_eq!(gdi(&ctx, &mut memory, "BitBlt", &[target, 0, 0, 10, 10, screen, 5, 20, 0x00CC_0020]), 1);
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[target, 0, 5]), 0x0000_00FF);
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[target, 0, 4]), 0x00EF_CDAB);
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[screen, 63, 25]), 0x0000_00FF);
    // As the desktop shows it: over its frame, where that is unchanged.
    let ink = ctx.shared.borrow().gdi.ink.clone();
    let mut frame = Surface::new(64, 48, 24);
    frame.pixels.fill(0x00AB_CDEF);
    frame.pixels[25 * 64 + 3] = 0x0011_1111;
    let whole = frame.bounds();
    ink.show(&mut frame, whole);
    assert_eq!((frame.pixels[25 * 64 + 2], frame.pixels[25 * 64 + 3], frame.pixels[24 * 64 + 2]), (0xFF_0000, 0x0011_1111, 0x00AB_CDEF));
}

/// #956: in the headless runner a read composes only the area it reads.
#[test]
fn a_read_in_the_runner_composes_only_its_area() {
    let mut memory = Sparse::new(4);
    let (ctx, hdc) = screen(&mut memory);
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[hdc, 50, 60]), 0x0056_3412);
    {
        let shared = ctx.shared.borrow();
        let surface = &shared.gdi.screen;
        assert_eq!((surface.width, surface.height), (320, 200));
        assert_eq!(surface.pixels[60 * 320 + 50], GREY);
        assert_eq!((surface.pixels[60 * 320 + 49], surface.pixels[59 * 320 + 50]), (0, 0), "nothing else composed");
    }
    let target = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[hdc]);
    let bitmap = gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[hdc, 8, 8]);
    gdi(&ctx, &mut memory, "SelectObject", &[target, bitmap]);
    assert_eq!(gdi(&ctx, &mut memory, "BitBlt", &[target, 0, 0, 8, 8, hdc, 26, 36, 0x00CC_0020]), 1);
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[target, 3, 3]), 0x0080_8000, "the desktop");
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[target, 4, 4]), 0x0056_3412, "the window");
    let shared = ctx.shared.borrow();
    let surface = &shared.gdi.screen;
    assert_eq!(surface.pixels[34 * 320 + 24], DESKTOP, "two pixels more each side");
    assert_eq!((surface.pixels[33 * 320 + 24], surface.pixels[34 * 320 + 23], surface.pixels[46 * 320 + 36]), (0, 0, 0), "and no more");
}

/// #957: the desktop's copy of the screen as a program reads it: the
/// rows asked for, as 0x00RRGGBB whether the screen is BGR or RGB, black
/// where nothing was shown yet; the surface made the screen's size.
#[test]
fn the_desktops_screen_is_read_as_rgb_rows() {
    let pixels = [0x0011_2233, 0x0044_5566, 0xFF00_0000, 0x0077_8899, 0x00AA_BBCC, 0x00DD_EEFF];
    let mut surface = Surface::new(1, 1, 24);
    shown_rows(&mut surface, 1..2, (3, 2), true, &pixels);
    assert_eq!((surface.width, surface.height), (3, 2));
    assert_eq!(surface.pixels, [0, 0, 0, 0x0077_8899, 0x00AA_BBCC, 0x00DD_EEFF], "row 1 only");
    shown_rows(&mut surface, 0..i32::MAX, (3, 2), false, &pixels);
    assert_eq!(surface.pixels, [0x0033_2211, 0x0066_5544, 0, 0x0099_8877, 0x00CC_BBAA, 0x00FF_EEDD], "swapped; the unshown pixel black");
    shown_rows(&mut surface, -5..0, (3, 2), true, &pixels);
    assert_eq!(surface.pixels[0], 0x0033_2211, "no rows: nothing");
}

/// #955: what a drawing changed, over what (ScreenInk alone).
#[test]
fn ink_keeps_the_pixels_a_drawing_changed_over_what_they_covered() {
    let mut before = Surface::new(4, 2, 24);
    before.pixels.fill(0x10);
    let mut after = before.clone();
    after.pixels[1] = 0x20;
    after.pixels[5] = 0x30;
    let mut ink = ScreenInk::default();
    ink.record(&before, &after);
    assert_eq!(ink.len(), 2);
    let serial = ink.serial();
    // Drawn over again: still over what was under it at first.
    let mut again = after.clone();
    again.pixels[1] = 0x40;
    ink.record(&after, &again);
    assert_ne!(ink.serial(), serial);
    let mut frame = before.clone();
    let whole = frame.bounds();
    ink.show(&mut frame, whole);
    assert_eq!(frame.pixels, [0x10, 0x40, 0x10, 0x10, 0x10, 0x30, 0x10, 0x10]);
    // Back to what was under it: no longer drawn.
    ink.record(&again, &{
        let mut s = again.clone();
        s.pixels[1] = 0x10;
        s
    });
    assert_eq!(ink.len(), 1);
    // Shown only inside the area asked, and where the screen is as it was.
    let mut frame = before.clone();
    ink.show(&mut frame, Rect::new(0, 0, 4, 1));
    assert_eq!(frame.pixels[5], 0x10);
    frame.pixels[5] = 0x77;
    ink.show(&mut frame, whole);
    assert_eq!(frame.pixels[5], 0x77);
    // A drawing that finds it not shown drops it.
    let mut found = before.clone();
    found.pixels[5] = 0x77;
    ink.record(&found, &found);
    assert!(ink.is_empty());
    // Another screen size: it starts again.
    ink.record(&Surface::new(2, 2, 24), &Surface::new(2, 2, 24));
    assert!(ink.is_empty());
}
