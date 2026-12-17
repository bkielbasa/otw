//! PNG images, as Windows Vista and later keep large and alpha icons in
//! icon resources (an `RT_ICON` that is a PNG file rather than a DIB).
//! Non-interlaced images of every colour type and bit depth up to 8.
//! [`encode`] writes one: 8-bit RGB, each row with the filter that suits
//! it (as libpng picks), for the shell's screenshots.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// Whether `data` is a PNG file.
pub fn is_png(data: &[u8]) -> bool {
    data.starts_with(SIGNATURE)
}

/// A decoded image: width, height and RGBA pixels, top row first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[u8; 4]>,
}

fn be32(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

/// Decode a PNG file (None if it is not one this reads).
pub fn decode(data: &[u8]) -> Option<Rgba> {
    if !is_png(data) {
        return None;
    }
    let mut at = SIGNATURE.len();
    let (mut width, mut height, mut depth, mut colour, mut interlace) = (0, 0, 0, 0, 0);
    let mut palette: Vec<[u8; 3]> = Vec::new();
    let mut alphas: Vec<u8> = Vec::new();
    let mut idat = Vec::new();
    while at + 8 <= data.len() {
        let length = be32(data, at)? as usize;
        let kind = data.get(at + 4..at + 8)?;
        let body = data.get(at + 8..at + 8 + length)?;
        match kind {
            b"IHDR" => {
                width = be32(body, 0)?;
                height = be32(body, 4)?;
                depth = *body.get(8)?;
                colour = *body.get(9)?;
                interlace = *body.get(12)?;
            }
            b"PLTE" => palette = body.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect(),
            b"tRNS" => alphas = body.to_vec(),
            b"IDAT" => idat.extend_from_slice(body),
            b"IEND" => break,
            _ => {}
        }
        at += 12 + length;
    }
    if width == 0 || height == 0 || width > 4096 || height > 4096 || interlace != 0 || depth > 8 {
        return None;
    }
    let channels = match colour {
        0 | 3 => 1,
        2 => 3,
        4 => 2,
        6 => 4,
        _ => return None,
    };
    // zlib: a 2-byte header, the deflate stream, a checksum.
    let bits = channels * depth as usize;
    let stride = (width as usize * bits).div_ceil(8);
    // No more than the rows take (a deflate bomb unpacked whole, #352).
    let raw = crate::archive::inflate::inflate_at_most(idat.get(2..)?, (stride + 1) * height as usize).ok()?;
    let step = bits.div_ceil(8).max(1);
    let mut rows: Vec<Vec<u8>> = Vec::with_capacity(height as usize);
    let mut previous = vec![0u8; stride];
    for y in 0..height as usize {
        let line = raw.get(y * (stride + 1)..(y + 1) * (stride + 1))?;
        let filter = line[0];
        let mut row = line[1..].to_vec();
        for x in 0..stride {
            let a = if x >= step { row[x - step] } else { 0 };
            let b = previous[x];
            let c = if x >= step { previous[x - step] } else { 0 };
            row[x] = row[x].wrapping_add(match filter {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((a as u16 + b as u16) / 2) as u8,
                4 => {
                    let p = a as i16 + b as i16 - c as i16;
                    let (pa, pb, pc) = ((p - a as i16).abs(), (p - b as i16).abs(), (p - c as i16).abs());
                    if pa <= pb && pa <= pc { a } else if pb <= pc { b } else { c }
                }
                _ => return None,
            });
        }
        previous.clone_from(&row);
        rows.push(row);
    }
    // A sample of `depth` bits, scaled to 8.
    let sample = |row: &[u8], index: usize| -> u8 {
        match depth {
            8 => row[index],
            _ => {
                let bit = index * depth as usize;
                let value = (row[bit / 8] >> (8 - depth as usize - bit % 8)) & ((1u16 << depth) - 1) as u8;
                value
            }
        }
    };
    let scale = |value: u8| -> u8 { if depth >= 8 { value } else { (value as u32 * 255 / ((1u32 << depth) - 1)) as u8 } };
    let mut pixels = Vec::with_capacity((width * height) as usize);
    for row in &rows {
        for x in 0..width as usize {
            let s = |i: usize| sample(row, x * channels + i);
            pixels.push(match colour {
                0 => {
                    let raw = s(0);
                    let grey = scale(raw);
                    let clear = alphas.len() >= 2 && u16::from_be_bytes([alphas[0], alphas[1]]) == raw as u16;
                    [grey, grey, grey, if clear { 0 } else { 255 }]
                }
                2 => {
                    let (r, g, b) = (s(0), s(1), s(2));
                    let clear = alphas.len() >= 6
                        && [r, g, b].iter().enumerate().all(|(i, &v)| u16::from_be_bytes([alphas[2 * i], alphas[2 * i + 1]]) == v as u16);
                    [r, g, b, if clear { 0 } else { 255 }]
                }
                3 => {
                    let index = s(0) as usize;
                    let [r, g, b] = palette.get(index).copied().unwrap_or([0, 0, 0]);
                    [r, g, b, alphas.get(index).copied().unwrap_or(255)]
                }
                4 => [s(0), s(0), s(0), s(1)],
                _ => [s(0), s(1), s(2), s(3)],
            });
        }
    }
    Some(Rgba { width, height, pixels })
}

/// Adler-32, zlib's checksum.
fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in data.chunks(5552) {
        for &byte in chunk {
            a += byte as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    b << 16 | a
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], body: &[u8]) {
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(body);
    let crc = crate::archive::crc32::crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// A PNG file of `width` x `height` 0x00RRGGBB pixels (top row first),
/// 8-bit RGB. Each row is filtered with None, Sub, Up or Paeth, whichever
/// leaves the smallest sum of bytes taken as signed (libpng's choice),
/// and the whole compressed at `level` (zlib's 1 to 9).
pub fn encode(width: u32, height: u32, pixels: &[u32], level: u32) -> Vec<u8> {
    let stride = width as usize * 3;
    let mut raw = Vec::with_capacity((stride + 1) * height as usize);
    let mut previous = vec![0u8; stride];
    let mut row = vec![0u8; stride];
    let mut trial = vec![0u8; stride];
    let mut best = vec![0u8; stride];
    for y in 0..height as usize {
        for (x, &p) in pixels[y * width as usize..(y + 1) * width as usize].iter().enumerate() {
            row[x * 3..x * 3 + 3].copy_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
        }
        let mut best_filter = 0u8;
        let mut best_cost = u64::MAX;
        for filter in [0u8, 1, 2, 4] {
            for x in 0..stride {
                let a = if x >= 3 { row[x - 3] } else { 0 };
                let b = previous[x];
                let c = if x >= 3 { previous[x - 3] } else { 0 };
                let predicted = match filter {
                    0 => 0,
                    1 => a,
                    2 => b,
                    _ => {
                        let p = a as i16 + b as i16 - c as i16;
                        let (pa, pb, pc) = ((p - a as i16).abs(), (p - b as i16).abs(), (p - c as i16).abs());
                        if pa <= pb && pa <= pc { a } else if pb <= pc { b } else { c }
                    }
                };
                trial[x] = row[x].wrapping_sub(predicted);
            }
            let cost: u64 = trial.iter().map(|&v| (v as i8).unsigned_abs() as u64).sum();
            if cost < best_cost {
                best_cost = cost;
                best_filter = filter;
                best.copy_from_slice(&trial);
            }
        }
        raw.push(best_filter);
        raw.extend_from_slice(&best);
        core::mem::swap(&mut previous, &mut row);
    }
    let mut zlib = vec![0x78, 0x9C];
    zlib.extend(crate::archive::deflate::deflate(&raw, level));
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());
    let mut out = SIGNATURE.to_vec();
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &zlib);
    chunk(&mut out, b"IEND", &[]);
    out
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// A PNG file of `width` x `height` with these IHDR colour settings
    /// and raw (filter byte + samples) rows, stored uncompressed.
    fn file(width: u32, height: u32, depth: u8, colour: u8, raw: &[u8], extra: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut out = SIGNATURE.to_vec();
        let mut chunk = |kind: &[u8; 4], body: &[u8]| {
            out.extend((body.len() as u32).to_be_bytes());
            out.extend(kind);
            out.extend(body);
            out.extend([0; 4]); // CRC: not checked
        };
        let mut ihdr = Vec::new();
        ihdr.extend(width.to_be_bytes());
        ihdr.extend(height.to_be_bytes());
        ihdr.extend([depth, colour, 0, 0, 0]);
        chunk(b"IHDR", &ihdr);
        for (kind, body) in extra {
            chunk(kind, body);
        }
        // zlib header, one final stored block, checksum.
        let mut z = vec![0x78, 0x01, 0x01];
        z.extend((raw.len() as u16).to_le_bytes());
        z.extend((!(raw.len() as u16)).to_le_bytes());
        z.extend(raw);
        z.extend([0; 4]);
        chunk(b"IDAT", &z);
        chunk(b"IEND", &[]);
        out
    }

    #[test]
    fn a_deflate_bomb_unpacks_no_more_than_the_rows() {
        // #352: 1x1 grey whose IDAT unpacks to 16 MiB: two bytes are
        // unpacked, not the rest.
        let mut f = file(1, 1, 8, 0, &[0, 77], &[]);
        let idat = f.windows(4).position(|w| w == b"IDAT").unwrap();
        f.truncate(idat - 4);
        let mut z = vec![0x78, 0x01];
        let mut rows = vec![0u8; 16 << 20];
        rows[1] = 77;
        z.extend(crate::archive::deflate::deflate(&rows, 6));
        f.extend((z.len() as u32).to_be_bytes());
        f.extend(b"IDAT");
        f.extend(&z);
        f.extend([0; 4]);
        f.extend([0, 0, 0, 0]);
        f.extend(b"IEND");
        f.extend([0; 4]);
        let image = decode(&f).unwrap();
        assert_eq!(image.pixels, vec![[77, 77, 77, 255]]);
    }

    #[test]
    fn rgba_rows_with_filters() {
        // 2x2 RGBA: row 0 unfiltered, row 1 "Up" (the same pixels again).
        let raw = [0, 255, 0, 0, 255, 0, 0, 255, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0];
        let image = decode(&file(2, 2, 8, 6, &raw, &[])).unwrap();
        assert_eq!((image.width, image.height), (2, 2));
        assert_eq!(image.pixels, vec![[255, 0, 0, 255], [0, 0, 255, 0], [255, 0, 0, 255], [0, 0, 255, 0]]);
    }

    #[test]
    fn sub_and_paeth_filters() {
        // 2x1 RGB with "Sub": the second pixel is the first plus (1,1,1).
        let image = decode(&file(2, 1, 8, 2, &[1, 10, 20, 30, 1, 1, 1], &[])).unwrap();
        assert_eq!(image.pixels, vec![[10, 20, 30, 255], [11, 21, 31, 255]]);
        // 1x2 grey with "Paeth" on the second row: it predicts from above.
        let image = decode(&file(1, 2, 8, 0, &[0, 100, 4, 5], &[])).unwrap();
        assert_eq!(image.pixels, vec![[100, 100, 100, 255], [105, 105, 105, 255]]);
    }

    #[test]
    fn palettes_with_transparency() {
        // 4x1, 2 bits per pixel: indices 0, 1, 2, 1; index 0 is clear.
        let image = decode(&file(4, 1, 2, 3, &[0, 0b00_01_10_01], &[(b"PLTE", &[0, 0, 0, 255, 255, 255, 9, 8, 7]), (b"tRNS", &[0])])).unwrap();
        assert_eq!(image.pixels, vec![[0, 0, 0, 0], [255, 255, 255, 255], [9, 8, 7, 255], [255, 255, 255, 255]]);
    }

    #[test]
    fn not_a_png() {
        assert!(decode(b"BM....").is_none());
        assert!(!is_png(&[0x28, 0, 0, 0]));
    }

    #[test]
    fn what_encode_writes_decodes_to_the_same_pixels() {
        // A gradient, flat runs and noise: every filter gets picked.
        let (w, h) = (37u32, 23u32);
        let mut seed = 12345u32;
        let pixels: Vec<u32> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                match y % 3 {
                    0 => x * 7 << 16 | y * 11 << 8 | (x + y),
                    1 => 0x00C0_FFEE,
                    _ => seed >> 8 & 0xFF_FFFF,
                }
            })
            .collect();
        for level in [1, 6] {
            let file = encode(w, h, &pixels, level);
            assert!(is_png(&file));
            let back = decode(&file).expect("decodes");
            assert_eq!((back.width, back.height), (w, h));
            let rgb: Vec<u32> = back.pixels.iter().map(|p| (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32).collect();
            assert_eq!(rgb, pixels, "level {level}");
            assert!(back.pixels.iter().all(|p| p[3] == 255), "opaque");
        }
        // The chunks' CRCs are right (other readers check them).
        let file = encode(2, 1, &[0xFF0000, 0x00FF00], 6);
        let ihdr = &file[8..8 + 4 + 4 + 13 + 4];
        let crc = u32::from_be_bytes(ihdr[21..25].try_into().unwrap());
        assert_eq!(crc, crate::archive::crc32::crc32(&ihdr[4..21]));
    }

    #[test]
    fn a_flat_screen_compresses_to_little() {
        let pixels = vec![0x0020_3040u32; 1024 * 768];
        let file = encode(1024, 768, &pixels, 6);
        assert!(file.len() < 20_000, "{} bytes", file.len());
    }
}
