//! The pixels of Direct3D 11's video processor (#391): the YUV formats a
//! texture may have (NV12, P010, P016, YUY2, AYUV), colour spaces, and
//! what ID3D11VideoContext::VideoProcessorBlt does with a stream: read
//! its source rectangle, convert it to RGB, rotate, mirror and scale it
//! into its destination rectangle, fill the rest of the output's target
//! rectangle with the background colour, and write the output's format
//! (RGB, or YUV again) in the output's colour space.
//!
//! Firefox's DCSurfaceVideo fills a swap chain made for a composition
//! surface handle so, each video frame: an NV12 texture in, BGRA out.
//!
//! A texture of a planar format (NV12, P010, P016) keeps its chroma
//! plane after its luma plane, at the same row pitch and half as tall,
//! as a mapped NV12 texture is laid out on Windows: its rows are
//! `rows` long.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::format;

pub const AYUV: u32 = 100;
pub const NV12: u32 = 103;
pub const P010: u32 = 104;
pub const P016: u32 = 105;
pub const YUY2: u32 = 107;

/// Whether `format` is one of the YUV formats OTW keeps.
pub fn is_yuv(format: u32) -> bool {
    matches!(format, AYUV | NV12 | P010 | P016 | YUY2)
}

/// Whether the chroma of `format` is a plane of its own after the luma.
pub fn is_planar(format: u32) -> bool {
    matches!(format, NV12 | P010 | P016)
}

/// Bytes of an element of a YUV format: a luma sample of a planar one
/// (its chroma rows hold a Cb, Cr pair in two), half a YUY2 macropixel,
/// an AYUV texel.
pub fn element_size(format: u32) -> Option<usize> {
    match format {
        NV12 => Some(1),
        P010 | P016 | YUY2 => Some(2),
        AYUV => Some(4),
        _ => None,
    }
}

/// The rows a subresource of `height` texels takes: a planar format's
/// chroma rows follow its luma rows.
pub fn rows(format: u32, height: u32) -> u32 {
    if is_planar(format) {
        height + height.div_ceil(2)
    } else {
        height
    }
}

/// Whether a texture of `format` may be `width` x `height`: a planar or
/// 4:2:2 format's sides are even (Windows refuses others).
pub fn fits(format: u32, width: u32, height: u32) -> bool {
    match format {
        NV12 | P010 | P016 => width % 2 == 0 && height % 2 == 0,
        YUY2 => width % 2 == 0,
        _ => true,
    }
}

/// The YCbCr to RGB matrix of a colour space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Matrix {
    Bt601,
    Bt709,
    Bt2020,
}

impl Matrix {
    /// Kr and Kb.
    fn k(self) -> (f64, f64) {
        match self {
            Matrix::Bt601 => (0.299, 0.114),
            Matrix::Bt709 => (0.2126, 0.0722),
            Matrix::Bt2020 => (0.2627, 0.0593),
        }
    }
}

/// How a stream's or the output's values are read and written: the
/// YCbCr matrix, and whether YCbCr and RGB values use the whole range
/// of their bits (0-255) or studio range (16-235, chroma 16-240).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorSpace {
    pub matrix: Matrix,
    pub ycbcr_full: bool,
    pub rgb_full: bool,
}

impl Default for ColorSpace {
    /// A D3D11_VIDEO_PROCESSOR_COLOR_SPACE of all zeros: BT.601 studio
    /// YCbCr, full-range RGB.
    fn default() -> Self {
        ColorSpace::from_legacy(0)
    }
}

impl ColorSpace {
    /// D3D11_VIDEO_PROCESSOR_COLOR_SPACE's bits: Usage (0), RGB_Range
    /// (1: 16-235), YCbCr_Matrix (2: BT.709), YCbCr_xvYCC (3),
    /// Nominal_Range (4-5: 1 16-235, 2 0-255, 0 undefined, which is
    /// studio range).
    pub fn from_legacy(bits: u32) -> Self {
        ColorSpace {
            matrix: if bits & 4 != 0 { Matrix::Bt709 } else { Matrix::Bt601 },
            ycbcr_full: (bits >> 4) & 3 == 2,
            rgb_full: bits & 2 == 0,
        }
    }

    /// A DXGI_COLOR_SPACE_TYPE (VideoProcessorSetStreamColorSpace1 and
    /// SetOutputColorSpace1); None for the reserved and custom ones.
    pub fn from_dxgi(space: u32) -> Option<Self> {
        use Matrix::*;
        // (matrix, full range)
        let (matrix, full) = match space {
            0 | 1 => (Bt709, true),
            2 | 20 => (Bt709, false),
            3 | 14 | 21 => (Bt2020, false),
            5 | 7 => (Bt601, true),
            6 => (Bt601, false),
            8 | 22 => (Bt709, false),
            9 => (Bt709, true),
            10 | 13 | 15 | 16 | 18 | 23 | 24 => (Bt2020, false),
            11 | 12 | 17 | 19 => (Bt2020, true),
            _ => return None,
        };
        Some(ColorSpace { matrix, ycbcr_full: full, rgb_full: full })
    }

    /// Whether the DXGI colour space is an RGB one (else YCbCr).
    pub fn dxgi_is_rgb(space: u32) -> bool {
        matches!(space, 0..=3 | 12 | 14 | 17 | 20 | 21)
    }
}

/// YCbCr codes of `bits` bits as R'G'B' in [0, 1] (not clamped).
pub fn to_rgb(y: u32, cb: u32, cr: u32, bits: u32, cs: ColorSpace) -> [f64; 3] {
    let (y, cb, cr) = (f64::from(y), f64::from(cb), f64::from(cr));
    let mid = f64::from(1u32 << (bits - 1));
    let (y, pb, pr) = if cs.ycbcr_full {
        let max = ((1u64 << bits) - 1) as f64;
        (y / max, (cb - mid) / max, (cr - mid) / max)
    } else {
        let step = f64::from(1u32 << (bits - 8));
        ((y - 16.0 * step) / (219.0 * step), (cb - mid) / (224.0 * step), (cr - mid) / (224.0 * step))
    };
    let (kr, kb) = cs.matrix.k();
    let r = y + 2.0 * (1.0 - kr) * pr;
    let b = y + 2.0 * (1.0 - kb) * pb;
    let g = (y - kr * r - kb * b) / (1.0 - kr - kb);
    [r, g, b]
}

/// R'G'B' in [0, 1] as YCbCr codes of `bits` bits.
pub fn from_rgb(rgb: [f64; 3], bits: u32, cs: ColorSpace) -> [u32; 3] {
    let [r, g, b] = rgb.map(|v| v.clamp(0.0, 1.0));
    let (kr, kb) = cs.matrix.k();
    let y = kr * r + (1.0 - kr - kb) * g + kb * b;
    let pb = (b - y) / (2.0 * (1.0 - kb));
    let pr = (r - y) / (2.0 * (1.0 - kr));
    let max = ((1u64 << bits) - 1) as f64;
    let mid = f64::from(1u32 << (bits - 1));
    let code = |v: f64| (v + 0.5).floor().clamp(0.0, max) as u32;
    if cs.ycbcr_full {
        [code(y * max), code(mid + pb * max), code(mid + pr * max)]
    } else {
        let step = f64::from(1u32 << (bits - 8));
        [code((16.0 + 219.0 * y) * step), code(mid + 224.0 * step * pb), code(mid + 224.0 * step * pr)]
    }
}

/// A texture's level as the video processor reads or writes it: its
/// format, size in texels and bytes (rows of `width` elements, a planar
/// format's chroma rows after its luma rows).
pub struct Surface<'a> {
    pub format: u32,
    pub width: u32,
    pub height: u32,
    pub data: &'a [u8],
}

pub struct SurfaceMut<'a> {
    pub format: u32,
    pub width: u32,
    pub height: u32,
    pub data: &'a mut [u8],
}

fn u16_at(data: &[u8], at: usize) -> u32 {
    data.get(at..at + 2).map_or(0, |b| u32::from(u16::from_le_bytes([b[0], b[1]])))
}

fn byte_at(data: &[u8], at: usize) -> u32 {
    data.get(at).map_or(0, |&b| u32::from(b))
}

/// The YCbCr codes at (x, y) of a YUV surface, their bits, and alpha.
fn ycbcr_at(s: &Surface, x: u32, y: u32) -> ([u32; 3], u32, f64) {
    let (w, h) = (s.width as usize, s.height as usize);
    let (x, y) = (x as usize, y as usize);
    match s.format {
        NV12 => {
            let chroma = (h + y / 2) * w + (x / 2) * 2;
            ([byte_at(s.data, y * w + x), byte_at(s.data, chroma), byte_at(s.data, chroma + 1)], 8, 1.0)
        }
        P010 | P016 => {
            let shift = if s.format == P010 { 6 } else { 0 };
            let chroma = ((h + y / 2) * w + (x / 2) * 2) * 2;
            let codes = [u16_at(s.data, (y * w + x) * 2), u16_at(s.data, chroma), u16_at(s.data, chroma + 2)];
            (codes.map(|c| c >> shift), if s.format == P010 { 10 } else { 16 }, 1.0)
        }
        YUY2 => {
            // Y0 U Y1 V
            let pair = y * w * 2 + (x / 2) * 4;
            let luma = byte_at(s.data, pair + if x % 2 == 0 { 0 } else { 2 });
            ([luma, byte_at(s.data, pair + 1), byte_at(s.data, pair + 3)], 8, 1.0)
        }
        // V U Y A
        _ => {
            let at = (y * w + x) * 4;
            ([byte_at(s.data, at + 2), byte_at(s.data, at + 1), byte_at(s.data, at)], 8, byte_at(s.data, at + 3) as f64 / 255.0)
        }
    }
}

/// The colour at texel (x, y) of a surface as full-range R'G'B'A.
fn texel(s: &Surface, x: u32, y: u32, cs: ColorSpace) -> [f64; 4] {
    if is_yuv(s.format) {
        let (codes, bits, alpha) = ycbcr_at(s, x, y);
        let [r, g, b] = to_rgb(codes[0], codes[1], codes[2], bits, cs);
        return [r, g, b, alpha];
    }
    let Some(size) = format::size(s.format).map(|n| n as usize) else { return [0.0, 0.0, 0.0, 1.0] };
    let at = (y as usize * s.width as usize + x as usize) * size;
    let Some(bytes) = s.data.get(at..at + size) else { return [0.0, 0.0, 0.0, 1.0] };
    let [r, g, b, a] = format::read_f32(unorm(s.format), bytes).map(f64::from);
    let expand = |v: f64| if cs.rgb_full { v } else { (v * 255.0 - 16.0) / 219.0 };
    [expand(r), expand(g), expand(b), a]
}

/// An sRGB format's UNORM twin: video values are already gamma-encoded.
fn unorm(format: u32) -> u32 {
    match format {
        format::B8G8R8A8_UNORM_SRGB => format::B8G8R8A8_UNORM,
        format::R8G8B8A8_UNORM_SRGB => format::R8G8B8A8_UNORM,
        format::B8G8R8X8_UNORM_SRGB => format::B8G8R8X8_UNORM,
        other => other,
    }
}

/// Whether the video processor reads or writes `format`.
pub fn supported(format: u32) -> bool {
    is_yuv(format)
        || matches!(
            format,
            format::B8G8R8A8_UNORM
                | format::B8G8R8X8_UNORM
                | format::R8G8B8A8_UNORM
                | format::B8G8R8A8_UNORM_SRGB
                | format::R8G8B8A8_UNORM_SRGB
                | format::R10G10B10A2_UNORM
                | format::R16G16B16A16_FLOAT
        )
}

/// A rectangle, right and bottom exclusive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Rect { left, top, right, bottom }
    }

    fn of(width: u32, height: u32) -> Self {
        Rect::new(0, 0, width as i32, height as i32)
    }

    fn width(&self) -> i32 {
        self.right - self.left
    }

    fn height(&self) -> i32 {
        self.bottom - self.top
    }

    fn is_empty(&self) -> bool {
        self.width() <= 0 || self.height() <= 0
    }

    fn intersect(&self, other: &Rect) -> Rect {
        Rect::new(self.left.max(other.left), self.top.max(other.top), self.right.min(other.right), self.bottom.min(other.bottom))
    }
}

/// D3D11_VIDEO_PROCESSOR_ALPHA_FILL_MODE.
pub const ALPHA_OPAQUE: u32 = 0;
pub const ALPHA_BACKGROUND: u32 = 1;
pub const ALPHA_DESTINATION: u32 = 2;
pub const ALPHA_SOURCE_STREAM: u32 = 3;

/// A stream's settings for a Blt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stream {
    /// The part of the input it shows (None: all of it).
    pub source: Option<Rect>,
    /// Where in the output it goes (None: the whole output).
    pub dest: Option<Rect>,
    pub color_space: ColorSpace,
    /// D3D11_VIDEO_PROCESSOR_ROTATION: 0, 1 (90 degrees clockwise), 2
    /// (180), 3 (270).
    pub rotation: u32,
    pub flip_horizontal: bool,
    pub flip_vertical: bool,
    /// Its planar alpha (VideoProcessorSetStreamAlpha), 1 when off.
    pub alpha: f64,
}

impl Default for Stream {
    fn default() -> Self {
        Stream { source: None, dest: None, color_space: ColorSpace::default(), rotation: 0, flip_horizontal: false, flip_vertical: false, alpha: 1.0 }
    }
}

/// The output's settings for a Blt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Output {
    /// The part of the output the Blt writes (None: all of it).
    pub target: Option<Rect>,
    /// The background colour, full-range R'G'B'A.
    pub background: [f64; 4],
    pub color_space: ColorSpace,
    pub alpha_fill: u32,
}

impl Default for Output {
    fn default() -> Self {
        Output { target: None, background: [0.0, 0.0, 0.0, 1.0], color_space: ColorSpace::default(), alpha_fill: ALPHA_OPAQUE }
    }
}

/// Where the stream's source texel centre for the destination texel
/// `(x, y)` is, in texels of the source rectangle (a texel's centre at
/// i + 0.5): rotation and mirroring turn the destination first.
fn source_position(stream: &Stream, dest: &Rect, source: &Rect, x: i32, y: i32) -> (f64, f64) {
    let (dw, dh) = (f64::from(dest.width()), f64::from(dest.height()));
    let mut cx = f64::from(x - dest.left) + 0.5;
    let mut cy = f64::from(y - dest.top) + 0.5;
    if stream.flip_horizontal {
        cx = dw - cx;
    }
    if stream.flip_vertical {
        cy = dh - cy;
    }
    // (along the source's x, its length; along its y, its length)
    let ((u, ul), (v, vl)) = match stream.rotation & 3 {
        // The input turned 90 degrees clockwise: its left column is the
        // output's top row, right to left.
        1 => ((cy, dh), (dw - cx, dw)),
        2 => ((dw - cx, dw), (dh - cy, dh)),
        3 => ((dh - cy, dh), (cx, dw)),
        _ => ((cx, dw), (cy, dh)),
    };
    // Scaled in this order (a product first), a 1:1 Blt lands on the
    // texel centres exactly.
    (u * f64::from(source.width()) / ul, v * f64::from(source.height()) / vl)
}

/// VideoProcessorBlt of one stream from `input` into `output`.
pub fn blt(input: &Surface, stream: &Stream, out: &mut SurfaceMut, settings: &Output) {
    let whole = Rect::of(out.width, out.height);
    let target = settings.target.unwrap_or(whole).intersect(&whole);
    if target.is_empty() {
        return;
    }
    let dest = stream.dest.unwrap_or(whole);
    let source = stream.source.unwrap_or(Rect::of(input.width, input.height)).intersect(&Rect::of(input.width, input.height));
    let shown = if source.is_empty() { Rect::default() } else { dest.intersect(&target) };

    // The source rectangle in full-range R'G'B'A.
    let (sw, sh) = (source.width().max(0) as usize, source.height().max(0) as usize);
    let mut colours = Vec::with_capacity(sw * sh);
    for y in 0..sh {
        for x in 0..sw {
            colours.push(texel(input, (source.left + x as i32) as u32, (source.top + y as i32) as u32, stream.color_space));
        }
    }
    // Bilinear between the four texels round a position (texel centres
    // at i + 0.5), clamped to the source rectangle's edges.
    let sample = |u: f64, v: f64| -> [f64; 4] {
        let (fx, fy) = ((u - 0.5).clamp(0.0, (sw - 1) as f64), (v - 0.5).clamp(0.0, (sh - 1) as f64));
        let (x0, y0) = (fx.floor() as usize, fy.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(sw - 1), (y0 + 1).min(sh - 1));
        let (tx, ty) = (fx - x0 as f64, fy - y0 as f64);
        let at = |x: usize, y: usize| colours[y * sw + x];
        let mut c = [0.0; 4];
        for (i, value) in c.iter_mut().enumerate() {
            let top = at(x0, y0)[i] * (1.0 - tx) + at(x1, y0)[i] * tx;
            let bottom = at(x0, y1)[i] * (1.0 - tx) + at(x1, y1)[i] * tx;
            *value = top * (1.0 - ty) + bottom * ty;
        }
        c
    };

    // The target rectangle's colours: the stream where it shows, the
    // background elsewhere.
    let (tw, th) = (target.width() as usize, target.height() as usize);
    let mut picture = vec![settings.background; tw * th];
    for y in shown.top..shown.bottom {
        for x in shown.left..shown.right {
            let (u, v) = source_position(stream, &dest, &source, x, y);
            let mut c = sample(u, v);
            c[3] = match settings.alpha_fill {
                ALPHA_BACKGROUND => settings.background[3],
                ALPHA_SOURCE_STREAM => c[3] * stream.alpha,
                _ => 1.0,
            };
            picture[(y - target.top) as usize * tw + (x - target.left) as usize] = c;
        }
    }
    if settings.alpha_fill == ALPHA_OPAQUE {
        for c in &mut picture {
            c[3] = 1.0;
        }
    }
    write(out, &target, &picture, settings);
}

/// Write the target rectangle's colours into the output.
fn write(out: &mut SurfaceMut, target: &Rect, picture: &[[f64; 4]], settings: &Output) {
    let cs = settings.color_space;
    let keep_alpha = settings.alpha_fill == ALPHA_DESTINATION;
    let tw = target.width() as usize;
    let (w, h) = (out.width as usize, out.height as usize);
    let at_picture = |x: i32, y: i32| picture[(y - target.top) as usize * tw + (x - target.left) as usize];
    match out.format {
        NV12 | P010 | P016 => {
            let wide = out.format != NV12;
            let bits = match out.format {
                NV12 => 8,
                P010 => 10,
                _ => 16,
            };
            let shift = if out.format == P010 { 6 } else { 0 };
            let put = |data: &mut [u8], index: usize, code: u32| {
                if wide {
                    if let Some(b) = data.get_mut(index * 2..index * 2 + 2) {
                        b.copy_from_slice(&((code << shift) as u16).to_le_bytes());
                    }
                } else if let Some(b) = data.get_mut(index) {
                    *b = code as u8;
                }
            };
            for y in target.top..target.bottom {
                for x in target.left..target.right {
                    let c = at_picture(x, y);
                    let [luma, _, _] = from_rgb([c[0], c[1], c[2]], bits, cs);
                    put(out.data, y as usize * w + x as usize, luma);
                }
            }
            // A chroma sample from the average of the 2x2 texels it
            // covers that are in the target rectangle.
            for cy in (target.top / 2)..(target.bottom + 1) / 2 {
                for cx in (target.left / 2)..(target.right + 1) / 2 {
                    let mut sum = [0.0; 3];
                    let mut n = 0.0;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let (x, y) = (cx * 2 + dx, cy * 2 + dy);
                        if x >= target.left && x < target.right && y >= target.top && y < target.bottom {
                            let c = at_picture(x, y);
                            for i in 0..3 {
                                sum[i] += c[i];
                            }
                            n += 1.0;
                        }
                    }
                    let [_, cb, cr] = from_rgb(sum.map(|v| v / n), bits, cs);
                    let index = (h + cy as usize) * w + cx as usize * 2;
                    put(out.data, index, cb);
                    put(out.data, index + 1, cr);
                }
            }
        }
        YUY2 => {
            for y in target.top..target.bottom {
                for x in target.left..target.right {
                    let c = at_picture(x, y);
                    let [luma, _, _] = from_rgb([c[0], c[1], c[2]], 8, cs);
                    let pair = y as usize * w * 2 + (x as usize / 2) * 4;
                    if let Some(b) = out.data.get_mut(pair + if x % 2 == 0 { 0 } else { 2 }) {
                        *b = luma as u8;
                    }
                }
                for px in (target.left / 2)..(target.right + 1) / 2 {
                    let (mut sum, mut n) = ([0.0; 3], 0.0);
                    for x in [px * 2, px * 2 + 1] {
                        if x >= target.left && x < target.right {
                            let c = at_picture(x, y);
                            for i in 0..3 {
                                sum[i] += c[i];
                            }
                            n += 1.0;
                        }
                    }
                    let [_, cb, cr] = from_rgb(sum.map(|v| v / n), 8, cs);
                    let pair = y as usize * w * 2 + px as usize * 4;
                    if let Some(b) = out.data.get_mut(pair..pair + 4) {
                        b[1] = cb as u8;
                        b[3] = cr as u8;
                    }
                }
            }
        }
        AYUV => {
            for y in target.top..target.bottom {
                for x in target.left..target.right {
                    let c = at_picture(x, y);
                    let [luma, cb, cr] = from_rgb([c[0], c[1], c[2]], 8, cs);
                    let at = (y as usize * w + x as usize) * 4;
                    if let Some(b) = out.data.get_mut(at..at + 4) {
                        let alpha = if keep_alpha { b[3] } else { (c[3].clamp(0.0, 1.0) * 255.0 + 0.5) as u8 };
                        b.copy_from_slice(&[cr as u8, cb as u8, luma as u8, alpha]);
                    }
                }
            }
        }
        rgb => {
            let rgb = unorm(rgb);
            let Some(size) = format::size(rgb).map(|n| n as usize) else { return };
            let narrow = |v: f64| if cs.rgb_full { v } else { (16.0 + 219.0 * v.clamp(0.0, 1.0)) / 255.0 };
            for y in target.top..target.bottom {
                for x in target.left..target.right {
                    let c = at_picture(x, y);
                    let at = (y as usize * w + x as usize) * size;
                    let Some(texel) = out.data.get_mut(at..at + size) else { continue };
                    let alpha = if keep_alpha { format::read_f32(rgb, texel)[3] } else { c[3] as f32 };
                    format::write_f32(rgb, [narrow(c[0]) as f32, narrow(c[1]) as f32, narrow(c[2]) as f32, alpha], texel);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An NV12 picture: luma rows, then interleaved Cb, Cr rows.
    fn nv12(width: u32, height: u32, luma: &[u8], chroma: &[(u8, u8)]) -> Vec<u8> {
        let mut data = luma.to_vec();
        for &(cb, cr) in chroma {
            data.extend([cb, cr]);
        }
        assert_eq!(data.len(), (width * rows(NV12, height)) as usize);
        data
    }

    fn bgra(data: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * width + x) * 4) as usize;
        [data[at], data[at + 1], data[at + 2], data[at + 3]]
    }

    #[test]
    fn planar_formats_keep_half_height_chroma_rows_after_their_luma() {
        assert_eq!(rows(NV12, 4), 6);
        assert_eq!(rows(NV12, 3), 5);
        assert_eq!(rows(YUY2, 4), 4);
        assert_eq!((element_size(NV12), element_size(P010), element_size(YUY2), element_size(AYUV)), (Some(1), Some(2), Some(2), Some(4)));
        assert!(fits(NV12, 320, 240));
        assert!(!fits(NV12, 321, 240));
        assert!(!fits(P010, 320, 241));
        assert!(!fits(YUY2, 3, 3));
        assert!(fits(YUY2, 4, 3));
    }

    #[test]
    fn colour_spaces_from_their_bits_and_from_dxgi() {
        // All zeros: BT.601, studio YCbCr, full RGB.
        assert_eq!(ColorSpace::default(), ColorSpace { matrix: Matrix::Bt601, ycbcr_full: false, rgb_full: true });
        // YCbCr_Matrix 709, Nominal_Range 0-255, RGB_Range 16-235.
        assert_eq!(ColorSpace::from_legacy(4 | 2 << 4 | 2), ColorSpace { matrix: Matrix::Bt709, ycbcr_full: true, rgb_full: false });
        assert_eq!(ColorSpace::from_legacy(1 << 4).ycbcr_full, false);
        // DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709 and friends.
        assert_eq!(ColorSpace::from_dxgi(8), Some(ColorSpace { matrix: Matrix::Bt709, ycbcr_full: false, rgb_full: false }));
        assert_eq!(ColorSpace::from_dxgi(0), Some(ColorSpace { matrix: Matrix::Bt709, ycbcr_full: true, rgb_full: true }));
        assert_eq!(ColorSpace::from_dxgi(5).map(|c| (c.matrix, c.ycbcr_full)), Some((Matrix::Bt601, true)));
        assert_eq!(ColorSpace::from_dxgi(10).map(|c| c.matrix), Some(Matrix::Bt2020));
        assert_eq!(ColorSpace::from_dxgi(4), None);
        assert!(ColorSpace::dxgi_is_rgb(0) && !ColorSpace::dxgi_is_rgb(8));
    }

    #[test]
    fn studio_and_full_range_ycbcr_meet_rgb_at_black_white_and_primaries() {
        let to8 = |c: [f64; 3]| c.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
        let s601 = ColorSpace::default();
        let s709 = ColorSpace::from_dxgi(8).unwrap();
        let f601 = ColorSpace::from_dxgi(5).unwrap();
        assert_eq!(to8(to_rgb(16, 128, 128, 8, s601)), [0, 0, 0]);
        assert_eq!(to8(to_rgb(235, 128, 128, 8, s601)), [255, 255, 255]);
        assert_eq!(to8(to_rgb(0, 128, 128, 8, f601)), [0, 0, 0]);
        assert_eq!(to8(to_rgb(255, 128, 128, 8, f601)), [255, 255, 255]);
        // BT.601 studio red, green, blue (Y Cb Cr rounded, so one off).
        assert_eq!(to8(to_rgb(81, 90, 240, 8, s601)), [254, 0, 0]);
        assert_eq!(to8(to_rgb(145, 54, 34, 8, s601)), [0, 255, 1]);
        assert_eq!(to8(to_rgb(41, 240, 110, 8, s601)), [0, 0, 255]);
        // BT.709 studio red: Y 63, Cb 102, Cr 240.
        assert_eq!(to8(to_rgb(63, 102, 240, 8, s709)), [255, 1, 0]);
        // 10-bit codes: 64 and 940 are black and white.
        assert_eq!(to8(to_rgb(64, 512, 512, 10, s709)), [0, 0, 0]);
        assert_eq!(to8(to_rgb(940, 512, 512, 10, s709)), [255, 255, 255]);
        // Back again.
        assert_eq!(from_rgb([1.0, 0.0, 0.0], 8, s601), [81, 90, 240]);
        assert_eq!(from_rgb([1.0, 1.0, 1.0], 8, s601), [235, 128, 128]);
        assert_eq!(from_rgb([0.0, 0.0, 0.0], 10, s709), [64, 512, 512]);
        assert_eq!(from_rgb([1.0, 1.0, 1.0], 8, f601), [255, 128, 128]);
    }

    #[test]
    fn an_nv12_frame_becomes_bgra_texel_for_texel() {
        // 4x2: white, black, grey and red pairs; each 2x2 block has its
        // own chroma.
        let luma = [235, 235, 81, 81, 235, 16, 81, 81];
        let data = nv12(4, 2, &luma, &[(128, 128), (90, 240)]);
        let input = Surface { format: NV12, width: 4, height: 2, data: &data };
        let mut pixels = vec![0u8; 4 * 2 * 4];
        let mut out = SurfaceMut { format: format::B8G8R8A8_UNORM, width: 4, height: 2, data: &mut pixels };
        blt(&input, &Stream::default(), &mut out, &Output::default());
        assert_eq!(bgra(&pixels, 4, 0, 0), [255, 255, 255, 255]);
        assert_eq!(bgra(&pixels, 4, 1, 1), [0, 0, 0, 255]);
        assert_eq!(bgra(&pixels, 4, 2, 0), [0, 0, 254, 255]);
        assert_eq!(bgra(&pixels, 4, 3, 1), [0, 0, 254, 255]);
    }

    #[test]
    fn rgba_output_keeps_its_byte_order_and_studio_rgb_narrows() {
        let data = nv12(2, 2, &[235, 16, 81, 81], &[(128, 128)]);
        let input = Surface { format: NV12, width: 2, height: 2, data: &data };
        let mut pixels = vec![0u8; 2 * 2 * 4];
        let mut out = SurfaceMut { format: format::R8G8B8A8_UNORM, width: 2, height: 2, data: &mut pixels };
        let settings = Output { color_space: ColorSpace::from_dxgi(2).unwrap(), ..Output::default() };
        blt(&input, &Stream::default(), &mut out, &settings);
        // Studio-range RGB: white is 235, black 16.
        assert_eq!(bgra(&pixels, 2, 0, 0), [235, 235, 235, 255]);
        assert_eq!(bgra(&pixels, 2, 1, 0), [16, 16, 16, 255]);
    }

    #[test]
    fn p010_yuy2_and_ayuv_read_as_their_layouts_say() {
        let cs = ColorSpace::default();
        // P010: 10-bit codes in the high bits of 16.
        let mut data = Vec::new();
        for code in [940u16, 64, 940, 64, 512, 512] {
            data.extend((code << 6).to_le_bytes());
        }
        let input = Surface { format: P010, width: 2, height: 2, data: &data };
        let mut pixels = vec![0u8; 16];
        let mut out = SurfaceMut { format: format::B8G8R8A8_UNORM, width: 2, height: 2, data: &mut pixels };
        blt(&input, &Stream { color_space: cs, ..Stream::default() }, &mut out, &Output::default());
        assert_eq!((bgra(&pixels, 2, 0, 0), bgra(&pixels, 2, 1, 0)), ([255, 255, 255, 255], [0, 0, 0, 255]));

        // YUY2: Y0 U Y1 V; one red and one white texel would share their
        // chroma, so take white and black.
        let data = [235, 128, 16, 128];
        let input = Surface { format: YUY2, width: 2, height: 1, data: &data };
        let mut pixels = vec![0u8; 8];
        let mut out = SurfaceMut { format: format::B8G8R8A8_UNORM, width: 2, height: 1, data: &mut pixels };
        blt(&input, &Stream::default(), &mut out, &Output::default());
        assert_eq!((bgra(&pixels, 2, 0, 0), bgra(&pixels, 2, 1, 0)), ([255, 255, 255, 255], [0, 0, 0, 255]));

        // AYUV: V U Y A, alpha from the stream when asked.
        let data = [240, 90, 81, 0x80];
        let input = Surface { format: AYUV, width: 1, height: 1, data: &data };
        let mut pixels = vec![0u8; 4];
        let mut out = SurfaceMut { format: format::B8G8R8A8_UNORM, width: 1, height: 1, data: &mut pixels };
        blt(&input, &Stream::default(), &mut out, &Output { alpha_fill: ALPHA_SOURCE_STREAM, ..Output::default() });
        assert_eq!(bgra(&pixels, 1, 0, 0), [0, 0, 254, 0x80]);
    }

    #[test]
    fn source_dest_and_target_rectangles_pick_scale_and_fill() {
        // A 4x4 BGRA input: column x has blue x * 60.
        let mut data = vec![0u8; 4 * 4 * 4];
        for y in 0..4 {
            for x in 0..4 {
                let at = (y * 4 + x) * 4;
                data[at..at + 4].copy_from_slice(&[(x * 60) as u8, 0, 0, 255]);
            }
        }
        let input = Surface { format: format::B8G8R8A8_UNORM, width: 4, height: 4, data: &data };
        // 8x4 output, all 0x11 to start.
        let mut pixels = vec![0x11u8; 8 * 4 * 4];
        let mut out = SurfaceMut { format: format::B8G8R8A8_UNORM, width: 8, height: 4, data: &mut pixels };
        // Source columns 1..3 into dest x 2..6 (twice as wide), target
        // x 1..7, rows 0..3; background green.
        let stream = Stream { source: Some(Rect::new(1, 0, 3, 4)), dest: Some(Rect::new(2, 0, 6, 4)), ..Stream::default() };
        let settings = Output { target: Some(Rect::new(1, 0, 7, 3)), background: [0.0, 1.0, 0.0, 1.0], ..Output::default() };
        blt(&input, &stream, &mut out, &settings);
        // Outside the target: untouched.
        assert_eq!(bgra(&pixels, 8, 0, 0), [0x11; 4]);
        assert_eq!(bgra(&pixels, 8, 7, 0), [0x11; 4]);
        assert_eq!(bgra(&pixels, 8, 3, 3), [0x11; 4]);
        // In the target, outside the dest: background.
        assert_eq!(bgra(&pixels, 8, 1, 0), [0, 255, 0, 255]);
        assert_eq!(bgra(&pixels, 8, 6, 2), [0, 255, 0, 255]);
        // Scaled 2x with bilinear filtering: texel centres of the
        // source (blue 60, 120) at quarters between them.
        assert_eq!(bgra(&pixels, 8, 2, 0)[0], 60);
        assert_eq!(bgra(&pixels, 8, 3, 1)[0], 75);
        assert_eq!(bgra(&pixels, 8, 4, 1)[0], 105);
        assert_eq!(bgra(&pixels, 8, 5, 2)[0], 120);
    }

    #[test]
    fn a_shrunk_frame_averages_and_rotation_and_mirroring_turn_it() {
        // A 2x2 BGRA input: red green over blue white.
        let texels: [[u8; 4]; 4] = [[0, 0, 255, 255], [0, 255, 0, 255], [255, 0, 0, 255], [255, 255, 255, 255]];
        let data: Vec<u8> = texels.iter().flatten().copied().collect();
        let input = Surface { format: format::B8G8R8A8_UNORM, width: 2, height: 2, data: &data };
        let run = |stream: Stream| {
            let mut pixels = vec![0u8; 16];
            let mut out = SurfaceMut { format: format::B8G8R8A8_UNORM, width: 2, height: 2, data: &mut pixels };
            blt(&input, &stream, &mut out, &Output::default());
            [bgra(&pixels, 2, 0, 0), bgra(&pixels, 2, 1, 0), bgra(&pixels, 2, 0, 1), bgra(&pixels, 2, 1, 1)]
        };
        let [red, green, blue, white] = texels;
        assert_eq!(run(Stream::default()), [red, green, blue, white]);
        // 90 degrees clockwise: the left column (red over blue) is the
        // top row, right to left.
        assert_eq!(run(Stream { rotation: 1, ..Stream::default() }), [blue, red, white, green]);
        assert_eq!(run(Stream { rotation: 2, ..Stream::default() }), [white, blue, green, red]);
        assert_eq!(run(Stream { rotation: 3, ..Stream::default() }), [green, white, red, blue]);
        assert_eq!(run(Stream { flip_horizontal: true, ..Stream::default() }), [green, red, white, blue]);
        assert_eq!(run(Stream { flip_vertical: true, ..Stream::default() }), [blue, white, red, green]);
        // Into one texel: the centre, all four averaged.
        let mut pixels = vec![0u8; 4];
        let mut out = SurfaceMut { format: format::B8G8R8A8_UNORM, width: 1, height: 1, data: &mut pixels };
        blt(&input, &Stream::default(), &mut out, &Output::default());
        assert_eq!(bgra(&pixels, 1, 0, 0), [128, 128, 128, 255]);
    }

    #[test]
    fn rgb_goes_back_to_nv12_and_yuy2_with_averaged_chroma() {
        // 2x2 BGRA: two white over two red.
        let data = [255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255];
        let input = Surface { format: format::B8G8R8A8_UNORM, width: 2, height: 2, data: &data };
        let mut planes = vec![0u8; 6];
        let mut out = SurfaceMut { format: NV12, width: 2, height: 2, data: &mut planes };
        blt(&input, &Stream::default(), &mut out, &Output::default());
        let average = from_rgb([1.0, 0.5, 0.5], 8, ColorSpace::default());
        assert_eq!(planes, [235, 235, 81, 81, average[1] as u8, average[2] as u8]);

        let mut packed = vec![0u8; 8];
        let mut out = SurfaceMut { format: YUY2, width: 2, height: 2, data: &mut packed };
        blt(&input, &Stream::default(), &mut out, &Output::default());
        assert_eq!(packed, [235, 128, 235, 128, 81, 90, 81, 240]);
    }

    #[test]
    fn the_alpha_fill_modes_choose_where_alpha_comes_from() {
        let data = [10, 20, 30, 0x40];
        let input = Surface { format: format::B8G8R8A8_UNORM, width: 1, height: 1, data: &data };
        let run = |alpha_fill: u32| {
            let mut pixels = vec![0, 0, 0, 0x99];
            let mut out = SurfaceMut { format: format::B8G8R8A8_UNORM, width: 1, height: 1, data: &mut pixels };
            let settings = Output { alpha_fill, background: [0.0, 0.0, 0.0, 0.2], ..Output::default() };
            blt(&input, &Stream::default(), &mut out, &settings);
            pixels
        };
        assert_eq!(run(ALPHA_OPAQUE), [10, 20, 30, 255]);
        assert_eq!(run(ALPHA_BACKGROUND), [10, 20, 30, 51]);
        assert_eq!(run(ALPHA_DESTINATION), [10, 20, 30, 0x99]);
        assert_eq!(run(ALPHA_SOURCE_STREAM), [10, 20, 30, 0x40]);
    }
}
