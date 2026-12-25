//! The bitmaps a program's own icons and cursors are made of
//! (CreateIconIndirect, CreateIcon, CreateCursor), kept by handle, and
//! DrawIcon / DrawIconEx of them as Windows draws them (#2081, measured:
//! `scripts/windows-oracle/icon2081.c`):
//!
//! - DI_NORMAL: the AND mask ANDed onto the destination, then the image
//!   (the colour bitmap, or a monochrome icon's XOR plane) XORed onto it.
//!   Where the mask is 1 the destination XOR the colour shows; a
//!   monochrome icon's AND 1 / XOR 1 pixels invert it. A 32-bit colour
//!   bitmap with any alpha set is blended by its alpha instead
//!   (premultiplied; alpha 0 leaves the destination), the mask not used.
//! - DI_MASK alone: the mask copied, 0 black and 1 white.
//! - DI_IMAGE alone: the image copied, whatever the mask or alpha.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;
use std::sync::Arc;

use crate::win32::{gdi, gfx, gfx::Surface, ApiContext, GuestMemory};

pub const DI_MASK: u32 = 0x0001;
pub const DI_IMAGE: u32 = 0x0002;
pub const DI_NORMAL: u32 = 0x0003;

/// An icon's or cursor's two planes, rows top-down.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconPlanes {
    pub width: i32,
    pub height: i32,
    /// The AND mask: true where it is 1.
    pub and: Vec<bool>,
    /// The image: the colour bitmap's pixels (0xAARRGGBB as the bitmap
    /// keeps them), a monochrome icon's XOR plane as black and white.
    pub image: Vec<u32>,
    /// A 32-bit colour bitmap with some alpha set: drawn by its alpha.
    pub alpha: bool,
}

impl IconPlanes {
    /// CreateIconIndirect's: a mask bitmap (set bits white) and a colour
    /// bitmap, or with no colour bitmap a mask twice as tall, AND above
    /// XOR.
    pub fn of_bitmaps(mask: &Surface, colour: Option<&Surface>) -> Option<IconPlanes> {
        let set = |x: i32, y: i32| mask.get(x, y).is_some_and(|p| p & 0xFF_FFFF != 0);
        let (width, height) = match colour {
            Some(colour) => (colour.width, colour.height),
            None => (mask.width, mask.height / 2),
        };
        if width <= 0 || height <= 0 || width > 512 || height > 512 {
            return None;
        }
        let points = || (0..height).flat_map(move |y| (0..width).map(move |x| (x, y)));
        let and = points().map(|(x, y)| set(x, y)).collect();
        let (image, alpha) = match colour {
            Some(colour) => {
                let image: Vec<u32> = points().map(|(x, y)| colour.get(x, y).unwrap_or(0)).collect();
                let alpha = colour.alpha && colour.bits_per_pixel == 32 && image.iter().any(|p| p >> 24 != 0);
                (image, alpha)
            }
            None => (points().map(|(x, y)| if set(x, y + height) { 0xFF_FFFF } else { 0 }).collect(), false),
        };
        Some(IconPlanes { width, height, and, image, alpha })
    }

    /// CreateIcon's (one plane, one bit) and CreateCursor's: monochrome
    /// AND and XOR planes, each row padded to a WORD.
    pub fn of_bits(width: i32, height: i32, and: &[u8], xor: &[u8]) -> Option<IconPlanes> {
        if !(1..=256).contains(&width) || !(1..=256).contains(&height) {
            return None;
        }
        let stride = (width as usize).div_ceil(16) * 2;
        let bit = |plane: &[u8], x: i32, y: i32| plane.get(y as usize * stride + x as usize / 8).is_some_and(|&b| b >> (7 - x % 8) & 1 != 0);
        let points = || (0..height).flat_map(move |y| (0..width).map(move |x| (x, y)));
        Some(IconPlanes {
            width,
            height,
            and: points().map(|(x, y)| bit(and, x, y)).collect(),
            image: points().map(|(x, y)| if bit(xor, x, y) { 0xFF_FFFF } else { 0 }).collect(),
            alpha: false,
        })
    }

    /// What it draws at its pixel (x, y) over `under` (0x00RRGGBB) with
    /// DrawIconEx's `flags` (none of DI_MASK and DI_IMAGE: DI_NORMAL).
    pub fn pixel(&self, x: i32, y: i32, under: u32, flags: u32) -> u32 {
        let at = (y * self.width + x) as usize;
        let (and, image) = (self.and.get(at).copied().unwrap_or(true), self.image.get(at).copied().unwrap_or(0));
        match flags & DI_NORMAL {
            DI_MASK => {
                if and {
                    0xFF_FFFF
                } else {
                    0
                }
            }
            DI_IMAGE => image & 0xFF_FFFF,
            // (Alpha 0 leaves the destination whatever the colour there,
            // measured: not added to it.)
            _ if self.alpha && image >> 24 == 0 => under,
            _ if self.alpha => {
                // Premultiplied: the colour plus what it leaves of the
                // destination.
                let a = image >> 24;
                let channel = |shift: u32| ((image >> shift & 0xFF) + ((under >> shift & 0xFF) * (255 - a) + 127) / 255).min(255) << shift;
                channel(16) | channel(8) | channel(0)
            }
            _ => (if and { under & 0xFF_FFFF } else { 0 }) ^ (image & 0xFF_FFFF),
        }
    }
}

#[derive(Default)]
struct KeptIconPlanes(HashMap<u32, Arc<IconPlanes>>);

/// Keep `planes` as icon or cursor `handle`'s.
pub fn remember_icon_planes(ctx: &ApiContext, handle: u32, planes: IconPlanes) {
    ctx.shared.borrow_mut().ext.get_mut::<KeptIconPlanes>().0.insert(handle, Arc::new(planes));
}

/// The planes of icon or cursor `handle` the program made, if it has any.
pub fn icon_planes(ctx: &ApiContext, handle: u32) -> Option<Arc<IconPlanes>> {
    ctx.shared.borrow_mut().ext.get_mut::<KeptIconPlanes>().0.get(&handle).cloned()
}

/// DestroyIcon / DestroyCursor: forget them.
pub fn forget_icon_planes(ctx: &ApiContext, handle: u32) {
    ctx.shared.borrow_mut().ext.get_mut::<KeptIconPlanes>().0.remove(&handle);
}

/// Draw `planes` at (x, y) of DC `hdc`, `size` wide and high (nearest
/// neighbour), with DrawIconEx's `flags`.
#[allow(clippy::too_many_arguments)]
pub fn draw_icon_planes(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, planes: &IconPlanes, size: (i32, i32), flags: u32) {
    let (w, h) = (size.0.max(1), size.1.max(1));
    gdi::with_dc(ctx, memory, hdc, |target, dctx| {
        for dy in 0..h {
            for dx in 0..w {
                let (sx, sy) = (dx * planes.width / w, dy * planes.height / h);
                let (px, py) = dctx.pt(x + dx, y + dy);
                let Some(under) = target.surface.get(px, py) else { continue };
                target.plot(px, py, planes.pixel(sx, sy, under & 0xFF_FFFF, flags), gfx::R2_COPYPEN);
            }
        }
    });
}
