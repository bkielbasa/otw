//! The part of a DIB section a blit draws on, read from the program's bits
//! before it and written back after it (#2986).
//!
//! A blit onto a DIB section had all of the section decoded before it and
//! encoded and written back after it, however little it drew. A Delphi
//! program with a VCL style paints its window's frame and background in a
//! 24-bit section as large as the window, in tiles of 32 x 29 pixels:
//! Dev-C++, maximized at 1920 x 1080, does 2,300 BitBlts for each such
//! picture and three pictures when it is closed, and each BitBlt took
//! 6 MB through the decoder and the encoder (5 to 15 ms).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The part of section `handle` to bring in and write back for a blit that
/// draws only inside `drawn` (of the surface, top-down): `drawn` inside
/// the surface, widened to whole bytes of a row. None when the section goes
/// as a whole: most of it is drawn on, or its pixels do not all survive a
/// trip through 8 bits a channel (`track_drawing`'s, written back by what
/// was drawn).
pub(super) fn part_of(shared: &SharedState, handle: u32, drawn: Rect) -> Option<Rect> {
    let Some(GdiObject::Bitmap(bitmap)) = shared.gdi.objects.get(&handle) else { return None };
    let section = bitmap.dib.as_ref()?;
    let (width, height) = (section.width.checked_abs()?, section.height.checked_abs()?);
    if lossy_fields(section).is_some() || !matches!(section.bpp, 1 | 4 | 8 | 24 | 32) || (bitmap.surface.width, bitmap.surface.height) != (width, height) {
        return None;
    }
    let inside = drawn.intersect(&bitmap.surface.bounds());
    if inside.is_empty() {
        return Some(Rect::new(0, 0, 0, 0));
    }
    // (Eight pixels of a 1-bit row are a byte, two of a 4-bit one.)
    let part = Rect::new(inside.left & !7, inside.top, (inside.right.saturating_add(7) & !7).min(width), inside.bottom);
    let area = |r: &Rect| i64::from(r.width()) * i64::from(r.height());
    (2 * area(&part) < area(&bitmap.surface.bounds())).then_some(part)
}

/// Where `part` of a section is in the program's memory: each row's
/// address, from the top one down, and its bytes; and the part as a
/// top-down DIB of its own.
fn rows_of(section: &DibSection, part: Rect) -> (impl Iterator<Item = u32>, usize, DibInfo) {
    let info = dib_section_info(section);
    let (stride, bits, bpp) = (info.stride() as u32, section.bits, u32::from(section.bpp));
    let (height, bottom_up) = (section.height.abs(), section.height > 0);
    let into = part.left as u32 * bpp / 8;
    let addresses = (part.top..part.bottom).map(move |y| {
        let line = if bottom_up { height - 1 - y } else { y } as u32;
        bits.wrapping_add(line * stride + into)
    });
    let bytes = (part.width() as usize * bpp as usize).div_ceil(8);
    (addresses, bytes, DibInfo { width: part.width(), height: -part.height(), ..info })
}

/// The part's pixels as a surface like the section's.
fn like(surface: &Surface, part: Rect) -> Surface {
    let mut like = Surface::new(part.width(), part.height(), surface.bits_per_pixel);
    like.alpha = surface.alpha;
    like
}

/// [`sync_in`] of `part` alone ([`part_of`]'s).
pub(super) fn sync_in_part(memory: &mut dyn GuestMemory, shared: &mut SharedState, handle: u32, part: Rect) {
    let Some(GdiObject::Bitmap(bitmap)) = shared.gdi.objects.get_mut(&handle) else { return };
    let Some(section) = bitmap.dib.as_ref().filter(|_| !part.is_empty()) else { return };
    let (addresses, bytes, info) = rows_of(section, part);
    let stride = info.stride();
    let mut data = Vec::with_capacity(stride * part.height() as usize);
    for address in addresses {
        let Some(row) = memory.read_bytes(address, bytes) else { return };
        data.extend_from_slice(&row);
        data.resize(data.len().next_multiple_of(stride), 0);
    }
    let mut pixels = like(&bitmap.surface, part);
    decode_dib(&info, &data, &mut pixels, 0, part.height() as usize);
    let columns = part.left as usize..part.right as usize;
    let rows = bitmap.surface.pixels.chunks_exact_mut(bitmap.surface.width as usize).skip(part.top as usize);
    for (to, from) in rows.zip(pixels.pixels.chunks_exact(part.width() as usize)) {
        to[columns.clone()].copy_from_slice(from);
    }
}

/// [`sync_out`] of `part` alone: the program's bits outside it stay
/// untouched.
pub(super) fn sync_out_part(memory: &mut dyn GuestMemory, shared: &mut SharedState, handle: u32, part: Rect) {
    let Some(GdiObject::Bitmap(bitmap)) = shared.gdi.objects.get_mut(&handle) else { return };
    let Some(section) = bitmap.dib.as_ref().filter(|_| !part.is_empty()) else { return };
    let (addresses, bytes, info) = rows_of(section, part);
    let mut pixels = like(&bitmap.surface, part);
    let columns = part.left as usize..part.right as usize;
    let rows = bitmap.surface.pixels.chunks_exact(bitmap.surface.width as usize).skip(part.top as usize);
    for (from, to) in rows.zip(pixels.pixels.chunks_exact_mut(part.width() as usize)) {
        to.copy_from_slice(&from[columns.clone()]);
    }
    let data = encode_dib(&info, &pixels, 0, part.height() as usize);
    for (address, row) in addresses.zip(data.chunks_exact(info.stride())) {
        let _ = memory.write_bytes(address, &row[..bytes]);
    }
}
