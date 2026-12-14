//! GIF: animated pictures read frame by frame as GDI+ shows them (each
//! frame composed over the ones before by their disposal, transparent
//! where nothing was drawn, 8 bits a pixel with the global palette), with
//! the frame delays and loop count as properties; and written, one frame
//! or many (each with its own palette when it has 256 colours or fewer,
//! else the halftone one GDI+ uses).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::image::{self, Bitmap, Property};

/// FrameDimensionTime.
pub const FRAME_TIME: [u8; 16] = image::guid(0x6AED_BD6D, 0x3FB5, 0x418A, [0x83, 0xA6, 0x7F, 0x45, 0x22, 0x9D, 0xC8, 0x72]);

/// Property tags GDI+ gives GIF images.
pub const TAG_FRAME_DELAY: u32 = 0x5100;
pub const TAG_LOOP_COUNT: u32 = 0x5101;
pub const TAG_GLOBAL_PALETTE: u32 = 0x5102;
pub const TAG_INDEX_BACKGROUND: u32 = 0x5103;
pub const TAG_INDEX_TRANSPARENT: u32 = 0x5104;

/// The most pixels an animation's frames have in all: 16 Mi (64 MiB).
const FRAME_PIXELS_LARGEST: usize = 16 << 20;

pub fn is_gif(data: &[u8]) -> bool {
    data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a")
}

/// GIF's LZW: codes least significant bit first, from `min + 1` bits.
pub fn lzw_decode(data: &[u8], min: u32, want: usize) -> Vec<u8> {
    let min = min.clamp(2, 11);
    let clear = 1u16 << min;
    let mut out = Vec::with_capacity(want);
    let mut table: Vec<(u16, u8)> = Vec::with_capacity(4096);
    let reset = |table: &mut Vec<(u16, u8)>| {
        table.clear();
        for b in 0..clear {
            table.push((0xFFFF, b as u8));
        }
        table.push((0xFFFF, 0));
        table.push((0xFFFF, 0));
    };
    reset(&mut table);
    let mut width = min + 1;
    let (mut acc, mut nbits, mut pos) = (0u32, 0u32, 0usize);
    let mut prev: Option<u16> = None;
    let mut scratch = Vec::new();
    let expand = |table: &Vec<(u16, u8)>, code: u16, buf: &mut Vec<u8>| {
        let start = buf.len();
        let mut c = code;
        while c != 0xFFFF && buf.len() - start < 4096 {
            let (p, b) = table[c as usize];
            buf.push(b);
            c = p;
        }
        buf[start..].reverse();
    };
    while out.len() < want {
        while nbits < width {
            let Some(&b) = data.get(pos) else { return finish(out, want) };
            acc |= (b as u32) << nbits;
            nbits += 8;
            pos += 1;
        }
        let code = (acc & ((1 << width) - 1)) as u16;
        acc >>= width;
        nbits -= width;
        if code == clear {
            reset(&mut table);
            width = min + 1;
            prev = None;
            continue;
        }
        if code == clear + 1 {
            break;
        }
        scratch.clear();
        if (code as usize) < table.len() {
            expand(&table, code, &mut scratch);
            if let Some(p) = prev {
                if table.len() < 4096 {
                    table.push((p, scratch[0]));
                }
            }
        } else if let (Some(p), true) = (prev, code as usize == table.len()) {
            expand(&table, p, &mut scratch);
            let first = scratch[0];
            scratch.push(first);
            if table.len() < 4096 {
                table.push((p, first));
            }
        } else {
            break;
        }
        out.extend_from_slice(&scratch);
        prev = Some(code);
        if table.len() == 1 << width && width < 12 {
            width += 1;
        }
    }
    finish(out, want)
}

fn finish(mut out: Vec<u8>, want: usize) -> Vec<u8> {
    out.resize(want, 0);
    out
}

pub fn lzw_encode(indices: &[u8], min: u32) -> Vec<u8> {
    let clear = 1u32 << min;
    let mut out = Vec::new();
    let (mut acc, mut nbits) = (0u64, 0u32);
    let mut put = |code: u32, width: u32, out: &mut Vec<u8>| {
        acc |= (code as u64) << nbits;
        nbits += width;
        while nbits >= 8 {
            out.push(acc as u8);
            acc >>= 8;
            nbits -= 8;
        }
    };
    let mut dict: std::collections::HashMap<(u16, u8), u16> = Default::default();
    let mut width = min + 1;
    let mut next = clear + 2;
    put(clear, width, &mut out);
    let mut prefix: Option<u16> = None;
    for &b in indices {
        prefix = match prefix {
            None => Some(b as u16),
            Some(p) => match dict.get(&(p, b)) {
                Some(&c) => Some(c),
                None => {
                    put(p as u32, width, &mut out);
                    dict.insert((p, b), next as u16);
                    next += 1;
                    // The reader widens when its table, a code behind,
                    // reaches the next power of two.
                    if next > 1 << width && width < 12 {
                        width += 1;
                    }
                    if next >= 4096 {
                        put(clear, width, &mut out);
                        dict.clear();
                        next = clear + 2;
                        width = min + 1;
                    }
                    Some(b as u16)
                }
            },
        };
    }
    if let Some(p) = prefix {
        put(p as u32, width, &mut out);
        next += 1;
        if next > 1 << width && width < 12 {
            width += 1;
        }
    }
    put(clear + 1, width, &mut out);
    if nbits > 0 {
        out.push(acc as u8);
    }
    out
}

fn sub_blocks(data: &[u8], mut at: usize) -> (Vec<u8>, usize) {
    let mut out = Vec::new();
    while let Some(&n) = data.get(at) {
        at += 1;
        if n == 0 {
            break;
        }
        let end = (at + n as usize).min(data.len());
        out.extend_from_slice(&data[at..end]);
        at = end;
    }
    (out, at)
}

fn read_palette(data: &[u8], at: usize, n: usize) -> Vec<u32> {
    (0..n).map(|i| data.get(at + 3 * i..at + 3 * i + 3).map_or(0xFF00_0000, |c| 0xFF00_0000 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32)).collect()
}

/// Every frame of a GIF file, the first with them all as its frames.
pub fn decode(data: &[u8]) -> Option<Bitmap> {
    if !is_gif(data) || data.len() < 13 {
        return None;
    }
    let (sw, sh) = (u16::from_le_bytes([data[6], data[7]]) as u32, u16::from_le_bytes([data[8], data[9]]) as u32);
    // (The file's numbers: a screen or a frame larger than a bitmap may
    // be is not decoded, #352.)
    if sw == 0 || sh == 0 || !super::image::fits(sw, sh) {
        return None;
    }
    let flags = data[10];
    let background = data[11];
    let mut at = 13;
    let global = if flags & 0x80 != 0 {
        let n = 2usize << (flags & 7);
        let p = read_palette(data, at, n);
        at += 3 * n;
        p
    } else {
        Vec::new()
    };
    let mut screen = vec![0u32; (sw * sh) as usize];
    let mut frames: Vec<Vec<u32>> = Vec::new();
    let mut delays: Vec<u32> = Vec::new();
    let mut loops: Option<u16> = None;
    let (mut transparent, mut delay, mut disposal) = (None::<u8>, 0u32, 0u8);
    let mut first_transparent = None;
    let mut first_local = None;
    while let Some(&kind) = data.get(at) {
        at += 1;
        match kind {
            0x21 => {
                let label = *data.get(at)?;
                let (body, next) = sub_blocks(data, at + 1);
                if label == 0xF9 && body.len() >= 4 {
                    disposal = body[0] >> 2 & 7;
                    delay = u16::from_le_bytes([body[1], body[2]]) as u32;
                    transparent = (body[0] & 1 != 0).then_some(body[3]);
                } else if label == 0xFF && body.starts_with(b"NETSCAPE2.0") && body.len() >= 14 {
                    loops = Some(u16::from_le_bytes([body[12], body[13]]));
                }
                at = next;
            }
            0x2C => {
                let d = data.get(at..at + 9)?;
                let (x, y) = (u16::from_le_bytes([d[0], d[1]]) as u32, u16::from_le_bytes([d[2], d[3]]) as u32);
                let (w, h) = (u16::from_le_bytes([d[4], d[5]]) as u32, u16::from_le_bytes([d[6], d[7]]) as u32);
                let lflags = d[8];
                at += 9;
                let local = if lflags & 0x80 != 0 {
                    let n = 2usize << (lflags & 7);
                    let p = read_palette(data, at, n);
                    at += 3 * n;
                    Some(p)
                } else {
                    None
                };
                let min = *data.get(at)? as u32;
                let (packed, next) = sub_blocks(data, at + 1);
                at = next;
                if !super::image::fits(w, h) {
                    return None;
                }
                // Every frame is kept whole: no more of them than
                // FRAME_PIXELS_LARGEST pixels in all (a few thousand
                // frames of a large screen were gigabytes, #352). The rest
                // are not shown.
                if (frames.len() + 1).saturating_mul(screen.len()) > FRAME_PIXELS_LARGEST {
                    break;
                }
                let indices = lzw_decode(&packed, min, (w * h) as usize);
                let palette = local.as_ref().unwrap_or(&global);
                if frames.is_empty() {
                    first_transparent = transparent;
                    first_local = local.clone();
                }
                let before = screen.clone();
                // Interlaced rows come in four passes.
                let rows: Vec<u32> = if lflags & 0x40 != 0 {
                    [(0, 8), (4, 8), (2, 4), (1, 2)].iter().flat_map(|&(s, step)| (s..h).step_by(step)).collect()
                } else {
                    (0..h).collect()
                };
                for (i, &row) in rows.iter().enumerate() {
                    for col in 0..w {
                        let index = indices[i * w as usize + col as usize];
                        if Some(index) == transparent {
                            continue;
                        }
                        let (sx, sy) = (x + col, y + row);
                        if sx < sw && sy < sh {
                            screen[(sy * sw + sx) as usize] = palette.get(index as usize).copied().unwrap_or(0xFF00_0000);
                        }
                    }
                }
                frames.push(screen.clone());
                delays.push(delay);
                match disposal {
                    2 => {
                        for row in y..(y + h).min(sh) {
                            for col in x..(x + w).min(sw) {
                                screen[(row * sw + col) as usize] = 0;
                            }
                        }
                    }
                    3 => screen = before,
                    _ => {}
                }
                transparent = None;
                delay = 0;
                disposal = 0;
            }
            _ => break,
        }
    }
    if frames.is_empty() {
        return None;
    }
    let mut palette = if global.is_empty() { first_local.unwrap_or_default() } else { global.clone() };
    if let Some(t) = first_transparent {
        if let Some(p) = palette.get_mut(t as usize) {
            *p &= 0xFF_FFFF;
        }
    }
    let mut properties = vec![
        Property { id: TAG_FRAME_DELAY, kind: super::tiff::LONG, value: delays.iter().flat_map(|d| d.to_le_bytes()).collect() },
        Property { id: TAG_LOOP_COUNT, kind: super::tiff::SHORT, value: loops.unwrap_or(1).to_le_bytes().to_vec() },
    ];
    if !global.is_empty() {
        properties.push(Property { id: TAG_GLOBAL_PALETTE, kind: super::tiff::BYTE, value: global.iter().flat_map(|c| [(c >> 16) as u8, (c >> 8) as u8, *c as u8]).collect() });
        properties.push(Property { id: TAG_INDEX_BACKGROUND, kind: super::tiff::BYTE, value: vec![background] });
    }
    if let Some(t) = first_transparent {
        properties.push(Property { id: TAG_INDEX_TRANSPARENT, kind: super::tiff::BYTE, value: vec![t] });
    }
    let make = |pixels: Vec<u32>| {
        let mut b = Bitmap::new(sw, sh, image::FORMAT_32BPP_ARGB, pixels);
        b.format = image::FORMAT_8BPP_INDEXED;
        b.palette = palette.clone();
        b.raw_format = image::RAW_GIF;
        b.frame_dim = FRAME_TIME;
        b.properties = properties.clone();
        b
    };
    let all: Vec<Bitmap> = frames.into_iter().map(make).collect();
    let mut first = all[0].clone();
    if all.len() > 1 {
        first.frames = all;
    }
    Some(first)
}

/// The halftone palette GDI+ dithers true-colour pictures to: the 216
/// web-safe colours, then greys.
pub fn halftone() -> Vec<u32> {
    let mut p: Vec<u32> = Vec::with_capacity(256);
    for r in 0..6 {
        for g in 0..6 {
            for b in 0..6 {
                p.push(0xFF00_0000 | (r * 51) << 16 | (g * 51) << 8 | b * 51);
            }
        }
    }
    while p.len() < 256 {
        let v = ((p.len() - 216) * 255 / 39) as u32;
        p.push(0xFF00_0000 | v << 16 | v << 8 | v);
    }
    p
}

/// A frame's colours: its palette (the bitmap's own when indexed, its
/// colours when 256 or fewer, a slot kept for transparency, else the
/// halftone one), the transparent index, bits per index and the indices.
fn quantize(bitmap: &Bitmap) -> (Vec<u32>, Option<usize>, usize, Vec<u8>) {
    let transparent_any = bitmap.pixels.iter().any(|p| p >> 24 < 128);
    let mut palette: Vec<u32> = if bitmap.format & 0x0001_0000 != 0 && !bitmap.palette.is_empty() {
        bitmap.palette.iter().take(256).copied().collect()
    } else {
        let mut colours: Vec<u32> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for &p in &bitmap.pixels {
            if p >> 24 >= 128 && seen.insert(p | 0xFF00_0000) {
                colours.push(p | 0xFF00_0000);
                if colours.len() > 256 {
                    break;
                }
            }
        }
        if colours.len() + usize::from(transparent_any) <= 256 {
            colours
        } else {
            halftone()
        }
    };
    let mut transparent = palette.iter().position(|c| c >> 24 == 0);
    if transparent_any && transparent.is_none() {
        if palette.len() < 256 {
            palette.push(0);
        } else {
            palette[255] = 0;
        }
        transparent = Some(palette.len() - 1);
    }
    let bits = (1..=8).find(|b| 1usize << b >= palette.len()).unwrap_or(8);
    let mut lookup: std::collections::HashMap<u32, u8> = Default::default();
    let opaque: Vec<u32> = palette.iter().map(|c| if c >> 24 == 0 { 0x7FFF_FFFF } else { *c }).collect();
    let indices: Vec<u8> = bitmap
        .pixels
        .iter()
        .map(|&p| {
            if p >> 24 < 128 {
                if let Some(t) = transparent {
                    return t as u8;
                }
            }
            *lookup.entry(p | 0xFF00_0000).or_insert_with(|| image::nearest_index(&opaque, p | 0xFF00_0000))
        })
        .collect();
    (palette, transparent, bits, indices)
}

fn colour_table(out: &mut Vec<u8>, palette: &[u32], bits: usize) {
    for i in 0..1usize << bits {
        let c = palette.get(i).copied().unwrap_or(0);
        out.extend_from_slice(&[(c >> 16) as u8, (c >> 8) as u8, c as u8]);
    }
}

/// A frame's delay in hundredths of a second: its FrameDelay property
/// (one value per frame of the file it came from).
fn delay_of(bitmap: &Bitmap) -> u16 {
    let Some(p) = bitmap.properties.iter().find(|p| p.id == TAG_FRAME_DELAY) else { return 0 };
    let at = if p.value.len() >= 4 * (bitmap.active + 1) { 4 * bitmap.active } else { 0 };
    p.value.get(at..at + 4).map_or(0, |v| u32::from_le_bytes([v[0], v[1], v[2], v[3]]).min(0xFFFF) as u16)
}

/// A GIF file of the bitmap (one frame).
pub fn encode(bitmap: &Bitmap) -> Vec<u8> {
    encode_frames(&[bitmap])
}

/// A GIF file of frames: the first frame's size and palette are the
/// file's (its logical screen and global colour table), later frames
/// carry colour tables of their own. More than one frame makes an
/// animation: each frame's delay from its FrameDelay property, and a
/// loop count (NETSCAPE2.0) from the first frame's LoopCount property.
/// The trailer is the last byte: a file of more frames is a file of
/// fewer without it, then the new frames.
pub fn encode_frames(frames: &[&Bitmap]) -> Vec<u8> {
    let mut out = b"GIF89a".to_vec();
    let Some(first) = frames.first() else {
        out.push(0x3B);
        return out;
    };
    let animated = frames.len() > 1;
    out.extend_from_slice(&(first.width as u16).to_le_bytes());
    out.extend_from_slice(&(first.height as u16).to_le_bytes());
    for (i, frame) in frames.iter().enumerate() {
        let (palette, transparent, bits, indices) = quantize(frame);
        if i == 0 {
            out.extend_from_slice(&[0xF0 | (bits as u8 - 1), 0, 0]);
            colour_table(&mut out, &palette, bits);
            let loops = frame.properties.iter().find(|p| p.id == TAG_LOOP_COUNT).and_then(|p| p.value.get(0..2)).map(|v| u16::from_le_bytes([v[0], v[1]]));
            if let Some(loops) = loops.filter(|_| animated) {
                out.extend_from_slice(&[0x21, 0xFF, 11]);
                out.extend_from_slice(b"NETSCAPE2.0");
                out.extend_from_slice(&[3, 1]);
                out.extend_from_slice(&loops.to_le_bytes());
                out.push(0);
            }
        }
        let delay = if animated { delay_of(frame) } else { 0 };
        if transparent.is_some() || delay > 0 {
            out.extend_from_slice(&[0x21, 0xF9, 4, u8::from(transparent.is_some())]);
            out.extend_from_slice(&delay.to_le_bytes());
            out.extend_from_slice(&[transparent.unwrap_or(0) as u8, 0]);
        }
        out.push(0x2C);
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.extend_from_slice(&(frame.width as u16).to_le_bytes());
        out.extend_from_slice(&(frame.height as u16).to_le_bytes());
        if i == 0 {
            out.push(0);
        } else {
            out.push(0x80 | (bits as u8 - 1));
            colour_table(&mut out, &palette, bits);
        }
        let min = bits.max(2) as u32;
        out.push(min as u8);
        for chunk in lzw_encode(&indices, min).chunks(255) {
            out.push(chunk.len() as u8);
            out.extend_from_slice(chunk);
        }
        out.push(0);
    }
    out.push(0x3B);
    out
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;

    /// A GIF of a `sw` by `sh` screen and `frames` frames of `w` by `h`
    /// at (0, 0), each one LZW block of a clear code and the end.
    fn gif(sw: u16, sh: u16, w: u16, h: u16, frames: usize) -> Vec<u8> {
        let mut data = b"GIF89a".to_vec();
        data.extend_from_slice(&sw.to_le_bytes());
        data.extend_from_slice(&sh.to_le_bytes());
        data.extend_from_slice(&[0, 0, 0]);
        for _ in 0..frames {
            data.extend_from_slice(&[0x2C, 0, 0, 0, 0]);
            data.extend_from_slice(&w.to_le_bytes());
            data.extend_from_slice(&h.to_le_bytes());
            data.extend_from_slice(&[0, 2, 1, 0x44, 0]);
        }
        data.push(0x3B);
        data
    }

    #[test]
    fn a_gif_whose_numbers_are_gigabytes_is_not_decoded() {
        // #352: the header's sizes are the file's. A 65535 by 65535 screen
        // is 16 GiB of pixels; so is a frame that size in a small one.
        assert!(decode(&gif(4, 4, 4, 4, 1)).is_some());
        assert!(decode(&gif(0xFFFF, 0xFFFF, 1, 1, 1)).is_none());
        assert!(decode(&gif(4, 4, 0xFFFF, 0xFFFF, 1)).is_none());
        // Thousands of frames of a large screen: kept up to a bitmap's
        // pixels in all, not one copy of the screen each.
        let many = decode(&gif(1024, 1024, 1, 1, 32)).expect("decoded");
        assert_eq!(many.frames.len(), 16);
    }

    #[test]
    fn lzw_round_trips_through_every_width() {
        let data: Vec<u8> = (0..20000u32).map(|i| ((i * 31 + i / 97) % 256) as u8).collect();
        assert_eq!(lzw_decode(&lzw_encode(&data, 8), 8, data.len()), data);
        let small: Vec<u8> = (0..3000u32).map(|i| (i % 3 + i / 1000) as u8 & 3).collect();
        assert_eq!(lzw_decode(&lzw_encode(&small, 2), 2, small.len()), small);
    }

    #[test]
    fn a_frame_round_trips_with_transparency() {
        let b = Bitmap::new(3, 2, image::FORMAT_32BPP_ARGB, vec![0xFFFF_0000, 0xFF00_FF00, 0, 0xFF00_00FF, 0xFFFF_FFFF, 0xFFFF_0000]);
        let gif = encode(&b);
        let back = decode(&gif).expect("our GIF reads");
        assert_eq!((back.width, back.height), (3, 2));
        assert_eq!(back.format, image::FORMAT_8BPP_INDEXED);
        assert_eq!(back.raw_format, image::RAW_GIF);
        assert_eq!(back.frame_dim, FRAME_TIME);
        assert_eq!(back.pixels[0], 0xFFFF_0000);
        assert_eq!(back.pixels[2] >> 24, 0, "transparent");
        assert_eq!(&back.pixels[3..], &b.pixels[3..]);
        // Many colours: the halftone palette, nearest colour.
        let many = Bitmap::new(300, 1, image::FORMAT_24BPP_RGB, (0..300).map(|i| 0xFF00_0000 | i * 0x10101 / 2).collect());
        let back = decode(&encode(&many)).unwrap();
        assert!(back.palette.iter().all(|c| halftone().contains(c)));
    }

    #[test]
    fn frames_are_written_with_their_delays_and_loop_count() {
        let mut red = Bitmap::new(2, 2, image::FORMAT_24BPP_RGB, vec![0xFFFF_0000; 4]);
        red.properties = vec![
            Property { id: TAG_FRAME_DELAY, kind: super::super::tiff::LONG, value: 30u32.to_le_bytes().to_vec() },
            Property { id: TAG_LOOP_COUNT, kind: super::super::tiff::SHORT, value: vec![0, 0] },
        ];
        // A frame of another file: its own delay among that file's.
        let mut blue = Bitmap::new(2, 2, image::FORMAT_32BPP_ARGB, vec![0xFF00_00FF, 0, 0xFF00_00FF, 0xFF00_00FF]);
        blue.properties = vec![Property { id: TAG_FRAME_DELAY, kind: super::super::tiff::LONG, value: [10u32, 70].iter().flat_map(|d| d.to_le_bytes()).collect() }];
        blue.active = 1;
        let one = encode_frames(&[&red]);
        let two = encode_frames(&[&red, &blue]);
        assert_eq!(one, encode(&red));
        let back = decode(&two).expect("our animation reads");
        assert_eq!(back.frames.len(), 2);
        assert_eq!(back.pixels, [0xFFFF_0000; 4]);
        assert_eq!(back.frames[1].pixels, [0xFF00_00FF, 0xFFFF_0000, 0xFF00_00FF, 0xFF00_00FF], "transparent: the frame before shows");
        let delay = back.properties.iter().find(|p| p.id == TAG_FRAME_DELAY).unwrap();
        assert_eq!(delay.value, [30, 0, 0, 0, 70, 0, 0, 0]);
        let loops = back.properties.iter().find(|p| p.id == TAG_LOOP_COUNT).unwrap();
        assert_eq!(loops.value, [0, 0]);
        // One more frame: the file so far without its trailer, then it.
        let three = encode_frames(&[&red, &blue, &red]);
        assert_eq!(&three[..two.len() - 1], &two[..two.len() - 1]);
        // One frame alone is not an animation.
        assert!(!one.windows(11).any(|w| w == b"NETSCAPE2.0"));
    }

    #[test]
    fn frames_compose_by_their_disposal() {
        // Two frames on a 2x2 screen: a red frame, then a 1x1 blue one at
        // (1, 1) with index 0 transparent, a delay of 25 and loop count 0.
        let mut gif = b"GIF89a\x02\x00\x02\x00\x80\x00\x00".to_vec();
        gif.extend_from_slice(&[255, 0, 0, 0, 0, 255]);
        gif.extend_from_slice(&[0x21, 0xFF, 11]);
        gif.extend_from_slice(b"NETSCAPE2.0");
        gif.extend_from_slice(&[3, 1, 0, 0, 0]);
        gif.extend_from_slice(&[0x2C, 0, 0, 0, 0, 2, 0, 2, 0, 0, 2]);
        let data = lzw_encode(&[0, 0, 0, 0], 2);
        gif.push(data.len() as u8);
        gif.extend_from_slice(&data);
        gif.push(0);
        gif.extend_from_slice(&[0x21, 0xF9, 4, 0x01, 25, 0, 0, 0]);
        gif.extend_from_slice(&[0x2C, 1, 0, 1, 0, 1, 0, 1, 0, 0, 2]);
        let data = lzw_encode(&[1], 2);
        gif.push(data.len() as u8);
        gif.extend_from_slice(&data);
        gif.push(0);
        gif.push(0x3B);
        let b = decode(&gif).unwrap();
        assert_eq!(b.frames.len(), 2);
        assert_eq!(b.pixels, [0xFFFF_0000; 4]);
        assert_eq!(b.frames[1].pixels, [0xFFFF_0000, 0xFFFF_0000, 0xFFFF_0000, 0xFF00_00FF]);
        let delay = b.properties.iter().find(|p| p.id == TAG_FRAME_DELAY).unwrap();
        assert_eq!(delay.value, [0, 0, 0, 0, 25, 0, 0, 0]);
        let loops = b.properties.iter().find(|p| p.id == TAG_LOOP_COUNT).unwrap();
        assert_eq!(loops.value, [0, 0]);
    }
}
