//! A solid FillRect copied a row at a time (#1780): the pixels, the
//! drawn marks and the clip as when it was put pixel by pixel.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The fill pixel by pixel, as before the row copy.
fn by_pixel(surface: &mut Surface, clip: &Region, rect: Rect, color: Rgb) {
    let rect = rect.normalized().intersect(&surface.bounds());
    for band in &clip.intersect_rect(&rect).rects {
        for y in band.top..band.bottom {
            for x in band.left..band.right {
                surface.put(x, y, color);
            }
        }
    }
}

#[test]
fn a_solid_fill_is_the_pixel_by_pixel_fill() {
    let mono = MonoColors { foreground: 0, background: 0xFF_FFFF };
    // A clip of two bands with a hole, a rectangle past the surface's edges.
    let clip = Region::from_rect(Rect::new(1, 1, 9, 7)).subtract_rect(&Rect::new(3, 2, 5, 4));
    let rect = Rect::new(-2, 0, 12, 6);
    for make in [|| Surface::new(10, 8, 24), || Surface::with_alpha(10, 8), || Surface::new(10, 8, 1)] {
        let (mut ours, mut theirs) = (make(), make());
        ours.pixels.fill(0x0012_3456);
        theirs.pixels.fill(0x0012_3456);
        ours.drawn = Some(vec![0; 2]);
        theirs.drawn = Some(vec![0; 2]);
        Target { surface: &mut ours, clip: &clip }.fill_rect(rect, &Fill::Solid(0x80AB_CDEF), R2_COPYPEN, (0, 0), mono);
        by_pixel(&mut theirs, &clip, rect, 0x80AB_CDEF);
        assert_eq!(ours.pixels, theirs.pixels, "{} bits", ours.bits_per_pixel);
        assert_eq!(ours.drawn, theirs.drawn, "{} bits: the marks", ours.bits_per_pixel);
        assert!(ours.pixels.iter().any(|&p| p == 0x0012_3456), "outside the clip kept");
    }
}

#[test]
fn a_row_is_put_within_the_surface_only() {
    let mut surface = Surface::new(4, 2, 24);
    surface.put_row(0, -3, 2, 0xFF);
    surface.put_row(1, 3, 9, 0xAA);
    surface.put_row(2, 0, 4, 0x11);
    surface.put_row(-1, 0, 4, 0x11);
    surface.put_row(0, 3, 3, 0x22);
    assert_eq!(surface.pixels, [0xFF, 0xFF, 0, 0, 0, 0, 0, 0xAA]);
}
