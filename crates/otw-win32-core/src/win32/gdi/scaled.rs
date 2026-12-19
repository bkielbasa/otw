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
//! - SetDIBitsToDevice maps its point only: the picture keeps its size.
//!   (Its ySrc counts from the DIB's bottom, a top-down one's too.)
//! - TransparentBlt and AlphaBlend fail on a source whose mapping flips
//!   it; a flipped destination reflects their picture. Both take the
//!   source pixel under each destination pixel's centre, growing or
//!   shrinking (7 to 5 is pixels 0, 2, 3, 4, 6).
//! - OffsetClipRgn's offset is scaled along each axis, signed, rounded.
//! - PlgBlt's three points are not rounded: the parallelogram covers the
//!   pixels whose top left corner is in it, its left and top edges in
//!   (`gfx::plg_blit`).
//!
//! Not yet as Windows (#1045): which source pixels PlgBlt and a
//! reflected TransparentBlt take in a scaled mapping, and a BitBlt
//! between two DCs whose mappings both flip it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{DcAttrs, DrawCtx};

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
