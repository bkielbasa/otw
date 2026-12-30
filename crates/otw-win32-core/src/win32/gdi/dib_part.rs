//! The part of a DIB section a call draws on, read from the program's bits
//! before it and written back after it (#2986, #2997).
//!
//! Each call that drew on a DIB section had all of the section decoded
//! before it and encoded and written back after it, however little it
//! drew. A Delphi program with a VCL style paints its window's frame and
//! background in a 24-bit section as large as the window, in tiles of 32 x
//! 29 pixels: Dev-C++, maximized at 1920 x 1080, does 2,300 BitBlts for
//! each such picture and three pictures when it is closed, and each BitBlt
//! took 6 MB through the decoder and the encoder (5 to 15 ms). Every
//! program that paints through a picture as large as its window (Qt, GTK,
//! wxWidgets, .NET) paid the same for each FillRect and each line of text.
//!
//! A program writes a section's bits straight in its memory, with no call
//! OTW sees, so what was decoded for one call is never trusted by the
//! next: the part is read each time.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Where `rect` of a section is in the program's memory. Its lines are
/// taken in the memory's order: a bottom-up section's lowest row first.
struct Lines {
    rect: Rect,
    /// `rect` as a DIB of its own, its rows in the same order.
    info: DibInfo,
    /// The first line's address, from one line to the next, and a line's
    /// bytes.
    first: u32,
    stride: u32,
    bytes: usize,
}

impl Lines {
    fn of(section: &DibSection, rect: Rect) -> Lines {
        let info = dib_section_info(section);
        let (stride, bottom_up) = (info.stride() as u32, section.height > 0);
        let line = if bottom_up { section.height - rect.bottom } else { rect.top } as u32;
        let into = rect.left as u32 * u32::from(section.bpp) / 8;
        Lines {
            rect,
            first: section.bits.wrapping_add(line * stride + into),
            stride,
            bytes: (rect.width() as usize * section.bpp as usize).div_ceil(8),
            info: DibInfo { width: rect.width(), height: if bottom_up { rect.height() } else { -rect.height() }, ..info },
        }
    }

    fn count(&self) -> usize {
        self.rect.height() as usize
    }

    /// The surface's row line `line` is.
    fn row(&self, line: usize) -> usize {
        (if self.info.height > 0 { self.rect.bottom - 1 - line as i32 } else { self.rect.top + line as i32 }) as usize
    }

    /// From one line to the next in a buffer of them.
    fn pitch(&self) -> usize {
        self.info.stride()
    }

    /// The lines from the program's memory, `pitch` apart.
    fn read(&self, memory: &mut dyn GuestMemory) -> Option<Vec<u8>> {
        if self.rect.left == 0 && self.pitch() == self.stride as usize {
            // (Whole rows: at once, their padding too.)
            return memory.read_bytes(self.first, self.pitch() * self.count());
        }
        let mut data = Vec::with_capacity(self.pitch() * self.count());
        for line in 0..self.count() {
            data.extend_from_slice(&memory.read_bytes(self.first.wrapping_add(line as u32 * self.stride), self.bytes)?);
            data.resize((line + 1) * self.pitch(), 0);
        }
        Some(data)
    }

    /// The lines back to the program's memory: nothing between them, a
    /// row's padding neither.
    fn write(&self, memory: &mut dyn GuestMemory, data: &[u8]) {
        if self.bytes == self.stride as usize {
            let _ = memory.write_bytes(self.first, data);
            return;
        }
        for (line, row) in data.chunks_exact(self.pitch()).enumerate() {
            let _ = memory.write_bytes(self.first.wrapping_add(line as u32 * self.stride), &row[..self.bytes]);
        }
    }

    /// Where line `line`'s pixels are in the surface's, `width` a row.
    fn pixels(&self, line: usize, width: usize) -> std::ops::Range<usize> {
        let start = self.row(line) * width;
        start + self.rect.left as usize..start + self.rect.right as usize
    }
}

/// Whether a section's pixels go to its surface and back as they are: 24
/// bits, or 32 laid out as BI_RGB's. The others' (a palette's indices, a
/// field of another length than 8 bits) go back only where drawn.
fn plain(section: &DibSection) -> bool {
    section.bpp == 24 || has_alpha_byte(section)
}

/// What is held of a section while a call draws on it.
pub(super) struct Held {
    handle: u32,
    /// Its part; None: all of it went the old way (`sync_in`).
    part: Option<Part>,
}

struct Part {
    rect: Rect,
    /// The part's lines as they were (`Lines::read`): empty where nothing
    /// needs them (a plain section's part drawn on whole), None where they
    /// could not be read.
    before: Option<Vec<u8>>,
}

/// The part of section `handle` that `reach` (None: anywhere) can touch
/// inside `clip`, widened to whole bytes, and whether the call writes all
/// of it. None when the section and its surface are not alike.
fn part_of(shared: &SharedState, handle: u32, clip: &Region, reach: Option<Reach>) -> Option<(Rect, bool)> {
    let Some(GdiObject::Bitmap(bitmap)) = shared.gdi.objects.get(&handle) else { return None };
    let section = bitmap.dib.as_ref()?;
    let (width, height) = (section.width.checked_abs()?, section.height.checked_abs()?);
    if !matches!(section.bpp, 1 | 4 | 8 | 16 | 24 | 32) || (bitmap.surface.width, bitmap.surface.height) != (width, height) || (section.bpp > 8 && bitmap.surface.is_mono()) {
        return None;
    }
    let told = reach.map_or_else(|| clip.clone(), |reach| clip.intersect_rect(&reach.rect));
    let inside = told.bounds().intersect(&bitmap.surface.bounds());
    if inside.is_empty() {
        return Some((Rect::default(), false));
    }
    let covers = plain(section) && told.rects.len() == 1 && reach.is_some_and(|reach| reach.covers);
    if section.bpp >= 8 {
        return Some((inside, covers));
    }
    // (Eight pixels of a 1-bit row are a byte, two of a 4-bit one.)
    Some((Rect::new(inside.left & !7, inside.top, (inside.right.saturating_add(7) & !7).min(width), inside.bottom), false))
}

impl Held {
    /// Bring the program's bits of section `handle` into its surface, those
    /// a call can touch that draws inside `clip` where `reach` says.
    pub(super) fn bring_in(memory: &mut dyn GuestMemory, shared: &mut SharedState, handle: u32, clip: &Region, reach: Option<Reach>) -> Held {
        let Some((rect, covers)) = part_of(shared, handle, clip, reach) else {
            sync_in(memory, shared, handle);
            track_drawing(shared, handle);
            return Held { handle, part: None };
        };
        let mut before = Some(Vec::new());
        if let Some(GdiObject::Bitmap(Bitmap { surface, dib: Some(section) })) = shared.gdi.objects.get_mut(&handle) {
            if !rect.is_empty() {
                if !covers {
                    let lines = Lines::of(section, rect);
                    before = lines.read(memory);
                    if let Some(data) = &before {
                        decode(section, &lines, data, surface);
                    }
                }
                if !plain(section) {
                    surface.track_drawing();
                }
            }
        }
        Held { handle, part: Some(Part { rect, before }) }
    }

    /// Write back what was drawn: the program's bits outside the part stay
    /// untouched, and those of its pixels that were not drawn keep their
    /// value.
    pub(super) fn write_back(self, memory: &mut dyn GuestMemory, shared: &mut SharedState) {
        let Some(part) = self.part else { return sync_out(memory, shared, self.handle) };
        let Some(GdiObject::Bitmap(Bitmap { surface, dib: Some(section) })) = shared.gdi.objects.get_mut(&self.handle) else { return };
        let drawn = surface.drawn.take();
        let Some(before) = part.before.filter(|_| !part.rect.is_empty()) else { return };
        let lines = Lines::of(section, part.rect);
        let data = if plain(section) { encode_plain(section, &lines, before, surface) } else { encode_drawn(section, &lines, before, surface, drawn.as_deref()) };
        lines.write(memory, &data);
    }
}

/// The lines' pixels into the section's surface.
fn decode(section: &DibSection, lines: &Lines, data: &[u8], surface: &mut Surface) {
    let (width, keep) = (surface.width as usize, surface.keep());
    let rows = data.chunks_exact(lines.pitch());
    if !plain(section) {
        let mut pixels = like(surface, lines.rect);
        decode_dib(&lines.info, data, &mut pixels, 0, lines.count());
        let n = lines.rect.width() as usize;
        for line in 0..lines.count() {
            let from = (lines.row(line) - lines.rect.top as usize) * n;
            surface.pixels[lines.pixels(line, width)].copy_from_slice(&pixels.pixels[from..from + n]);
        }
        return;
    }
    for (line, row) in rows.enumerate() {
        let to = surface.pixels[lines.pixels(line, width)].iter_mut();
        if section.bpp == 32 {
            to.zip(row.chunks_exact(4)).for_each(|(to, b)| *to = u32::from_le_bytes([b[0], b[1], b[2], b[3]]) & keep);
        } else {
            to.zip(row.chunks_exact(3)).for_each(|(to, b)| *to = u32::from_le_bytes([b[0], b[1], b[2], 0]));
        }
    }
}

/// A surface like the section's for `rect` of it.
fn like(surface: &Surface, rect: Rect) -> Surface {
    let mut like = Surface::new(rect.width(), rect.height(), surface.bits_per_pixel);
    like.alpha = surface.alpha;
    like
}

/// A [`plain`] section's lines from its surface, in the buffer they were
/// read in.
fn encode_plain(section: &DibSection, lines: &Lines, mut data: Vec<u8>, surface: &Surface) -> Vec<u8> {
    let (width, keep, pitch) = (surface.width as usize, surface.keep(), lines.pitch());
    data.resize(pitch * lines.count(), 0);
    for (line, row) in data.chunks_exact_mut(pitch).enumerate() {
        let from = surface.pixels[lines.pixels(line, width)].iter();
        if section.bpp == 32 {
            from.zip(row.chunks_exact_mut(4)).for_each(|(from, to)| to.copy_from_slice(&(from & keep).to_le_bytes()));
        } else {
            from.zip(row.chunks_exact_mut(3)).for_each(|(from, to)| to.copy_from_slice(&from.to_le_bytes()[..3]));
        }
    }
    data
}

/// Any other section's lines: as they were (`data`), its `drawn` pixels
/// (a bit each of the surface's) encoded from the surface. Without `drawn`
/// (a surface changed in a way not tracked) as `keep_undrawn` tells.
fn encode_drawn(section: &DibSection, lines: &Lines, mut data: Vec<u8>, surface: &Surface, drawn: Option<&[u64]>) -> Vec<u8> {
    let width = surface.width as usize;
    let mut pixels = like(surface, lines.rect);
    let n = lines.rect.width() as usize;
    for line in 0..lines.count() {
        let to = (lines.row(line) - lines.rect.top as usize) * n;
        pixels.pixels[to..to + n].copy_from_slice(&surface.pixels[lines.pixels(line, width)]);
    }
    let mut new = encode_dib(&lines.info, &pixels, 0, lines.count());
    let Some(drawn) = drawn else {
        if let Some(fields) = lossy_fields(section) {
            keep_undrawn(fields, (section.bpp, lines.info.width, lines.info.height), None, &data, &mut new);
        }
        return new;
    };
    let bpp = section.bpp as usize;
    for (line, (row, new)) in data.chunks_exact_mut(lines.pitch()).zip(new.chunks_exact(lines.pitch())).enumerate() {
        for (x, index) in lines.pixels(line, width).enumerate() {
            if drawn[index / 64] & (1 << (index % 64)) == 0 {
                continue;
            }
            if bpp >= 8 {
                let at = x * bpp / 8..(x + 1) * bpp / 8;
                row[at.clone()].copy_from_slice(&new[at]);
            } else {
                // (The leftmost pixel is a byte's highest bits.)
                let bits = (0xFF00u16 >> bpp) as u8 >> (x * bpp % 8);
                let at = x * bpp / 8;
                row[at] = row[at] & !bits | new[at] & bits;
            }
        }
    }
    data
}
