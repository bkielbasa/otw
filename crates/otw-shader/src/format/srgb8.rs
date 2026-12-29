//! The formats of 8-bit sRGB channels, read and written by tables (#2762).
//!
//! A linear sample of such a texture drawn into such a target took 18
//! powers a pixel, each some tens of nanoseconds: three channels of four
//! texels, of the target's pixel and of the result. OBS Studio draws all
//! of its picture so, and its three draws a frame took a tenth of a
//! second each. There are only 256 values to read, and of those to write
//! only the 255 places where the byte changes matter: found once, with
//! the powers themselves, so that every value is the same bit for bit.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{linear_to_srgb, srgb_to_linear, B8G8R8A8_UNORM_SRGB, BGRA, R8G8B8A8_UNORM_SRGB, RGBA};

/// Below this every value writes 0 (12.92 * 255 of it is under a half).
const LEAST: f32 = 1.0 / 8192.0;
/// The buckets of values from `LEAST` to 1: 64 for each power of two.
const SHIFT: u32 = 23 - 6;
const BUCKETS: usize = 13 * 64 + 1;

struct Tables {
    /// Each byte as the shader sees it.
    linear: [f32; 256],
    /// The least value written as each byte or a greater one.
    from: [f32; 256],
    /// The byte the least value of each bucket is written as.
    first: [u8; BUCKETS],
}

/// How the format's layout writes `c`.
pub(super) fn by_power(c: f32) -> u8 {
    let c = linear_to_srgb(c.clamp(0.0, 1.0));
    ((f64::from(c.clamp(0.0, 1.0)) * 255.0 + 0.5) as u32).min(255) as u8
}

impl Tables {
    fn new() -> Tables {
        // (The bits of floats from 0 up count in their order.)
        let from = core::array::from_fn(|byte| {
            let (mut below, mut at) = (0, 1.0f32.to_bits());
            if byte == 0 {
                return 0.0;
            }
            while at - below > 1 {
                let middle = below + (at - below) / 2;
                if usize::from(by_power(f32::from_bits(middle))) >= byte {
                    at = middle;
                } else {
                    below = middle;
                }
            }
            f32::from_bits(at)
        });
        Tables {
            linear: core::array::from_fn(|byte| srgb_to_linear(byte as f32 / 255.0)),
            from,
            first: core::array::from_fn(|bucket| by_power(f32::from_bits(LEAST.to_bits() + ((bucket as u32) << SHIFT)))),
        }
    }

    fn get() -> &'static Tables {
        static TABLES: std::sync::OnceLock<Tables> = std::sync::OnceLock::new();
        TABLES.get_or_init(Tables::new)
    }

    #[inline]
    fn byte(&self, c: f32) -> u8 {
        if c.is_nan() || c < LEAST {
            return 0;
        }
        let c = c.min(1.0);
        let mut byte = self.first[((c.to_bits() - LEAST.to_bits()) >> SHIFT) as usize];
        while byte < 255 && c >= self.from[usize::from(byte) + 1] {
            byte += 1;
        }
        byte
    }
}

/// Where each byte's channel goes, for the formats read and written here.
#[inline]
pub(super) fn order(format: u32) -> Option<&'static [usize]> {
    match format {
        R8G8B8A8_UNORM_SRGB => Some(RGBA),
        B8G8R8A8_UNORM_SRGB => Some(BGRA),
        _ => None,
    }
}

/// `read` of such a format, as floats (`bytes`: four at least).
#[inline]
pub(super) fn read(order: &[usize], bytes: &[u8]) -> [f32; 4] {
    let tables = Tables::get();
    let mut out = [0.0; 4];
    for i in 0..3 {
        out[order[i]] = tables.linear[usize::from(bytes[i])];
    }
    out[3] = f32::from(bytes[3]) / 255.0;
    out
}

/// `write` of such a format, from floats (`out`: four bytes at least).
#[inline]
pub(super) fn write(order: &[usize], value: [f32; 4], out: &mut [u8]) {
    let tables = Tables::get();
    for i in 0..3 {
        out[i] = tables.byte(value[order[i]]);
    }
    out[3] = ((f64::from(value[3].clamp(0.0, 1.0)) * 255.0 + 0.5) as u32).min(255) as u8;
}

#[cfg(test)]
#[path = "srgb8_tests.rs"]
mod tests;
