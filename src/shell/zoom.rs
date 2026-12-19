//! How a picture shows in a window: fitted, or at a zoom the user picked,
//! scrolled when it is larger than the room (#616, #631). Shared by the
//! picture viewer and the screenshot markup window.
//!
//! - **Fit** shows the whole picture as large as the room allows, but
//!   never larger than its own pixels (a small picture stays sharp at
//!   100 %, as Windows' Photos and Photo Viewer show it).
//! - **A zoom** (Ctrl+plus, Ctrl+minus, Ctrl+wheel) goes through the
//!   steps Photo Viewer and browsers use, 5 % to 1600 %; from "fit" the
//!   next step is the one past the fitted size.
//! - **Scrolling** is in the view's pixels; a picture narrower than the
//!   room is centred that way and does not scroll.
//! - **Zooming at the pointer** keeps the pixel under it where it was.
//!
//! Pure: rectangles and numbers only.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::gfx::{Rect, Rgb, Surface};

/// How large the picture shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Zoom {
    /// All of it, never larger than 100 %.
    #[default]
    Fit,
    /// This many percent of its pixels.
    Percent(i32),
}

/// The zooms Ctrl+plus and Ctrl+minus step through, in percent.
pub const STEPS: [i32; 14] = [5, 10, 17, 25, 33, 50, 67, 100, 150, 200, 300, 400, 800, 1600];

/// The fitted size of a picture `size` in `room`: as large as fits, never
/// larger than the picture (at least one pixel each way).
pub fn fit_size(size: (i32, i32), room: (i32, i32)) -> (i32, i32) {
    let (pw, ph) = (size.0.max(1) as i64, size.1.max(1) as i64);
    let (cw, ch) = (room.0.max(1) as i64, room.1.max(1) as i64);
    let (vw, vh) = if pw <= cw && ph <= ch {
        (pw, ph)
    } else if pw * ch > ph * cw {
        (cw, (ph * cw / pw).max(1))
    } else {
        ((pw * ch / ph).max(1), ch)
    };
    (vw as i32, vh as i32)
}

/// The view's size at `zoom`.
pub fn view_size(size: (i32, i32), room: (i32, i32), zoom: Zoom) -> (i32, i32) {
    match zoom {
        Zoom::Fit => fit_size(size, room),
        Zoom::Percent(z) => {
            let at = |n: i32| ((n.max(1) as i64 * z as i64 + 50) / 100).max(1) as i32;
            (at(size.0), at(size.1))
        }
    }
}

/// How large a view `view_w` wide shows a picture `width` wide, in
/// percent (rounded down, as the markup's status line has said).
pub fn percent(width: i32, view_w: i32) -> i32 {
    (view_w as i64 * 100 / width.max(1) as i64) as i32
}

/// The next step up (`up`) or down from `current` percent: the first
/// step past it, or the end of the steps.
pub fn step(current: i32, up: bool) -> i32 {
    if up {
        STEPS.into_iter().find(|&s| s > current).unwrap_or(STEPS[STEPS.len() - 1])
    } else {
        STEPS.into_iter().rev().find(|&s| s < current).unwrap_or(STEPS[0])
    }
}

/// `scroll` kept where a view `view` big can be scrolled in `room`
/// (nothing where it fits).
pub fn clamp_scroll(view: (i32, i32), room: (i32, i32), scroll: (i32, i32)) -> (i32, i32) {
    (scroll.0.clamp(0, (view.0 - room.0).max(0)), scroll.1.clamp(0, (view.1 - room.1).max(0)))
}

/// Where the picture (`size`) shows in `room` at `zoom`, scrolled by
/// `scroll` (clamped): centred each way it fits, else its left (top) is
/// `scroll` before the room's.
pub fn place(size: (i32, i32), room: Rect, zoom: Zoom, scroll: (i32, i32)) -> Rect {
    let (cw, ch) = (room.width().max(1), room.height().max(1));
    let (vw, vh) = view_size(size, (cw, ch), zoom);
    let (sx, sy) = clamp_scroll((vw, vh), (cw, ch), scroll);
    let left = if vw <= cw { room.left + (cw - vw) / 2 } else { room.left - sx };
    let top = if vh <= ch { room.top + (ch - vh) / 2 } else { room.top - sy };
    Rect::sized(left, top, vw, vh)
}

/// The picture's pixel under the screen's (x, y), outside it too.
pub fn to_picture(view: Rect, size: (i32, i32), x: i32, y: i32) -> (i32, i32) {
    let fx = ((x - view.left) as i64 * size.0 as i64).div_euclid(view.width().max(1) as i64);
    let fy = ((y - view.top) as i64 * size.1 as i64).div_euclid(view.height().max(1) as i64);
    (fx as i32, fy as i32)
}

/// Where the picture's pixel `p` (its top left) is on the screen.
pub fn to_screen(view: Rect, size: (i32, i32), p: (i32, i32)) -> (i32, i32) {
    let (pw, ph) = (size.0.max(1) as i64, size.1.max(1) as i64);
    (view.left + (p.0 as i64 * view.width() as i64 / pw) as i32, view.top + (p.1 as i64 * view.height() as i64 / ph) as i32)
}

/// The scroll that shows the picture at `to` with the pixel under the
/// screen's `at` (inside `room`) still under it.
pub fn anchored(size: (i32, i32), room: Rect, before: Rect, to: Zoom, at: (i32, i32)) -> (i32, i32) {
    let (vw, vh) = view_size(size, (room.width(), room.height()), to);
    // The point of the picture under `at`, as a fraction of it.
    let fx = (at.0 - before.left) as f64 / before.width().max(1) as f64;
    let fy = (at.1 - before.top) as f64 / before.height().max(1) as f64;
    let left = at.0 as f64 - fx * vw as f64;
    let top = at.1 as f64 - fy * vh as f64;
    let scroll = ((room.left as f64 - left).round() as i32, (room.top as f64 - top).round() as i32);
    clamp_scroll((vw, vh), (room.width(), room.height()), scroll)
}

/// The scroll, changed as little as can be, that brings `target` (a
/// rectangle of the screen, of the view now) into the room.
pub fn reveal(view: Rect, room: Rect, scroll: (i32, i32), target: Rect) -> (i32, i32) {
    let axis = |scroll: i32, lo: i32, hi: i32, room_lo: i32, room_hi: i32| {
        if hi - lo > room_hi - room_lo || lo < room_lo {
            scroll - (room_lo - lo)
        } else if hi > room_hi {
            scroll + (hi - room_hi)
        } else {
            scroll
        }
    };
    let scroll = (axis(scroll.0, target.left, target.right, room.left, room.right), axis(scroll.1, target.top, target.bottom, room.top, room.bottom));
    clamp_scroll((view.width(), view.height()), (room.width(), room.height()), scroll)
}

/// The colour of the view's pixel (`vx`, `vy`) of a view `view` big of
/// `picture`: the average of the pixels it covers when smaller, the
/// nearest pixel when larger (a zoomed-in picture shows its pixels as
/// squares, as an editor must).
pub fn sample(picture: &Surface, view: (i32, i32), vx: i32, vy: i32) -> Rgb {
    let (sw, sh) = (picture.width.max(1), picture.height.max(1));
    let (vw, vh) = (view.0.max(1) as i64, view.1.max(1) as i64);
    let y0 = ((vy as i64 * sh as i64 / vh) as i32).clamp(0, sh - 1);
    let y1 = (((vy + 1) as i64 * sh as i64 / vh) as i32).max(y0 + 1).min(sh);
    let x0 = ((vx as i64 * sw as i64 / vw) as i32).clamp(0, sw - 1);
    let x1 = (((vx + 1) as i64 * sw as i64 / vw) as i32).max(x0 + 1).min(sw);
    if x1 - x0 == 1 && y1 - y0 == 1 {
        return picture.pixels[(y0 * sw + x0) as usize];
    }
    let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
    for y in y0..y1 {
        for x in x0..x1 {
            let c = picture.pixels[(y * sw + x) as usize];
            r += c >> 16 & 0xFF;
            g += c >> 8 & 0xFF;
            b += c & 0xFF;
            n += 1;
        }
    }
    (r / n) << 16 | (g / n) << 8 | b / n
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn fit_never_enlarges_and_keeps_the_shape() {
        // Smaller than the room: its own size.
        assert_eq!(fit_size((300, 200), (900, 600)), (300, 200));
        // A 1920 x 1080 capture in a 940 x 560 room: width-bound.
        assert_eq!(fit_size((1920, 1080), (940, 560)), (940, 528));
        // Tall: height-bound.
        assert_eq!(fit_size((1000, 3000), (900, 600)), (200, 600));
        // Degenerate sizes still give a pixel.
        assert_eq!(fit_size((10_000, 1), (100, 100)), (100, 1));
        assert_eq!(view_size((1920, 1080), (940, 560), Zoom::Fit), (940, 528));
    }

    #[test]
    fn a_zoom_scales_the_pixels() {
        assert_eq!(view_size((640, 480), (100, 100), Zoom::Percent(100)), (640, 480));
        assert_eq!(view_size((640, 480), (100, 100), Zoom::Percent(200)), (1280, 960));
        assert_eq!(view_size((640, 480), (100, 100), Zoom::Percent(33)), (211, 158));
        assert_eq!(view_size((3, 3), (100, 100), Zoom::Percent(5)), (1, 1));
        assert_eq!(percent(1920, 940), 48);
        assert_eq!(percent(640, 1280), 200);
    }

    #[test]
    fn steps_go_to_the_next_one_past_the_zoom_and_stop_at_the_ends() {
        // From a fitted 48 %: up to 50, down to 33.
        assert_eq!(step(48, true), 50);
        assert_eq!(step(48, false), 33);
        // From a step: the next.
        assert_eq!(step(100, true), 150);
        assert_eq!(step(100, false), 67);
        // The ends hold.
        assert_eq!(step(1600, true), 1600);
        assert_eq!(step(5, false), 5);
        assert_eq!(step(3, false), 5);
    }

    #[test]
    fn a_picture_that_fits_is_centred_and_one_that_does_not_scrolls() {
        let room = Rect::sized(10, 20, 400, 300);
        // Centred, whatever the scroll asks.
        assert_eq!(place((200, 100), room, Zoom::Percent(100), (50, 50)), Rect::sized(110, 120, 200, 100));
        // 800 x 600 at 100 %: scrolled, the scroll kept inside it.
        assert_eq!(place((800, 600), room, Zoom::Percent(100), (100, 40)), Rect::sized(-90, -20, 800, 600));
        assert_eq!(place((800, 600), room, Zoom::Percent(100), (9999, -5)), Rect::sized(10 - 400, 20, 800, 600));
        // Wide but short: scrolls across, centred down.
        assert_eq!(place((800, 100), room, Zoom::Percent(100), (0, 0)), Rect::sized(10, 120, 800, 100));
        assert_eq!(clamp_scroll((800, 100), (400, 300), (500, 30)), (400, 0));
    }

    #[test]
    fn screen_and_picture_points_map_both_ways() {
        let view = Rect::sized(100, 50, 200, 100);
        // Half size: a screen pixel is two of the picture's.
        assert_eq!(to_picture(view, (400, 200), 100, 50), (0, 0));
        assert_eq!(to_picture(view, (400, 200), 150, 75), (100, 50));
        assert_eq!(to_picture(view, (400, 200), 99, 49), (-2, -2));
        assert_eq!(to_screen(view, (400, 200), (100, 50)), (150, 75));
        // Double size: each picture pixel is two of the screen's.
        let big = Rect::sized(0, 0, 800, 400);
        assert_eq!(to_picture(big, (400, 200), 3, 3), (1, 1));
        assert_eq!(to_screen(big, (400, 200), (1, 1)), (2, 2));
    }

    #[test]
    fn zooming_at_the_pointer_keeps_the_pixel_under_it() {
        let room = Rect::sized(0, 0, 400, 300);
        let size = (1600, 1200);
        let before = place(size, room, Zoom::Fit, (0, 0));
        assert_eq!(before, Rect::sized(0, 0, 400, 300));
        let at = (300, 75);
        let under = to_picture(before, size, at.0, at.1);
        assert_eq!(under, (1200, 300));
        let scroll = anchored(size, room, before, Zoom::Percent(100), at);
        let after = place(size, room, Zoom::Percent(100), scroll);
        assert_eq!(to_picture(after, size, at.0, at.1), under);
        // Near an edge it is clamped: the picture does not leave the room.
        let scroll = anchored(size, room, before, Zoom::Percent(100), (0, 0));
        assert_eq!(scroll, (0, 0));
    }

    #[test]
    fn reveal_scrolls_only_as_far_as_needed() {
        let room = Rect::sized(0, 0, 400, 300);
        let view = Rect::sized(-100, 0, 1600, 1200);
        // Already in sight: no change.
        assert_eq!(reveal(view, room, (100, 0), Rect::sized(10, 10, 20, 20)), (100, 0));
        // Past the right: scrolled until its right is the room's.
        assert_eq!(reveal(view, room, (100, 0), Rect::sized(390, 10, 30, 20)), (120, 0));
        // Before the top: scrolled up to it, not past the start.
        assert_eq!(reveal(view, room, (100, 50), Rect::sized(10, -20, 10, 10)), (100, 30));
        assert_eq!(reveal(view, room, (100, 0), Rect::sized(10, -20, 10, 10)), (100, 0));
    }

    #[test]
    fn sampling_averages_down_and_repeats_up() {
        let mut picture = Surface::new(2, 2, 32);
        picture.pixels = vec![0x000000, 0xFFFFFF, 0xFFFFFF, 0x000000];
        // One view pixel for all four: their average.
        assert_eq!(sample(&picture, (1, 1), 0, 0), 0x7F7F7F);
        // Twice the size: each pixel a 2 x 2 square.
        assert_eq!(sample(&picture, (4, 4), 0, 0), 0x000000);
        assert_eq!(sample(&picture, (4, 4), 1, 1), 0x000000);
        assert_eq!(sample(&picture, (4, 4), 2, 1), 0xFFFFFF);
        assert_eq!(sample(&picture, (4, 4), 3, 3), 0x000000);
    }
}
