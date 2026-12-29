//! A straight copy between colour surfaces that says which pixels it
//! changed (#1785).
//!
//! Firefox's software renderer keeps its window's picture in a DIB section
//! and puts all of it into the window with one BitBlt a frame, whatever
//! changed: a spinner 64 pixels square in a maximized window is a copy of
//! two million pixels of which four thousand are others. The copy reads
//! both surfaces anyway, so it compares them on the way: only the blocks
//! that differ are written, and the rectangle around them is what the
//! caller tells the desktop the program drew (`gdi::drawn_parts`), so the
//! desktop copies, composes and shows that part and not the window.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{Rect, Region, Surface};

/// How many pixels are compared (and, when one differs, written) at a
/// time: a row's changed part is known to this many pixels.
pub const BLOCK: usize = 64;

/// Copy `src` into `dest` inside `region` (in `dest`'s coordinates), the
/// pixel at (x, y) from (x + `offset.0`, y + `offset.1`) of `src`, where
/// `src` has one; each pixel masked to the bits both surfaces keep. The
/// rectangle of `dest` around the pixels that are others than before
/// (to [`BLOCK`] pixels along a row; empty: none changed).
pub fn copy_rows(dest: &mut Surface, region: &Region, src: &Surface, (offset_x, offset_y): (i32, i32)) -> Rect {
    // (Alpha only from a surface with it into one with it.)
    let keep = dest.keep() & src.keep();
    let mut changed = Rect::new(0, 0, 0, 0);
    for band in &region.rects {
        // (GDI clips the transfer to the source: no source, no change.)
        let left = band.left.max(-offset_x);
        let right = band.right.min(src.width - offset_x);
        if left >= right {
            continue;
        }
        let n = (right - left) as usize;
        for y in band.top.max(-offset_y)..band.bottom.min(src.height - offset_y) {
            let d = (y * dest.width + left) as usize;
            let s = ((y + offset_y) * src.width + left + offset_x) as usize;
            let mut span: Option<(usize, usize)> = None;
            for (block, (to, from)) in dest.pixels[d..d + n].chunks_mut(BLOCK).zip(src.pixels[s..s + n].chunks(BLOCK)).enumerate() {
                let differs = to.iter().zip(from).fold(0, |differs, (to, from)| differs | (*to ^ (from & keep)));
                if differs == 0 {
                    continue;
                }
                for (to, from) in to.iter_mut().zip(from) {
                    *to = from & keep;
                }
                let at = block * BLOCK;
                span = Some((span.map_or(at, |(first, _)| first), at + to.len()));
            }
            // (Drawn, whatever colour it had: `gdi::keep_undrawn`.)
            dest.mark_drawn(d..d + n);
            if let Some((first, end)) = span {
                changed = changed.union(&Rect::new(left + first as i32, y, left + end as i32, y + 1));
            }
        }
    }
    changed
}
