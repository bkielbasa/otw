//! GDI+'s bitmaps: pixels kept as ARGB with the pixel format the program
//! sees, decoded from PNG, JPEG, BMP, ICO, GIF and TIFF files (OTW's own
//! decoders; frames and pages, and the files' tags as properties), saved
//! as PNG, BMP, JPEG, GIF or TIFF, read and written in the formats
//! LockBits offers, and the codecs GDI+ lists (ImageCodecInfo). A
//! metafile is an image too: its pixels are its picture played at its
//! own size, and it keeps the records to play it at any other.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// PixelFormat values.
pub const FORMAT_1BPP_INDEXED: u32 = 0x0003_0101;
pub const FORMAT_4BPP_INDEXED: u32 = 0x0003_0402;
pub const FORMAT_8BPP_INDEXED: u32 = 0x0003_0803;
pub const FORMAT_16BPP_GRAY: u32 = 0x0010_1004;
pub const FORMAT_16BPP_RGB555: u32 = 0x0002_1005;
pub const FORMAT_16BPP_RGB565: u32 = 0x0002_1006;
pub const FORMAT_16BPP_ARGB1555: u32 = 0x0006_1007;
pub const FORMAT_24BPP_RGB: u32 = 0x0002_1808;
pub const FORMAT_32BPP_RGB: u32 = 0x0002_2009;
pub const FORMAT_32BPP_ARGB: u32 = 0x0026_200A;
pub const FORMAT_32BPP_PARGB: u32 = 0x000E_200B;
pub const FORMAT_48BPP_RGB: u32 = 0x0010_300C;
pub const FORMAT_64BPP_ARGB: u32 = 0x0034_400D;
pub const FORMAT_64BPP_PARGB: u32 = 0x001A_400E;

/// PixelFormatAlpha.
const ALPHA: u32 = 0x0004_0000;

pub fn bits_per_pixel(format: u32) -> u32 {
    format >> 8 & 0xFF
}

pub fn has_alpha(format: u32) -> bool {
    format & ALPHA != 0
}

/// Formats LockBits converts to and from.
pub fn lockable(format: u32) -> bool {
    matches!(format, FORMAT_24BPP_RGB | FORMAT_32BPP_RGB | FORMAT_32BPP_ARGB | FORMAT_32BPP_PARGB | FORMAT_16BPP_RGB565 | FORMAT_16BPP_RGB555 | FORMAT_16BPP_ARGB1555 | FORMAT_8BPP_INDEXED)
}

/// A GUID as its 16 bytes in memory.
pub const fn guid(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> [u8; 16] {
    let a = d1.to_le_bytes();
    let b = d2.to_le_bytes();
    let c = d3.to_le_bytes();
    [a[0], a[1], a[2], a[3], b[0], b[1], c[0], c[1], d4[0], d4[1], d4[2], d4[3], d4[4], d4[5], d4[6], d4[7]]
}

const FORMAT_TAIL: [u8; 8] = [0x9D, 0x7B, 0x00, 0x00, 0xF8, 0x1E, 0xF3, 0x2E];
const CODEC_TAIL: [u8; 8] = [0x9A, 0x73, 0x00, 0x00, 0xF8, 0x1E, 0xF3, 0x2E];

/// ImageFormat GUIDs (RawFormat).
pub const RAW_MEMORY_BMP: [u8; 16] = guid(0xB96B_3CAA, 0x0728, 0x11D3, FORMAT_TAIL);
pub const RAW_BMP: [u8; 16] = guid(0xB96B_3CAB, 0x0728, 0x11D3, FORMAT_TAIL);
pub const RAW_EMF: [u8; 16] = guid(0xB96B_3CAC, 0x0728, 0x11D3, FORMAT_TAIL);
pub const RAW_JPEG: [u8; 16] = guid(0xB96B_3CAE, 0x0728, 0x11D3, FORMAT_TAIL);
pub const RAW_PNG: [u8; 16] = guid(0xB96B_3CAF, 0x0728, 0x11D3, FORMAT_TAIL);
pub const RAW_GIF: [u8; 16] = guid(0xB96B_3CB0, 0x0728, 0x11D3, FORMAT_TAIL);
pub const RAW_TIFF: [u8; 16] = guid(0xB96B_3CB1, 0x0728, 0x11D3, FORMAT_TAIL);
pub const RAW_ICON: [u8; 16] = guid(0xB96B_3CB5, 0x0728, 0x11D3, FORMAT_TAIL);

/// Codec CLSIDs.
pub const CLSID_BMP: [u8; 16] = guid(0x557C_F400, 0x1A04, 0x11D3, CODEC_TAIL);
pub const CLSID_JPEG: [u8; 16] = guid(0x557C_F401, 0x1A04, 0x11D3, CODEC_TAIL);
pub const CLSID_GIF: [u8; 16] = guid(0x557C_F402, 0x1A04, 0x11D3, CODEC_TAIL);
pub const CLSID_EMF: [u8; 16] = guid(0x557C_F403, 0x1A04, 0x11D3, CODEC_TAIL);
pub const CLSID_TIFF: [u8; 16] = guid(0x557C_F405, 0x1A04, 0x11D3, CODEC_TAIL);
pub const CLSID_PNG: [u8; 16] = guid(0x557C_F406, 0x1A04, 0x11D3, CODEC_TAIL);
pub const CLSID_ICO: [u8; 16] = guid(0x557C_F407, 0x1A04, 0x11D3, CODEC_TAIL);

/// FrameDimensionPage: what an image without frames of its own has.
pub const FRAME_PAGE: [u8; 16] = guid(0x7462_DC86, 0x6180, 0x4C7E, [0x8E, 0x3F, 0xEE, 0x73, 0x33, 0xA7, 0xA4, 0x83]);

/// A codec as ImageCodecInfo describes it.
pub struct Codec {
    pub clsid: [u8; 16],
    pub format: [u8; 16],
    pub name: &'static str,
    pub extensions: &'static str,
    pub description: &'static str,
    pub mime: &'static str,
    pub signature: &'static [u8],
    /// ImageCodecFlags.
    pub flags: u32,
}

/// ImageCodecFlags: encoder, decoder, bitmaps, vectors, built in.
const ENCODES: u32 = 0x1 | 0x4 | 0x10000;
const DECODES: u32 = 0x2 | 0x4 | 0x10000;
const DECODES_VECTORS: u32 = 0x2 | 0x8 | 0x10000;

const BMP: Codec = Codec { clsid: CLSID_BMP, format: RAW_BMP, name: "Built-in BMP Codec", extensions: "*.BMP;*.DIB;*.RLE", description: "BMP", mime: "image/bmp", signature: b"BM", flags: 0 };
const JPEG: Codec = Codec { clsid: CLSID_JPEG, format: RAW_JPEG, name: "Built-in JPEG Codec", extensions: "*.JPG;*.JPEG;*.JPE;*.JFIF", description: "JPEG", mime: "image/jpeg", signature: b"\xFF\xD8", flags: 0 };
const GIF: Codec = Codec { clsid: CLSID_GIF, format: RAW_GIF, name: "Built-in GIF Codec", extensions: "*.GIF", description: "GIF", mime: "image/gif", signature: b"GIF8", flags: 0 };
const TIFF: Codec = Codec { clsid: CLSID_TIFF, format: RAW_TIFF, name: "Built-in TIFF Codec", extensions: "*.TIF;*.TIFF", description: "TIFF", mime: "image/tiff", signature: b"II*\x00", flags: 0 };
const PNG: Codec = Codec { clsid: CLSID_PNG, format: RAW_PNG, name: "Built-in PNG Codec", extensions: "*.PNG", description: "PNG", mime: "image/png", signature: b"\x89PNG\r\n\x1a\n", flags: 0 };

/// In Windows' order.
pub const ENCODERS: &[Codec] = &[Codec { flags: ENCODES, ..BMP }, Codec { flags: ENCODES, ..JPEG }, Codec { flags: ENCODES, ..GIF }, Codec { flags: ENCODES, ..TIFF }, Codec { flags: ENCODES, ..PNG }];

pub const DECODERS: &[Codec] = &[
    Codec { flags: DECODES, ..BMP },
    Codec { flags: DECODES, ..JPEG },
    Codec { flags: DECODES, ..GIF },
    Codec { clsid: CLSID_EMF, format: RAW_EMF, name: "Built-in EMF Codec", extensions: "*.EMF", description: "EMF", mime: "image/x-emf", signature: b"\x01\x00\x00\x00", flags: DECODES_VECTORS },
    Codec { flags: DECODES, ..TIFF },
    Codec { flags: DECODES, ..PNG },
    Codec { clsid: CLSID_ICO, format: RAW_ICON, name: "Built-in ICO Codec", extensions: "*.ICO", description: "ICO", mime: "image/x-icon", signature: b"\x00\x00\x01\x00", flags: DECODES },
];

/// An image property (PropertyItem): its tag, type and value (little-endian).
#[derive(Clone, Debug, PartialEq)]
pub struct Property {
    pub id: u32,
    pub kind: u16,
    pub value: Vec<u8>,
}

/// A bitmap: ARGB pixels (not premultiplied), top row first.
#[derive(Clone, Debug, PartialEq)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub format: u32,
    pub pixels: Vec<u32>,
    pub raw_format: [u8; 16],
    pub dpi: (f32, f32),
    /// The program's own pixel memory (GdipCreateBitmapFromScan0 with
    /// one): address and stride; the pixels are read from it before use
    /// and written back after drawing.
    pub external: Option<(u32, i32)>,
    /// A LockBits in progress: its rectangle, mode, format, buffer and
    /// stride, and whether the buffer is OTW's.
    pub lock: Option<Lock>,
    /// A palette for indexed formats (ARGB).
    pub palette: Vec<u32>,
    /// Every frame (GIF) or page (TIFF) when there is more than one, the
    /// one shown among them; the dimension they are frames of.
    pub frames: Vec<Bitmap>,
    pub active: usize,
    pub frame_dim: [u8; 16],
    pub properties: Vec<Property>,
    /// A metafile's records (the pixels are its picture at its own size).
    pub metafile: Option<Box<super::metafile::Metafile>>,
    /// A JPEG's layout and tables, kept for a lossless transformation.
    pub jpeg: Option<super::jpegenc::Options>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lock {
    pub rect: (u32, u32, u32, u32),
    pub mode: u32,
    pub format: u32,
    pub buffer: u32,
    pub stride: i32,
    pub owned: bool,
}

/// Whether a `width` by `height` bitmap may be made: as many pixels as a
/// GDI surface at most (64 Mi). Its size is a program's or a file's
/// numbers, and a bitmap past it is GDI+'s OutOfMemory, not gigabytes of
/// the bare-metal kernel's heap (#348, #352).
pub fn fits(width: u32, height: u32) -> bool {
    (width as usize).checked_mul(height as usize).is_some_and(|pixels| pixels <= crate::win32::gfx::SURFACE_LARGEST)
}

impl Bitmap {
    /// A blank bitmap, or None if it is larger than may be made.
    pub fn try_blank(width: u32, height: u32, format: u32) -> Option<Bitmap> {
        fits(width, height).then(|| Bitmap::blank(width, height, format))
    }

    pub fn new(width: u32, height: u32, format: u32, pixels: Vec<u32>) -> Bitmap {
        // (Too large: an empty bitmap, for the places that cannot fail.)
        let (width, height) = if fits(width, height) { (width, height) } else { (0, 0) };
        let mut b = Bitmap {
            width,
            height,
            format,
            pixels,
            raw_format: RAW_MEMORY_BMP,
            dpi: (96.0, 96.0),
            external: None,
            lock: None,
            palette: Vec::new(),
            frames: Vec::new(),
            active: 0,
            frame_dim: FRAME_PAGE,
            properties: Vec::new(),
            metafile: None,
            jpeg: None,
        };
        b.pixels.resize(width as usize * height as usize, 0);
        if !has_alpha(format) {
            b.make_opaque();
        }
        b
    }

    pub fn blank(width: u32, height: u32, format: u32) -> Bitmap {
        // A new bitmap is transparent black (opaque black without alpha).
        let pixels = if fits(width, height) { vec![0; width as usize * height as usize] } else { Vec::new() };
        Bitmap::new(width, height, format, pixels)
    }

    pub fn make_opaque(&mut self) {
        for p in &mut self.pixels {
            *p |= 0xFF00_0000;
        }
    }

    pub fn get(&self, x: i32, y: i32) -> Option<u32> {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return None;
        }
        Some(self.pixels[(y as u32 * self.width + x as u32) as usize])
    }

    pub fn set(&mut self, x: i32, y: i32, argb: u32) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let argb = if has_alpha(self.format) { argb } else { argb | 0xFF00_0000 };
        let i = (y as u32 * self.width + x as u32) as usize;
        self.pixels[i] = argb;
    }

    /// The bitmap's rows in `format` (`stride` bytes a row), over `rect`.
    pub fn encode_rows(&self, rect: (u32, u32, u32, u32), format: u32, stride: usize) -> Vec<u8> {
        let (x0, y0, w, h) = rect;
        let mut out = vec![0u8; stride * h as usize];
        for y in 0..h {
            let row = &mut out[y as usize * stride..];
            for x in 0..w {
                let p = self.get((x0 + x) as i32, (y0 + y) as i32).unwrap_or(0);
                write_pixel(row, x as usize, format, p, &self.palette);
            }
        }
        out
    }

    /// Rows in `format` written over `rect`.
    pub fn decode_rows(&mut self, rect: (u32, u32, u32, u32), format: u32, stride: usize, bytes: &[u8]) {
        let (x0, y0, w, h) = rect;
        for y in 0..h {
            let Some(row) = bytes.get(y as usize * stride..) else { break };
            for x in 0..w {
                let p = read_pixel(row, x as usize, format, &self.palette);
                self.set((x0 + x) as i32, (y0 + y) as i32, p);
            }
        }
    }
}

/// Premultiply an ARGB colour.
pub fn premultiply(p: u32) -> u32 {
    let a = p >> 24;
    let m = |c: u32| (c * a + 127) / 255;
    a << 24 | m(p >> 16 & 0xFF) << 16 | m(p >> 8 & 0xFF) << 8 | m(p & 0xFF)
}

pub fn unpremultiply(p: u32) -> u32 {
    let a = p >> 24;
    if a == 0 {
        return 0;
    }
    let m = |c: u32| ((c * 255 + a / 2) / a).min(255);
    a << 24 | m(p >> 16 & 0xFF) << 16 | m(p >> 8 & 0xFF) << 8 | m(p & 0xFF)
}

pub fn nearest_index(palette: &[u32], p: u32) -> u8 {
    let d = |q: u32| (0..4).map(|i| ((p >> (i * 8) & 0xFF) as i32 - (q >> (i * 8) & 0xFF) as i32).pow(2)).sum::<i32>();
    palette.iter().enumerate().min_by_key(|(_, &q)| d(q)).map_or(0, |(i, _)| i as u8)
}

fn write_pixel(row: &mut [u8], x: usize, format: u32, p: u32, palette: &[u32]) {
    let (a, r, g, b) = (p >> 24, p >> 16 & 0xFF, p >> 8 & 0xFF, p & 0xFF);
    match format {
        FORMAT_24BPP_RGB => {
            if let Some(s) = row.get_mut(x * 3..x * 3 + 3) {
                s.copy_from_slice(&[b as u8, g as u8, r as u8]);
            }
        }
        FORMAT_32BPP_RGB | FORMAT_32BPP_ARGB | FORMAT_32BPP_PARGB => {
            let v = match format {
                FORMAT_32BPP_RGB => p | 0xFF00_0000,
                FORMAT_32BPP_PARGB => premultiply(p),
                _ => p,
            };
            if let Some(s) = row.get_mut(x * 4..x * 4 + 4) {
                s.copy_from_slice(&v.to_le_bytes());
            }
        }
        FORMAT_16BPP_RGB565 | FORMAT_16BPP_RGB555 | FORMAT_16BPP_ARGB1555 => {
            let v = if format == FORMAT_16BPP_RGB565 { (r >> 3) << 11 | (g >> 2) << 5 | b >> 3 } else { u32::from(a >= 128 && format == FORMAT_16BPP_ARGB1555) << 15 | (r >> 3) << 10 | (g >> 3) << 5 | b >> 3 };
            if let Some(s) = row.get_mut(x * 2..x * 2 + 2) {
                s.copy_from_slice(&(v as u16).to_le_bytes());
            }
        }
        FORMAT_8BPP_INDEXED => {
            if let Some(s) = row.get_mut(x) {
                *s = nearest_index(palette, p);
            }
        }
        _ => {}
    }
}

fn read_pixel(row: &[u8], x: usize, format: u32, palette: &[u32]) -> u32 {
    match format {
        FORMAT_24BPP_RGB => row.get(x * 3..x * 3 + 3).map_or(0, |s| 0xFF00_0000 | (s[2] as u32) << 16 | (s[1] as u32) << 8 | s[0] as u32),
        FORMAT_32BPP_RGB | FORMAT_32BPP_ARGB | FORMAT_32BPP_PARGB => {
            let v = row.get(x * 4..x * 4 + 4).map_or(0, |s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]));
            match format {
                FORMAT_32BPP_RGB => v | 0xFF00_0000,
                FORMAT_32BPP_PARGB => unpremultiply(v),
                _ => v,
            }
        }
        FORMAT_16BPP_RGB565 | FORMAT_16BPP_RGB555 | FORMAT_16BPP_ARGB1555 => {
            let v = row.get(x * 2..x * 2 + 2).map_or(0, |s| u16::from_le_bytes([s[0], s[1]]) as u32);
            let x5 = |c: u32| c << 3 | c >> 2;
            let (r, g, b, a) = if format == FORMAT_16BPP_RGB565 {
                (x5(v >> 11 & 31), (v >> 5 & 63) << 2 | (v >> 5 & 63) >> 4, x5(v & 31), 255)
            } else {
                (x5(v >> 10 & 31), x5(v >> 5 & 31), x5(v & 31), if format == FORMAT_16BPP_ARGB1555 && v & 0x8000 == 0 { 0 } else { 255 })
            };
            a << 24 | r << 16 | g << 8 | b
        }
        FORMAT_8BPP_INDEXED => row.get(x).and_then(|&i| palette.get(i as usize)).copied().unwrap_or(0xFF00_0000),
        _ => 0,
    }
}

/// Bytes a row of `width` pixels takes in `format`, padded to 4.
pub fn stride_of(width: u32, format: u32) -> usize {
    ((width as usize * bits_per_pixel(format) as usize).div_ceil(8) + 3) & !3
}

// ── Decoding ─────────────────────────────────────────────────────────────

/// Decode a PNG, JPEG, BMP, ICO, GIF, TIFF or EMF file.
pub fn decode(bytes: &[u8]) -> Option<Bitmap> {
    if super::gif::is_gif(bytes) {
        return super::gif::decode(bytes);
    }
    if super::tiff::is_tiff(bytes) {
        return super::tiff::decode(bytes);
    }
    if super::metafile::is_emf(bytes) {
        return super::metafile::decode(bytes);
    }
    if crate::win32::png::is_png(bytes) {
        let rgba = crate::win32::png::decode(bytes)?;
        // An alpha channel (grey or colour with alpha), or transparency.
        let colour = bytes.get(25).copied().unwrap_or(6);
        let alpha = colour == 4 || colour == 6 || rgba.pixels.iter().any(|p| p[3] != 255);
        let pixels = rgba.pixels.iter().map(|&[r, g, b, a]| (a as u32) << 24 | (r as u32) << 16 | (g as u32) << 8 | b as u32).collect();
        let mut bitmap = Bitmap::new(rgba.width, rgba.height, if alpha { FORMAT_32BPP_ARGB } else { FORMAT_24BPP_RGB }, pixels);
        bitmap.raw_format = RAW_PNG;
        return Some(bitmap);
    }
    if crate::win32::jpeg::is_jpeg(bytes) {
        let surface = crate::win32::jpeg::decode(bytes)?;
        let pixels = surface.pixels.iter().map(|&p| p | 0xFF00_0000).collect();
        let mut bitmap = Bitmap::new(surface.width as u32, surface.height as u32, FORMAT_24BPP_RGB, pixels);
        bitmap.raw_format = RAW_JPEG;
        bitmap.properties = super::exif::from_jpeg(bytes);
        bitmap.jpeg = super::jpegenc::layout_of(bytes);
        return Some(bitmap);
    }
    if bytes.starts_with(b"BM") {
        return decode_bmp(bytes);
    }
    if bytes.len() >= 6 && bytes[0..4] == [0, 0, 1, 0] {
        return decode_ico(bytes);
    }
    None
}

fn u16_at(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 2).map_or(0, |s| u16::from_le_bytes([s[0], s[1]]) as u32)
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4).map_or(0, |s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn decode_bmp(bytes: &[u8]) -> Option<Bitmap> {
    let header = 14;
    let bpp = u16_at(bytes, header + 14);
    let compression = u32_at(bytes, header + 16);
    let size = u32_at(bytes, header);
    // 32-bit pixels keep their alpha when there is any (BI_RGB or
    // BI_BITFIELDS with an alpha mask, as GDI+ writes them).
    if bpp == 32 && size >= 40 && (compression == 0 || compression == 3) {
        let w = u32_at(bytes, header + 4) as i32;
        let h = u32_at(bytes, header + 8) as i32;
        let offset = u32_at(bytes, 10) as usize;
        let (width, height) = (w.unsigned_abs(), h.unsigned_abs());
        if width == 0 || height == 0 || width > 16384 || height > 16384 {
            return None;
        }
        // The file holds every pixel (16384 x 16384 is 1 GiB of pixels
        // from a file of 60 bytes, #352).
        let end = (width as usize * height as usize).checked_mul(4).and_then(|n| n.checked_add(offset));
        if end.is_none_or(|end| end > bytes.len()) {
            return None;
        }
        let mut pixels = vec![0u32; (width * height) as usize];
        for y in 0..height {
            let src_row = if h > 0 { height - 1 - y } else { y };
            for x in 0..width {
                let at = offset + (src_row * width + x) as usize * 4;
                pixels[(y * width + x) as usize] = u32_at(bytes, at);
            }
        }
        let alpha = pixels.iter().any(|p| p >> 24 != 0);
        let mut bitmap = Bitmap::new(width, height, if alpha { FORMAT_32BPP_ARGB } else { FORMAT_32BPP_RGB }, pixels);
        bitmap.raw_format = RAW_BMP;
        return Some(bitmap);
    }
    let surface = crate::win32::gdi::surface_from_bmp_file(bytes)?;
    let pixels = surface.pixels.iter().map(|&p| p | 0xFF00_0000).collect();
    let mut bitmap = Bitmap::new(surface.width as u32, surface.height as u32, if bpp == 32 { FORMAT_32BPP_RGB } else { FORMAT_24BPP_RGB }, pixels);
    bitmap.raw_format = RAW_BMP;
    Some(bitmap)
}

/// The largest, deepest image of an icon file.
fn decode_ico(bytes: &[u8]) -> Option<Bitmap> {
    let count = u16_at(bytes, 4) as usize;
    let best = (0..count)
        .map(|i| 6 + i * 16)
        .filter(|&e| e + 16 <= bytes.len())
        .max_by_key(|&e| {
            let w = if bytes[e] == 0 { 256 } else { bytes[e] as u32 };
            (w, u16_at(bytes, e + 6))
        })?;
    let (size, offset) = (u32_at(bytes, best + 8) as usize, u32_at(bytes, best + 12) as usize);
    let data = bytes.get(offset..offset.checked_add(size)?)?;
    let mut bitmap = if crate::win32::png::is_png(data) {
        let mut b = decode(data)?;
        b.format = FORMAT_32BPP_ARGB;
        b
    } else if u16_at(data, 14) == 32 {
        let w = u32_at(data, 4);
        let h = u32_at(data, 8) / 2;
        let header = u32_at(data, 0) as usize;
        // The icon's data holds every pixel: its sizes are the file's, and
        // w * h overflowed (#352).
        let end = (w as usize).checked_mul(h as usize).and_then(|n| n.checked_mul(4)).and_then(|n| n.checked_add(header));
        if w == 0 || h == 0 || !fits(w, h) || end.is_none_or(|end| end > data.len()) {
            return None;
        }
        let mut pixels = vec![0u32; (w * h) as usize];
        for y in 0..h {
            for x in 0..w {
                pixels[(y * w + x) as usize] = u32_at(data, header + (((h - 1 - y) * w + x) * 4) as usize);
            }
        }
        Bitmap::new(w, h, FORMAT_32BPP_ARGB, pixels)
    } else {
        let image = crate::win32::icon::decode_dib(data)?;
        let pixels = image.pixels.iter().map(|p| p.map_or(0, |rgb| 0xFF00_0000 | rgb)).collect();
        Bitmap::new(image.width as u32, image.height as u32, FORMAT_32BPP_ARGB, pixels)
    };
    bitmap.raw_format = RAW_ICON;
    Some(bitmap)
}

// ── Encoding ─────────────────────────────────────────────────────────────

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

fn png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], body: &[u8]) {
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(body);
    let crc = crate::archive::crc32::crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// A PNG file of the bitmap: RGBA when it has alpha, else RGB.
pub fn encode_png(bitmap: &Bitmap) -> Vec<u8> {
    let alpha = has_alpha(bitmap.format);
    let mut raw = Vec::with_capacity((bitmap.width as usize * 4 + 1) * bitmap.height as usize);
    for row in bitmap.pixels.chunks(bitmap.width.max(1) as usize) {
        raw.push(0);
        for &p in row {
            raw.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
            if alpha {
                raw.push((p >> 24) as u8);
            }
        }
    }
    let mut zlib = vec![0x78, 0x9C];
    zlib.extend(crate::archive::deflate::deflate(&raw, 6));
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&bitmap.width.to_be_bytes());
    ihdr.extend_from_slice(&bitmap.height.to_be_bytes());
    ihdr.extend_from_slice(&[8, if alpha { 6 } else { 2 }, 0, 0, 0]);
    png_chunk(&mut out, b"IHDR", &ihdr);
    png_chunk(&mut out, b"IDAT", &zlib);
    png_chunk(&mut out, b"IEND", &[]);
    out
}

/// A BMP file of the bitmap: 32 bits a pixel with alpha, else 24.
pub fn encode_bmp(bitmap: &Bitmap) -> Vec<u8> {
    let alpha = has_alpha(bitmap.format);
    let format = if alpha { FORMAT_32BPP_ARGB } else { FORMAT_24BPP_RGB };
    let stride = stride_of(bitmap.width, format);
    let rows = bitmap.encode_rows((0, 0, bitmap.width, bitmap.height), format, stride);
    let image_size = stride * bitmap.height as usize;
    let mut out = Vec::with_capacity(54 + image_size);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&((54 + image_size) as u32).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(bitmap.width as i32).to_le_bytes());
    out.extend_from_slice(&(bitmap.height as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(if alpha { 32u16 } else { 24 }).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(image_size as u32).to_le_bytes());
    out.extend_from_slice(&3780u32.to_le_bytes());
    out.extend_from_slice(&3780u32.to_le_bytes());
    out.extend_from_slice(&[0; 8]);
    for y in (0..bitmap.height as usize).rev() {
        out.extend_from_slice(&rows[y * stride..(y + 1) * stride]);
    }
    out
}

/// What a program asks of an encoder (EncoderParameters).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Params {
    pub quality: Option<u32>,
    pub compression: Option<u32>,
    pub save_flag: Option<u32>,
    /// EncoderTransformation: an EncoderValue from TransformRotate90 (13)
    /// to TransformFlipVertical (17).
    pub transform: Option<u32>,
    /// EncoderRenderMethod RenderProgressive or EncoderScanMethod
    /// ScanMethodInterlaced.
    pub progressive: bool,
    /// EncoderLuminanceTable, EncoderChrominanceTable (natural order).
    pub tables: [Option<[u16; 64]>; 2],
}

/// EncoderValue: the SaveFlag values.
pub const SAVE_MULTI_FRAME: u32 = 18;
pub const SAVE_LAST_FRAME: u32 = 19;
pub const SAVE_FLUSH: u32 = 20;
/// EncoderValueFrameDimensionTime and EncoderValueFrameDimensionPage:
/// SaveAddImage's "another frame".
pub const SAVE_FRAME_TIME: u32 = 21;
pub const SAVE_FRAME_PAGE: u32 = 23;

/// The file of the bitmap for an encoder CLSID.
pub fn encode(bitmap: &Bitmap, clsid: &[u8], params: &Params) -> Option<Vec<u8>> {
    if clsid == CLSID_PNG {
        Some(encode_png(bitmap))
    } else if clsid == CLSID_BMP {
        Some(encode_bmp(bitmap))
    } else if clsid == CLSID_JPEG {
        let exif = super::exif::to_tiff(&bitmap.properties);
        // Turned or flipped as EncoderTransformation says.
        let turned;
        let input = match params.transform.and_then(transform_kind) {
            Some(kind) => {
                turned = super::api::rotate_flip(bitmap, kind);
                &turned
            }
            None => bitmap,
        };
        Some(super::jpegenc::encode_with(input, &jpeg_options(bitmap, params), exif.as_deref()))
    } else if clsid == CLSID_GIF {
        Some(super::gif::encode(bitmap))
    } else if clsid == CLSID_TIFF {
        Some(super::tiff::encode(&[bitmap], params.compression != Some(super::tiff::COMPRESSION_NONE)))
    } else {
        None
    }
}

/// RotateFlipType for an EncoderTransformation value.
fn transform_kind(value: u32) -> Option<u32> {
    match value {
        13 => Some(1),
        14 => Some(2),
        15 => Some(3),
        16 => Some(4),
        17 => Some(6),
        _ => None,
    }
}

/// How a JPEG save lays its file out. A transformation of a picture read
/// from a JPEG is lossless in GDI+: the file keeps its sampling, scan
/// order and tables. Otherwise it is baseline 4:2:0 at the quality asked
/// (75 by default), progressive when the render or scan method asks, with
/// the program's own tables when it gives them.
fn jpeg_options(bitmap: &Bitmap, params: &Params) -> super::jpegenc::Options {
    let mut opts = super::jpegenc::Options { quality: params.quality.unwrap_or(super::jpegenc::DEFAULT_QUALITY), ..Default::default() };
    if params.transform.and_then(transform_kind).is_some() {
        if let Some(source) = &bitmap.jpeg {
            opts = source.clone();
        }
    }
    opts.progressive |= params.progressive;
    for (i, table) in params.tables.iter().enumerate() {
        if let Some(t) = table {
            let mut both = opts.tables.unwrap_or([super::jpegenc::scaled(&super::jpegenc::LUMINANCE, opts.quality), super::jpegenc::scaled(&super::jpegenc::CHROMINANCE, opts.quality)]);
            both[i] = *t;
            opts.tables = Some(both);
        }
    }
    opts
}

/// The frames an image has along its dimension (1 when it has none).
pub fn frame_count(bitmap: &Bitmap) -> usize {
    bitmap.frames.len().max(1)
}

/// Show another of the bitmap's frames.
pub fn select_frame(bitmap: &mut Bitmap, index: usize) -> bool {
    if index >= frame_count(bitmap) {
        return false;
    }
    if bitmap.frames.is_empty() {
        return true;
    }
    let frames = core::mem::take(&mut bitmap.frames);
    let mut shown = frames[index].clone();
    shown.frames = frames;
    shown.active = index;
    *bitmap = shown;
    true
}

/// ImageCodecInfo records for `codecs` and the strings and signatures
/// after them, for a buffer at `base` (pointers are `ptr` bytes).
pub fn codec_info(codecs: &[Codec], base: u64, ptr: usize) -> Vec<u8> {
    let record = if ptr == 8 { 104 } else { 76 };
    let mut tail: Vec<u8> = Vec::new();
    let tail_base = base + (record * codecs.len()) as u64;
    let mut records = Vec::new();
    let put_ptr = |out: &mut Vec<u8>, value: u64| {
        if ptr == 8 {
            out.extend_from_slice(&value.to_le_bytes());
        } else {
            out.extend_from_slice(&(value as u32).to_le_bytes());
        }
    };
    for codec in codecs {
        let add_str = |tail: &mut Vec<u8>, s: &str| -> u64 {
            let at = tail_base + tail.len() as u64;
            for u in s.encode_utf16().chain([0]) {
                tail.extend_from_slice(&u.to_le_bytes());
            }
            at
        };
        let strings = [add_str(&mut tail, codec.name), add_str(&mut tail, "gdiplus.dll"), add_str(&mut tail, codec.description), add_str(&mut tail, codec.extensions), add_str(&mut tail, codec.mime)];
        let sig = tail_base + tail.len() as u64;
        tail.extend_from_slice(codec.signature);
        let mask = tail_base + tail.len() as u64;
        tail.extend(core::iter::repeat_n(0xFFu8, codec.signature.len()));
        while tail.len() % 8 != 0 {
            tail.push(0);
        }
        let mut r = Vec::with_capacity(record);
        r.extend_from_slice(&codec.clsid);
        r.extend_from_slice(&codec.format);
        for s in strings {
            put_ptr(&mut r, s);
        }
        // Flags: encoder/decoder, built in, supports bitmaps.
        r.extend_from_slice(&codec.flags.to_le_bytes());
        r.extend_from_slice(&1u32.to_le_bytes());
        r.extend_from_slice(&1u32.to_le_bytes());
        r.extend_from_slice(&(codec.signature.len() as u32).to_le_bytes());
        put_ptr(&mut r, sig);
        put_ptr(&mut r, mask);
        r.resize(record, 0);
        records.extend(r);
    }
    records.extend(tail);
    records
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;

    fn sample() -> Bitmap {
        Bitmap::new(3, 2, FORMAT_32BPP_ARGB, vec![0xFFFF_0000, 0x8000_FF00, 0x0000_0000, 0xFF00_00FF, 0xFF12_3456, 0x40FF_FFFF])
    }

    #[test]
    fn png_files_round_trip() {
        let b = sample();
        let png = encode_png(&b);
        let back = decode(&png).expect("our PNG decodes");
        assert_eq!(back.pixels, b.pixels);
        assert_eq!(back.format, FORMAT_32BPP_ARGB);
        assert_eq!(back.raw_format, RAW_PNG);
        // Without alpha: RGB.
        let opaque = Bitmap::new(2, 1, FORMAT_24BPP_RGB, vec![0x0011_2233, 0x0044_5566]);
        let back = decode(&encode_png(&opaque)).unwrap();
        assert_eq!(back.format, FORMAT_24BPP_RGB);
        assert_eq!(back.pixels, [0xFF11_2233, 0xFF44_5566]);
    }

    #[test]
    fn bmp_files_round_trip_with_alpha() {
        let b = sample();
        let back = decode(&encode_bmp(&b)).expect("our BMP decodes");
        assert_eq!(back.pixels, b.pixels);
        assert_eq!(back.raw_format, RAW_BMP);
        let opaque = Bitmap::new(3, 1, FORMAT_24BPP_RGB, vec![0x11_2233, 0x44_5566, 0x77_8899]);
        let back = decode(&encode_bmp(&opaque)).unwrap();
        assert_eq!(back.pixels, [0xFF11_2233, 0xFF44_5566, 0xFF77_8899]);
        assert_eq!(back.format, FORMAT_24BPP_RGB);
    }

    #[test]
    fn a_bmp_or_icon_whose_sizes_the_file_cannot_hold_is_not_decoded() {
        // #352: a 32-bit BMP that says 16384 x 16384 (1 GiB of pixels) in
        // a file of a few dozen bytes.
        let mut bmp = encode_bmp(&sample());
        assert!(decode(&bmp).is_some());
        bmp[18..22].copy_from_slice(&16384u32.to_le_bytes());
        bmp[22..26].copy_from_slice(&16384u32.to_le_bytes());
        assert!(decode(&bmp).is_none());
        // An icon of one 32-bit DIB: 2 x 2 decodes, sizes past its data or
        // whose product overflows do not.
        let icon = |w: u32, h: u32| {
            let mut f = vec![0, 0, 1, 0, 1, 0, 2, 2, 0, 0, 1, 0, 32, 0];
            let mut dib = vec![0u8; 40];
            dib[0..4].copy_from_slice(&40u32.to_le_bytes());
            dib[4..8].copy_from_slice(&w.to_le_bytes());
            dib[8..12].copy_from_slice(&(h.wrapping_mul(2)).to_le_bytes());
            dib[14..16].copy_from_slice(&32u16.to_le_bytes());
            dib.extend_from_slice(&[0xFF; 16]);
            f.extend_from_slice(&(dib.len() as u32).to_le_bytes());
            f.extend_from_slice(&22u32.to_le_bytes());
            f.extend_from_slice(&dib);
            f
        };
        assert_eq!(decode(&icon(2, 2)).expect("decoded").pixels, [0xFFFF_FFFF; 4]);
        assert!(decode(&icon(0x1_0000, 0x1_0000 / 2)).is_none());
        assert!(decode(&icon(0x7FFF_FFFF, 0x4000_0000)).is_none());
        assert!(decode(&icon(4096, 4096)).is_none());
    }

    #[test]
    fn a_bitmap_larger_than_a_surface_is_not_made() {
        // #352: GdipCreateBitmapFromScan0 and friends take sizes of up to
        // 32768 x 32768, 4 GiB of pixels.
        assert!(Bitmap::try_blank(32768, 32768, FORMAT_32BPP_ARGB).is_none());
        assert!(fits(8192, 8192) && !fits(8193, 8192) && !fits(u32::MAX, u32::MAX));
        assert!(Bitmap::try_blank(64, 64, FORMAT_32BPP_ARGB).is_some());
        let b = Bitmap::blank(32768, 32768, FORMAT_32BPP_ARGB);
        assert_eq!((b.width, b.height, b.pixels.len()), (0, 0, 0));
    }

    #[test]
    fn lockbits_formats_convert_both_ways() {
        let mut b = sample();
        let rect = (0, 0, 3, 2);
        let rows = b.encode_rows(rect, FORMAT_24BPP_RGB, stride_of(3, FORMAT_24BPP_RGB));
        assert_eq!(stride_of(3, FORMAT_24BPP_RGB), 12);
        assert_eq!(&rows[0..3], &[0, 0, 0xFF], "BGR");
        let pargb = b.encode_rows(rect, FORMAT_32BPP_PARGB, 12);
        assert_eq!(u32::from_le_bytes(pargb[4..8].try_into().unwrap()), 0x8000_8000, "premultiplied");
        // Writing premultiplied pixels back gives straight ones.
        b.decode_rows((1, 0, 1, 1), FORMAT_32BPP_PARGB, 4, &0x8040_0000u32.to_le_bytes());
        assert_eq!(b.get(1, 0), Some(0x8080_0000));
        let rgb565 = b.encode_rows((0, 0, 1, 1), FORMAT_16BPP_RGB565, 4);
        assert_eq!(u16::from_le_bytes([rgb565[0], rgb565[1]]), 0xF800);
        let mut c = Bitmap::blank(1, 1, FORMAT_24BPP_RGB);
        assert_eq!(c.get(0, 0), Some(0xFF00_0000), "opaque black without alpha");
        c.decode_rows((0, 0, 1, 1), FORMAT_32BPP_ARGB, 4, &0x0012_3456u32.to_le_bytes());
        assert_eq!(c.get(0, 0), Some(0xFF12_3456), "alpha ignored");
    }

    #[test]
    fn icons_give_their_largest_image() {
        // An ICO with a 2x1 32-bit image.
        let mut dib = Vec::new();
        dib.extend_from_slice(&40u32.to_le_bytes());
        dib.extend_from_slice(&2i32.to_le_bytes());
        dib.extend_from_slice(&2i32.to_le_bytes());
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&32u16.to_le_bytes());
        dib.extend_from_slice(&[0; 24]);
        dib.extend_from_slice(&0x80FF_0000u32.to_le_bytes());
        dib.extend_from_slice(&0xFF00_FF00u32.to_le_bytes());
        dib.extend_from_slice(&[0; 4]);
        let mut ico = vec![0, 0, 1, 0, 1, 0, 2, 1, 0, 0, 1, 0, 32, 0];
        ico.extend_from_slice(&(dib.len() as u32).to_le_bytes());
        ico.extend_from_slice(&22u32.to_le_bytes());
        ico.extend(dib);
        let b = decode(&ico).expect("an icon");
        assert_eq!((b.width, b.height), (2, 1));
        assert_eq!(b.pixels, [0x80FF_0000, 0xFF00_FF00]);
        assert_eq!(b.raw_format, RAW_ICON);
    }

    #[test]
    fn codec_records_point_at_their_strings() {
        let info = codec_info(ENCODERS, 0x1000, 4);
        assert_eq!(&info[0..16], &CLSID_BMP);
        assert_eq!(&info[76..92], &CLSID_JPEG);
        assert_eq!(&info[4 * 76..4 * 76 + 16], &CLSID_PNG);
        let name = u32_at(&info, 32) as usize - 0x1000;
        let units: Vec<u16> = info[name..].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
        assert_eq!(String::from_utf16_lossy(&units), "Built-in BMP Codec");
        let mime = u32_at(&info, 4 * 76 + 48) as usize - 0x1000;
        let units: Vec<u16> = info[mime..].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
        assert_eq!(String::from_utf16_lossy(&units), "image/png");
        assert_eq!(u32_at(&info, 52), 0x10005, "an encoder of bitmaps, built in");
        let wide = codec_info(ENCODERS, 0x1000, 8);
        assert_eq!(&wide[104..120], &CLSID_JPEG);
    }
}
