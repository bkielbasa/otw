//! The straight copy that says what it changed (#1785): the pixels and
//! the drawn marks as the copy pixel by pixel before it left them, and a
//! rectangle that has every pixel that became another.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::copy_rows::{copy_rows, BLOCK};
use super::*;

/// The copy as it was before: every pixel written.
fn by_pixel(dest: &mut Surface, region: &Region, src: &Surface, (offset_x, offset_y): (i32, i32)) {
    let keep = dest.keep() & src.keep();
    for band in &region.rects {
        let left = band.left.max(-offset_x);
        let right = band.right.min(src.width - offset_x);
        if left >= right {
            continue;
        }
        let n = (right - left) as usize;
        for y in band.top.max(-offset_y)..band.bottom.min(src.height - offset_y) {
            let d = (y * dest.width + left) as usize;
            let s = ((y + offset_y) * src.width + left + offset_x) as usize;
            for (to, from) in dest.pixels[d..d + n].iter_mut().zip(&src.pixels[s..s + n]) {
                *to = from & keep;
            }
            dest.mark_drawn(d..d + n);
        }
    }
}

/// Numbers that look random, the same each run.
struct Dice(u32);
impl Dice {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.0 >> 8
    }
    fn below(&mut self, n: i32) -> i32 {
        (self.next() % n as u32) as i32
    }
}

fn surface(width: i32, height: i32, alpha: bool, dice: &mut Dice) -> Surface {
    let mut surface = if alpha { Surface::with_alpha(width, height) } else { Surface::new(width, height, 24) };
    let keep = surface.keep();
    for p in &mut surface.pixels {
        *p = dice.next().wrapping_mul(0x101) & keep;
    }
    surface
}

/// `rect` has every pixel of `after` that is another than in `before`.
fn assert_has_the_changes(rect: Rect, before: &Surface, after: &Surface, what: &str) {
    for y in 0..after.height {
        for x in 0..after.width {
            let i = (y * after.width + x) as usize;
            assert!(before.pixels[i] == after.pixels[i] || rect.contains(x, y), "{what}: ({x}, {y}) changed outside {rect:?}");
        }
    }
}

#[test]
fn the_pixels_and_marks_are_those_of_the_copy_pixel_by_pixel() {
    let mut dice = Dice(1785);
    for case in 0..400 {
        let (dw, dh) = (1 + dice.below(200), 1 + dice.below(12));
        let (sw, sh) = (1 + dice.below(200), 1 + dice.below(12));
        let (dest_alpha, src_alpha) = (case % 2 == 0, case % 4 < 2);
        let mut ours = surface(dw, dh, dest_alpha, &mut dice);
        let mut src = surface(sw, sh, src_alpha, &mut dice);
        // (A source with bits the destination does not keep, and one much
        // like the destination: few pixels differ.)
        if case % 3 == 0 {
            for (i, p) in src.pixels.iter_mut().enumerate() {
                let (x, y) = (i as i32 % sw, i as i32 / sw);
                if x < dw && y < dh && dice.below(40) != 0 {
                    *p = ours.pixels[(y * dw + x) as usize] | if src_alpha { 0xFF00_0000 } else { 0 };
                }
            }
        }
        if case % 5 == 0 {
            ours.track_drawing();
        }
        let mut theirs = ours.clone();
        let before = ours.clone();
        // Two bands with a hole between, past the destination's edges cut off.
        let a = Rect::new(dice.below(dw), dice.below(dh), dw, dh);
        let hole = Rect::new(a.left + dice.below(20), a.top, a.left + 20 + dice.below(60), a.top + 1 + dice.below(4));
        let region = Region::from_rect(a).subtract_rect(&hole);
        let offset = if case % 3 == 0 { (0, 0) } else { (dice.below(40) - 20, dice.below(6) - 3) };
        let changed = copy_rows(&mut ours, &region, &src, offset);
        by_pixel(&mut theirs, &region, &src, offset);
        assert!(ours.pixels == theirs.pixels, "case {case}: the pixels");
        assert_eq!(ours.drawn, theirs.drawn, "case {case}: the marks");
        assert_has_the_changes(changed, &before, &ours, &format!("case {case}"));
        assert!(changed.is_empty() || (region.bounds().intersect(&changed) == changed), "case {case}: {changed:?} inside {:?}", region.bounds());
        assert_eq!(changed.is_empty(), before.pixels == ours.pixels, "case {case}: empty when none changed");
    }
}

#[test]
fn a_small_change_in_a_whole_window_copy_is_a_small_rectangle() {
    // A browser's window, 1920 x 1032, copied whole from its picture, of
    // which 64 x 64 at (100, 200) is another: the rows of it, to a block.
    let mut dice = Dice(7);
    let mut window = surface(1920, 1032, false, &mut dice);
    let mut picture = Surface::with_alpha(1920, 1032);
    for (to, from) in picture.pixels.iter_mut().zip(&window.pixels) {
        *to = from | 0xFF00_0000;
    }
    let whole = Region::from_rect(window.bounds());
    assert!(copy_rows(&mut window, &whole, &picture, (0, 0)).is_empty(), "the same picture: nothing");
    for y in 200..264 {
        for x in 100..164 {
            picture.pixels[y * 1920 + x] ^= 0x0001_0101;
        }
    }
    let changed = copy_rows(&mut window, &whole, &picture, (0, 0));
    assert_eq!(changed, Rect::new(64, 200, 192, 264), "to {BLOCK} pixels");
    assert_eq!((changed.width() * changed.height()) as usize, 2 * BLOCK * 64, "of {}", 1920 * 1032);
    assert!(window.pixels.iter().zip(&picture.pixels).all(|(w, p)| *w == p & 0xFF_FFFF), "the window is the picture");
    // Two changes far apart: one rectangle around both.
    picture.pixels[0] ^= 1;
    picture.pixels[1031 * 1920 + 1919] ^= 1;
    assert_eq!(copy_rows(&mut window, &whole, &picture, (0, 0)), Rect::new(0, 0, 1920, 1032));
    // Part of the window from elsewhere in the picture, a row of it past
    // the picture's end.
    let part = Region::from_rect(Rect::new(10, 1000, 300, 1032));
    let before = window.clone();
    let changed = copy_rows(&mut window, &part, &picture, (5, 1));
    assert_has_the_changes(changed, &before, &window, "moved");
    assert!(changed.bottom <= 1031 && changed.left >= 10 && changed.right <= 300, "{changed:?}");
}
