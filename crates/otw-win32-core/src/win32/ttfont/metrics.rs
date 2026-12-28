//! TEXTMETRIC and GLYPHMETRICS as a `Font` answers them, and their bytes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

#[allow(unused_imports)]
use super::*;

impl Font {
    /// TEXTMETRIC's values, in logical units. On a scaled DC
    /// (`realize_scaled_in`) the device font's scaled back as Windows
    /// does it (measured: scripts/windows-oracle/hfont1228.c and
    /// hfont1254.c, #1254): the height and the ascent each as
    /// `gdi::mapping::Back::metric_y` takes them (as a raster font's,
    /// #1255, #1441), the descent the
    /// height less the ascent; the internal leading that height over the
    /// em asked for, as its 16.16 scale keeps it, in logical units,
    /// rounded (lfHeight -16 where a logical unit is two thirds of a
    /// pixel: 20 high, 4 over the 16 asked for, where the 11 pixel em is
    /// 16.5 units; -152 where it is a hundredth: 100 high, the em of
    /// 49/32 pixels 153 units, #1282); the
    /// external leading and the average width the design's at the 16.16
    /// scale scaled back (DejaVu Sans' average in MM_HIMETRIC is 215,
    /// where the 16 pixel em's 8 scaled back would be 212), and so is the
    /// greatest width (DejaVu Sans' 56 at -20 doubled, not 57; with a
    /// width given, at its own scale: `design_max_width`). (DejaVu Sans with no height
    /// where two device pixels are a logical unit: 10 8 2 2, its 16
    /// pixel em's 19 15 4 halved, not the 8 pixel em's 9 7 2 1.)
    pub fn text_metrics(&self) -> TextMetrics {
        let device = self.device_metrics();
        if !self.scaled() {
            return device;
        }
        let (across, up) = (true, false);
        let to_logical = self.to_logical();
        let back = |v: f64, along: bool| if along { to_logical.metric_x(v) } else { to_logical.metric_y(v) };
        // (The design's measures by the inverse even where the scales are
        // alike, #1487.)
        let design_back = |v: f64, along: bool| if along { to_logical.design_x(v) } else { to_logical.design_y(v) };
        let height = back(f64::from(device.height), up);
        let ascent = back(f64::from(device.ascent), up);
        let em = match self.fitted_em {
            Some(em) => f64::from(em),
            None => f64::from(self.upem()) * f64::from(self.metric) / 65536.0,
        };
        let design = |units: f32, by: bool| design_back(f64::from(units) * f64::from(self.metric) / 65536.0, by);
        let (ascent_units, descent_units) = self.win_metrics();
        let hhea = |at| self.table_u16(b"hhea", at) as i16 as f32;
        // (A CFF face has no external leading, `cff`; Microsoft Sans Serif
        // neither, `measured`.)
        let gap = if self.data.is_cff() || self.design.is_some() { 0.0 } else { hhea(8) - ((ascent_units + descent_units) - (hhea(4) - hhea(6))) };
        let bold = f64::from(i32::from(self.bold));
        let average = if self.has_os2() && self.average_units() > 0 {
            let scale = if self.width_metric > 0 { f64::from(self.width_metric) } else { f64::from(self.metric) * f64::from(self.x_scale) };
            design_back(f64::from(self.average_units()) * scale / 65536.0 + bold, across)
        } else {
            back(f64::from(device.average_width), across)
        };
        TextMetrics {
            height,
            ascent,
            descent: height - ascent,
            internal_leading: height - design_back(em, up),
            external_leading: design(gap, up).max(0),
            average_width: average,
            max_width: design_back(self.design_max_width() + bold, across),
            ..device
        }
    }

    /// The design box's width (`head` xMax less xMin) on the device, in
    /// pixels unrounded: at a LOGFONT width's own 16.16 scale where one is
    /// given (`width_metric`), else at the em's stretched. As Windows
    /// (scripts/windows-oracle/hfont1228.c and hfont1254.c, #1283): DejaVu
    /// Sans with a width of 10 is 55 in MM_TEXT (5763 units at 10 over
    /// its average of 1038, 55.49; the 16 pixel em's 45.02 stretched by
    /// 10 over 8.11 is 55.52), 56 where a logical unit is a pixel and a
    /// half (the 15 pixel width's 83.28, scaled back 55.52).
    fn design_max_width(&self) -> f64 {
        let scale = if self.width_metric > 0 { f64::from(self.width_metric) } else { f64::from(self.metric) * f64::from(self.x_scale) };
        f64::from(self.design_box_width()) * scale / 65536.0
    }

    /// The ascent and descent of the font's cell on the device, in
    /// pixels: where its glyphs' pixels are cut off.
    pub fn device_cell(&self) -> (i32, i32) {
        let tm = self.device_metrics();
        (tm.ascent, tm.descent)
    }

    /// TEXTMETRIC's values at the font's size on the device.
    fn device_metrics(&self) -> TextMetrics {
        let (ascent_units, descent_units) = self.win_metrics();
        let upem = self.upem();
        let (ascent, descent) = if self.turn != Turn::Upright {
            // (Turned: its own cell, #1374.)
            self.turned_cell()
        } else {
            self.vdmx.unwrap_or((self.metric_units(ascent_units), self.metric_units(descent_units)))
        };
        let hhea = |at| self.table_u16(b"hhea", at) as i16 as f32;
        // (A CFF face has no external leading, `cff`; Microsoft Sans Serif
        // neither, `measured`.)
        let gap = if self.data.is_cff() || self.design.is_some() { 0.0 } else { hhea(8) - ((ascent_units + descent_units) - (hhea(4) - hhea(6))) };
        // (With a width given, the average is the width, at its own 16.16
        // scale: DejaVu Sans of -16 and 13 where a logical unit is a tenth
        // of a pixel is 13, where the em of 1.6 made at 2 would say 10.)
        let average = match self.has_os2() {
            true if self.width_metric > 0 => super::fixed_measure(i64::from(self.average_units()) * i64::from(self.width_metric)),
            true => self.metric_width(f32::from(self.average_units())),
            false => 0,
        };
        let fixed = self.data.table(b"post").is_some_and(|t| be32(t, 12) != 0);
        let panose = |i: usize| self.data.table(b"OS/2").and_then(|t| t.get(32 + i).copied()).unwrap_or(0);
        let family = match panose(0) {
            3 => 0x40,
            4 | 5 => 0x50,
            2 if fixed || panose(3) == 9 => 0x30,
            2 => match panose(1) {
                11..=13 => 0x20,
                2..=10 => 0x10,
                _ => 0,
            },
            _ if fixed => 0x30,
            _ => 0,
        };
        let first = if self.has_os2() { self.os2(64) } else { 0x20 };
        let last = if self.has_os2() { self.os2(66) } else { 0xFFFF };
        let break_char = if self.has_os2() && self.os2(92) != 0 { self.os2(92) } else { 0x20 };
        let default = if self.has_os2() && (self.os2(90) != 0 || self.data.is_cff()) { self.os2(90) } else { break_char.saturating_sub(1) };
        // Windows' own for Segoe UI, Tahoma and Arial (#1377).
        let measured = self.measured.as_ref().filter(|_| self.x_scale == 1.0 && self.width_metric == 0 && self.turn == Turn::Upright);
        let tm = TextMetrics {
            height: ascent + descent,
            ascent,
            descent,
            // What the cell has over the em (measured: not the font's
            // own difference scaled, which may round another way).
            internal_leading: ascent + descent - self.fitted_em.unwrap_or_else(|| self.metric_units(upem)),
            external_leading: self.metric_units(gap).max(0),
            average_width: if average > 0 { average } else { ((ascent + descent) * 2 + 3) / 5 } + i32::from(self.bold),
            max_width: if self.width_metric > 0 {
                super::fixed_measure(i64::from(self.design_box_width() as i32) * i64::from(self.width_metric))
            } else {
                self.metric_width(self.design_box_width())
            } + i32::from(self.bold),
            weight: if self.bold {
                700
            } else if self.has_os2() {
                self.os2(4) as i32
            } else {
                self.face.weight as i32
            },
            first,
            last,
            default,
            break_char,
            italic: self.face.style != 0 || self.oblique,
            underlined: self.underline,
            struck: self.strike,
            // TMPF_FIXED_PITCH (set for a variable pitch), TMPF_VECTOR,
            // TMPF_TRUETYPE.
            // (A CFF face: TMPF_DEVICE instead, `cff`.)
            pitch_and_family: if self.data.is_cff() { self.cff_pitch_and_family(family, fixed) } else { family | if fixed { 0 } else { 1 } | 2 | 4 },
            charset: if self.face.symbol { 2 } else if matches!(self.charset, 1 | 2 | 77) || self.measured.as_ref().is_some_and(|m| m.lacks(self.charset)) { 0 } else { self.charset },
        };
        match measured.map(|m| (m, m.widths())) {
            Some((m, (external_leading, average_width, max_width))) => {
                let weight = if m.emboldened() { 700 } else { tm.weight };
                TextMetrics { external_leading, average_width, max_width, weight, ..tm }
            }
            None => tm,
        }
    }
}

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

/// The VDMX record (em, yMax, yMin) a LOGFONT height selects among a
/// font's, which are in the order of their ems: for an em (negative) that
/// em's; for a cell (positive) the first record at least that high if it
/// is exactly that high, else the one before it. Measured on Segoe UI
/// (scripts/windows-oracle/segoe1083.c), whose cells do not only grow
/// (131 pixels per em: 174, 132: 176, 133: 175): a cell of 175 has the
/// 131 record (174 high, though 133's would fit) and one of 176 the 132
/// one. None, and the design metrics scaled: no record of that em, a
/// cell lower than the first record's (Segoe UI's 9, under its 7 pixel
/// em's 10) or higher than every record's (its 341 over the 255 pixel
/// em's 339).
pub(crate) fn vdmx_pick(entries: impl Iterator<Item = (i32, i32, i32)>, height: i32) -> Option<(i32, i32, i32)> {
    let mut entries = entries;
    let picked = if height > 0 {
        let mut before = None;
        loop {
            let entry = entries.next()?;
            match (entry.1 - entry.2).cmp(&height) {
                core::cmp::Ordering::Less => before = Some(entry),
                core::cmp::Ordering::Equal => break Some(entry),
                core::cmp::Ordering::Greater => break before,
            }
        }
    } else {
        entries.find(|&(ppem, _, _)| ppem == -height)
    };
    picked.filter(|&(ppem, high, low)| ppem > 0 && high - low > 0)
}
