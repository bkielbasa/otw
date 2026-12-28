//! GDI's side of a face with CFF outlines (an OpenType font with a `CFF `
//! table, #2443), where Windows answers otherwise than for a TrueType
//! face. Measured with scripts/windows-oracle/cff2443.c (run 52295464975,
//! Windows Server 2025 and 2022 alike) on the sample font of
//! `fonts::cff::build`, loaded with AddFontMemResourceEx:
//!
//! * TEXTMETRIC: tmPitchAndFamily has TMPF_DEVICE and TMPF_VECTOR and not
//!   TMPF_TRUETYPE (0x3B for the sample, whose PANOSE says nothing:
//!   FF_MODERN), tmDefaultChar is the font's own (0), tmMaxCharWidth
//!   is the widest advance (`hhea`), not the font box's width, and
//!   tmExternalLeading is 0 whatever `hhea`'s line gap.
//! * A glyph's box (GGO_METRICS, the ABC widths) is its black-and-white
//!   bitmap's, with font smoothing on too. GetFontData of `ttcf` fails
//!   for a font that is no collection.
//! * OUTLINETEXTMETRIC: otmpFaceName is the PostScript name and
//!   otmMacLineGap 0; the rest is as a TrueType face's.
//! * GetGlyphOutline: GGO_BEZIER hands out the charstring's own lines and
//!   cubics (TT_PRIM_LINE runs, one TT_PRIM_CSPLINE of three points per
//!   curve), contour by contour in the font's order and direction;
//!   GGO_NATIVE the same with each cubic as a TT_PRIM_QSPLINE: one
//!   quadratic at small sizes, two (cut at its middle) at larger ones,
//!   three for the most bent, each quadratic's control point
//!   (3(c1 + c2) - p0 - p3) / 4. A coordinate is the font unit times the
//!   16.16 scale (the em over the units per em, rounded), rounded. Both
//!   say the same GLYPHMETRICS, not the glyph's box: the cell's height
//!   both ways, from the ascent. GetFontData gives the `CFF ` table (and
//!   fails for `glyf`); EnumFontFamiliesEx says DEVICE_FONTTYPE and
//!   NTM_PS_OPENTYPE (`gdi::enum_fonts`).
//!
//! Not followed: Windows fits a CFF glyph to the pixel grid with the
//! charstring's stem hints (GGO_NATIVE without GGO_UNHINTED moves a
//! hinted glyph's points by sixteenths of a pixel); OTW hands out and
//! draws the unhinted outline, with the TrueType rasteriser's rule for
//! a stem between pixel centres (Windows' CFF one lights the pixel on
//! the other side; an accent of `endchar` is moved by whole pixels
//! there). tmDigitizedAspectX/Y are 1001 there, 96
//! here. GGO_METRICS returns a size there, 1 here.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::fonts::cff::Segment as Piece;

/// A glyph's figures of lines and cubic Béziers, placed by `at` (font
/// units to the caller's): a CFF glyph's own curves, in the font's order;
/// a TrueType glyph's quadratics as cubics (`outline_figures`), at the
/// variable font's `coords`.
pub fn glyph_figures(data: &FaceData, glyph: u16, coords: &[f32], at: impl Fn(f32, f32) -> (f32, f32)) -> Vec<Figure> {
    let Some(contours) = data.cubic_outline(glyph) else { return outline_figures(&data.outline_at(glyph, coords), at) };
    contours
        .iter()
        .map(|c| Figure {
            start: at(c.start.0, c.start.1),
            segments: c
                .segments
                .iter()
                .map(|s| match *s {
                    Piece::Line(p) => Segment::Line(at(p.0, p.1)),
                    Piece::Cubic(a, b, p) => Segment::Bezier(at(a.0, a.1), at(b.0, b.1), at(p.0, p.1)),
                })
                .collect(),
        })
        .collect()
}

/// How many quadratics GGO_NATIVE cuts a cubic into, by how far its
/// third difference (p3 - 3 c2 + 3 c1 - p0) reaches in pixels. Measured
/// on the sample's curves at 16, 100 and 1000 pixels per em: one up to
/// 1.07, two from 1.76 to 67, three (equal thirds) at 110. Where
/// between those Windows changes over is not measured: taken as 1.4 and
/// 88 here; past the measured, as many as keep them within a quarter of
/// a pixel.
pub(super) fn quadratics_of(bend: f64) -> usize {
    if bend <= 1.4 {
        1
    } else if bend <= 88.0 {
        2
    } else {
        let mut pieces = 3usize;
        while pieces < 32 && bend * 0.0481 > 0.25 * (pieces * pieces * pieces) as f64 {
            pieces += 1;
        }
        pieces
    }
}

type P = (f64, f64);

fn lerp(a: P, b: P, t: f64) -> P {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

/// The part of a cubic from `t0` to `t1`.
fn part(c: [P; 4], t0: f64, t1: f64) -> [P; 4] {
    let at = |t: f64| {
        let (ab, bc, cd) = (lerp(c[0], c[1], t), lerp(c[1], c[2], t), lerp(c[2], c[3], t));
        let (abc, bcd) = (lerp(ab, bc, t), lerp(bc, cd, t));
        (lerp(abc, bcd, t), (bcd.0 - abc.0, bcd.1 - abc.1))
    };
    let ((p0, d0), (p3, d3)) = (at(t0), at(t1));
    let h = t1 - t0;
    [p0, (p0.0 + d0.0 * h, p0.1 + d0.1 * h), (p3.0 - d3.0 * h, p3.1 - d3.1 * h), p3]
}

impl Font {
    /// tmPitchAndFamily of a face with CFF outlines, from the family its
    /// PANOSE numbers give (none: FF_MODERN).
    pub(super) fn cff_pitch_and_family(&self, family: u8, fixed: bool) -> u8 {
        (if family == 0 { 0x30 } else { family }) | u8::from(!fixed) | 2 | 8
    }

    /// The design width TEXTMETRIC's greatest width is of: the font box's
    /// (`head`), or a CFF face's widest advance (`hhea`).
    pub(super) fn design_box_width(&self) -> f32 {
        if let Some(design) = self.design {
            design.greatest
        } else if self.data.is_cff() {
            f32::from(self.table_u16(b"hhea", 10))
        } else {
            f32::from(self.table_u16(b"head", 40) as i16) - f32::from(self.table_u16(b"head", 36) as i16)
        }
    }

    /// GLYPHMETRICS as GGO_NATIVE and GGO_BEZIER say them for a CFF
    /// glyph: the cell's height both ways, from the ascent.
    pub(super) fn cff_outline_box(&self, mut metrics: GlyphMetrics) -> GlyphMetrics {
        let tm = self.text_metrics();
        metrics.black = (tm.height.max(1) as u32, tm.height.max(1) as u32);
        metrics.origin = (0, tm.ascent);
        metrics
    }

    /// GGO_BEZIER (`cubic`) or GGO_NATIVE of a glyph with CFF outlines,
    /// through `extra` (GetGlyphOutline's matrix and the DC's, after the
    /// font's own) and mirrored by `flip`: TTPOLYGONHEADERs with their
    /// TTPOLYCURVEs, 16.16, y up. None for a face with TrueType outlines.
    pub(crate) fn cff_native(&self, glyph: u16, extra: Option<[f32; 4]>, flip: (bool, bool), cubic: bool) -> Option<Vec<u8>> {
        let contours = self.data.cubic_outline(glyph)?;
        let base = self.device_matrix(true);
        let full = extra.filter(|e| *e != [1.0, 0.0, 0.0, 1.0]).map_or(base, |e| mul(e, base));
        // The matrix in 16.16, as Windows keeps the scale.
        let m = full.map(|v| (f64::from(v) * 65536.0).round());
        let (sx, sy) = (if flip.0 { -1.0 } else { 1.0 }, if flip.1 { -1.0 } else { 1.0 });
        let fixed = |p: P| ((sx * (p.0 * m[0] + p.1 * m[2])).round() as i32, (sy * (p.0 * m[1] + p.1 * m[3])).round() as i32);
        let wide = |p: (f32, f32)| (f64::from(p.0), f64::from(p.1));
        let mut out = Vec::new();
        for contour in &contours {
            let header = out.len();
            out.extend_from_slice(&[0; 4]);
            out.extend_from_slice(&TT_POLYGON_TYPE.to_le_bytes());
            let mut curves: Vec<(u16, Vec<P>)> = Vec::new();
            let mut from = wide(contour.start);
            for segment in &contour.segments {
                match *segment {
                    Piece::Line(p) => {
                        match curves.last_mut() {
                            // (A TTPOLYCURVE counts its points in a WORD.)
                            Some((TT_PRIM_LINE, points)) if points.len() < 0xFFFF => points.push(wide(p)),
                            _ => curves.push((TT_PRIM_LINE, vec![wide(p)])),
                        }
                        from = wide(p);
                    }
                    Piece::Cubic(a, b, p) => {
                        let c = [from, wide(a), wide(b), wide(p)];
                        if cubic {
                            curves.push((TT_PRIM_CSPLINE, vec![c[1], c[2], c[3]]));
                        } else {
                            let third = (c[3].0 - 3.0 * c[2].0 + 3.0 * c[1].0 - c[0].0, c[3].1 - 3.0 * c[2].1 + 3.0 * c[1].1 - c[0].1);
                            let (bx, by) = ((third.0 * m[0] + third.1 * m[2]) / 65536.0, (third.0 * m[1] + third.1 * m[3]) / 65536.0);
                            let pieces = quadratics_of((bx * bx + by * by).sqrt());
                            let mut points = Vec::with_capacity(pieces + 1);
                            for i in 0..pieces {
                                let q = if pieces == 1 { c } else { part(c, i as f64 / pieces as f64, (i + 1) as f64 / pieces as f64) };
                                points.push(((3.0 * (q[1].0 + q[2].0) - q[0].0 - q[3].0) / 4.0, (3.0 * (q[1].1 + q[2].1) - q[0].1 - q[3].1) / 4.0));
                            }
                            points.push(c[3]);
                            curves.push((TT_PRIM_QSPLINE, points));
                        }
                        from = wide(p);
                    }
                }
            }
            let point = |out: &mut Vec<u8>, p: P| {
                let (x, y) = fixed(p);
                out.extend_from_slice(&x.to_le_bytes());
                out.extend_from_slice(&y.to_le_bytes());
            };
            point(&mut out, wide(contour.start));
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
        Some(out)
    }
}
