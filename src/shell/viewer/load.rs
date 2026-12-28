//! Reading a picture for the viewer (#2442): what kind a file is and how
//! large its picture, from its first bytes, before anything is decoded;
//! what cannot be shown and why, in words; an icon file's largest image;
//! and a picture turned a quarter.
//!
//! The shell decodes on its own thread (as all of its windows do their
//! work), so a picture is bounded before it is read: a file past
//! [`MAX_FILE`] is not read at all, and a picture past [`MAX_PIXELS`]
//! is not decoded (40 megapixels are 160 MB of pixels). Either is said in
//! the window, as is a file that is damaged.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::gfx::Surface;

/// The most pixels a picture shown has.
pub const MAX_PIXELS: u64 = 40_000_000;
/// The largest file read.
pub const MAX_FILE: u64 = 256 * 1024 * 1024;

/// What a file is, by its bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Png,
    Bmp,
    Jpeg,
    Gif,
    Ico,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Bmp => "BMP",
            Self::Jpeg => "JPEG",
            Self::Gif => "GIF",
            Self::Ico => "ICO",
        }
    }
}

/// Why a file is not shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// The file could not be read from the disk.
    Unreadable,
    /// It is none of the kinds the viewer reads.
    NotPicture,
    /// It is of this kind, but could not be decoded.
    Broken(Kind),
    /// Its picture is larger than [`MAX_PIXELS`].
    TooLarge { width: u32, height: u32 },
    /// The file is larger than [`MAX_FILE`] (its size in bytes).
    FileTooLarge(u64),
}

impl Problem {
    /// What the window says.
    pub fn words(&self) -> String {
        match self {
            Self::Unreadable => "This file cannot be shown: it could not be read.".into(),
            Self::NotPicture => "This file cannot be shown: it is not a PNG, JPEG, BMP, GIF or ICO picture.".into(),
            Self::Broken(kind) => format!("This {} picture cannot be shown: the file is damaged, or of a kind this viewer does not read.", kind.name()),
            Self::TooLarge { width, height } => {
                let megapixels = (*width as u64 * *height as u64).div_ceil(1_000_000);
                format!("This picture is too large to show: {width} \u{d7} {height} pixels ({megapixels} megapixels). The viewer shows up to {} megapixels.", MAX_PIXELS / 1_000_000)
            }
            Self::FileTooLarge(bytes) => format!("This file is too large to show ({}). The viewer reads files up to {}.", crate::shell::recycle::size_text(*bytes), crate::shell::recycle::size_text(MAX_FILE)),
        }
    }
}

fn u16_le(data: &[u8], at: usize) -> Option<u32> {
    data.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as u32)
}

fn u32_le(data: &[u8], at: usize) -> Option<u32> {
    data.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn u16_be(data: &[u8], at: usize) -> Option<u32> {
    data.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]]) as u32)
}

fn u32_be(data: &[u8], at: usize) -> Option<u32> {
    data.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// A JPEG's size: its frame header's (SOF0 to SOF15, which are not the
/// Huffman tables, the JPEG extension or the arithmetic conditioning).
fn jpeg_size(data: &[u8]) -> Option<(u32, u32)> {
    let mut at = 2;
    loop {
        // (Fill bytes before a marker.)
        while *data.get(at)? == 0xFF && *data.get(at + 1)? == 0xFF {
            at += 1;
        }
        if *data.get(at)? != 0xFF {
            return None;
        }
        let marker = *data.get(at + 1)?;
        match marker {
            // Without a length: restarts, the start, TEM.
            0xD0..=0xD8 | 0x01 => at += 2,
            // The end, or the scan before any frame.
            0xD9 | 0xDA => return None,
            0xC0..=0xCF if !matches!(marker, 0xC4 | 0xC8 | 0xCC) => return Some((u16_be(data, at + 7)?, u16_be(data, at + 5)?)),
            _ => at += 2 + u16_be(data, at + 2)?.max(2) as usize,
        }
    }
}

/// What kind of picture `data` is and its size in pixels as its header
/// says (an icon's: of its largest image), without decoding it. None: not
/// a picture the viewer reads (or too short to say).
pub fn probe(data: &[u8]) -> Option<(Kind, u32, u32)> {
    if crate::win32::png::is_png(data) {
        return Some((Kind::Png, u32_be(data, 16)?, u32_be(data, 20)?));
    }
    if data.starts_with(b"BM") && data.len() > 14 {
        // BITMAPCOREHEADER: 16-bit sizes; else 32-bit, the height
        // negative for a top-down bitmap.
        let (w, h) = if u32_le(data, 14)? == 12 { (u16_le(data, 18)?, u16_le(data, 20)?) } else { (u32_le(data, 18)?, (u32_le(data, 22)? as i32).unsigned_abs()) };
        return Some((Kind::Bmp, w, h));
    }
    if crate::win32::jpeg::is_jpeg(data) {
        let (w, h) = jpeg_size(data).unwrap_or((0, 0));
        return Some((Kind::Jpeg, w, h));
    }
    if crate::win32::gif::is_gif(data) {
        return Some((Kind::Gif, u16_le(data, 6)?, u16_le(data, 8)?));
    }
    // ICONDIR: reserved 0, type 1, a count.
    if data.len() >= 22 && data[..4] == [0, 0, 1, 0] && u16_le(data, 4)? > 0 {
        let side = |n: u8| if n == 0 { 256 } else { n as u32 };
        let largest = (0..u16_le(data, 4)? as usize).filter_map(|i| data.get(6 + i * 16..8 + i * 16)).map(|e| (side(e[0]), side(e[1]))).max_by_key(|(w, h)| w * h)?;
        return Some((Kind::Ico, largest.0, largest.1));
    }
    None
}

/// An icon file's largest image (of those as large, the one with the
/// most colours), what is transparent over white.
fn icon(data: &[u8]) -> Option<Surface> {
    let groups = crate::win32::icon::file_icon_groups(data)?;
    let best = groups.first()?.images.iter().max_by_key(|i| (i.width * i.height, i.bits))?;
    let image = crate::win32::icon::decode_dib(&best.data)?;
    let mut out = Surface::new(image.width, image.height, 32);
    for (to, pixel) in out.pixels.iter_mut().zip(&image.pixels) {
        *to = pixel.unwrap_or(0xFFFFFF);
    }
    Some(out)
}

/// The picture of a file's bytes, or why it is not shown.
pub fn load(data: &[u8]) -> Result<Surface, Problem> {
    let (kind, width, height) = probe(data).ok_or(Problem::NotPicture)?;
    if width as u64 * height as u64 > MAX_PIXELS {
        return Err(Problem::TooLarge { width, height });
    }
    let picture = if kind == Kind::Ico { icon(data) } else { super::decode(data) };
    picture.filter(|p| p.width > 0 && p.height > 0).ok_or(Problem::Broken(kind))
}

/// `picture` turned a quarter: to the right (clockwise), or to the left.
pub fn rotated(picture: &Surface, clockwise: bool) -> Surface {
    let (w, h) = (picture.width, picture.height);
    let mut out = Surface::new(h, w, picture.bits_per_pixel);
    for y in 0..h {
        for x in 0..w {
            let (tx, ty) = if clockwise { (h - 1 - y, x) } else { (y, w - 1 - x) };
            out.pixels[(ty * h + tx) as usize] = picture.pixels[(y * w + x) as usize];
        }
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
    use crate::shell::capture;

    fn picture(w: i32, h: i32) -> Surface {
        let mut s = Surface::new(w, h, 32);
        for (i, p) in s.pixels.iter_mut().enumerate() {
            *p = 0x010203 * (i as u32 + 1);
        }
        s
    }

    /// A PNG's first bytes that say `w` x `h` (nothing after its header).
    fn png_header(w: u32, h: u32) -> Vec<u8> {
        let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R'];
        out.extend_from_slice(&w.to_be_bytes());
        out.extend_from_slice(&h.to_be_bytes());
        out.extend_from_slice(&[8, 2, 0, 0, 0, 0, 0, 0, 0]);
        out
    }

    /// An .ico file of 32-bit images, each `side` wide and of one colour.
    fn ico(images: &[(u8, u32)]) -> Vec<u8> {
        let mut out = vec![0, 0, 1, 0, images.len() as u8, 0];
        let mut bodies = Vec::new();
        let mut offset = 6 + 16 * images.len();
        for &(side, colour) in images {
            let n = side as usize;
            let mut dib = Vec::new();
            dib.extend_from_slice(&40u32.to_le_bytes());
            dib.extend_from_slice(&(n as u32).to_le_bytes());
            dib.extend_from_slice(&(2 * n as u32).to_le_bytes());
            dib.extend_from_slice(&[1, 0, 32, 0]);
            dib.extend_from_slice(&[0; 24]);
            for i in 0..n * n {
                // The bottom row's first pixel is transparent.
                let alpha = if i == 0 { 0 } else { 0xFF };
                dib.extend_from_slice(&[colour as u8, (colour >> 8) as u8, (colour >> 16) as u8, alpha]);
            }
            dib.extend(std::iter::repeat_n(0u8, n * n.div_ceil(32) * 4));
            out.extend_from_slice(&[side, side, 0, 0, 1, 0, 32, 0]);
            out.extend_from_slice(&(dib.len() as u32).to_le_bytes());
            out.extend_from_slice(&(offset as u32).to_le_bytes());
            offset += dib.len();
            bodies.push(dib);
        }
        for body in bodies {
            out.extend(body);
        }
        out
    }

    const GIF: &[u8] = &[
        b'G', b'I', b'F', b'8', b'9', b'a', 2, 0, 1, 0, 0x80, 0, 0, // screen 2 x 1, a 2-colour table
        0xFF, 0x00, 0x00, 0x00, 0x00, 0xFF, // red, blue
        0x2C, 0, 0, 0, 0, 2, 0, 1, 0, 0, // the image
        2, 2, 0x44, 0x0A, 0, // LZW: clear, 0, 1, end
        0x3B,
    ];

    #[test]
    fn a_files_kind_and_size_are_read_from_its_header() {
        let p = picture(5, 3);
        assert_eq!(probe(&capture::png_file(&p)), Some((Kind::Png, 5, 3)));
        assert_eq!(probe(&capture::bmp_file(&p)), Some((Kind::Bmp, 5, 3)));
        assert_eq!(probe(GIF), Some((Kind::Gif, 2, 1)));
        assert_eq!(probe(&ico(&[(16, 0), (48, 0), (32, 0)])), Some((Kind::Ico, 48, 48)), "its largest image");
        // A top-down bitmap (a negative height), and an OS/2 header.
        let mut bmp = capture::bmp_file(&p);
        bmp[22..26].copy_from_slice(&(-3i32).to_le_bytes());
        assert_eq!(probe(&bmp), Some((Kind::Bmp, 5, 3)));
        let mut core = b"BM".to_vec();
        core.extend_from_slice(&[0; 12]);
        core.extend_from_slice(&12u32.to_le_bytes());
        core.extend_from_slice(&[7, 0, 9, 0, 1, 0, 24, 0]);
        assert_eq!(probe(&core), Some((Kind::Bmp, 7, 9)));
        // A JPEG: APP0, a table, then the frame (SOF2, progressive) with
        // its height before its width; fill bytes before a marker.
        let jpeg: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 1, 2, 0xFF, 0xFF, 0xC4, 0, 3, 9, 0xFF, 0xC2, 0, 11, 8, 0x01, 0x2C, 0x02, 0x58, 1, 1, 0x11, 0];
        assert_eq!(probe(jpeg), Some((Kind::Jpeg, 600, 300)));
        // One cut before its frame: a JPEG still, its size unknown.
        assert_eq!(probe(&jpeg[..10]), Some((Kind::Jpeg, 0, 0)));
        for other in [&b"not a picture at all, just text"[..], b"", b"BM", b"MZ\x90\0\x03\0\0\0", &[0, 0, 2, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]] {
            assert_eq!(probe(other), None, "{other:?}");
        }
    }

    #[test]
    fn each_kind_loads_and_an_icon_shows_its_largest_image_over_white() {
        let p = picture(5, 3);
        assert_eq!(load(&capture::png_file(&p)).unwrap().pixels, p.pixels);
        let bmp = load(&capture::bmp_file(&p)).unwrap();
        assert_eq!((bmp.width, bmp.height, bmp.pixels[0]), (5, 3, p.pixels[0]));
        assert_eq!(load(GIF).unwrap().pixels, vec![0xFF0000, 0x0000FF]);
        let icon = load(&ico(&[(2, 0x112233), (4, 0x445566)])).unwrap();
        assert_eq!((icon.width, icon.height), (4, 4));
        // (Its rows are bottom-up: the transparent pixel is the last row's first.)
        assert_eq!((icon.pixels[0], icon.pixels[12], icon.pixels[13]), (0x445566, 0xFFFFFF, 0x445566));
    }

    #[test]
    fn a_picture_too_large_is_refused_by_its_header_and_a_damaged_one_says_so() {
        // 8000 x 8000: refused before a byte of it is decoded (there is
        // none here to decode).
        let huge = load(&png_header(8000, 8000)).unwrap_err();
        assert_eq!(huge, Problem::TooLarge { width: 8000, height: 8000 });
        assert_eq!(huge.words(), "This picture is too large to show: 8000 \u{d7} 8000 pixels (64 megapixels). The viewer shows up to 40 megapixels.");
        // Sizes whose product would wrap 32 bits.
        assert_eq!(load(&png_header(u32::MAX, u32::MAX)).unwrap_err(), Problem::TooLarge { width: u32::MAX, height: u32::MAX });
        // Within the bound: read, and found damaged (its data is missing).
        assert_eq!(load(&png_header(60, 40)).unwrap_err(), Problem::Broken(Kind::Png));
        assert_eq!(Problem::Broken(Kind::Png).words(), "This PNG picture cannot be shown: the file is damaged, or of a kind this viewer does not read.");
        // A PNG cut short, a JPEG with no frame, an icon whose image is not there.
        let png = capture::png_file(&picture(40, 30));
        assert_eq!(load(&png[..png.len() / 2]).unwrap_err(), Problem::Broken(Kind::Png));
        assert_eq!(load(&[0xFF, 0xD8, 0xFF, 0xD9]).unwrap_err(), Problem::Broken(Kind::Jpeg));
        let mut icon = ico(&[(4, 0)]);
        icon.truncate(30);
        assert_eq!(load(&icon).unwrap_err(), Problem::Broken(Kind::Ico));
        assert_eq!(load(b"just some text").unwrap_err(), Problem::NotPicture);
        assert_eq!(Problem::NotPicture.words(), "This file cannot be shown: it is not a PNG, JPEG, BMP, GIF or ICO picture.");
        assert_eq!(Problem::FileTooLarge(300 * 1024 * 1024).words(), "This file is too large to show (300 MB). The viewer reads files up to 256 MB.");
    }

    #[test]
    fn a_quarter_turn_moves_each_pixel_and_four_bring_it_back() {
        // 3 x 2:  1 2 3      right:  4 1     left:  3 6
        //         4 5 6              5 2            2 5
        //                            6 3            1 4
        let mut p = Surface::new(3, 2, 32);
        p.pixels = vec![1, 2, 3, 4, 5, 6];
        let right = rotated(&p, true);
        assert_eq!((right.width, right.height), (2, 3));
        assert_eq!(right.pixels, vec![4, 1, 5, 2, 6, 3]);
        let left = rotated(&p, false);
        assert_eq!(left.pixels, vec![3, 6, 2, 5, 1, 4]);
        assert_eq!(rotated(&right, false).pixels, p.pixels, "left undoes right");
        let mut round = p.clone();
        for _ in 0..4 {
            round = rotated(&round, true);
        }
        assert_eq!((round.width, round.height, &round.pixels), (3, 2, &p.pixels));
    }
}
