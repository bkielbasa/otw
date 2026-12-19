//! Blits in scaled mappings (#1035), as Windows places them.
//!
//! Measured on Windows Server 2025 and 2022 (`scripts/windows-oracle/
//! caps1032.c blit`, run 50516154052; `scaled/tests.rs` replays it):
//!
//! - A logical point goes to the device rounded to the nearest, halves
//!   up (`DcAttrs::lp_to_dp`): in a mapping of 1.5 across, x 3 is 5.
//! - A blit's device rectangle runs from its first corner's device point
//!   to its far corner's (`x + w`, `y + h`), each mapped: its extents
//!   are the difference, along each axis by that axis's own scale, and
//!   negative where the axis is flipped. They are then placed as
//!   StretchBlt places extents of either sign (`mirror::stretch_rects`).
//! - BitBlt and MaskBlt take the source's extents from the same logical
//!   width and height mapped in the source DC: where the two DCs map
//!   them to different sizes the picture is stretched, as StretchBlt.
//!   But a BitBlt (not a MaskBlt) between DCs that both flip it along
//!   an axis is not stretched: it is as wide as the destination's
//!   extent, from the destination's rounded corners, and from the
//!   source's start rounded down back (`DrawCtx::flipped_bit_blt`).
//! - SetDIBitsToDevice maps its point only: the picture keeps its size.
//!   (Its ySrc counts from the DIB's bottom, a top-down one's too.)
//! - TransparentBlt and AlphaBlend fail on a source whose mapping flips
//!   it; a flipped destination reflects their picture. Both take the
//!   source pixel under each destination pixel's centre, growing or
//!   shrinking (7 to 5 is pixels 0, 2, 3, 4, 6); into a destination
//!   that flips it, TransparentBlt's pixels go by the exact ends of each
//!   axis instead (`gfx::Stretch::Centre`, #1045).
//! - OffsetClipRgn's offset is scaled along each axis, signed, rounded.
//! - PlgBlt's three points are taken in sixteenths of a pixel, the
//!   mapping's scale and offset each rounded (`DrawCtx::pt_sixteenths`):
//!   the parallelogram covers the pixels whose top left corner is in it,
//!   its left and top edges in (`gfx::plg_blit`). One that is a
//!   rectangle with whole-pixel corners on the device is StretchBlt's;
//!   any other rectangle takes for each pixel the source pixel under its
//!   top-left corner, each axis by itself (#1045, `caps1032b plg`, run
//!   50537681171, replayed in `scaled/tests.rs`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{DcAttrs, DrawCtx};
use crate::win32::gfx::Rect;

/// `n * num / den` to the nearest, halves up, as GDI rounds a point it
/// maps.
pub fn mul_div_round(n: i64, num: i64, den: i64) -> i32 {
    let (mut p, mut d) = (n * num, den);
    if d == 0 {
        return n as i32;
    }
    if d < 0 {
        p = -p;
        d = -d;
    }
    (2 * p + d).div_euclid(2 * d) as i32
}

impl DcAttrs {
    /// A logical offset `(dx, dy)` in device units: each axis scaled by
    /// its own (signed) scale, rounded (OffsetClipRgn's).
    pub fn offset_to_dp(&self, dx: i32, dy: i32) -> (i32, i32) {
        if self.map_mode == 1 {
            return (dx, dy);
        }
        (
            mul_div_round(dx as i64, self.viewport_ext.0 as i64, self.window_ext.0 as i64),
            mul_div_round(dy as i64, self.viewport_ext.1 as i64, self.window_ext.1 as i64),
        )
    }
}

impl DrawCtx {
    /// A blit rectangle's device extents: the device point of its far
    /// corner less its first's, unmirrored (negative along an axis the
    /// mapping flips).
    pub fn extent(&self, x: i32, y: i32, w: i32, h: i32) -> (i32, i32) {
        let (x0, y0) = self.attrs.lp_to_dp_ltr(x, y);
        let (x1, y1) = self.attrs.lp_to_dp_ltr(x.wrapping_add(w), y.wrapping_add(h));
        (x1 - x0, y1 - y0)
    }

    /// A BitBlt from `source`'s `from` where both mappings turn it round
    /// along an axis: there as wide as here, whatever the source's
    /// extent (by one pixel at most), between the rounded corners here
    /// and on from the source's start (rounded down) back, unstretched
    /// (Windows, #1045: 3..14 at x -1.5 from 190 is 169..186, from 2 at
    /// -1.5 from 60, 57, 41..57; 5..14 at y -2.5 from 190 is 155..178,
    /// from 3 at -2.5 from 60, 52.5, 30..52). The rectangles here and
    /// there; none where neither does.
    pub fn flipped_bit_blt(&self, source: &DrawCtx, dest: (i32, i32, i32, i32), from: (i32, i32)) -> Option<(Rect, Rect)> {
        let (x, y, w, h) = dest;
        // (Turned round by the mappings, not by a negative extent.)
        if self.attrs.mirrored() || source.attrs.mirrored() || w <= 0 || h <= 0 {
            return None;
        }
        let (d, s) = (self.extent(x, y, w, h), source.extent(from.0, from.1, w, h));
        if !(d.0 < 0 && s.0 < 0 || d.1 < 0 && s.1 < 0) {
            return None;
        }
        let (d0, s0, exact) = (self.pt(x, y), source.pt(from.0, from.1), source.pt_f64(from.0, from.1));
        let axis = |d: i32, s: i32, d0: i32, s0: i32, exact: f64| {
            if d >= 0 && s >= 0 && (d - s).abs() <= 1 {
                // (The other axis as wide as here too: 4.5..21 from 3,
                // 19.5 at 1.5, is 5..21 from 3..18.)
                Some((d0, s0, d))
            } else if d < 0 && s < 0 && (d - s).abs() <= 1 {
                Some((d0 + d, (exact + 1e-9).floor() as i32 + 1 + d, -d))
            } else {
                None
            }
        };
        let (dl, sl, w) = axis(d.0, s.0, d0.0, s0.0, exact.0)?;
        let (dt, st, h) = axis(d.1, s.1, d0.1, s0.1, exact.1)?;
        Some((Rect::new(dl, dt, dl + w, dt + h), Rect::new(sl, st, sl + w, st + h)))
    }

    /// A logical point on the surface as PlgBlt takes it: where the
    /// mapping's scale puts it and the mapping's offset, each in
    /// sixteenths of a pixel, added (Windows, #1045: 3 and 14 at 4/3
    /// with the window's origin 1 and the viewport's 5 are 4 + 3.6875
    /// and 18.6875 + 3.6875, not 7.6875 and 22.3125).
    pub fn pt_sixteenths(&self, x: i32, y: i32) -> (f64, f64) {
        let q = |v: f64| (v * 16.0 + 0.5).floor() / 16.0;
        let (ox, oy) = crate::win32::gdipath::to_device64(&self.attrs, 0.0, 0.0);
        let (px, py) = crate::win32::gdipath::to_device64(&self.attrs, x as f64, y as f64);
        (q(px - ox) + q(ox) + self.origin.0 as f64, q(py - oy) + q(oy) + self.origin.1 as f64)
    }

    /// A logical point on the surface, unrounded (PlgBlt's).
    pub fn pt_f64(&self, x: i32, y: i32) -> (f64, f64) {
        let (dx, dy) = crate::win32::gdipath::to_device64(&self.attrs, x as f64, y as f64);
        (dx + self.origin.0 as f64, dy + self.origin.1 as f64)
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod world_tests;
