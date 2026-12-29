//! A DIB section's rows on their way into a blit, with fewer copies
//! (#1785).
//!
//! A program that keeps its window's picture in a 32-bit section and
//! BitBlts all of it each frame (Firefox's software renderer, Qt's backing
//! store) had the picture read from its memory, a buffer of its size
//! zeroed, the picture decoded into that, and the buffer copied into the
//! section's surface before the blit looked at a pixel: at 1920 x 1080
//! four passes over 8 MB, 60 times a second. The 32-bit rows now go
//! straight from the bytes read into a buffer that is not zeroed first,
//! and a buffer that is the whole surface becomes the surface's pixels
//! instead of being copied into them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The pixels of `lines` rows, `width` wide, of a 32-bit DIB with no
/// masks or the usual ones, top row first, as `decode_dib` gives them to
/// a colour surface that keeps the bits `keep`. None when `data` is too
/// short for them or there is no memory for the pixels: the caller
/// decodes the usual way.
pub(super) fn plain_rows(data: &[u8], width: usize, lines: usize, bottom_up: bool, keep: u32) -> Option<Vec<Rgb>> {
    let stride = width.checked_mul(4)?;
    if stride == 0 || data.len() < stride.checked_mul(lines)? {
        return None;
    }
    let mut pixels: Vec<Rgb> = Vec::new();
    pixels.try_reserve_exact(width * lines).ok()?;
    let mut row = |line: usize| pixels.extend(data[line * stride..][..stride].chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) & keep));
    if bottom_up {
        (0..lines).rev().for_each(&mut row);
    } else {
        (0..lines).for_each(&mut row);
    }
    Some(pixels)
}

/// [`put_decoded_rows`] of rows the caller needs no longer: rows that are
/// the whole of the section's surface become its pixels, and `rows` is
/// left with the old ones. How many pixels were copied (0 when they
/// changed hands); None where `put_decoded_rows` is false.
pub(super) fn give_decoded_rows(shared: &mut SharedState, rows: &mut DecodedRows) -> Option<usize> {
    if let Some(GdiObject::Bitmap(bitmap)) = shared.gdi.objects.get_mut(&rows.handle) {
        let same = bitmap.dib.as_ref().is_some_and(|section| section.bits == rows.bits && section.width.abs() == bitmap.surface.width);
        if same && rows.top == 0 && rows.bottom == bitmap.surface.height && rows.pixels.len() == bitmap.surface.pixels.len() {
            core::mem::swap(&mut bitmap.surface.pixels, &mut rows.pixels);
            return Some(0);
        }
    }
    put_decoded_rows(shared, rows).then_some(rows.pixels.len())
}
