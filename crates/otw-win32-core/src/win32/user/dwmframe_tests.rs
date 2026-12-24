//! A window whose client area takes its caption's place under DWM glass,
//! as SumatraPDF's (#2004): the DWM's caption buttons through dwmapi's
//! calls and on the screen.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::message_tests::Sparse;
use super::screen_tests::{end_process, process_with_window};

const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const WM_NCHITTEST: u32 = 0x84;

/// A process (64-bit or not) with a WS_OVERLAPPEDWINDOW 503 x 652 at
/// (300, 200) whose client area starts at its top (as WM_NCCALCSIZE gave
/// it), and its memory.
fn sumatra_like(x64: bool) -> (ApiContext, u32, Sparse) {
    let (ctx, hwnd) = process_with_window("OTW_Dwm2004", WS_OVERLAPPEDWINDOW, 0, "");
    ctx.shared.borrow_mut().x64 = x64;
    let pid = ctx.shared.borrow().pid;
    let mut m = Sparse(Default::default(), crate::win32::tid::first_thread(pid));
    dispatch(&ctx, &mut m, &ImportName::ByName("MoveWindow".into()), &[hwnd, 300, 200, 503, 652, 0], 0);
    ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().nc_override = Some((8, 0, 8, 8));
    (ctx, hwnd, m)
}

fn modern(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::modern::dispatch(ctx, m, name, args).unwrap().value
}

/// Extend the frame 38 rows into the client area at the top.
fn extend(ctx: &ApiContext, m: &mut Sparse, hwnd: u32) -> u64 {
    let _ = m.write_bytes(0x6100, &[0, 0, 0, 0, 0, 0, 0, 0, 38, 0, 0, 0, 0, 0, 0, 0]);
    crate::win32::nt6::display::call(ctx, m, "DwmExtendFrameIntoClientArea", &[u64::from(hwnd), 0x6100]).unwrap()
}

fn lparam(x: i32, y: i32) -> u32 {
    (x as u32 & 0xFFFF) | ((y as u32 & 0xFFFF) << 16)
}

#[test]
fn caption_button_bounds_are_answered_in_the_windows_coordinates() {
    for x64 in [true, false] {
        let (ctx, hwnd, mut m) = sumatra_like(x64);
        assert_eq!(modern(&ctx, &mut m, "DwmGetWindowAttribute", &[hwnd, 5, 0x6000, 16]), 0);
        let rect: Vec<u32> = (0..4).map(|i| m.read_u32(0x6000 + 4 * i).unwrap()).collect();
        assert_eq!(rect, [350, 0, 496, 30], "x64 {x64}");
        // A buffer under a RECT: HRESULT_FROM_WIN32(ERROR_INSUFFICIENT_BUFFER).
        assert_eq!(modern(&ctx, &mut m, "DwmGetWindowAttribute", &[hwnd, 5, 0x6000, 15]), 0x8007_007A);
        end_process(&ctx);
    }
}

#[test]
fn dwm_def_window_proc_finds_the_buttons_on_glass() {
    let (ctx, hwnd, mut m) = sumatra_like(true);
    // No glass yet: FALSE, the result as it was.
    let _ = m.write_u32(0x6200, 0x77);
    assert_eq!(modern(&ctx, &mut m, "DwmDefWindowProc", &[hwnd, WM_NCHITTEST, 0, lparam(300 + 470, 200 + 15), 0x6200]), 0);
    assert_eq!(m.read_u32(0x6200), Some(0x77));
    assert_eq!(extend(&ctx, &mut m, hwnd), 0);
    // The close, maximize and minimize buttons (screen coordinates).
    for (x, hit) in [(470, HTCLOSE), (420, HTMAXBUTTON), (380, HTMINBUTTON)] {
        assert_eq!(modern(&ctx, &mut m, "DwmDefWindowProc", &[hwnd, WM_NCHITTEST, 0, lparam(300 + x, 200 + 15), 0x6200]), 1, "{x}");
        assert_eq!(m.read_u32(0x6200), Some(hit as u32), "{x}");
    }
    // Beside them, and other messages: FALSE.
    let _ = m.write_u32(0x6200, 0x77);
    assert_eq!(modern(&ctx, &mut m, "DwmDefWindowProc", &[hwnd, WM_NCHITTEST, 0, lparam(300 + 200, 200 + 15), 0x6200]), 0);
    assert_eq!(modern(&ctx, &mut m, "DwmDefWindowProc", &[hwnd, 0xA1, HTCLOSE as u32, lparam(300 + 470, 200 + 15), 0x6200]), 0);
    assert_eq!(m.read_u32(0x6200), Some(0x77));
    end_process(&ctx);
}

#[test]
fn a_32_bit_program_has_no_glass_so_no_dwm_buttons() {
    // (OTW composes 32-bit programs' windows without the DWM: their
    // DwmExtendFrameIntoClientArea fails, #2004 keeps that.)
    let (ctx, hwnd, mut m) = sumatra_like(false);
    assert_ne!(extend(&ctx, &mut m, hwnd), 0);
    assert_eq!(modern(&ctx, &mut m, "DwmDefWindowProc", &[hwnd, WM_NCHITTEST, 0, lparam(300 + 470, 200 + 15), 0x6200]), 0);
    end_process(&ctx);
}

#[test]
fn the_screen_shows_the_dwm_buttons_on_the_glass() {
    let (ctx, hwnd, mut m) = sumatra_like(true);
    assert_eq!(extend(&ctx, &mut m, hwnd), 0);
    dispatch(&ctx, &mut m, &ImportName::ByName("ShowWindow".into()), &[hwnd, 5], 0);
    {
        // The program paints black (alpha 0) under the glass, as
        // SumatraPDF does; white below.
        let mut shared = ctx.shared.borrow_mut();
        let surface = shared.gdi.surfaces.get_mut(&hwnd).unwrap();
        let width = surface.width as usize;
        for (at, p) in surface.pixels.iter_mut().enumerate() {
            *p = if at / width < 38 { 0 } else { 0xFF_FFFF };
        }
    }
    let shared = ctx.shared.borrow();
    let (w, h) = shared.gdi.surfaces.get(&hwnd).map(|s| (s.width, s.height)).unwrap();
    let mut screen = crate::win32::gfx::Surface::new(w, h, 24);
    screen.pixels.fill(0x2060A0);
    let _ = crate::win32::gdi::compose_window(&shared, hwnd, &mut screen, 0, 0, true);
    let active = shared.gui.active_hwnd == hwnd;
    drop(shared);
    let at = |x: i32, y: i32| screen.pixels[(y * w + x) as usize];
    let glyph = crate::win32::theme::caption_text(active);
    // The close button's glyph, rows 1 to 30 at 449 to 495.
    let drawn = (1..31).flat_map(|y| (449..496).map(move |x| (x, y))).filter(|&(x, y)| at(x, y) == glyph).count();
    assert!(drawn >= 9, "{drawn} pixels of the close glyph");
    // The glass beside the buttons: the frame's colour; under it the
    // window's own pixels.
    assert_eq!(at(200, 15), crate::win32::theme::caption(active));
    end_process(&ctx);
}
