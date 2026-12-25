//! Icons as OTW's caption and the taskbar show them, by their planes
//! (#2111): a pixel where the AND mask is 1 shows what is under XOR its
//! colour, and a 32-bit icon's alpha is blended, as DrawIconEx draws them
//! on Windows (`scripts/windows-oracle/icon2081.c`: 0x00FF00 under
//! 0x123456 where the mask is 1 is 0x12CB56; `icon2106.c`: 0x123456 at
//! alpha 0x80 over 0x00FF00 is 0x09992B).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::Arc;

use super::icon_planes::{remember_icon_planes, remember_small_icon_planes, IconPlanes};
use super::icon_shown::{of_window, paint, Shown};
use crate::win32::gfx::{Region, Surface};
use crate::win32::icon::{Icon, IconImage};
use crate::win32::user::{Painter, Zoom};
use crate::win32::ApiContext;

const LIT: u32 = 0x12_3456;
const UNDER: u32 = 0x00_FF00;

/// `side` square of `colour`, its AND mask 1 in its right half (as the
/// probes' images); `alpha`: a 32-bit one's alpha byte everywhere.
fn planes(side: i32, colour: u32, alpha: Option<u32>) -> IconPlanes {
    let points = (0..side * side).map(|at| (at % side, at / side));
    IconPlanes {
        width: side,
        height: side,
        and: points.clone().map(|(x, _)| x >= side / 2).collect(),
        image: points.map(|_| alpha.unwrap_or(0) << 24 | colour).collect(),
        alpha: alpha.is_some(),
        premultiplied: false,
        mono: false,
        hot: None,
    }
}

/// The image OTW decodes of [`planes`]: the left half shown.
fn image(side: i32, colour: u32) -> IconImage {
    IconImage { width: side, height: side, pixels: (0..side * side).map(|at| (at % side < side / 2).then_some(colour)).collect() }
}

#[test]
fn a_mask_1_pixel_shows_what_is_under_xor_its_colour_and_alpha_is_blended() {
    let shown = Shown::with_planes(image(16, LIT), Some(Arc::new(planes(16, LIT, None))));
    assert_eq!(shown.over(2, 2, UNDER), Some(LIT), "AND 0: its colour");
    assert_eq!(shown.over(10, 2, UNDER), Some(0x12_CB56), "AND 1: under XOR its colour (icon2081)");
    // Without planes the image alone: nothing there.
    assert_eq!(Shown::from(image(16, LIT)).over(10, 2, UNDER), None);
    assert_eq!(Shown::from(image(16, LIT)).over(2, 2, UNDER), Some(LIT));
    // Straight alpha 0x80, premultiplied rounded down (icon2106).
    let soft = Shown::with_planes(image(16, LIT), Some(Arc::new(planes(16, LIT, Some(0x80)))));
    assert_eq!(soft.over(2, 2, UNDER), Some(0x09_992B));
    assert_eq!(soft.over(10, 2, UNDER), Some(0x09_992B), "alpha, not the mask");
}

#[test]
fn shown_icons_keep_their_planes_the_images_size() {
    let shown = Shown::with_planes(image(16, LIT), Some(Arc::new(planes(32, LIT, None))));
    assert_eq!(shown.planes.as_ref().map(|p| (p.width, p.height)), Some((16, 16)), "made the image's size");
    let big = shown.scaled(32);
    assert_eq!((big.image.width, big.planes.as_ref().map(|p| p.width)), (32, Some(32)));
    assert_eq!(big.over(20, 2, UNDER), Some(0x12_CB56));
}

#[test]
fn a_windows_icon_comes_with_the_planes_of_the_handles_it_is_from() {
    const HWND: u32 = 0x20;
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.classes.push(crate::win32::GuestClass { name: "Main".into(), icon: 0x50_0001, ..Default::default() });
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: HWND, class: "Main".into(), ..Default::default() });
        shared.gui.icons.insert(0x50_0001, Icon { large: image(32, LIT), small: image(16, LIT) });
    }
    // No planes: the images alone.
    let own = || {
        let shared = ctx.shared.borrow();
        of_window(&shared, shared.gui.window(HWND).unwrap()).map(|(small, large)| (small.planes.map(|p| p.width), large.planes.map(|p| p.width)))
    };
    assert_eq!(own(), Some((None, None)));
    // Its planes, and its small image's for the small one.
    remember_icon_planes(&ctx, 0x50_0001, planes(32, LIT, None));
    assert_eq!(own(), Some((Some(16), Some(32))));
    remember_small_icon_planes(&ctx, 0x50_0001, planes(16, 0xAB_CDEF, None));
    let small = {
        let shared = ctx.shared.borrow();
        of_window(&shared, shared.gui.window(HWND).unwrap()).unwrap().0
    };
    assert_eq!(small.over(2, 2, UNDER), Some(0xAB_CDEF), "the small image's own planes");
}

#[test]
fn shown_icons_paint_over_what_is_there() {
    let mut surface = Surface::new(40, 20, 32);
    for pixel in surface.pixels.iter_mut() {
        *pixel = UNDER;
    }
    let shown = Shown::with_planes(image(16, LIT), Some(Arc::new(planes(16, LIT, None))));
    let mut p = Painter { clip: Region::from_rect(surface.bounds()), surface: &mut surface, ox: 0, oy: 0, mirror: None, zoom: Zoom::NONE };
    paint(&mut p, &shown, 2, 1);
    assert_eq!([surface.get(3, 2), surface.get(12, 2), surface.get(30, 2)].map(|p| p.map(|p| p & 0xFF_FFFF)), [Some(LIT), Some(0x12_CB56), Some(UNDER)]);
}

#[test]
fn a_caption_draws_its_icons_xor_and_alpha_pixels() {
    use crate::win32::user::{paint_nc, CAPTION_HEIGHT, WS_CAPTION, WS_SYSMENU, WS_VISIBLE};
    const HWND: u32 = 0x20;
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.classes.push(crate::win32::GuestClass { name: "Main".into(), icon_small: 0x50_0002, ..Default::default() });
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: HWND, class: "Main".into(), title: "Okno".into(), style: WS_CAPTION | WS_SYSMENU | WS_VISIBLE, visible: true, width: 300, height: 100, ..Default::default() });
        shared.gui.active_hwnd = HWND;
        shared.gui.icons.insert(0x50_0002, Icon { large: image(16, LIT), small: image(16, LIT) });
    }
    let bar = crate::win32::gdi::sys_color(2);
    let count = |colour: u32| {
        paint_nc(&mut ctx.shared.borrow_mut(), HWND);
        let shared = ctx.shared.borrow();
        let surface = shared.gdi.surfaces.get(&HWND).unwrap();
        (0..CAPTION_HEIGHT + 4).flat_map(|y| (0..300).map(move |x| (x, y))).filter(|&(x, y)| surface.get(x, y).is_some_and(|p| p & 0xFF_FFFF == colour)).count()
    };
    // The image alone: the left half, nothing where the mask is 1.
    assert_eq!((count(LIT), count(bar ^ LIT)), (128, 0));
    // Its planes: the caption's colour XOR the icon's there.
    remember_icon_planes(&ctx, 0x50_0002, planes(16, LIT, None));
    assert_eq!((count(LIT), count(bar ^ LIT)), (128, 128));
    // A 32-bit icon at alpha 0x80: blended over the caption, all of it.
    remember_icon_planes(&ctx, 0x50_0002, planes(16, LIT, Some(0x80)));
    let blended = |c: u32| ((LIT >> c & 0xFF) * 0x80 / 255 + ((bar >> c & 0xFF) * 0x7F + 127) / 255) << c;
    assert_eq!(count(blended(16) | blended(8) | blended(0)), 256);
}
