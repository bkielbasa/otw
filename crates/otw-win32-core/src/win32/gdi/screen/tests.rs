//! The screen DC: reading only what a call reads (#956), and the
//! desktop's screen as a program reads it (#957).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::atomic::{AtomicI32, Ordering};

use super::*;
use crate::{
    kernel::pe::ImportName,
    win32::{gdi::DcTarget, nt6::testing::Sparse, ApiContext},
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
