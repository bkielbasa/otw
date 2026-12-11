//! TIFF: the tag structure (image file directories, IFDs) that TIFF files
//! and JPEG files' EXIF blocks share, and TIFF images themselves, one
//! bitmap a page: read uncompressed, PackBits, LZW (with the horizontal
//! predictor) and Deflate strips or tiles of bilevel, grey, palette, RGB,
//! RGBA and CMYK pixels; written as GDI+ writes them by default (LZW, one
//! strip a page, RGB, RGBA or palette), several pages to a file.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::image::{self, Bitmap, Property};

/// Tag types and the bytes one value of each takes.
pub const BYTE: u16 = 1;
pub const ASCII: u16 = 2;
pub const SHORT: u16 = 3;
pub const LONG: u16 = 4;
pub const RATIONAL: u16 = 5;
pub const UNDEFINED: u16 = 7;
pub const SLONG: u16 = 9;
pub const SRATIONAL: u16 = 10;

pub fn type_size(kind: u16) -> usize {
    match kind {
        SHORT | 8 => 2,
        LONG | SLONG | 11 | 13 => 4,
        RATIONAL | SRATIONAL | 12 => 8,
        _ => 1,
    }
}

/// One tag: its values as little-endian bytes (as GDI+ hands them out).
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub tag: u16,
    pub kind: u16,
    pub count: u32,
    pub value: Vec<u8>,
}

impl Entry {
    pub fn new(tag: u16, kind: u16, count: u32, value: Vec<u8>) -> Entry {
        Entry { tag, kind, count, value }
    }

    pub fn shorts(tag: u16, values: &[u16]) -> Entry {
        Entry::new(tag, SHORT, values.len() as u32, values.iter().flat_map(|v| v.to_le_bytes()).collect())
    }

    pub fn long(tag: u16, value: u32) -> Entry {
        Entry::new(tag, LONG, 1, value.to_le_bytes().to_vec())
    }

    pub fn rational(tag: u16, num: u32, den: u32) -> Entry {
        Entry::new(tag, RATIONAL, 1, [num.to_le_bytes(), den.to_le_bytes()].concat())
    }

    /// The i-th value as an unsigned integer (BYTE, SHORT or LONG).
    pub fn uint(&self, i: usize) -> Option<u32> {
        let size = type_size(self.kind);
        let b = self.value.get(i * size..i * size + size)?;
        Some(match self.kind {
            BYTE | UNDEFINED | ASCII => b[0] as u32,
            SHORT => u16::from_le_bytes([b[0], b[1]]) as u32,
            LONG | SLONG => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            _ => return None,
        })
    }

    pub fn uints(&self) -> Vec<u32> {
        (0..self.count as usize).map_while(|i| self.uint(i)).collect()
    }

    /// A rational's value.
    pub fn ratio(&self) -> Option<f32> {
        if self.kind != RATIONAL && self.kind != SRATIONAL {
            return self.uint(0).map(|v| v as f32);
        }
        let b = self.value.get(0..8)?;
        let (n, d) = (u32::from_le_bytes([b[0], b[1], b[2], b[3]]), u32::from_le_bytes([b[4], b[5], b[6], b[7]]));
        (d != 0).then(|| n as f32 / d as f32)
    }

    pub fn as_property(&self) -> Property {
        Property { id: self.tag as u32, kind: self.kind, value: self.value.clone() }
    }
}

/// A byte order and the data it reads.
#[derive(Clone, Copy)]
pub struct Reader<'a> {
    pub data: &'a [u8],
    pub big: bool,
}

impl<'a> Reader<'a> {
    /// A TIFF header's byte order and first IFD.
    pub fn header(data: &'a [u8]) -> Option<(Reader<'a>, u32)> {
        let big = match data.get(0..4)? {
            [b'I', b'I', 42, 0] => false,
            [b'M', b'M', 0, 42] => true,
            _ => return None,
        };
        let r = Reader { data, big };
        Some((r, r.u32(4)?))
    }

    pub fn u16(&self, at: usize) -> Option<u16> {
        let b = self.data.get(at..at + 2)?;
        Some(if self.big { u16::from_be_bytes([b[0], b[1]]) } else { u16::from_le_bytes([b[0], b[1]]) })
    }

    pub fn u32(&self, at: usize) -> Option<u32> {
        let b = self.data.get(at..at + 4)?;
        Some(if self.big { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) })
    }

    /// The IFD at `at`: its entries and the next IFD's offset.
    pub fn ifd(&self, at: u32) -> Option<(Vec<Entry>, u32)> {
        let at = at as usize;
        let n = self.u16(at)? as usize;
        if n > 4096 {
            return None;
        }
        let mut entries = Vec::with_capacity(n);
        for i in 0..n {
            let e = at + 2 + 12 * i;
            let (tag, kind, count) = (self.u16(e)?, self.u16(e + 2)?, self.u32(e + 4)?);
            let size = type_size(kind);
            let total = size.checked_mul(count as usize)?;
            if total > 1 << 26 {
                continue;
            }
            let start = if total <= 4 { e + 8 } else { self.u32(e + 8)? as usize };
            let Some(raw) = self.data.get(start..start + total) else { continue };
            // To little-endian, a unit at a time (a rational is two LONGs).
            let unit = match kind {
                RATIONAL | SRATIONAL => 4,
                12 => 8,
                _ => size,
            };
            let mut value = raw.to_vec();
            if self.big && unit > 1 {
                for chunk in value.chunks_exact_mut(unit) {
                    chunk.reverse();
                }
            }
            entries.push(Entry { tag, kind, count, value });
        }
        let next = self.u32(at + 2 + 12 * n).unwrap_or(0);
        Some((entries, next))
    }

    /// Every IFD of the chain from `first`.
    pub fn chain(&self, first: u32) -> Vec<Vec<Entry>> {
        let mut out = Vec::new();
        let mut at = first;
        while at != 0 && out.len() < 1024 {
            let Some((entries, next)) = self.ifd(at) else { break };
            out.push(entries);
            if next <= at && next != 0 {
                break;
            }
            at = next;
        }
        out
    }
}

pub fn find(entries: &[Entry], tag: u16) -> Option<&Entry> {
    entries.iter().find(|e| e.tag == tag)
}

/// The bytes an IFD of `entries` takes, its overflow values included.
pub fn ifd_size(entries: &[Entry]) -> usize {
    2 + 12 * entries.len() + 4 + entries.iter().map(|e| if e.value.len() > 4 { (e.value.len() + 1) & !1 } else { 0 }).sum::<usize>()
}

/// An IFD (little-endian) that will sit at `at`, followed by its values
/// that do not fit an entry; `next` is the next IFD's offset.
pub fn ifd_bytes(entries: &[Entry], at: u32, next: u32) -> Vec<u8> {
    let mut sorted: Vec<&Entry> = entries.iter().collect();
    sorted.sort_by_key(|e| e.tag);
    let mut head = Vec::with_capacity(ifd_size(entries));
    let mut tail = Vec::new();
    let tail_at = at as usize + 2 + 12 * sorted.len() + 4;
    head.extend_from_slice(&(sorted.len() as u16).to_le_bytes());
    for e in &sorted {
        head.extend_from_slice(&e.tag.to_le_bytes());
        head.extend_from_slice(&e.kind.to_le_bytes());
        head.extend_from_slice(&e.count.to_le_bytes());
        if e.value.len() <= 4 {
            let mut v = e.value.clone();
            v.resize(4, 0);
            head.extend_from_slice(&v);
        } else {
            head.extend_from_slice(&((tail_at + tail.len()) as u32).to_le_bytes());
            tail.extend_from_slice(&e.value);
            if tail.len() % 2 == 1 {
                tail.push(0);
            }
        }
    }
    head.extend_from_slice(&next.to_le_bytes());
    head.extend(tail);
    head
}

// ── Compression ──────────────────────────────────────────────────────────

/// PackBits.
pub fn unpack_bits(data: &[u8], want: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(want);
    let mut i = 0;
    while i < data.len() && out.len() < want {
        let n = data[i] as i8;
        i += 1;
        if n >= 0 {
            let end = (i + n as usize + 1).min(data.len());
            out.extend_from_slice(&data[i..end]);
            i = end;
        } else if n != -128 {
            if let Some(&b) = data.get(i) {
                out.extend(core::iter::repeat_n(b, (1 - n as i32) as usize));
            }
            i += 1;
        }
    }
    out
}

/// TIFF's LZW: codes most significant bit first, 9 to 12 bits, the
/// width growing one code early.
pub fn lzw_decode(data: &[u8], want: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(want);
    let mut table: Vec<(u16, u8, u16)> = Vec::with_capacity(4096); // (prefix, byte, length)
    let reset = |table: &mut Vec<(u16, u8, u16)>| {
        table.clear();
        for b in 0..256u16 {
            table.push((0xFFFF, b as u8, 1));
        }
        table.push((0xFFFF, 0, 0));
        table.push((0xFFFF, 0, 0));
    };
    reset(&mut table);
    let (mut bit, mut width) = (0usize, 9u32);
    let mut prev: Option<u16> = None;
    let entry = |table: &Vec<(u16, u8, u16)>, code: u16, buf: &mut Vec<u8>| {
        let start = buf.len();
        let mut c = code;
        while c != 0xFFFF {
            let (p, b, _) = table[c as usize];
            buf.push(b);
            c = p;
        }
        buf[start..].reverse();
    };
    let mut scratch = Vec::new();
    while out.len() < want {
        if bit + width as usize > data.len() * 8 {
            break;
        }
        let mut code = 0u32;
        for k in 0..width as usize {
            let b = bit + k;
            code = code << 1 | (data[b / 8] >> (7 - b % 8) & 1) as u32;
        }
        bit += width as usize;
        let code = code as u16;
        if code == 256 {
            reset(&mut table);
            width = 9;
            prev = None;
            continue;
        }
        if code == 257 {
            break;
        }
        scratch.clear();
        match prev {
            None => {
                if code as usize >= table.len() {
                    break;
                }
                entry(&table, code, &mut scratch);
            }
            Some(p) => {
                if (code as usize) < table.len() {
                    entry(&table, code, &mut scratch);
                    let first = scratch[0];
                    if table.len() < 4096 {
                        let len = table[p as usize].2 + 1;
                        table.push((p, first, len));
                    }
                } else if code as usize == table.len() {
                    entry(&table, p, &mut scratch);
                    let first = scratch[0];
                    scratch.push(first);
                    if table.len() < 4096 {
                        let len = table[p as usize].2 + 1;
                        table.push((p, first, len));
                    }
                } else {
                    break;
                }
            }
        }
        out.extend_from_slice(&scratch);
        prev = Some(code);
        // Early change: one code before the table fills the width.
        width = match table.len() + 1 {
            n if n >= 2048 => 12,
            n if n >= 1024 => 11,
            n if n >= 512 => 10,
            _ => 9,
        };
    }
    out.truncate(want);
    out
}

/// LZW as TIFF writers make it.
pub fn lzw_encode(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let (mut acc, mut nbits) = (0u64, 0u32);
    let mut put = |code: u32, width: u32, out: &mut Vec<u8>| {
        acc = acc << width | code as u64;
        nbits += width;
        while nbits >= 8 {
            out.push((acc >> (nbits - 8)) as u8);
            nbits -= 8;
        }
    };
    let mut dict: std::collections::HashMap<(u16, u8), u16> = Default::default();
    let mut next = 258u32;
    let mut width = 9;
    put(256, width, &mut out);
    let mut prefix: Option<u16> = None;
    for &b in data {
        prefix = match prefix {
            None => Some(b as u16),
            Some(p) => match dict.get(&(p, b)) {
                Some(&c) => Some(c),
                None => {
                    put(p as u32, width, &mut out);
                    dict.insert((p, b), next as u16);
                    next += 1;
                    // The decoder widens one code early.
                    if next + 1 > (1 << width) && width < 12 {
                        width += 1;
                    }
                    if next >= 4094 {
                        put(256, width, &mut out);
                        dict.clear();
                        next = 258;
                        width = 9;
                    }
                    Some(b as u16)
                }
            },
        };
    }
    if let Some(p) = prefix {
        put(p as u32, width, &mut out);
        next += 1;
        if next + 1 > (1 << width) && width < 12 {
            width += 1;
        }
    }
    put(257, width, &mut out);
    if nbits > 0 {
        out.push((acc << (8 - nbits)) as u8);
    }
    out
}

// ── Images ───────────────────────────────────────────────────────────────

pub fn is_tiff(data: &[u8]) -> bool {
    matches!(data.get(0..4), Some([b'I', b'I', 42, 0] | [b'M', b'M', 0, 42]))
}

/// FrameDimensionPage.
pub const FRAME_PAGE: [u8; 16] = image::guid(0x7462_DC86, 0x6180, 0x4C7E, [0x8E, 0x3F, 0xEE, 0x73, 0x33, 0xA7, 0xA4, 0x83]);

/// Every page of a TIFF file, the first with the others as its frames.
/// The most bytes a page's samples, or one strip or tile of them, take
/// once unpacked: 256 MiB. They are the file's numbers (#352).
const RAW_LARGEST: usize = 256 << 20;

pub fn decode(data: &[u8]) -> Option<Bitmap> {
    decode_within(data, crate::win32::gfx::SURFACE_LARGEST)
}

fn decode_within(data: &[u8], budget: usize) -> Option<Bitmap> {
    let (r, first) = Reader::header(data)?;
    // Every page is kept decoded: no more of them than a bitmap's pixels
    // in all (up to 1024 pages of 64 Mi pixels each were 256 GiB, #352).
    // The rest are not shown.
    let mut pixels = 0usize;
    let mut pages: Vec<Bitmap> = Vec::new();
    for ifd in r.chain(first) {
        let size = |tag| find(&ifd, tag).and_then(|e| e.uint(0)).unwrap_or(0) as usize;
        pixels = pixels.saturating_add(size(256).saturating_mul(size(257)));
        if !pages.is_empty() && pixels > budget {
            break;
        }
        pages.extend(decode_page(&r, &ifd));
    }
    let mut first = pages.first()?.clone();
    if pages.len() > 1 {
        first.frames = pages;
    }
    first.frame_dim = FRAME_PAGE;
    Some(first)
}

fn decode_page(r: &Reader, ifd: &[Entry]) -> Option<Bitmap> {
    let get = |tag: u16| find(ifd, tag);
    let num = |tag: u16, default: u32| get(tag).and_then(|e| e.uint(0)).unwrap_or(default);
    let (width, height) = (num(256, 0), num(257, 0));
    if width == 0 || height == 0 || width as u64 * height as u64 > 64 << 20 {
        return None;
    }
    let spp = num(277, 1).clamp(1, 8) as usize;
    let bps = num(258, 1);
    let compression = num(259, 1);
    let photometric = num(262, if spp >= 3 { 2 } else { 1 });
    let predictor = num(317, 1);
    if num(284, 1) != 1 || !matches!(bps, 1 | 2 | 4 | 8 | 16) {
        return None;
    }
    let row_bits = width as usize * spp * bps as usize;
    let row_bytes = row_bits.div_ceil(8);
    // The pieces: strips (the whole width) or tiles.
    let tiled = get(322).is_some();
    let (tw, th) = if tiled { (num(322, width), num(323, height)) } else { (width, num(278, height).min(height).max(1)) };
    if tw == 0 || th == 0 {
        return None;
    }
    let offsets = get(if tiled { 324 } else { 273 })?.uints();
    let counts = get(if tiled { 325 } else { 279 }).map(|e| e.uints()).unwrap_or_default();
    let tile_row = (tw as usize * spp * bps as usize).div_ceil(8);
    let raw_len = row_bytes.checked_mul(height as usize).filter(|&n| n <= RAW_LARGEST)?;
    if tile_row.checked_mul(if tiled { th as usize } else { 1 }).is_none_or(|n| n > RAW_LARGEST) {
        return None;
    }
    let mut raw = crate::kernel::sized::zeroed(raw_len)?;
    let across = width.div_ceil(tw) as usize;
    for (i, &offset) in offsets.iter().enumerate() {
        let (tx, ty) = ((i % across) as u32 * tw, (i / across) as u32 * th);
        if ty >= height {
            break;
        }
        let rows = th.min(height - ty) as usize;
        let piece_rows = if tiled { th as usize } else { rows };
        let want = tile_row * piece_rows;
        let count = counts.get(i).copied().unwrap_or((r.data.len() as u32).saturating_sub(offset)) as usize;
        let Some(src) = r.data.get(offset as usize..(offset as usize + count).min(r.data.len())) else { continue };
        let mut piece = match compression {
            1 => src.to_vec(),
            5 => lzw_decode(src, want),
            32773 => unpack_bits(src, want),
            8 | 32946 => crate::archive::inflate::inflate_at_most(src.get(2..).unwrap_or_default(), want).unwrap_or_default(),
            _ => return None,
        };
        piece.resize(want, 0);
        if predictor == 2 && bps == 8 {
            for row in piece.chunks_exact_mut(tile_row) {
                for x in spp..row.len() {
                    row[x] = row[x].wrapping_add(row[x - spp]);
                }
            }
        }
        // Into place (tiles only cover whole bytes at 8 bits and more).
        let bytes_per_pixel = (spp * bps as usize) / 8;
        for y in 0..rows {
            let dst = (ty as usize + y) * row_bytes;
            if tiled && bytes_per_pixel > 0 {
                let x0 = tx as usize * bytes_per_pixel;
                let n = (tw.min(width - tx) as usize) * bytes_per_pixel;
                raw[dst + x0..dst + x0 + n].copy_from_slice(&piece[y * tile_row..y * tile_row + n]);
            } else if !tiled {
                raw[dst..dst + row_bytes].copy_from_slice(&piece[y * tile_row..y * tile_row + row_bytes]);
            }
        }
    }
    let sample = |row: &[u8], index: usize| -> u32 {
        match bps {
            16 => row.get(index * 2..index * 2 + 2).map_or(0, |b| if r.big { b[0] } else { b[1] }) as u32,
            8 => row.get(index).copied().unwrap_or(0) as u32,
            _ => {
                let bit = index * bps as usize;
                let byte = row.get(bit / 8).copied().unwrap_or(0) as u32;
                byte >> (8 - bps as usize - bit % 8) & ((1 << bps) - 1)
            }
        }
    };
    let max = if bps >= 8 { 255 } else { (1u32 << bps) - 1 };
    let extra = get(338).and_then(|e| e.uint(0));
    let alpha = (photometric == 2 && spp >= 4) || (photometric <= 1 && spp >= 2);
    let associated = extra == Some(1);
    let colormap = get(320).map(|e| e.uints()).unwrap_or_default();
    let palette: Vec<u32> = if photometric == 3 {
        let n = 1usize << bps.min(8);
        (0..n).map(|i| 0xFF00_0000 | (colormap.get(i).copied().unwrap_or(0) >> 8) << 16 | (colormap.get(n + i).copied().unwrap_or(0) >> 8) << 8 | colormap.get(2 * n + i).copied().unwrap_or(0) >> 8).collect()
    } else if photometric <= 1 && !alpha && bps <= 8 {
        (0..=max).map(|v| {
            let g = if photometric == 0 { max - v } else { v } * 255 / max;
            0xFF00_0000 | g << 16 | g << 8 | g
        }).collect()
    } else {
        Vec::new()
    };
    let mut pixels = Vec::with_capacity((width * height) as usize);
    for row in raw.chunks_exact(row_bytes).take(height as usize) {
        for x in 0..width as usize {
            let s = |c: usize| sample(row, x * spp + c);
            let p = match photometric {
                0 | 1 => {
                    let v = s(0) * 255 / max;
                    let v = if photometric == 0 { 255 - v } else { v };
                    let a = if alpha { s(1) * 255 / max } else { 255 };
                    a << 24 | v << 16 | v << 8 | v
                }
                3 => palette.get(s(0) as usize).copied().unwrap_or(0xFF00_0000),
                5 if spp >= 4 => {
                    let k = 255 - s(3);
                    let c = |v: u32| (255 - v) * k / 255;
                    0xFF00_0000 | c(s(0)) << 16 | c(s(1)) << 8 | c(s(2))
                }
                _ => {
                    let a = if alpha { s(3) } else { 255 };
                    a << 24 | s(0) << 16 | s(1) << 8 | s(2)
                }
            };
            pixels.push(if associated { image::unpremultiply(p) } else { p });
        }
    }
    let format = match (photometric, bps) {
        (3, 1) | (0 | 1, 1) if !alpha => image::FORMAT_1BPP_INDEXED,
        (3, 4) | (0 | 1, 4) if !alpha => image::FORMAT_4BPP_INDEXED,
        (3, _) => image::FORMAT_8BPP_INDEXED,
        (0 | 1, _) if !alpha => image::FORMAT_8BPP_INDEXED,
        _ if alpha && associated => image::FORMAT_32BPP_PARGB,
        _ if alpha => image::FORMAT_32BPP_ARGB,
        _ => image::FORMAT_24BPP_RGB,
    };
    let mut bitmap = Bitmap::new(width, height, format, pixels);
    bitmap.palette = palette;
    bitmap.raw_format = image::RAW_TIFF;
    // Resolution, per inch.
    let per = if num(296, 2) == 3 { 2.54 } else { 1.0 };
    if let (Some(x), Some(y)) = (get(282).and_then(Entry::ratio), get(283).and_then(Entry::ratio)) {
        if x > 0.0 && y > 0.0 {
            bitmap.dpi = (x * per, y * per);
        }
    }
    // The tags are its properties, but for where its pixels were.
    bitmap.properties = ifd.iter().filter(|e| !matches!(e.tag, 273 | 279 | 324 | 325)).map(Entry::as_property).collect();
    Some(bitmap)
}

/// GDI+'s TIFF compression values (EncoderValueCompression*).
pub const COMPRESSION_LZW: u32 = 2;
pub const COMPRESSION_NONE: u32 = 6;

/// A TIFF file of pages, `lzw` compressed or not.
pub fn encode(pages: &[&Bitmap], lzw: bool) -> Vec<u8> {
    let mut out = b"II*\0\0\0\0\0".to_vec();
    let mut link_at = 4usize;
    for page in pages {
        let indexed = page.format & 0x0001_0000 != 0 && !page.palette.is_empty() && page.palette.len() <= 256;
        let alpha = image::has_alpha(page.format) && !indexed;
        let spp: usize = if indexed { 1 } else if alpha { 4 } else { 3 };
        let mut raw = Vec::with_capacity(page.pixels.len() * spp);
        for &p in &page.pixels {
            if indexed {
                raw.push(image::nearest_index(&page.palette, p));
            } else {
                raw.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
                if alpha {
                    raw.push((p >> 24) as u8);
                }
            }
        }
        let data = if lzw { lzw_encode(&raw) } else { raw };
        let data_at = out.len() as u32;
        out.extend_from_slice(&data);
        if out.len() % 2 == 1 {
            out.push(0);
        }
        let mut entries = vec![
            Entry::long(254, 0),
            Entry::long(256, page.width),
            Entry::long(257, page.height),
            Entry::shorts(258, &vec![8; spp]),
            Entry::shorts(259, &[if lzw { 5 } else { 1 }]),
            Entry::shorts(262, &[if indexed { 3 } else { 2 }]),
            Entry::long(273, data_at),
            Entry::shorts(277, &[spp as u16]),
            Entry::long(278, page.height),
            Entry::long(279, data.len() as u32),
            Entry::rational(282, page.dpi.0.round() as u32, 1),
            Entry::rational(283, page.dpi.1.round() as u32, 1),
            Entry::shorts(284, &[1]),
            Entry::shorts(296, &[2]),
        ];
        if alpha {
            entries.push(Entry::shorts(338, &[2]));
        }
        if indexed {
            let mut map = vec![0u16; 3 * 256];
            for (i, c) in page.palette.iter().enumerate() {
                for (k, shift) in [16, 8, 0].into_iter().enumerate() {
                    map[k * 256 + i] = ((c >> shift & 0xFF) * 257) as u16;
                }
            }
            entries.push(Entry::shorts(320, &map));
        }
        let at = out.len() as u32;
        out[link_at..link_at + 4].copy_from_slice(&at.to_le_bytes());
        let ifd = ifd_bytes(&entries, at, 0);
        // The next IFD's link is the last four bytes before the values.
        link_at = at as usize + 2 + 12 * entries.len();
        out.extend(ifd);
    }
    out
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;

    #[test]
    fn lzw_round_trips_and_widens_early() {
        let data: Vec<u8> = (0..5000u32).map(|i| (i * 7 % 251) as u8 ^ (i / 300) as u8).collect();
        let packed = lzw_encode(&data);
        assert_eq!(lzw_decode(&packed, data.len()), data);
        // A run compresses.
        let run = vec![9u8; 4000];
        let packed = lzw_encode(&run);
        assert!(packed.len() < 200, "{}", packed.len());
        assert_eq!(lzw_decode(&packed, run.len()), run);
        // The first code is Clear, 9 bits most significant first.
        assert_eq!(packed[0], 0x80);
    }

    /// A little-endian TIFF of one IFD of (tag, kind, count, value)
    /// entries, then `body` at offset 0x100.
    fn tiff(entries: &[(u16, u16, u32, u32)], body: &[u8]) -> Vec<u8> {
        let mut f = b"II\x2A\0\x08\0\0\0".to_vec();
        f.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        for &(tag, kind, count, value) in entries {
            f.extend_from_slice(&tag.to_le_bytes());
            f.extend_from_slice(&kind.to_le_bytes());
            f.extend_from_slice(&count.to_le_bytes());
            f.extend_from_slice(&value.to_le_bytes());
        }
        f.extend_from_slice(&0u32.to_le_bytes());
        f.resize(0x100, 0);
        f.extend_from_slice(body);
        f
    }

    #[test]
    fn a_tiff_whose_numbers_are_gigabytes_is_not_decoded() {
        // #352: a 4x4 grey page in one tile of the given size.
        let tiled = |tw: u32, th: u32| tiff(&[(256, 4, 1, 4), (257, 4, 1, 4), (258, 3, 1, 8), (262, 3, 1, 1), (322, 4, 1, tw), (323, 4, 1, th), (324, 4, 1, 0x100), (325, 4, 1, 16)], &[0x80; 16]);
        assert!(decode(&tiled(4, 4)).is_some());
        // A tile of no width was a division by zero; one 4 Gi wide or tall
        // was gigabytes of tile.
        assert!(decode(&tiled(0, 4)).is_none());
        assert!(decode(&tiled(0xFFFF_FFF0, 4)).is_none());
        assert!(decode(&tiled(4, 0xFFFF_FFF0)).is_none());
        // 8192 x 8192 at eight 16-bit samples a pixel is 1 GiB of samples
        // from a file of a few hundred bytes.
        assert!(decode(&tiff(&[(256, 4, 1, 8192), (257, 4, 1, 8192), (258, 3, 1, 16), (277, 3, 1, 8), (273, 4, 1, 0x100)], &[0; 16])).is_none());
        // A deflated strip that unpacks to far more than the page.
        let bomb = crate::archive::deflate::deflate(&vec![0x80u8; 8 << 20], 6);
        let mut zlib = vec![0x78, 0x01];
        zlib.extend_from_slice(&bomb);
        let b = decode(&tiff(&[(256, 4, 1, 4), (257, 4, 1, 4), (258, 3, 1, 8), (259, 3, 1, 8), (262, 3, 1, 1), (273, 4, 1, 0x100), (279, 4, 1, zlib.len() as u32)], &zlib)).unwrap();
        assert_eq!(b.pixels.len(), 16);
    }

    #[test]
    fn pages_past_the_budget_are_not_decoded() {
        let page = Bitmap::new(2, 2, image::FORMAT_24BPP_RGB, vec![0xFF00_0000; 4]);
        let file = encode(&[&page; 10], false);
        assert_eq!(decode(&file).unwrap().frames.len(), 10);
        // 16 pixels: four pages of four, the rest are not shown.
        assert_eq!(decode_within(&file, 16).unwrap().frames.len(), 4);
    }

    #[test]
    fn packbits_repeats_and_copies() {
        assert_eq!(unpack_bits(&[0xFE, 0xAA, 0x02, 1, 2, 3, 0x80, 0xFF, 7], 9), [0xAA, 0xAA, 0xAA, 1, 2, 3, 7, 7]);
    }

    #[test]
    fn pages_round_trip_with_their_formats() {
        let rgb = Bitmap::new(3, 2, image::FORMAT_24BPP_RGB, vec![0xFF11_2233, 0xFF44_5566, 0xFF77_8899, 0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF]);
        let mut rgba = Bitmap::new(2, 1, image::FORMAT_32BPP_ARGB, vec![0x80FF_0000, 0x0000_0000]);
        rgba.dpi = (300.0, 150.0);
        for lzw in [true, false] {
            let file = encode(&[&rgb, &rgba], lzw);
            let back = decode(&file).expect("our TIFF reads");
            assert_eq!(back.frames.len(), 2);
            assert_eq!(back.pixels, rgb.pixels);
            assert_eq!(back.format, image::FORMAT_24BPP_RGB);
            assert_eq!(back.raw_format, image::RAW_TIFF);
            assert_eq!(back.frame_dim, FRAME_PAGE);
            let second = &back.frames[1];
            assert_eq!(second.pixels, rgba.pixels);
            assert_eq!(second.format, image::FORMAT_32BPP_ARGB);
            assert_eq!(second.dpi, (300.0, 150.0));
            assert!(second.properties.iter().any(|p| p.id == 256), "its tags are properties");
        }
        // A palette page stays one.
        let mut indexed = Bitmap::new(2, 1, image::FORMAT_8BPP_INDEXED, vec![0xFF00_00FF, 0xFFFF_FFFF]);
        indexed.palette = vec![0xFF00_00FF, 0xFFFF_FFFF];
        let back = decode(&encode(&[&indexed], true)).unwrap();
        assert_eq!(back.format, image::FORMAT_8BPP_INDEXED);
        assert_eq!(back.pixels, indexed.pixels);
        assert_eq!(&back.palette[..2], &indexed.palette[..]);
    }

    #[test]
    fn big_endian_files_and_predictors_read() {
        // MM, one 2x1 RGB strip with the horizontal predictor, uncompressed.
        let mut f = b"MM\0\x2A\0\0\0\x08".to_vec();
        let entries: [(u16, u16, u32, u32); 8] = [(256, 3, 1, 2 << 16), (257, 3, 1, 1 << 16), (258, 3, 1, 8 << 16), (262, 3, 1, 2 << 16), (273, 4, 1, 8 + 2 + 8 * 12 + 4), (277, 3, 1, 3 << 16), (279, 4, 1, 6), (317, 3, 1, 2 << 16)];
        f.extend_from_slice(&(entries.len() as u16).to_be_bytes());
        for (tag, kind, count, value) in entries {
            f.extend_from_slice(&tag.to_be_bytes());
            f.extend_from_slice(&kind.to_be_bytes());
            f.extend_from_slice(&count.to_be_bytes());
            f.extend_from_slice(&value.to_be_bytes());
        }
        f.extend_from_slice(&0u32.to_be_bytes());
        f.extend_from_slice(&[10, 20, 30, 5, 5, 5]);
        let b = decode(&f).unwrap();
        assert_eq!(b.pixels, [0xFF0A_141E, 0xFF0F_1923]);
    }

    #[test]
    fn ifds_write_their_long_values_after_them() {
        let entries = [Entry::new(270, ASCII, 6, b"hello\0".to_vec()), Entry::shorts(274, &[6])];
        let mut file = b"II*\0\x08\0\0\0".to_vec();
        file.extend(ifd_bytes(&entries, 8, 0));
        assert_eq!(file.len(), 8 + ifd_size(&entries));
        let (r, first) = Reader::header(&file).unwrap();
        let (back, next) = r.ifd(first).unwrap();
        assert_eq!(next, 0);
        assert_eq!(back, entries.to_vec());
        assert_eq!(find(&back, 274).unwrap().uint(0), Some(6));
    }
}
