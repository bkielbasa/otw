//! Image lists in a stream: `ImageList_Write`/`ImageList_Read` and
//! comctl32 6's `ImageList_WriteEx`/`ImageList_ReadEx` (#458).
//!
//! The stream is an `ILHEAD` (28 bytes, packed to 2) and the list's
//! bitmaps as BMP files, the colour images and then, when the list has
//! `ILC_MASK`, the 1-bit mask:
//!
//! ```text
//! ILHEAD      'IL', version, cCurImage, cMaxImage, cGrow, cx, cy,
//!             bkcolor, flags, overlays[4]
//! BITMAPFILEHEADER  BITMAPINFOHEADER  [palette]  bits    (the images)
//! BITMAPFILEHEADER  BITMAPINFOHEADER  palette    bits    (ILC_MASK only)
//! ```
//!
//! Two layouts, by the version (what Windows writes, as Wine's tests of
//! the real comctl32 pin it):
//!
//! - 0x0101, comctl32 5 and `ILP_DOWNLEVEL`: the images four to a row,
//!   the bitmap `cx * 4` wide and `ceil(cMaxImage / 4) * cy` high.
//! - 0x0600 (0x0620 on later Windows), comctl32 6's `ILP_NORMAL`: one
//!   image to a row, `cx` wide and `cMaxImage * cy` high. Its `cGrow`
//!   is the grow rounded up to 4, as XP's and Vista's comctl32 6 write
//!   it (Windows 7's writes the requested one plus 2, rounded up to 4).
//!
//! The bitmaps are bottom-up DIBs at the list's depth (`flags & 0xFE`).
//! Windows' `bfSize` is the header's size, not the file's (`bfOffBits`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{
    commctrl::{ImageList, ListImage},
    icon::IconImage,
    ApiContext, GuestMemory,
};

/// `ILP_NORMAL`: comctl32 6's own format.
pub const ILP_NORMAL: u32 = 0;
/// `ILP_DOWNLEVEL`: the format comctl32 5 reads.
pub const ILP_DOWNLEVEL: u32 = 1;

/// The version comctl32 5 and `ILP_DOWNLEVEL` write.
pub const VERSION_DOWNLEVEL: u16 = 0x0101;
/// The version comctl32 6 writes for `ILP_NORMAL`.
pub const VERSION_NORMAL: u16 = 0x0600;

/// "IL".
const MAGIC: u16 = 0x4C49;
/// `ILC_MASK`.
pub const ILC_MASK: u32 = 1;
/// The size of `ILHEAD`.
pub const HEADER_SIZE: usize = 28;
const FILE_HEADER: usize = 14;
const INFO_HEADER: usize = 40;
/// Images to a row in the downlevel layout.
const TILES: u32 = 4;
/// The most pixels a stream's bitmap may have (the image list budget's).
const MOST_PIXELS: u64 = 16 << 20;

/// An `ILHEAD`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub version: u16,
    pub count: u16,
    pub max: u16,
    pub grow: u16,
    pub cx: u16,
    pub cy: u16,
    pub background: u32,
    pub flags: u16,
    pub overlays: [i16; 4],
}

impl Header {
    pub fn to_bytes(&self) -> [u8; HEADER_SIZE] {
        let mut out = [0u8; HEADER_SIZE];
        let words = [MAGIC, self.version, self.count, self.max, self.grow, self.cx, self.cy];
        for (i, word) in words.iter().enumerate() {
            out[i * 2..i * 2 + 2].copy_from_slice(&word.to_le_bytes());
        }
        out[14..18].copy_from_slice(&self.background.to_le_bytes());
        out[18..20].copy_from_slice(&self.flags.to_le_bytes());
        for (i, overlay) in self.overlays.iter().enumerate() {
            out[20 + i * 2..22 + i * 2].copy_from_slice(&overlay.to_le_bytes());
        }
        out
    }

    /// The header, if it is an image list's of a version known.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < HEADER_SIZE {
            return None;
        }
        let word = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
        if word(0) != MAGIC {
            return None;
        }
        let header = Header {
            version: word(2),
            count: word(4),
            max: word(6),
            grow: word(8),
            cx: word(10),
            cy: word(12),
            background: u32::from_le_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]),
            flags: word(18),
            overlays: [0, 1, 2, 3].map(|i| word(20 + i * 2) as i16),
        };
        (header.version == VERSION_DOWNLEVEL || header.is_v6()).then_some(header)
    }

    /// comctl32 6's layout: one image to a row.
    pub fn is_v6(&self) -> bool {
        self.version & 0xFF00 == 0x0600
    }

    /// The bitmaps' size in pixels.
    pub fn bitmap_size(&self) -> (u32, u32) {
        let (cx, cy, max) = (u32::from(self.cx), u32::from(self.cy), u32::from(self.max));
        if self.is_v6() {
            (cx, max * cy)
        } else {
            (cx * TILES, max.div_ceil(TILES) * cy)
        }
    }

    /// Where image `index` is in the bitmaps (from the top).
    fn cell(&self, index: u32) -> (u32, u32) {
        let (cx, cy) = (u32::from(self.cx), u32::from(self.cy));
        if self.is_v6() {
            (0, index * cy)
        } else {
            (index % TILES * cx, index / TILES * cy)
        }
    }
}

/// The bits a pixel of a list with `flags` has in its stream.
pub fn depth(flags: u32) -> u16 {
    match flags & 0xFE {
        // ILC_COLOR: the default, 4 bits as Windows writes it.
        0 => 4,
        bits @ (4 | 8 | 16 | 24 | 32) => bits as u16,
        // ILC_COLORDDB: the screen's.
        _ => 32,
    }
}

/// The bytes of a DIB row.
fn stride(width: u32, bits: u16) -> usize {
    (width as usize * bits as usize).div_ceil(32) * 4
}

/// The standard 16 colours (0xRRGGBB), for 4-bit lists.
const VGA: [u32; 16] = [
    0x000000, 0x800000, 0x008000, 0x808000, 0x000080, 0x800080, 0x008080, 0xC0C0C0, 0x808080, 0xFF0000, 0x00FF00, 0xFFFF00, 0x0000FF, 0xFF00FF, 0x00FFFF, 0xFFFFFF,
];

/// The 256 colours of an 8-bit image list before a program sets any
/// (measured on Windows Server 2022 and 2025, comctl32 versions 5 and 6:
/// `scripts/windows-oracle/il2564.c`, run 53270603038).
const HALFTONE_256: [u32; 256] = [
    0x000000, 0x800000, 0x008000, 0x808000, 0x000080, 0x800080, 0x008080, 0xC0C0C0,
    0xC0DCC0, 0xA6CAF0, 0x000033, 0x330000, 0x330033, 0x003333, 0x161616, 0x1C1C1C,
    0x222222, 0x292929, 0x555555, 0x4D4D4D, 0x424242, 0x393939, 0xFF7C80, 0xFF5050,
    0xD60093, 0xCCECFF, 0xEFD6C6, 0xE7E7D6, 0xADA990, 0x33FF00, 0x660000, 0x990000,
    0xCC0000, 0x003300, 0x333300, 0x663300, 0x993300, 0xCC3300, 0xFF3300, 0x006600,
    0x336600, 0x666600, 0x996600, 0xCC6600, 0xFF6600, 0x009900, 0x339900, 0x669900,
    0x999900, 0xCC9900, 0xFF9900, 0x00CC00, 0x33CC00, 0x66CC00, 0x99CC00, 0xCCCC00,
    0xFFCC00, 0x66FF00, 0x99FF00, 0xCCFF00, 0x00FF33, 0x3300FF, 0x660033, 0x990033,
    0xCC0033, 0xFF0033, 0x0033FF, 0x333333, 0x663333, 0x993333, 0xCC3333, 0xFF3333,
    0x006633, 0x336633, 0x666633, 0x996633, 0xCC6633, 0xFF6633, 0x009933, 0x339933,
    0x669933, 0x999933, 0xCC9933, 0xFF9933, 0x00CC33, 0x33CC33, 0x66CC33, 0x99CC33,
    0xCCCC33, 0xFFCC33, 0x33FF33, 0x66FF33, 0x99FF33, 0xCCFF33, 0xFFFF33, 0x000066,
    0x330066, 0x660066, 0x990066, 0xCC0066, 0xFF0066, 0x003366, 0x333366, 0x663366,
    0x993366, 0xCC3366, 0xFF3366, 0x006666, 0x336666, 0x666666, 0x996666, 0xCC6666,
    0x009966, 0x339966, 0x669966, 0x999966, 0xCC9966, 0xFF9966, 0x00CC66, 0x33CC66,
    0x99CC66, 0xCCCC66, 0xFFCC66, 0x00FF66, 0x33FF66, 0x99FF66, 0xCCFF66, 0xFF00CC,
    0xCC00FF, 0x009999, 0x993399, 0x990099, 0xCC0099, 0x000099, 0x333399, 0x660099,
    0xCC3399, 0xFF0099, 0x006699, 0x336699, 0x663399, 0x996699, 0xCC6699, 0xFF3399,
    0x339999, 0x669999, 0x999999, 0xCC9999, 0xFF9999, 0x00CC99, 0x33CC99, 0x66CC66,
    0x99CC99, 0xCCCC99, 0xFFCC99, 0x00FF99, 0x33FF99, 0x66CC99, 0x99FF99, 0xCCFF99,
    0xFFFF99, 0x0000CC, 0x330099, 0x6600CC, 0x9900CC, 0xCC00CC, 0x003399, 0x3333CC,
    0x6633CC, 0x9933CC, 0xCC33CC, 0xFF33CC, 0x0066CC, 0x3366CC, 0x666699, 0x9966CC,
    0xCC66CC, 0xFF6699, 0x0099CC, 0x3399CC, 0x6699CC, 0x9999CC, 0xCC99CC, 0xFF99CC,
    0x00CCCC, 0x33CCCC, 0x66CCCC, 0x99CCCC, 0xCCCCCC, 0xFFCCCC, 0x00FFCC, 0x33FFCC,
    0x66FF99, 0x99FFCC, 0xCCFFCC, 0xFFFFCC, 0x3300CC, 0x6600FF, 0x9900FF, 0x0033CC,
    0x3333FF, 0x6633FF, 0x9933FF, 0xCC33FF, 0xFF33FF, 0x0066FF, 0x3366FF, 0x6666CC,
    0x9966FF, 0xCC66FF, 0xFF66CC, 0x0099FF, 0x3399FF, 0x6699FF, 0x9999FF, 0xCC99FF,
    0xFF99FF, 0x00CCFF, 0x33CCFF, 0x66CCFF, 0x99CCFF, 0xCCCCFF, 0xFFCCFF, 0x33FFFF,
    0x66FFCC, 0x99FFFF, 0xCCFFFF, 0xFF6666, 0x66FF66, 0xFFFF66, 0x6666FF, 0xFF66FF,
    0x66FFFF, 0xA50021, 0x5F5F5F, 0x777777, 0x868686, 0x969696, 0xCBCBCB, 0xB2B2B2,
    0xD7D7D7, 0xDDDDDD, 0xE3E3E3, 0xEAEAEA, 0xF1F1F1, 0xF8F8F8, 0xFFFBF0, 0xA0A0A4,
    0x808080, 0xFF0000, 0x00FF00, 0xFFFF00, 0x0000FF, 0xFF00FF, 0x00FFFF, 0xFFFFFF,
];

/// A palette of `size` colours for `colours`: theirs when they fit, else
/// the default 16- or 256-colour table.
fn palette(colours: &[u32], size: usize) -> Vec<u32> {
    let mut used: Vec<u32> = Vec::new();
    for &colour in colours {
        if !used.contains(&colour) {
            used.push(colour);
            if used.len() > size {
                break;
            }
        }
    }
    if used.len() <= size {
        used.resize(size, 0);
        return used;
    }
    default_table(size)
}

/// The colours of a list with a table of `size` before a program sets any.
pub fn default_table(size: usize) -> Vec<u32> {
    if size == 16 { VGA.to_vec() } else { HALFTONE_256.to_vec() }
}

/// The nearest palette entry to `colour` (`0xRRGGBB`), breaking ties toward
/// the lowest index (`cc2263.c` "more" and `il2564.c`).
pub fn nearest(palette: &[u32], colour: u32) -> usize {
    let channel = |c: u32, shift: u32| (c >> shift & 0xFF) as i32;
    let distance = |p: u32| {
        2 * (channel(p, 16) - channel(colour, 16)).pow(2)
            + 3 * (channel(p, 8) - channel(colour, 8)).pow(2)
            + 2 * (channel(p, 0) - channel(colour, 0)).pow(2)
    };
    (0..palette.len()).min_by_key(|&i| distance(palette[i])).unwrap_or(0)
}

/// A BMP file of `width` by `height` pixels at `bits` per pixel, bottom-up,
/// as Windows writes an image list's: `pixel(x, y)` is `(0xRRGGBB, alpha,
/// palette_index)` from the top.
fn bitmap(width: u32, height: u32, bits: u16, own_table: Option<&[u32]>, pixel: &dyn Fn(u32, u32) -> (u32, u8, Option<u8>)) -> Vec<u8> {
    let row = stride(width, bits);
    let table = match bits {
        1 => vec![0x000000, 0xFFFFFF],
        4 | 8 => match own_table.filter(|t| t.len() == 1usize << bits) {
            Some(t) => t.to_vec(),
            None => {
                let colours: Vec<u32> = (0..height).flat_map(|y| (0..width).map(move |x| pixel(x, y).0)).collect();
                palette(&colours, 1 << bits)
            }
        },
        _ => Vec::new(),
    };
    let offset = FILE_HEADER + INFO_HEADER + table.len() * 4;
    let mut out = Vec::with_capacity(offset + row * height as usize);
    out.extend_from_slice(b"BM");
    // bfSize is the headers' size, as Windows writes it.
    out.extend_from_slice(&(offset as u32).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&(offset as u32).to_le_bytes());
    out.extend_from_slice(&(INFO_HEADER as u32).to_le_bytes());
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&bits.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&((row * height as usize) as u32).to_le_bytes());
    out.extend_from_slice(&[0; 16]);
    for colour in &table {
        out.extend_from_slice(&[*colour as u8, (colour >> 8) as u8, (colour >> 16) as u8, 0]);
    }
    for y in (0..height).rev() {
        let mut line = vec![0u8; row];
        for x in 0..width {
            let (colour, alpha, idx) = pixel(x, y);
            let (r, g, b) = ((colour >> 16) as u8, (colour >> 8) as u8, colour as u8);
            let x = x as usize;
            match bits {
                1 | 4 | 8 => {
                    let index = if bits == 1 {
                        usize::from(colour & 0xFF_FFFF != 0)
                    } else {
                        idx.map_or_else(|| nearest(&table, colour), usize::from) & ((1 << bits) - 1)
                    };
                    let per = 8 / bits as usize;
                    let shift = (per - 1 - x % per) * bits as usize;
                    line[x / per] |= (index as u8) << shift;
                }
                16 => {
                    let value = u16::from(r >> 3) << 10 | u16::from(g >> 3) << 5 | u16::from(b >> 3);
                    line[x * 2..x * 2 + 2].copy_from_slice(&value.to_le_bytes());
                }
                24 => line[x * 3..x * 3 + 3].copy_from_slice(&[b, g, r]),
                _ => line[x * 4..x * 4 + 4].copy_from_slice(&[b, g, r, alpha]),
            }
        }
        out.extend_from_slice(&line);
    }
    out
}

/// `list` as `ImageList_WriteEx` writes it: `version` is
/// [`VERSION_DOWNLEVEL`] or [`VERSION_NORMAL`]. None if it does not fit
/// the header's 16-bit fields.
pub fn encode(list: &ImageList, version: u16) -> Option<Vec<u8>> {
    let count = u16::try_from(list.images.len()).ok()?;
    let max = u16::try_from((list.max as usize).max(list.images.len() + 1)).ok()?;
    let v6 = version & 0xFF00 == 0x0600;
    let header = Header {
        version,
        count,
        max,
        grow: u16::try_from(list.grow).ok()?,
        cx: u16::try_from(list.width).ok()?,
        cy: u16::try_from(list.height).ok()?,
        background: list.background,
        flags: list.flags as u16,
        overlays: list.overlays,
    };
    let (width, height) = header.bitmap_size();
    // Which image, and where in it, a pixel of the bitmaps is: its colour
    // and alpha as the images' bitmap has them, its palette index, and
    // whether the mask is 1.
    let at = |x: u32, y: u32| -> Option<(u32, u8, Option<u8>, bool)> {
        let (cx, cy) = (u32::from(header.cx).max(1), u32::from(header.cy).max(1));
        let index = if v6 { y / cy } else { y / cy * TILES + x / cx };
        let image = list.images.get(index as usize)?;
        let (left, top) = header.cell(index);
        let i = ((y - top) * u32::from(header.cx) + (x - left)) as usize;
        if i >= image.pixels.len() {
            return None;
        }
        let pal = image.indices.as_ref().and_then(|indices| indices.get(i).copied());
        Some(match &image.alpha {
            // Kept by its alpha: premultiplied, whatever the mask (il2105.c).
            Some(alpha) => {
                let p = alpha.pixels.get(i).copied().unwrap_or(0);
                (p & 0xFF_FFFF, (p >> 24) as u8, pal, image.hidden(i))
            }
            None => image.pixels[i].map_or((0, 0, Some(pal.unwrap_or(0)), true), |colour| (colour & 0xFF_FFFF, 0xFF, pal, false)),
        })
    };
    let bits = depth(list.flags);
    let mut out = header.to_bytes().to_vec();
    // Hidden pixels are entry 0 / black in the images (as `ImageList_AddMasked`
    // leaves them), white in the mask; a 32-bit image's alpha is 0 there.
    out.extend(bitmap(width, height, bits, list.table.as_deref(), &|x, y| at(x, y).map_or((0, 0, Some(0)), |(colour, alpha, idx, _)| (colour, alpha, idx))));
    if list.flags & ILC_MASK != 0 {
        out.extend(bitmap(width, height, 1, None, &|x, y| (if at(x, y).is_some_and(|(.., hidden)| hidden) { 0xFFFFFF } else { 0 }, 0, None)));
    }
    Some(out)
}

/// A bitmap read back: its pixels (0xRRGGBB, alpha) from the top, and for
/// an indexed bitmap its colour table and indices.
struct Dib {
    width: u32,
    height: u32,
    bits: u16,
    table: Vec<u32>,
    indices: Vec<u8>,
    pixels: Vec<(u32, u8)>,
}

impl Dib {
    fn get(&self, x: u32, y: u32) -> (u32, u8) {
        if x < self.width && y < self.height {
            self.pixels[(y * self.width + x) as usize]
        } else {
            (0, 0)
        }
    }

    fn index(&self, x: u32, y: u32) -> u8 {
        if x < self.width && y < self.height {
            self.indices.get((y * self.width + x) as usize).copied().unwrap_or(0)
        } else {
            0
        }
    }
}

/// Read one BMP file of an image list stream from `read`.
fn read_bitmap(read: &mut dyn FnMut(usize) -> Option<Vec<u8>>) -> Option<Dib> {
    let file = read(FILE_HEADER)?;
    if file.len() < FILE_HEADER || &file[..2] != b"BM" {
        return None;
    }
    let info = read(INFO_HEADER)?;
    if info.len() < INFO_HEADER || u32::from_le_bytes(info[0..4].try_into().ok()?) as usize != INFO_HEADER {
        return None;
    }
    let width = i32::from_le_bytes(info[4..8].try_into().ok()?);
    let height = i32::from_le_bytes(info[8..12].try_into().ok()?);
    let planes = u16::from_le_bytes([info[12], info[13]]);
    let bits = u16::from_le_bytes([info[14], info[15]]).saturating_mul(planes.max(1));
    let compression = u32::from_le_bytes(info[16..20].try_into().ok()?);
    if width <= 0 || height == 0 || compression != 0 || !matches!(bits, 1 | 4 | 8 | 16 | 24 | 32) {
        return None;
    }
    let (width, rows) = (width as u32, height.unsigned_abs());
    if u64::from(width) * u64::from(rows) > MOST_PIXELS {
        return None;
    }
    let table: Vec<u32> = if bits <= 8 {
        let bytes = read((1usize << bits) * 4)?;
        bytes.chunks_exact(4).map(|c| u32::from(c[2]) << 16 | u32::from(c[1]) << 8 | u32::from(c[0])).collect()
    } else {
        Vec::new()
    };
    let row = stride(width, bits);
    let data = read(row * rows as usize)?;
    if data.len() < row * rows as usize {
        return None;
    }
    let mut pixels = Vec::with_capacity((width * rows) as usize);
    let mut indices = if bits <= 8 { Vec::with_capacity((width * rows) as usize) } else { Vec::new() };
    for y in 0..rows {
        // Bottom-up unless the height is negative.
        let line = &data[(if height > 0 { rows - 1 - y } else { y }) as usize * row..][..row];
        for x in 0..width as usize {
            pixels.push(match bits {
                1 | 4 | 8 => {
                    let per = 8 / bits as usize;
                    let shift = (per - 1 - x % per) * bits as usize;
                    let index = (line[x / per] >> shift) as usize & ((1 << bits) - 1);
                    indices.push(index as u8);
                    (table.get(index).copied().unwrap_or(0), 0xFF)
                }
                16 => {
                    let v = u32::from(u16::from_le_bytes([line[x * 2], line[x * 2 + 1]]));
                    let five = |c: u32| (c & 0x1F) << 3 | (c & 0x1F) >> 2;
                    (five(v >> 10) << 16 | five(v >> 5) << 8 | five(v), 0xFF)
                }
                24 => (u32::from(line[x * 3 + 2]) << 16 | u32::from(line[x * 3 + 1]) << 8 | u32::from(line[x * 3]), 0xFF),
                _ => (u32::from(line[x * 4 + 2]) << 16 | u32::from(line[x * 4 + 1]) << 8 | u32::from(line[x * 4]), line[x * 4 + 3]),
            });
        }
    }
    Some(Dib { width, height: rows, bits, table, indices, pixels })
}

/// An image list read from a stream as `ImageList_Read` reads it: `read(n)`
/// gives the stream's next `n` bytes. Both layouts are read, whatever the
/// caller's comctl32.
pub fn decode(read: &mut dyn FnMut(usize) -> Option<Vec<u8>>) -> Option<ImageList> {
    let header = Header::parse(&read(HEADER_SIZE)?)?;
    let (cx, cy) = (i32::from(header.cx), i32::from(header.cy));
    let images = read_bitmap(read)?;
    let mask = if u32::from(header.flags) & ILC_MASK != 0 { Some(read_bitmap(read)?) } else { None };
    // The images the bitmap holds, in its layout.
    let cells = if header.is_v6() {
        images.height / u32::from(header.cy).max(1)
    } else {
        images.height / u32::from(header.cy).max(1) * (images.width / u32::from(header.cx).max(1)).min(TILES)
    };
    if u32::from(header.count) > cells || u64::from(header.cx) * u64::from(header.cy) * u64::from(header.count) > MOST_PIXELS {
        return None;
    }
    let mut list = ImageList::new(cx, cy, u32::from(header.flags), 0, 1);
    list.max = u32::from(header.max).max(u32::from(header.count) + 1);
    list.initial = list.max.saturating_sub(1);
    list.grow = u32::from(header.grow).clamp(1, 256).div_ceil(4) * 4;
    list.background = header.background;
    list.overlays = header.overlays;
    let indexed = matches!(images.bits, 4 | 8) && depth(list.flags) == images.bits;
    if indexed {
        list.table = Some(images.table.clone());
        list.custom_table = true;
    }
    for index in 0..u32::from(header.count) {
        let (left, top) = header.cell(index);
        let coords = || (0..cy as u32).flat_map(|y| (0..cx as u32).map(move |x| (x, y)));
        let cell: Vec<(u32, u8)> = coords().map(|(x, y)| images.get(left + x, top + y)).collect();
        // A 32-bit image with alpha is kept by it, premultiplied as
        // comctl32 6 writes it, the mask kept too; one without (all 0) is
        // opaque, and the mask decides.
        let alpha = images.bits == 32 && cell.iter().any(|&(_, a)| a != 0);
        let masked = |i: usize| {
            let (x, y) = (i as u32 % cx as u32, i as u32 / cx as u32);
            mask.as_ref().is_some_and(|m| m.get(left + x, top + y).0 & 0xFF_FFFF != 0)
        };
        if alpha {
            let pixels = cell.iter().map(|&(colour, a)| u32::from(a) << 24 | colour).collect();
            list.images.push(ListImage::with_alpha(cx, cy, pixels, (0..cell.len()).map(masked).collect()));
            continue;
        }
        let pixels = cell.iter().enumerate().map(|(i, &(colour, _))| (!masked(i)).then_some(colour)).collect();
        let mut item: ListImage = IconImage { width: cx, height: cy, pixels }.into();
        if indexed {
            item.indices = Some(coords().map(|(x, y)| images.index(left + x, top + y)).collect());
        }
        list.images.push(item);
    }
    Some(list)
}

// ── Through the program's IStream ───────────────────────────────────────

/// `S_OK`, `E_FAIL`, `E_INVALIDARG`, `E_POINTER`, `E_NOINTERFACE`.
pub const S_OK: u32 = 0;
pub const E_FAIL: u32 = 0x8000_4005;
pub const E_INVALIDARG: u32 = 0x8007_0057;
pub const E_POINTER: u32 = 0x8000_4003;
pub const E_NOINTERFACE: u32 = 0x8000_4002;

/// IID_IImageList {46EB5926-582E-4017-9FDF-E8998DAA0950} and
/// IID_IImageList2 {192B9D83-50FC-457B-90A0-2B82A8B5DAE1}, as GUID bytes.
pub const IID_IIMAGELIST: [u8; 16] = [0x26, 0x59, 0xEB, 0x46, 0x2E, 0x58, 0x17, 0x40, 0x9F, 0xDF, 0xE8, 0x99, 0x8D, 0xAA, 0x09, 0x50];
pub const IID_IIMAGELIST2: [u8; 16] = [0x83, 0x9D, 0x2B, 0x19, 0xFC, 0x50, 0x7B, 0x45, 0x90, 0xA0, 0x2B, 0x82, 0xA8, 0xB5, 0xDA, 0xE1];

/// Call IStream method `slot` (Read 3, Write 4) with a buffer and a count:
/// the stream, its vtable and the method whole (a 64-bit program's may be
/// above 4 GiB, #1666).
fn stream_call(memory: &mut dyn GuestMemory, stream: u64, slot: u32, buffer: u32, count: u32, done: u32) -> Option<u32> {
    crate::win32::clipboard::com_call_wide(memory, stream, slot, &[u64::from(buffer), u64::from(count), u64::from(done)])
}

/// Write `bytes` to the program's IStream (its whole address).
pub fn write_to(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64, bytes: &[u8]) -> bool {
    if stream == 0 {
        return false;
    }
    let Some(buffer) = ctx.shared.borrow_mut().heap.alloc(bytes.len() as u32 + 8) else { return false };
    let _ = memory.write_bytes(buffer, bytes);
    let done = buffer + bytes.len() as u32;
    let _ = memory.write_u32(done, 0);
    let status = stream_call(memory, stream, 4, buffer, bytes.len() as u32, done);
    let written = memory.read_u32(done).unwrap_or(0);
    ctx.shared.borrow_mut().heap.free(buffer);
    status.is_some_and(|s| s & 0x8000_0000 == 0) && written as usize == bytes.len()
}

/// The program's IStream's next `n` bytes (fewer at its end), read a
/// piece at a time.
pub fn read_from(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64, n: usize) -> Option<Vec<u8>> {
    const PIECE: u32 = 0x1_0000;
    if stream == 0 {
        return None;
    }
    let buffer = ctx.shared.borrow_mut().heap.alloc(PIECE + 4)?;
    let mut data = Vec::with_capacity(n.min(1 << 20));
    while data.len() < n {
        let want = (n - data.len()).min(PIECE as usize) as u32;
        let _ = memory.write_u32(buffer + PIECE, 0);
        let status = stream_call(memory, stream, 3, buffer, want, buffer + PIECE);
        let got = memory.read_u32(buffer + PIECE).unwrap_or(0).min(want);
        data.extend(memory.read_bytes(buffer, got as usize).unwrap_or_default());
        if status.is_none_or(|s| s & 0x8000_0000 != 0) || got == 0 {
            break;
        }
    }
    ctx.shared.borrow_mut().heap.free(buffer);
    Some(data)
}

/// `ImageList_Write(himl, pstm)`, `ImageList_WriteEx(himl, flags, pstm)`,
/// `ImageList_Read(pstm)` and `ImageList_ReadEx(flags, pstm, riid, ppv)`.
/// `ImageList_Write` writes the downlevel format, which every comctl32
/// reads.
pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    use crate::win32::commctrl::{add_image_list, ImageLists};
    use crate::win32::nt6::typeinfo::write_ptr;
    let count = match name {
        "ImageList_Read" => 1,
        "ImageList_Write" => 2,
        "ImageList_WriteEx" => 3,
        "ImageList_ReadEx" => 4,
        _ => return None,
    };
    // The program's stream, IID and out pointer whole: a 64-bit
    // program's may be above 4 GiB (#1666).
    let mut w = crate::win32::x64::whole_args(ctx, &args[..count.min(args.len())]);
    w.resize(count, 0);
    let write = |memory: &mut dyn GuestMemory, handle: u32, version: u16, stream: u64| -> Option<bool> {
        let list = ctx.shared.borrow().ext.get::<ImageLists>().get(&handle).cloned()?;
        let bytes = encode(&list, version)?;
        Some(write_to(ctx, memory, stream, &bytes))
    };
    let read = |memory: &mut dyn GuestMemory, stream: u64| -> u32 {
        let mut next = |n: usize| read_from(ctx, memory, stream, n).filter(|bytes| bytes.len() == n);
        decode(&mut next).map_or(0, |list| add_image_list(ctx, memory, list))
    };
    Some(match name {
        "ImageList_Write" => u32::from(write(memory, args[0], VERSION_DOWNLEVEL, w[1]).unwrap_or(false)),
        "ImageList_WriteEx" => {
            let version = match args[1] {
                ILP_NORMAL => VERSION_NORMAL,
                ILP_DOWNLEVEL => VERSION_DOWNLEVEL,
                _ => return Some(E_INVALIDARG),
            };
            match write(memory, args[0], version, w[2]) {
                None => E_INVALIDARG,
                Some(true) => S_OK,
                Some(false) => E_FAIL,
            }
        }
        "ImageList_Read" => read(memory, w[0]),
        "ImageList_ReadEx" => {
            // ReadEx(flags, stream, riid, ppv): the list is the interface
            // (an HIMAGELIST is an IImageList in comctl32 6).
            let (stream, riid, out) = (w[1], w[2], w[3]);
            if out == 0 {
                return Some(E_POINTER);
            }
            write_ptr(memory, out, 0);
            let iid = memory.read_bytes_at(riid, 16).unwrap_or_default();
            if iid != IID_IIMAGELIST && iid != IID_IIMAGELIST2 {
                return Some(E_NOINTERFACE);
            }
            match read(memory, stream) {
                0 => E_FAIL,
                handle => {
                    write_ptr(memory, out, u64::from(handle));
                    S_OK
                }
            }
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::commctrl::CLR_NONE;

    /// An image of `cx` by `cy` in one colour, its top-left pixel hidden.
    fn image(cx: i32, cy: i32, colour: u32) -> IconImage {
        let mut pixels = vec![Some(colour); (cx * cy) as usize];
        pixels[0] = None;
        IconImage { width: cx, height: cy, pixels }
    }

    fn list(flags: u32, colours: &[u32]) -> ImageList {
        let mut list = ImageList::new(16, 16, flags, 1, 1);
        for &colour in colours {
            list.push(vec![image(16, 16, colour)]);
        }
        list
    }

    fn reader(bytes: &[u8]) -> impl FnMut(usize) -> Option<Vec<u8>> + '_ {
        let mut at = 0;
        move |n| {
            let end = (at + n).min(bytes.len());
            let out = bytes[at..end].to_vec();
            at = end;
            (out.len() == n).then_some(out)
        }
    }

    fn u16_at(bytes: &[u8], at: usize) -> u16 {
        u16::from_le_bytes([bytes[at], bytes[at + 1]])
    }

    fn u32_at(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }

    /// A 32-bit program's memory with an IStream over `data` at 0x100:
    /// its vtable at 0x200, Read and Write "code" at 0x5000 and 0x5004.
    struct Program {
        memory: crate::win32::nt6::testing::Sparse,
        data: Vec<u8>,
        at: usize,
    }

    impl Program {
        fn new(data: Vec<u8>) -> Self {
            let mut memory = crate::win32::nt6::testing::Sparse::new(4);
            memory.write_u32(0x100, 0x200);
            memory.write_u32(0x200 + 12, 0x5000);
            memory.write_u32(0x200 + 16, 0x5004);
            Self { memory, data, at: 0 }
        }
    }

    impl GuestMemory for Program {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            4
        }
        fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
            assert_eq!(args[0], 0x100, "the stream is `this`");
            let (buffer, count, done) = (args[1], args[2] as usize, args[3]);
            let moved = match func {
                0x5000 => {
                    let end = (self.at + count).min(self.data.len());
                    let bytes = self.data[self.at..end].to_vec();
                    self.memory.write_bytes(buffer, &bytes);
                    bytes.len()
                }
                0x5004 => {
                    let bytes = self.memory.read_bytes(buffer, count).unwrap();
                    self.data.truncate(self.at);
                    self.data.extend_from_slice(&bytes);
                    count
                }
                _ => panic!("no method at {func:#x}"),
            };
            self.at += moved;
            if done != 0 {
                self.memory.write_u32(done, moved as u32);
            }
            Some(if moved < count { 1 } else { 0 }) // S_FALSE at the end
        }
    }

    #[test]
    fn write_ex_and_read_ex_go_through_the_programs_istream() {
        use crate::win32::commctrl::{dispatch as comctl, ImageLists};
        let ctx = ApiContext::default();
        let mut program = Program::new(Vec::new());
        let call = |p: &mut Program, name: &str, args: &[u32]| comctl(&ctx, p, name, args).unwrap().value;
        let list = call(&mut program, "ImageList_Create", &[16, 16, 32 | ILC_MASK, 1, 1]);
        assert_eq!(call(&mut program, "ImageList_SetImageCount", &[list, 3]), 1);
        assert_eq!(call(&mut program, "ImageList_WriteEx", &[list, 2, 0x100]), E_INVALIDARG, "flags not ILP_*");
        assert_eq!(call(&mut program, "ImageList_WriteEx", &[0x1234, ILP_NORMAL, 0x100]), E_INVALIDARG, "no such list");
        assert_eq!(call(&mut program, "ImageList_WriteEx", &[list, ILP_NORMAL, 0x100]), S_OK);
        assert_eq!(&program.data[..4], &[0x49, 0x4C, 0x00, 0x06]);
        let normal = program.data.len();
        assert_eq!(call(&mut program, "ImageList_WriteEx", &[list, ILP_DOWNLEVEL, 0x100]), S_OK);
        assert_eq!(&program.data[normal..normal + 4], &[0x49, 0x4C, 0x01, 0x01]);
        let both = program.data.len();
        assert_eq!(call(&mut program, "ImageList_Write", &[list, 0x100]), 1);
        assert_eq!(&program.data[both..], &program.data[normal..both], "ImageList_Write writes the downlevel format");

        // Read the three back from the start, ReadEx as an IImageList.
        program.at = 0;
        program.memory.write_bytes(0x300, &IID_IIMAGELIST);
        program.memory.write_bytes(0x310, &[0x11; 16]);
        assert_eq!(call(&mut program, "ImageList_ReadEx", &[ILP_NORMAL, 0x100, 0x310, 0x400]), E_NOINTERFACE);
        assert_eq!(call(&mut program, "ImageList_ReadEx", &[ILP_NORMAL, 0x100, 0x300, 0]), E_POINTER);
        assert_eq!(call(&mut program, "ImageList_ReadEx", &[ILP_NORMAL, 0x100, 0x300, 0x400]), S_OK);
        let first = program.memory.read_u32(0x400).unwrap();
        assert_eq!(program.at, normal, "it read the first list's bytes, no more");
        let second = call(&mut program, "ImageList_Read", &[0x100]);
        let third = call(&mut program, "ImageList_Read", &[0x100]);
        for handle in [first, second, third] {
            assert_ne!(handle, 0);
            assert_eq!(call(&mut program, "ImageList_GetImageCount", &[handle]), 3);
            let lists = ctx.shared.borrow();
            let read = &lists.ext.get::<ImageLists>()[&handle];
            assert_eq!((read.width, read.flags, read.max), (16, 32 | ILC_MASK, 4));
        }
        // At the stream's end there is no list.
        assert_eq!(call(&mut program, "ImageList_Read", &[0x100]), 0);
        assert_eq!(call(&mut program, "ImageList_ReadEx", &[ILP_DOWNLEVEL, 0x100, 0x300, 0x400]), E_FAIL);
        assert_eq!(program.memory.read_u32(0x400), Some(0));
    }

    #[test]
    fn the_room_an_image_list_has_grows_as_windows_grows_it() {
        // Wine's tests of the real comctl32 (test_imagelist_storage):
        // Create(cx, cy, ILC_COLOR24, 1, 1), then images one by one.
        let mut l = ImageList::new(16, 16, 24, 1, 1);
        let mut seen = vec![l.max];
        for _ in 0..12 {
            l.push(vec![l.blank()]);
            seen.push(l.max);
        }
        assert_eq!(seen, [2, 2, 7, 7, 7, 7, 7, 12, 12, 12, 12, 12, 17]);
        l.clear();
        assert_eq!(l.max, 4, "ImageList_Remove(-1) leaves room for the grow");
        // Create(.., 4, 4) and nine images at once, twice: 15, then 25.
        let mut l = ImageList::new(16, 16, 24, 4, 4);
        assert_eq!(l.max, 5);
        l.push(vec![l.blank(); 9]);
        assert_eq!(l.max, 15);
        l.push(vec![l.blank(); 9]);
        assert_eq!(l.max, 25);
        // Create(.., 0, 32) and one image: 34.
        let mut l = ImageList::new(16, 16, 24, 0, 32);
        l.push(vec![l.blank()]);
        assert_eq!(l.max, 34);
    }

    #[test]
    fn a_downlevel_stream_has_the_header_and_four_images_to_a_row() {
        let list = list(24, &[0x112233, 0x445566, 0x778899, 0xAABBCC, 0xDDEEFF]);
        assert_eq!(list.max, 7);
        let bytes = encode(&list, VERSION_DOWNLEVEL).unwrap();
        // ILHEAD: 'IL', 0x101, cCurImage 5, cMaxImage 7, cGrow 4, 16 x 16,
        // CLR_NONE, ILC_COLOR24, no overlays (-1).
        let head: Vec<u16> = (0..7).map(|i| u16_at(&bytes, i * 2)).collect();
        assert_eq!(head, [0x4C49, 0x0101, 5, 7, 4, 16, 16]);
        assert_eq!(u32_at(&bytes, 14), CLR_NONE);
        assert_eq!(u16_at(&bytes, 18), 24);
        assert_eq!(&bytes[20..28], &[0xFF; 8]);
        // The images: 64 x 32 (four to a row, two rows for seven), 24-bit,
        // and bfSize as Windows writes it, the headers' size.
        let bmp = &bytes[HEADER_SIZE..];
        assert_eq!(&bmp[..2], b"BM");
        assert_eq!(u32_at(bmp, 2), 54);
        assert_eq!(u32_at(bmp, 10), 54);
        assert_eq!(u32_at(bmp, 14), 40);
        assert_eq!((u32_at(bmp, 18), u32_at(bmp, 22)), (64, 32));
        assert_eq!((u16_at(bmp, 26), u16_at(bmp, 28)), (1, 24));
        assert_eq!(u32_at(bmp, 34), 64 * 3 * 32);
        // No mask without ILC_MASK.
        assert_eq!(bytes.len(), HEADER_SIZE + 54 + 64 * 3 * 32);
        // Bottom-up: image 4 (the fifth) starts the second row, at the
        // bottom-left; its bottom-left pixel is its colour, BGR.
        let bits = &bmp[54..];
        assert_eq!(&bits[0..3], &[0xFF, 0xEE, 0xDD]);
        // Image 1's top row is the bitmap's 32nd row up, at x 16; its
        // first pixel is hidden (black), its second the colour.
        let top = &bits[31 * 64 * 3..];
        assert_eq!(&top[16 * 3..16 * 3 + 6], &[0, 0, 0, 0x66, 0x55, 0x44]);
    }

    #[test]
    fn a_normal_stream_has_one_image_to_a_row() {
        let list = list(32 | ILC_MASK, &[0x112233, 0x445566]);
        let bytes = encode(&list, VERSION_NORMAL).unwrap();
        let head: Vec<u16> = (0..7).map(|i| u16_at(&bytes, i * 2)).collect();
        assert_eq!(head, [0x4C49, 0x0600, 2, 7, 4, 16, 16]);
        let bmp = &bytes[HEADER_SIZE..];
        assert_eq!((u32_at(bmp, 18), u32_at(bmp, 22)), (16, 7 * 16));
        assert_eq!(u16_at(bmp, 28), 32);
        // The mask follows: 1 bit, two colours.
        let mask = &bmp[54 + 16 * 4 * 7 * 16..];
        assert_eq!(&mask[..2], b"BM");
        assert_eq!(u32_at(mask, 10), 62);
        assert_eq!((u32_at(mask, 18), u32_at(mask, 22), u16_at(mask, 28)), (16, 7 * 16, 1));
        assert_eq!(bytes.len(), HEADER_SIZE + 54 + 16 * 4 * 7 * 16 + 62 + 4 * 7 * 16);
        // Image 0's top-left pixel, hidden: alpha 0 and a white mask bit
        // (the bitmap's top row is the stream's last).
        let images = &bmp[54..];
        let top = &images[(7 * 16 - 1) * 64..];
        assert_eq!(&top[..8], &[0, 0, 0, 0, 0x33, 0x22, 0x11, 0xFF]);
        let mask_top = &mask[62 + (7 * 16 - 1) * 4..];
        assert_eq!(mask_top[0], 0x80);
    }

    #[test]
    fn image_lists_come_back_from_their_streams() {
        for flags in [24, 24 | ILC_MASK, 32, 32 | ILC_MASK, 16 | ILC_MASK, 8 | ILC_MASK, 4 | ILC_MASK, ILC_MASK] {
            for version in [VERSION_DOWNLEVEL, VERSION_NORMAL] {
                let mut original = list(flags, &[0xFF0000, 0x00FF00, 0x0000FF, 0x848484, 0xFFFFFF]);
                original.background = 0x00C0C0C0;
                original.overlays = [2, -1, -1, -1];
                let bytes = encode(&original, version).unwrap();
                let back = decode(&mut reader(&bytes)).unwrap_or_else(|| panic!("{flags:#x} {version:#x}"));
                assert_eq!((back.width, back.height, back.flags, back.max, back.grow), (16, 16, flags, 7, 4), "{flags:#x} {version:#x}");
                assert_eq!((back.background, back.overlays), (0x00C0C0C0, [2, -1, -1, -1]));
                assert_eq!(back.images.len(), 5);
                for (a, b) in original.images.iter().zip(&back.images) {
                    // A hidden pixel stays hidden only with a mask or alpha.
                    let hides = flags & ILC_MASK != 0 || flags & 0xFE == 32;
                    let expected: Vec<_> = a.pixels.iter().map(|p| if hides { *p } else { Some(p.unwrap_or(0)) }).collect();
                    assert_eq!(b.pixels, expected, "{flags:#x} {version:#x}");
                }
                // Every byte was read: the next thing in the stream is the
                // program's.
                let mut extra = bytes.clone();
                extra.extend_from_slice(b"next");
                let mut read = reader(&extra);
                decode(&mut read).unwrap();
                assert_eq!(read(4).as_deref(), Some(&b"next"[..]));
            }
        }
    }

    #[test]
    fn colours_beyond_a_palette_take_the_nearest_of_the_standard_ones() {
        let colours: Vec<u32> = (0..20).map(|i| i * 0x0C_0C0C).collect();
        let bytes = encode(&list(4, &colours), VERSION_DOWNLEVEL).unwrap();
        let back = decode(&mut reader(&bytes)).unwrap();
        assert!(back.images.iter().flat_map(|i| &i.pixels).all(|p| VGA.contains(&p.unwrap())));
        assert_eq!(back.images[19].pixels[1], Some(0xFFFFFF), "0xE4E4E4 is nearest white");
    }

    #[test]
    fn streams_not_an_image_lists_or_too_large_are_refused() {
        let bytes = encode(&list(24, &[1, 2]), VERSION_DOWNLEVEL).unwrap();
        let mut bad = bytes.clone();
        bad[0] = b'X';
        assert!(decode(&mut reader(&bad)).is_none(), "the magic");
        let mut bad = bytes.clone();
        bad[2] = 0x02;
        assert!(decode(&mut reader(&bad)).is_none(), "version 0x102");
        assert!(decode(&mut reader(&bytes[..bytes.len() - 1])).is_none(), "cut short");
        // More images than its bitmap holds.
        let mut bad = bytes.clone();
        bad[4..6].copy_from_slice(&100u16.to_le_bytes());
        assert!(decode(&mut reader(&bad)).is_none());
        // A bitmap of 2 G pixels.
        let mut bad = bytes.clone();
        bad[HEADER_SIZE + 18..HEADER_SIZE + 26].copy_from_slice(&[0, 0, 1, 0, 0, 0, 0x80, 0]);
        assert!(decode(&mut reader(&bad)).is_none());
        // A later Windows' 0x620 is comctl32 6's layout.
        let mut later = encode(&list(24, &[1, 2]), VERSION_NORMAL).unwrap();
        later[2] = 0x20;
        assert_eq!(decode(&mut reader(&later)).unwrap().images.len(), 2);
    }

    /// A 64-bit program's IStream, its vtable and methods, IID and out
    /// pointer on its heap above 4 GiB (#1666): Write and Read called
    /// through the whole object, ReadEx's out pointer written whole.
    #[test]
    fn a_64_bit_programs_stream_above_4_gib_is_called_whole() {
        use crate::win32::commctrl::{dispatch as comctl, ImageLists};
        use crate::win32::nt6::testing::High;
        const STREAM: u64 = 0x2_0000_1000;
        const READ: u64 = 0x3_0000_0030;
        const WRITE: u64 = 0x3_0000_0040;
        const IID_AT: u64 = 0x2_0000_2000;
        const OUT: u64 = 0x2_0000_3000;
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut m = High::new();
        m.object(STREAM, 0x2_0000_1100, &[0x3_0000_0000, 0x3_0000_0010, 0x3_0000_0020, READ, WRITE]);
        let call = |m: &mut High, name: &str, wide: &[u64]| {
            let narrow: Vec<u32> = wide.iter().map(|&value| value as u32).collect();
            crate::win32::x64::with_whole(&ctx, wide, || comctl(&ctx, m, name, &narrow)).unwrap().value
        };
        let list = call(&mut m, "ImageList_Create", &[16, 16, u64::from(32 | ILC_MASK), 1, 1]);
        assert_eq!(call(&mut m, "ImageList_SetImageCount", &[list.into(), 3]), 1);
        let bytes = encode(&ctx.shared.borrow().ext.get::<ImageLists>()[&list], VERSION_DOWNLEVEL).unwrap();
        // Write says it wrote them all (at its fourth argument, `done`).
        m.answers.push((WRITE, 3, bytes.len() as u64));
        assert_eq!(call(&mut m, "ImageList_WriteEx", &[list.into(), ILP_DOWNLEVEL.into(), STREAM]), S_OK);
        let calls = m.take_calls();
        assert_eq!(calls.len(), 1);
        assert_eq!((calls[0].0, calls[0].1[0], calls[0].1[2]), (WRITE, STREAM, bytes.len() as u64));
        let _ = m.write_bytes_at(IID_AT, &IID_IIMAGELIST);
        let _ = m.write_bytes_at(OUT, &[0xAA; 8]);
        // The stream gives nothing: no list, the out pointer cleared whole.
        assert_eq!(call(&mut m, "ImageList_ReadEx", &[ILP_DOWNLEVEL.into(), STREAM, IID_AT, OUT]), E_FAIL);
        assert_eq!(m.take_calls().iter().map(|c| (c.0, c.1[0])).collect::<Vec<_>>(), [(READ, STREAM)]);
        assert_eq!(m.read_bytes_at(OUT, 8), Some(vec![0; 8]));
        let _ = m.write_bytes_at(IID_AT, &[0x11; 16]);
        assert_eq!(call(&mut m, "ImageList_ReadEx", &[ILP_DOWNLEVEL.into(), STREAM, IID_AT, OUT]), E_NOINTERFACE, "the IID read whole");
        assert_eq!(call(&mut m, "ImageList_Read", &[STREAM]), 0);
        assert_eq!(m.take_calls().iter().map(|c| (c.0, c.1[0])).collect::<Vec<_>>(), [(READ, STREAM)]);
    }
}
