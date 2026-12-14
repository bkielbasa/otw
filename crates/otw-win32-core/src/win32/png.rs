//! PNG images, as Windows Vista and later keep large and alpha icons in
//! icon resources (an `RT_ICON` that is a PNG file rather than a DIB).
//! Non-interlaced images of every colour type and bit depth up to 8.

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
}
