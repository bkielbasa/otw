//! GIF files' pieces (sub-blocks, palettes, the LZW codes) and their first
//! frame as a picture: what an OLE picture loaded from a GIF shows
//! (OleLoadPicture, #625). GDI+ reads the whole animation from the same
//! pieces (`gdiplus::gif`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::gfx::Surface;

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

/// A GIF block's sub-blocks from `at`: their bytes, and where the
/// next block starts.
pub fn sub_blocks(data: &[u8], mut at: usize) -> (Vec<u8>, usize) {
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

/// `n` colours of a palette at `at`, as 0xFFRRGGBB.
pub fn read_palette(data: &[u8], at: usize, n: usize) -> Vec<u32> {
    (0..n).map(|i| data.get(at + 3 * i..at + 3 * i + 3).map_or(0xFF00_0000, |c| 0xFF00_0000 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32)).collect()
}


/// The first frame of a GIF file over its logical screen: a 24-bit
/// surface, and which pixels are transparent (those the frame does not
/// cover, and its transparent colour's). None if it is not a GIF.
pub fn first_frame(data: &[u8]) -> Option<(Surface, Vec<bool>)> {
    if !is_gif(data) || data.len() < 13 {
        return None;
    }
    let (sw, sh) = (i32::from(u16::from_le_bytes([data[6], data[7]])), i32::from(u16::from_le_bytes([data[8], data[9]])));
    let flags = data[10];
    let mut at = 13;
    let global = if flags & 0x80 != 0 {
        let n = 2usize << (flags & 7);
        at += 3 * n;
        read_palette(data, 13, n)
    } else {
        Vec::new()
    };
    let mut surface = Surface::try_new(sw, sh, 24)?;
    let mut transparent_pixels = vec![true; surface.pixels.len()];
    let mut transparent = None;
    while let Some(&kind) = data.get(at) {
        at += 1;
        match kind {
            // An extension: a graphic control one says which colour is
            // transparent.
            0x21 => {
                let label = *data.get(at)?;
                let (body, next) = sub_blocks(data, at + 1);
                if label == 0xF9 && body.len() >= 4 {
                    transparent = (body[0] & 1 != 0).then_some(body[3]);
                }
                at = next;
            }
            0x2C => {
                let d = data.get(at..at + 9)?;
                let (x, y) = (i32::from(u16::from_le_bytes([d[0], d[1]])), i32::from(u16::from_le_bytes([d[2], d[3]])));
                let (w, h) = (i32::from(u16::from_le_bytes([d[4], d[5]])), i32::from(u16::from_le_bytes([d[6], d[7]])));
                let local_flags = d[8];
                at += 9;
                let local = if local_flags & 0x80 != 0 {
                    let n = 2usize << (local_flags & 7);
                    let palette = read_palette(data, at, n);
                    at += 3 * n;
                    Some(palette)
                } else {
                    None
                };
                let min = u32::from(*data.get(at)?);
                let (packed, _) = sub_blocks(data, at + 1);
                if i64::from(w) * i64::from(h) > 64 << 20 {
                    return None;
                }
                let indices = lzw_decode(&packed, min, (w * h) as usize);
                let palette = local.as_ref().unwrap_or(&global);
                // Interlaced rows come in four passes.
                let rows: Vec<i32> = if local_flags & 0x40 != 0 {
                    [(0, 8), (4, 8), (2, 4), (1, 2)].iter().flat_map(|&(s, step)| (s..h).step_by(step)).collect()
                } else {
                    (0..h).collect()
                };
                for (i, &row) in rows.iter().enumerate() {
                    for col in 0..w {
                        let index = indices[i * w as usize + col as usize];
                        let (sx, sy) = (x + col, y + row);
                        if Some(index) == transparent || sx >= sw || sy >= sh {
                            continue;
                        }
                        let at = (sy * sw + sx) as usize;
                        surface.pixels[at] = palette.get(usize::from(index)).copied().unwrap_or(0) & 0xFF_FFFF;
                        transparent_pixels[at] = false;
                    }
                }
                return Some((surface, transparent_pixels));
            }
            _ => break,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Wine's olepicture tests' 2 x 2 GIF: palette black, #3962FC,
    /// #FF1AE5, white; pixels 2, 0 / 3, 1.
    const GIF4: [u8; 42] = [
        0x47, 0x49, 0x46, 0x38, 0x37, 0x61, 0x02, 0x00, 0x02, 0x00, 0xa1, 0x00, 0x00, 0x00, 0x00, 0x00, 0x39, 0x62, 0xfc, 0xff, 0x1a, 0xe5, 0xff, 0xff, 0xff, 0x2c, 0x00, 0x00, 0x00, 0x00, 0x02,
        0x00, 0x02, 0x00, 0x00, 0x02, 0x03, 0x14, 0x16, 0x05, 0x00, 0x3b,
    ];

    #[test]
    fn the_first_frame_of_a_gif_is_its_picture() {
        let (surface, transparent) = first_frame(&GIF4).unwrap();
        assert_eq!((surface.width, surface.height, surface.bits_per_pixel), (2, 2, 24));
        assert!(transparent.iter().all(|&t| !t));
        assert_eq!(surface.pixels, [0xFF1AE5, 0, 0xFFFFFF, 0x3962FC]);
        assert!(first_frame(b"BM not a gif").is_none());
        assert!(first_frame(&GIF4[..20]).is_none(), "no image in it");
    }
}
