//! WM_PAINT with a DC in wParam (#1908).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// #1908: WM_PAINT with a DC in wParam draws the list into that DC (the
/// common controls' documented WM_PAINT: "If wParam is non-NULL, the
/// control assumes that the value is an HDC and paints using that device
/// context") and leaves the window's update region as it was. The Delphi
/// VCL paints a double-buffered list so: BeginPaint, WM_PAINT with its
/// memory DC, then that DC copied to the window. WinSCP's file panels,
/// drawn into the window instead and covered by the blank copy, showed
/// none of their rows. In a 32-bit and a 64-bit program.
#[test]
fn wm_paint_with_a_dc_draws_the_rows_into_it_and_leaves_the_window_as_it_was() {
    for ptr in [4u32, 8] {
        let (ctx, mut program, list) = program_list(ptr, 0x1);
        let program = &mut program;
        fill(&ctx, program, list, &[("Name", 150), ("Size", 70)], &["Extensions", "PuTTY", "license.txt"]);
        let gdi = |program: &mut Program, name: &str, args: &[u32]| {
            crate::win32::dispatch_with_memory(&ctx, program, "GDI32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).unwrap().value
        };
        let dc = gdi(program, "CreateCompatibleDC", &[0]);
        let bitmap = gdi(program, "CreateBitmap", &[300, 200, 1, 32, 0]);
        gdi(program, "SelectObject", &[dc, bitmap]);
        // Red (PATCOPY): what the list does not draw stays red.
        let red = gdi(program, "CreateSolidBrush", &[0x0000FF]);
        gdi(program, "SelectObject", &[dc, red]);
        gdi(program, "PatBlt", &[dc, 0, 0, 300, 200, 0x00F0_0021]);
        assert_eq!(ctx.shared.borrow().gdi.bitmap_surface(bitmap).unwrap().get(5, 5).map(|p| p & 0xFF_FFFF), Some(0xFF_0000));
        // Validated, as the VCL's BeginPaint left it; then a part
        // invalid again, which the WM_PAINT with a DC leaves so.
        let left = crate::win32::gfx::Region::from_rect(crate::win32::gfx::Rect::new(0, 0, 10, 10));
        ctx.shared.borrow_mut().gui.window_mut(list).unwrap().update = left.clone();
        assert_eq!(send(&ctx, program, list, 0x000F, dc, 0), 0);
        assert_eq!(ctx.shared.borrow().gui.window(list).unwrap().update, left, "{ptr}: the window's update region kept");
        let shared = ctx.shared.borrow();
        let surface = shared.gdi.bitmap_surface(bitmap).unwrap();
        let pixel = |x: i32, y: i32| surface.get(x, y).unwrap() & 0xFF_FFFF;
        assert_eq!(pixel(200, 150), 0xFF_FFFF, "{ptr}: the list's background below its rows");
        // The rows' labels: ink in the first column, under the header.
        let ink = (24..100).flat_map(|y| (0..150).map(move |x| (x, y))).filter(|&(x, y)| pixel(x, y) != 0xFF_FFFF && pixel(x, y) != 0xFF_0000).count();
        assert!(ink > 30, "{ptr}: the labels drawn into the DC ({ink} pixels of ink)");
    }
}
