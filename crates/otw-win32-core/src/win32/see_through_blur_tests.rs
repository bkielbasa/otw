//! A window with DwmEnableBlurBehindWindow is composed with its pixels'
//! alpha (#3020), with the colours `dcomp3020.c` read off the screen of
//! Windows Server 2025 and 2022 (run 52714193860): a popup over a red
//! window, erased by GDI in one colour, then with a premultiplied picture
//! whose three strips are clear, green at half and green.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::ApiContext;

const RED: u32 = 0xFF0000;
const PICTURE: [u32; 3] = [0, 0x8000_8000, 0xFF00_FF00];

/// The popup's three pixels on the screen, erased with `colour`: before
/// and with the picture.
fn screen(window: &GuestWindow, colour: u32) -> ([u32; 3], [u32; 3]) {
    let look = look(window);
    let mut surface = Surface::new(3, 1, 24);
    set_surface_alpha(&mut surface, wants_alpha(window));
    surface.pixels.fill(colour);
    let mut frame = Surface::new(3, 1, 24);
    frame.pixels.fill(RED);
    let whole = Region::from_rect(surface.bounds());
    blend_surface(&mut frame, &surface, 0, 0, &whole, &look);
    let before = [frame.pixels[0], frame.pixels[1], frame.pixels[2]];
    blend_frame(&mut frame, &whole, 0, 0, 3, 1, &PICTURE, true, &look);
    (before, [frame.pixels[0], frame.pixels[1], frame.pixels[2]])
}

fn near(got: [u32; 3], want: [u32; 3]) -> bool {
    // (Windows rounds a half down, OTW up.)
    let channel = |v: u32, shift: u32| (v >> shift & 0xFF) as i32;
    got.iter().zip(want).all(|(&g, w)| [0, 8, 16].iter().all(|&s| (channel(g, s) - channel(w, s)).abs() <= 1))
}

fn popup(ex_style: u32) -> GuestWindow {
    let layering = (ex_style & WS_EX_LAYERED != 0).then(|| Layering::attributes(0, 255, LWA_ALPHA));
    GuestWindow { hwnd: 0x40, style: 0x9000_0000, ex_style, layering, visible: true, width: 3, height: 1, blur_behind: true, ..Default::default() }
}

#[test]
fn what_is_behind_shows_through_where_the_pixels_have_no_alpha() {
    // Layered at alpha 255 (as Qt makes its popups) and not: the same.
    for ex_style in [0, WS_EX_LAYERED] {
        let window = popup(ex_style);
        assert!(look(&window).shows_behind());
        let (before, with) = screen(&window, 0x000000);
        assert_eq!(before, [RED; 3], "black: what is behind");
        assert!(near(with, [0xFF0000, 0x7F8000, 0x00FF00]), "{with:x?}");
        let (before, with) = screen(&window, 0x0000FF);
        assert_eq!(before, [0xFF00FF; 3], "blue: added to what is behind");
        assert!(near(with, [0xFF00FF, 0x7F807F, 0x00FF00]), "{with:x?}");
    }
}

#[test]
fn switching_it_off_makes_the_window_opaque_again() {
    let ctx = ApiContext::default();
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.windows.push(GuestWindow { blur_behind: false, ..popup(WS_EX_LAYERED) });
    shared.gdi.surfaces.insert(0x40, Surface::new(3, 1, 24));
    assert!(look(shared.gui.window(0x40).unwrap()).is_opaque());
    blur_behind(&mut shared, 0x40, true);
    assert!(!look(shared.gui.window(0x40).unwrap()).is_opaque());
    assert!(shared.gdi.surfaces[&0x40].alpha, "its surface keeps an alpha");
    blur_behind(&mut shared, 0x40, false);
    assert!(look(shared.gui.window(0x40).unwrap()).is_opaque());
    assert!(!shared.gdi.surfaces[&0x40].alpha);
}
