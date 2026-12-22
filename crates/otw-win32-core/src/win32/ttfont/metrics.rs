//! TEXTMETRIC and GLYPHMETRICS as a `Font` answers them, and their bytes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

#[allow(unused_imports)]
use super::*;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextMetrics {
    pub height: i32,
    pub ascent: i32,
    pub descent: i32,
    pub internal_leading: i32,
    pub external_leading: i32,
    pub average_width: i32,
    pub max_width: i32,
    pub weight: i32,
    pub first: u16,
    pub last: u16,
    pub default: u16,
    pub break_char: u16,
    pub italic: bool,
    pub underlined: bool,
    pub struck: bool,
    pub pitch_and_family: u8,
    pub charset: u8,
}

impl TextMetrics {
    fn longs(&self) -> Vec<u8> {
        [self.height, self.ascent, self.descent, self.internal_leading, self.external_leading, self.average_width, self.max_width, self.weight, 0, 96, 96]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect()
    }

    fn tail(&self) -> [u8; 5] {
        [self.italic as u8, self.underlined as u8, self.struck as u8, self.pitch_and_family, self.charset]
    }

    /// TEXTMETRICW (60 bytes).
    pub fn bytes_w(&self) -> Vec<u8> {
        let mut out = self.longs();
        for c in [self.first, self.last, self.default, self.break_char] {
            out.extend_from_slice(&c.to_le_bytes());
        }
        out.extend_from_slice(&self.tail());
        out.resize(60, 0);
        out
    }

    /// TEXTMETRICA (56 bytes): the characters as the code page's.
    pub fn bytes_a(&self) -> Vec<u8> {
        let mut out = self.longs();
        let byte = |c: u16| c.min(0xFF) as u8;
        out.extend_from_slice(&[byte(self.first.max(0x20) - 2), 0xFF, byte(self.default.min(0x1F)), byte(self.break_char)]);
        out.extend_from_slice(&self.tail());
        out.resize(56, 0);
        out
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GlyphMetrics {
    /// gmBlackBoxX, gmBlackBoxY (at least 1 each).
    pub black: (u32, u32),
    /// gmptGlyphOrigin: the black box's top left from the glyph's origin
    /// (y up).
    pub origin: (i32, i32),
    /// gmCellIncX, gmCellIncY.
    pub increment: (i32, i32),
    /// No outline (a space).
    pub empty: bool,
    /// The outline, y up, from the glyph's origin.
    pub contours: Vec<Vec<(f32, f32, bool)>>,
    /// The glyph's pixels as the rasteriser makes them, where it is
    /// upright (`Font::pixels`): the black box is theirs.
    pub levels: Option<crate::win32::ttscan::Levels>,
}

impl GlyphMetrics {
    /// GLYPHMETRICS (20 bytes).
    pub fn bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(20);
        out.extend_from_slice(&self.black.0.to_le_bytes());
        out.extend_from_slice(&self.black.1.to_le_bytes());
        out.extend_from_slice(&self.origin.0.to_le_bytes());
        out.extend_from_slice(&self.origin.1.to_le_bytes());
        out.extend_from_slice(&(self.increment.0 as i16).to_le_bytes());
        out.extend_from_slice(&(self.increment.1 as i16).to_le_bytes());
        out
    }

    /// The glyph mirrored about its origin, across (x) and up the page
    /// (y), as GetGlyphOutline answers it where GM_ADVANCED flips the text
    /// (`ttfont::device_flip`): its box, outline, pixels and advance.
    pub fn mirrored(self, x: bool, y: bool) -> GlyphMetrics {
        let (w, h) = (self.black.0 as i32, self.black.1 as i32);
        let origin = (if x { -(self.origin.0 + w) } else { self.origin.0 }, if y { h - self.origin.1 } else { self.origin.1 });
        let increment = (if x { -self.increment.0 } else { self.increment.0 }, if y { -self.increment.1 } else { self.increment.1 });
        let contours = self.contours.into_iter().map(|c| c.into_iter().map(|(px, py, on)| (if x { -px } else { px }, if y { -py } else { py }, on)).collect()).collect();
        let levels = self.levels.map(|l| l.mirrored(x, y));
        GlyphMetrics { black: self.black, origin, increment, empty: self.empty, contours, levels }
    }

    /// The glyph's coverage in its black box, row by row from the top.
    pub fn coverage(&self) -> Vec<u8> {
        if self.empty {
            return Vec::new();
        }
        let (left, top) = (self.origin.0 as f32, self.origin.1 as f32);
        let shifted: Vec<Vec<(f32, f32, bool)>> = self.contours.iter().map(|c| c.iter().map(|&(x, y, on)| (x - left, top - y, on)).collect()).collect();
        fonts::coverage(&shifted, self.black.0 as usize, self.black.1 as usize)
    }

    /// GGO_BITMAP (1 bit per pixel) or GGO_GRAY2/4/8_BITMAP (a byte per
    /// pixel, 0 to 4, 16 or 64): rows of DWORDs, from the top.
    /// The bytes `bitmap(format)` gives, without drawing it.
    pub fn bitmap_size(&self, format: u32) -> usize {
        if self.empty {
            return 0;
        }
        let (w, h) = (self.black.0 as usize, self.black.1 as usize);
        let pitch = if format == GGO_BITMAP { w.div_ceil(32) * 4 } else { (w + 3) & !3 };
        pitch.saturating_mul(h)
    }

    pub fn bitmap(&self, format: u32) -> Vec<u8> {
        if self.empty {
            return Vec::new();
        }
        let (w, h) = (self.black.0 as usize, self.black.1 as usize);
        // The rasteriser's pixels, where the metrics were made for this
        // format (`Font::glyph_metrics_as`): on or off, or their levels.
        let wanted = if format == GGO_BITMAP { 1 } else { [4u8, 16, 64][(format - GGO_GRAY2_BITMAP) as usize] };
        if let Some(levels) = self.levels.as_ref().filter(|l| l.full == wanted && l.width == w && l.height == h) {
            let pitch = if format == GGO_BITMAP { w.div_ceil(32) * 4 } else { (w + 3) & !3 };
            let mut out = vec![0u8; pitch * h];
            for y in 0..h {
                for x in 0..w {
                    let level = levels.levels[y * w + x];
                    if format != GGO_BITMAP {
                        out[y * pitch + x] = level;
                    } else if level != 0 {
                        out[y * pitch + x / 8] |= 0x80 >> (x % 8);
                    }
                }
            }
            return out;
        }
        let coverage = self.coverage();
        if format == GGO_BITMAP {
            let pitch = w.div_ceil(32) * 4;
            let mut out = vec![0u8; pitch * h];
            for y in 0..h {
                for x in 0..w {
                    if coverage[y * w + x] >= 128 {
                        out[y * pitch + x / 8] |= 0x80 >> (x % 8);
                    }
                }
            }
            out
        } else {
            let levels = [4u32, 16, 64][(format - GGO_GRAY2_BITMAP) as usize];
            let pitch = (w + 3) & !3;
            let mut out = vec![0u8; pitch * h];
            for y in 0..h {
                for x in 0..w {
                    out[y * pitch + x] = ((coverage[y * w + x] as u32 * levels + 127) / 255) as u8;
                }
            }
            out
        }
    }

    /// GGO_NATIVE (quadratic B-splines and lines) or GGO_BEZIER (cubic
    /// Béziers and lines): a TTPOLYGONHEADER per contour, then its
    /// TTPOLYCURVEs, in 16.16 fixed point, y up from the glyph's origin.
    pub fn native(&self, cubic: bool) -> Vec<u8> {
        let fixed = |v: f32| ((v * 65536.0).round() as i32).to_le_bytes();
        let point = |out: &mut Vec<u8>, p: (f32, f32)| {
            out.extend_from_slice(&fixed(p.0));
            out.extend_from_slice(&fixed(p.1));
        };
        let mut out = Vec::new();
        for contour in self.contours.iter().filter(|c| c.len() >= 2) {
            let (start, curves) = if cubic { cubic_curves(contour) } else { quadratic_curves(contour) };
            let header = out.len();
            out.extend_from_slice(&[0; 4]);
            out.extend_from_slice(&TT_POLYGON_TYPE.to_le_bytes());
            point(&mut out, start);
            for (kind, points) in curves {
                out.extend_from_slice(&kind.to_le_bytes());
                out.extend_from_slice(&(points.len() as u16).to_le_bytes());
                for p in points {
                    point(&mut out, p);
                }
            }
            let size = (out.len() - header) as u32;
            out[header..header + 4].copy_from_slice(&size.to_le_bytes());
        }
        out
    }
}
