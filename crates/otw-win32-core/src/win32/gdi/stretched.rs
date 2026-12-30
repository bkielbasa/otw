//! The compositor's side of DPI virtualization (#1771): a DPI-unaware
//! program's top-level window, drawn at its logical size, shown stretched
//! by the screen's scale with a bilinear filter, as Windows' window
//! manager shows it (its frame and caption too: the program draws them at
//! 96 DPI, and Windows stretches them with the rest).
//!
//! Each frame the window is composed as it always is (its surface, its GL
//! layer, its caret; what is behind a see-through window, taken from the
//! frame) into a picture of its logical size, which is compared with the
//! last one: only the part that changed is stretched again, the rest of
//! the stretched picture is kept (a 1536 x 864 window at 125 % is two
//! million filtered pixels; a caret's blink a few hundred). The stretched
//! picture is the window's logical size scaled (`dpi::scale` of its width
//! and height), at the physical point of its logical position: moving the
//! window does not stretch it again.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::win32::dpi;
use crate::win32::gfx::{Rect, Region, Surface};
use crate::win32::virtualized::to_physical;

use super::dress::changed_box;
use super::{Changed, WindowShot};

#[cfg(test)]
#[path = "stretched_tests.rs"]
mod tests;

/// Where a stretched top-level window at logical (`x`, `y`) whose shown
/// rectangles are `rects` (screen rectangles at its logical position,
/// `user::shown_rects`) shows on the screen at `dpi`: its physical origin
/// and its rectangles, each scaled from the window's corner.
pub fn place(x: i32, y: i32, rects: &[Rect], dpi: u32) -> ((i32, i32), Vec<Rect>) {
    let origin = (to_physical(x, dpi), to_physical(y, dpi));
    let scaled = rects
        .iter()
        .map(|r| {
            let r = r.offset(-x, -y);
            Rect::new(dpi::scale(r.left, dpi), dpi::scale(r.top, dpi), dpi::scale(r.right, dpi), dpi::scale(r.bottom, dpi)).offset(origin.0, origin.1)
        })
        .filter(|r| !r.is_empty())
        .collect();
    (origin, scaled)
}

/// A window's pictures: as composed (logical) and stretched.
struct Pictures {
    logical: Surface,
    stretched: Surface,
    dpi: u32,
    /// The caret is in them.
    caret: bool,
    seen: bool,
    /// The program drew in the window while nothing of it was composed:
    /// they are to be made again before they are shown.
    stale: bool,
}

/// Where the pixels `changed` of a window's surface show in its picture
/// stretched by `dpi`: those whose samples read them, one more on each
/// side.
fn reaches(changed: &Rect, dpi: u32) -> Rect {
    Rect::new(dpi::scale(changed.left - 1, dpi), dpi::scale(changed.top - 1, dpi), dpi::scale(changed.right + 1, dpi), dpi::scale(changed.bottom + 1, dpi))
}

/// The part of the screen that changes with `part` of the surface of a
/// window stretched by `dpi`, its corner at physical `at` (#2995).
pub fn part_on_screen(part: &Region, at: (i32, i32), dpi: u32) -> Region {
    // (Two parts next to each other reach over one another.)
    part.rects.iter().filter(|r| !r.is_empty()).fold(Region::empty(), |all, rect| all.union_rect(&reaches(rect, dpi).offset(at.0, at.1)))
}

/// The desktop's stretched windows, by (program, window).
#[derive(Default)]
pub struct StretchedWindows {
    windows: HashMap<(u64, u32), Pictures>,
    /// Physical pixels filtered since the last `take_filtered`.
    filtered: u64,
}

impl StretchedWindows {
    /// Compose window `hwnd` of program `program` (`shot`, with its
    /// surface's pixels `surface`) stretched by `dpi` onto `frame`, its
    /// corner at physical (`x`, `y`), only inside `place` (physical
    /// rectangles, [`place`]). Its GL layer and caret are in the picture.
    #[allow(clippy::too_many_arguments)]
    pub fn compose(&mut self, program: u64, hwnd: u32, shot: WindowShot, surface: &Surface, frame: &mut Surface, x: i32, y: i32, dpi: u32, place: &[Rect]) {
        self.picture(program, hwnd, shot, surface, frame, (x, y), dpi);
        self.show(program, hwnd, frame, (x, y), place);
    }

    /// Compose a window, stretched (`stretch`; then a
    /// [`plain`](WindowShot::plain) one) or not, only inside `within` (the
    /// frame's coordinates): the pixels there are what a whole frame gives
    /// them. `changed`: what of its surface did since the last frame: a
    /// stretched one's picture is used as it is (#2517), or that part of
    /// it stretched again (#2995). How many pixels it copied.
    #[allow(clippy::too_many_arguments)]
    pub fn compose_within(&mut self, program: u64, hwnd: u32, shot: &WindowShot, surface: &Surface, changed: &Changed, frame: &mut Surface, at: (i32, i32), stretch: Option<u32>, place: &[Rect], within: &Region) -> usize {
        let Some(dpi) = stretch else {
            return shot.compose_within(surface, frame, at.0, at.1, within);
        };
        let part = Region { rects: place.to_vec() }.intersect(within);
        let kept = self.windows.get_mut(&(program, hwnd));
        if part.is_empty() {
            // (Not shown there: only remembered.)
            if let Some(kept) = kept {
                kept.seen = true;
                kept.stale |= changed.any();
            }
            return 0;
        }
        let fits = |kept: &Pictures| !kept.stale && !kept.caret && !shot.has_caret() && kept.dpi == dpi && (kept.logical.width, kept.logical.height) == (surface.width, surface.height);
        match (kept.filter(|kept| fits(kept)), changed) {
            (Some(kept), Changed::Nothing) => kept.seen = true,
            (Some(kept), Changed::Part(drawn)) => {
                kept.seen = true;
                shot.compose_within(surface, &mut kept.logical, 0, 0, drawn);
                for rect in &drawn.rects {
                    let dest = reaches(rect, dpi).intersect(&kept.stretched.bounds());
                    stretch_into(&kept.logical, &mut kept.stretched, dest);
                    self.filtered += (dest.width().max(0) as u64) * (dest.height().max(0) as u64);
                }
            }
            _ => self.picture(program, hwnd, shot.clone(), surface, frame, at, dpi),
        }
        self.show(program, hwnd, frame, at, &part.rects)
    }

    /// Bring window `hwnd`'s pictures up to date with `shot` (and with
    /// what `frame` has behind it, where that shows).
    #[allow(clippy::too_many_arguments)]
    fn picture(&mut self, program: u64, hwnd: u32, shot: WindowShot, surface: &Surface, frame: &Surface, (x, y): (i32, i32), dpi: u32) {
        let caret = shot.has_caret();
        let (w, h) = (surface.width, surface.height);
        let mut logical = Surface::new(w, h, 24);
        if logical.pixels.len() != (w.max(0) as usize) * (h.max(0) as usize) {
            self.windows.remove(&(program, hwnd));
            return;
        }
        if shot.shows_behind() {
            // What is behind it, as the frame has it (at the logical
            // pixels' corners): blended under it, then stretched with it.
            for ly in 0..h {
                let fy = y + to_physical(ly, dpi);
                for lx in 0..w {
                    let fx = x + to_physical(lx, dpi);
                    if fx >= 0 && fy >= 0 && fx < frame.width && fy < frame.height {
                        logical.pixels[(ly * w + lx) as usize] = frame.pixels[(fy * frame.width + fx) as usize];
                    }
                }
            }
        }
        let _ = shot.compose(surface, &mut logical, 0, 0, false);
        let (sw, sh) = (dpi::scale(w, dpi), dpi::scale(h, dpi));
        let pictures = self.windows.entry((program, hwnd)).or_insert_with(|| Pictures { logical: Surface::new(0, 0, 24), stretched: Surface::new(0, 0, 24), dpi, caret, seen: true, stale: false });
        (pictures.seen, pictures.caret, pictures.stale) = (true, caret, false);
        let same_size = (pictures.logical.width, pictures.logical.height) == (w, h) && pictures.dpi == dpi && (pictures.stretched.width, pictures.stretched.height) == (sw, sh);
        let changed = if same_size { changed_box(&pictures.logical.pixels, &logical.pixels, w.max(0) as usize) } else { Some(Rect::new(0, 0, w, h)) };
        if !same_size {
            pictures.stretched = Surface::new(sw, sh, 24);
            pictures.dpi = dpi;
        }
        if let Some(changed) = changed {
            let dest = reaches(&changed, dpi).intersect(&Rect::new(0, 0, sw, sh));
            stretch_into(&logical, &mut pictures.stretched, dest);
            self.filtered += (dest.width().max(0) as u64) * (dest.height().max(0) as u64);
        }
        pictures.logical = logical;
    }

    /// Copy window `hwnd`'s stretched picture to (`x`, `y`) of `frame`,
    /// inside `place`. How many pixels.
    fn show(&self, program: u64, hwnd: u32, frame: &mut Surface, (x, y): (i32, i32), place: &[Rect]) -> usize {
        let Some(Pictures { stretched, .. }) = self.windows.get(&(program, hwnd)) else { return 0 };
        let screen = frame.bounds();
        let mut copied = 0;
        for rect in place {
            let to = rect.intersect(&screen).intersect(&Rect::sized(x, y, stretched.width, stretched.height));
            if to.is_empty() {
                continue;
            }
            let width = to.width() as usize;
            for fy in to.top..to.bottom {
                let from = ((fy - y) * stretched.width + (to.left - x)) as usize;
                let row = (fy * frame.width + to.left) as usize;
                frame.pixels[row..row + width].copy_from_slice(&stretched.pixels[from..from + width]);
            }
            copied += width * to.height() as usize;
        }
        copied
    }

    /// Forget the windows not composed since the last sweep.
    pub fn sweep(&mut self) {
        self.windows.retain(|_, p| core::mem::take(&mut p.seen));
    }

    /// Physical pixels filtered since the last call (OTW_PROFILE).
    pub fn take_filtered(&mut self) -> u64 {
        core::mem::take(&mut self.filtered)
    }
}

/// Where physical pixel `d` (of `to` pixels stretched from `from`)
/// samples: the logical pixel at its left and the weight (of 256) of the
/// one after it, with pixel centres matched ((d + 0.5) * from / to - 0.5)
/// and the edges held.
fn sample(d: i32, from: i32, to: i32) -> (usize, usize, u32) {
    if from <= 1 || to <= 0 {
        return (0, 0, 0);
    }
    // In 1/256ths of a logical pixel.
    let at = ((2 * i64::from(d) + 1) * i64::from(from) * 256 / (2 * i64::from(to)) - 128).max(0);
    let left = (at >> 8) as i32;
    if left >= from - 1 {
        return ((from - 1) as usize, (from - 1) as usize, 0);
    }
    (left as usize, left as usize + 1, (at & 0xFF) as u32)
}

/// `a` and `b` mixed, `weight` (of 256) of `b`.
fn mix(a: u32, b: u32, weight: u32) -> u32 {
    if weight == 0 {
        return a;
    }
    let keep = 256 - weight;
    let rb = ((a & 0xFF_00FF) * keep + (b & 0xFF_00FF) * weight) >> 8;
    let g = ((a & 0x00_FF00) * keep + (b & 0x00_FF00) * weight) >> 8;
    (rb & 0xFF_00FF) | (g & 0x00_FF00)
}

/// Stretch `from` onto all of `to` (bilinear), drawing only `dest` (of
/// `to`).
pub fn stretch_into(from: &Surface, to: &mut Surface, dest: Rect) {
    let dest = dest.intersect(&to.bounds());
    if dest.is_empty() || from.width <= 0 || from.height <= 0 {
        return;
    }
    let columns: Vec<(usize, usize, u32)> = (dest.left..dest.right).map(|d| sample(d, from.width, to.width)).collect();
    let fw = from.width as usize;
    let mut upper = vec![0u32; columns.len()];
    let mut lower = vec![0u32; columns.len()];
    for dy in dest.top..dest.bottom {
        let (y0, y1, wy) = sample(dy, from.height, to.height);
        for (row, y) in [(&mut upper, y0), (&mut lower, y1)] {
            let line = &from.pixels[y * fw..][..fw];
            for (out, &(x0, x1, wx)) in row.iter_mut().zip(&columns) {
                *out = mix(line[x0], line[x1], wx);
            }
        }
        let start = (dy * to.width + dest.left) as usize;
        for (i, out) in to.pixels[start..start + columns.len()].iter_mut().enumerate() {
            *out = mix(upper[i], lower[i], wy);
        }
    }
}
