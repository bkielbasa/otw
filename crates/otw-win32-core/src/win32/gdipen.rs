//! GDI's pens as Windows draws them (#304).
//!
//! A pen is drawn one of two ways, as on Windows:
//!
//! - A cosmetic pen one pixel wide plots the pixels of each line (the
//!   end point left out), in the pen's colour. A dashed one walks its
//!   dash pattern pixel by pixel along the whole polyline; where the
//!   pattern is off, an old-style pen (`CreatePen`) paints the
//!   background colour when the DC is OPAQUE, a pen from `ExtCreatePen`
//!   leaves the pixel alone.
//! - A geometric pen (`PS_GEOMETRIC`), or any pen wider than a pixel, is
//!   drawn through a region: every segment becomes a band as wide as the
//!   pen, the ends get their caps (round, square or flat), the corners
//!   their joins (round, bevel or a mitre within the DC's mitre limit),
//!   and the whole is painted once with the pen's brush, which can be a
//!   hatch or a pattern. A dashed wide pen's dashes are each such a
//!   polyline, with their own caps.
//!
//! A solid wide polyline or polygon is built as Windows builds it
//! (#1032, [`fixed`]): its outline in sixteenths of a pixel round the
//! pen's polygon, filled by the pixel-corner rule, as measured on
//! Windows. So are curves, ellipses, round rectangles, arcs and
//! StrokePath (#1102, [`widen_traces`] of the path `gdipath` makes of
//! the call). Rectangles and dashed wide pens keep the older geometry
//! below, which is Wine's dib driver's
//! (dlls/win32u/dibdrv/objects.c: `wide_line_segment`, `add_cap`, `add_join`, `create_miter_region`,
//! `dashed_wide_pen_lines`), whose results match Windows' in Wine's
//! dlls/gdi32/tests/dib.c ("wide pen", "wide pen - flat caps, mitred",
//! "wide pen - square caps, bevelled", "wide brushed pen", "dashed wide
//! brushed pen") and pen.c (`test_ps_alternate`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use crate::win32::gfx::{self, Fill, MonoColors, Rect, Region, Rgb, Target};

pub const PS_STYLE_MASK: u32 = 0xF;
pub const PS_SOLID: u32 = 0;
pub const PS_NULL: u32 = 5;
pub const PS_INSIDEFRAME: u32 = 6;
pub const PS_USERSTYLE: u32 = 7;
pub const PS_ALTERNATE: u32 = 8;
pub const PS_ENDCAP_ROUND: u32 = 0;
pub const PS_ENDCAP_SQUARE: u32 = 0x100;
pub const PS_ENDCAP_FLAT: u32 = 0x200;
pub const PS_ENDCAP_MASK: u32 = 0xF00;
pub const PS_JOIN_ROUND: u32 = 0;
pub const PS_JOIN_BEVEL: u32 = 0x1000;
pub const PS_JOIN_MITER: u32 = 0x2000;
pub const PS_JOIN_MASK: u32 = 0xF000;
pub const PS_GEOMETRIC: u32 = 0x10000;
pub const PS_TYPE_MASK: u32 = 0xF0000;

/// `PS_DASH` to `PS_DASHDOTDOT` of a pen one pixel wide, in pixels.
const COSMETIC_DASHES: [&[u32]; 4] = [&[18, 6], &[3, 3], &[9, 6, 3, 6], &[9, 3, 3, 3, 3, 3]];
/// The same of a geometric pen, in pen widths.
const GEOMETRIC_DASHES: [&[u32]; 4] = [&[3, 1], &[1, 1], &[3, 1, 1, 1], &[3, 1, 1, 1, 1, 1]];

/// A pen resolved for drawing on a DC: device width, style, brush.
#[derive(Clone, Debug)]
pub struct PenDraw {
    /// `PS_NULL`: nothing is drawn.
    pub null: bool,
    /// In device pixels (1 for a cosmetic pen).
    pub width: i32,
    /// `PS_SOLID` to `PS_ALTERNATE`.
    pub style: u32,
    pub endcap: u32,
    pub join: u32,
    /// Drawn through a region (geometric, or wider than a pixel).
    pub region: bool,
    /// The pen's brush (its colour, for most pens).
    pub fill: Fill,
    /// The DC's ROP2.
    pub mode: u32,
    /// Where a one-pixel dashed pen's pattern is off: the background
    /// colour (an old-style pen on an OPAQUE DC), else nothing.
    pub gap: Option<Rgb>,
    /// The dash pattern, on first (empty: solid).
    pub dashes: Vec<u32>,
    /// A geometric pen's dash pattern in logical units, as the widener
    /// counts dashes along a line (#1192; empty for any other pen).
    pub dash_units: Vec<u32>,
    /// The brush origin, in surface pixels.
    pub origin: (i32, i32),
    pub mono: MonoColors,
    /// The DC's mitre limit (SetMiterLimit).
    pub miter: f32,
    /// The pen's device width and height, each rounded half up (they
    /// differ under an anisotropic mapping): the polygon a solid wide
    /// line is widened with (#1032).
    pub nib: (i32, i32),
    /// Half the pen's device width and height in sixteenths of a pixel,
    /// unrounded (the radii of the flattened ellipse a pen from seven
    /// pixels widens with, #1081).
    pub radius: (i32, i32),
    /// A logical unit in pixels across and down (the world transform's
    /// and the mapping's scale): a square cap's length is worked out in
    /// logical units (#1195).
    pub unit: (f64, f64),
    /// The world transform's turn as its cosine and sine, (1, 0) for
    /// none: a square cap's length counts the line's logical units along
    /// the turned axes (#1233).
    pub turn: (f64, f64),
    /// The half axes of a geometric or wide pen's circle through a world
    /// transform that neither keeps the axes nor only turns an even scale
    /// (`fixed::Pen::skew`, #1385); None otherwise.
    pub skew: Option<((f64, f64), (f64, f64))>,
}

impl PenDraw {
    /// Whether the 28.4 widener draws the pen ([`fixed`]): a solid wide
    /// one, or a geometric one of any width, dashed or not (#1192;
    /// measured, caps1192 "tie1192": a solid geometric pen one pixel wide
    /// draws FillPath of WidenPath too, all 32 cases, where OTW's thin
    /// line had 6).
    pub fn widens_fixed(&self) -> bool {
        !self.null && self.region && (self.dashes.is_empty() || !self.dash_units.is_empty())
    }

    /// A plain one-pixel solid pen of `color`.
    pub fn solid(color: Rgb, mode: u32) -> PenDraw {
        PenDraw {
            null: false,
            width: 1,
            style: PS_SOLID,
            endcap: PS_ENDCAP_ROUND,
            join: PS_JOIN_ROUND,
            region: false,
            fill: Fill::Solid(color),
            mode,
            gap: None,
            dashes: Vec::new(),
            dash_units: Vec::new(),
            origin: (0, 0),
            mono: MonoColors { foreground: 0, background: 0xFF_FFFF },
            miter: 10.0,
            nib: (1, 1),
            radius: (8, 8),
            unit: (1.0, 1.0),
            turn: (1.0, 0.0),
            skew: None,
        }
    }

    /// The dash pattern of a pen of `style` (the whole of it) and device
    /// `width`; `ext` for a pen from ExtCreatePen, with its `entries`
    /// (PS_USERSTYLE). As Wine's `dibdrv_SelectPen`: a geometric pen's
    /// dashes are in pen widths, shortened by a width each when its caps
    /// stick out; a cosmetic user style is in units of three pixels; a
    /// wide cosmetic pen is not dashed.
    pub fn dash_pattern(style: u32, width: i32, ext: bool, entries: &[u32]) -> Vec<u32> {
        let geometric = ext && style & PS_TYPE_MASK == PS_GEOMETRIC;
        let endcap = style & PS_ENDCAP_MASK;
        let scale = |mut dashes: Vec<u32>, by: u32, endcap: u32| {
            for d in &mut dashes {
                *d = d.saturating_mul(by);
            }
            if endcap != PS_ENDCAP_FLAT {
                for i in (0..dashes.len().saturating_sub(1)).step_by(2) {
                    dashes[i] = dashes[i].saturating_sub(by);
                    dashes[i + 1] = dashes[i + 1].saturating_add(by);
                }
            }
            dashes
        };
        let dashes = match style & PS_STYLE_MASK {
            kind @ 1..=4 => {
                let i = kind as usize - 1;
                if geometric {
                    let d = GEOMETRIC_DASHES[i].to_vec();
                    if width > 1 {
                        scale(d, width as u32, endcap)
                    } else {
                        d
                    }
                } else if width == 1 {
                    COSMETIC_DASHES[i].to_vec()
                } else {
                    Vec::new()
                }
            }
            PS_ALTERNATE => vec![1, 1],
            PS_USERSTYLE if ext => {
                let d = entries.to_vec();
                if geometric {
                    d
                } else {
                    scale(d, 3, PS_ENDCAP_FLAT)
                }
            }
            _ => Vec::new(),
        };
        // A pattern with nothing in it is drawn solid.
        if dashes.iter().all(|&d| d == 0) {
            Vec::new()
        } else {
            dashes
        }
    }

    /// The dashes and gaps of a geometric pen of `style` in logical
    /// units, a dash first, as the widener counts them along a line
    /// ([`fixed::dashes`]); empty for a solid one. `width` is the pen's
    /// own, as it was made.
    ///
    /// Measured (caps1192, pens 1 to 13 wide): PS_DASH is 3 widths and a
    /// gap of 1, PS_DOT 1 and 1, PS_DASHDOT 3, 1, 1, 1 and PS_DASHDOTDOT
    /// 3, 1, 1, 1, 1, 1, at a width of 1 too; with round or square caps
    /// each dash is a width shorter and its caps make it up, so a dot is
    /// a dash without length. PS_USERSTYLE's entries are logical units
    /// whatever the width and are not shortened: the caps stick out of
    /// them.
    pub fn dash_units(style: u32, width: i32, entries: &[u32]) -> Vec<u32> {
        let w = width.max(1) as u32;
        let dashes: Vec<u32> = match style & PS_STYLE_MASK {
            kind @ 1..=4 => {
                let flat = style & PS_ENDCAP_MASK == PS_ENDCAP_FLAT;
                GEOMETRIC_DASHES[kind as usize - 1].iter().enumerate().map(|(i, d)| if flat { d * w } else if i % 2 == 0 { (d - 1) * w } else { (d + 1) * w }).collect()
            }
            PS_USERSTYLE => entries.to_vec(),
            _ => Vec::new(),
        };
        if dashes.iter().all(|&d| d == 0) {
            Vec::new()
        } else {
            dashes
        }
    }
}

/// Where in its dash pattern a pen is.
#[derive(Clone, Copy, Debug)]
struct DashPos {
    index: usize,
    left: u32,
    mark: bool,
}

struct Dasher<'a> {
    dashes: &'a [u32],
    total: u32,
    pos: DashPos,
}

impl<'a> Dasher<'a> {
    fn new(dashes: &'a [u32]) -> Dasher<'a> {
        let mut total: u32 = dashes.iter().fold(0u32, |a, &d| a.saturating_add(d));
        // An odd count goes round twice, on and off swapped.
        if dashes.len() % 2 == 1 {
            total = total.saturating_mul(2);
        }
        Dasher { dashes, total, pos: DashPos { index: 0, left: dashes.first().copied().unwrap_or(0), mark: true } }
    }

    /// Move `n` pixels along the pattern.
    fn skip(&mut self, n: u32) {
        if self.dashes.is_empty() || self.total == 0 {
            return;
        }
        let mut skip = n % self.total;
        loop {
            if self.pos.left > skip {
                self.pos.left -= skip;
                return;
            }
            skip -= self.pos.left;
            self.pos.index = (self.pos.index + 1) % self.dashes.len();
            self.pos.left = self.dashes[self.pos.index];
            self.pos.mark = !self.pos.mark;
            if skip == 0 {
                return;
            }
        }
    }
}

/// The pixels a pen covers, as spans by row; overlaps count once, so a
/// ROP like XOR touches each pixel once.
#[derive(Clone, Debug, Default)]
pub struct Coverage {
    rows: BTreeMap<i32, Vec<(i32, i32)>>,
}

impl Coverage {
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn add_span(&mut self, y: i32, x0: i32, x1: i32) {
        if x1 > x0 {
            self.rows.entry(y).or_default().push((x0, x1));
        }
    }

    pub fn add_rect(&mut self, r: Rect) {
        let r = r.normalized();
        for y in r.top..r.bottom {
            self.add_span(y, r.left, r.right);
        }
    }

    fn add_point(&mut self, x: i32, y: i32) {
        self.add_span(y, x, x + 1);
    }

    fn add_region(&mut self, region: &Region, dx: i32, dy: i32) {
        for r in &region.rects {
            self.add_rect(r.offset(dx, dy));
        }
    }

    /// A polygon's region (ALTERNATE), as CreatePolygonRgn makes it.
    fn add_polygon(&mut self, points: &[(i32, i32)]) {
        for (y, x0, x1) in gfx::polygon_spans(points, false) {
            self.add_span(y, x0, x1);
        }
    }

    /// The covered spans `(y, x0, x1)`, each row's merged and in order.
    pub fn spans(&self) -> Vec<(i32, i32, i32)> {
        let mut out = Vec::new();
        for (&y, row) in &self.rows {
            let mut row = row.clone();
            row.sort_unstable();
            let mut current: Option<(i32, i32)> = None;
            for (x0, x1) in row {
                match &mut current {
                    Some((_, end)) if x0 <= *end => *end = (*end).max(x1),
                    _ => {
                        if let Some((a, b)) = current {
                            out.push((y, a, b));
                        }
                        current = Some((x0, x1));
                    }
                }
            }
            if let Some((a, b)) = current {
                out.push((y, a, b));
            }
        }
        out
    }

    /// `spans` without what is covered (a shape's interior less its
    /// outline, as Wine's dibdrv takes the pen's region from the brush's).
    pub fn uncovered(&self, spans: &[(i32, i32, i32)]) -> Vec<(i32, i32, i32)> {
        let mut covered: BTreeMap<i32, Vec<(i32, i32)>> = BTreeMap::new();
        for (y, x0, x1) in self.spans() {
            covered.entry(y).or_default().push((x0, x1));
        }
        let mut out = Vec::new();
        for &(y, left, right) in spans {
            let mut x = left;
            for &(x0, x1) in covered.get(&y).map(Vec::as_slice).unwrap_or(&[]) {
                if x1 <= x {
                    continue;
                }
                if x0 >= right {
                    break;
                }
                if x0 > x {
                    out.push((y, x, x0));
                }
                x = x.max(x1);
            }
            if x < right {
                out.push((y, x, right));
            }
        }
        out
    }

    /// `rect`'s spans without what is covered.
    pub fn outside_in(&self, rect: Rect) -> Vec<(i32, i32, i32)> {
        let rect = rect.normalized();
        let mut covered: BTreeMap<i32, Vec<(i32, i32)>> = BTreeMap::new();
        for (y, x0, x1) in self.spans() {
            covered.entry(y).or_default().push((x0, x1));
        }
        let mut out = Vec::new();
        for y in rect.top..rect.bottom {
            let mut x = rect.left;
            for &(x0, x1) in covered.get(&y).map(Vec::as_slice).unwrap_or(&[]) {
                if x0 > x {
                    out.push((y, x, x0.min(rect.right)));
                }
                x = x.max(x1);
                if x >= rect.right {
                    break;
                }
            }
            if x < rect.right {
                out.push((y, x, rect.right));
            }
        }
        out.retain(|&(_, a, b)| b > a);
        out
    }
}

/// Stroke a polyline (closed: back to its first point) of surface points
/// with the pen.
pub fn stroke(target: &mut Target<'_>, pen: &PenDraw, points: &[(i32, i32)], close: bool) {
    if pen.null || points.len() < 2 {
        return;
    }
    if !pen.region {
        thin(target, pen, points, close);
        return;
    }
    let mut cover = Coverage::default();
    outline_widened(pen, points, close, &mut cover);
    paint(target, pen, &cover);
}

/// [`outline`] of a polyline or polygon: a solid wide pen's as Windows
/// widens it (#1032), the rest as before. (Rectangle keeps [`outline`]:
/// Windows' Rectangle is not its widened path.)
pub fn outline_widened(pen: &PenDraw, points: &[(i32, i32)], close: bool, cover: &mut Coverage) {
    if pen.null || points.len() < 2 {
        return;
    }
    let pts: Vec<fixed::P16> = points.iter().map(|&(x, y)| (x * 16, y * 16)).collect();
    if widen_fixed(pen, &pts, close, cover) {
        return;
    }
    outline(pen, points, close, cover);
}

/// A solid wide pen's polyline from points in sixteenths of a pixel (a
/// transform's fractions kept, as Windows widens them); false, drawing
/// nothing, for any other pen or a polyline without length.
pub fn stroke_fixed(target: &mut Target<'_>, pen: &PenDraw, points: &[fixed::P16], close: bool) -> bool {
    if pen.null || points.len() < 2 {
        return true;
    }
    let mut cover = Coverage::default();
    if !widen_fixed(pen, points, close, &mut cover) {
        return false;
    }
    paint(target, pen, &cover);
    true
}

/// What a wide pen covers along a path's figures, their points in
/// sixteenths of a pixel on the surface (#1102): the figures' outlines
/// ([`fixed::outline_trace`]; a dashed geometric pen's dashes',
/// [`fixed::outline_dashed`], #1192) filled together, which is what
/// Windows draws for StrokePath and for a curve or a shape made of curves
/// (measured, caps1102 "shape1102": all 380 drawings are FillPath of
/// WidenPath). A figure without length is the old geometry's dot. False,
/// covering nothing, for any other pen.
pub fn widen_traces(pen: &PenDraw, traces: &[fixed::Trace], cover: &mut Coverage) -> bool {
    if !pen.widens_fixed() {
        return false;
    }
    let wide = widen_pen(pen);
    let mut figures = Vec::new();
    for trace in traces {
        if !pen.dash_units.is_empty() {
            figures.extend(fixed::outline_dashed(wide, trace, &pen.dash_units));
            continue;
        }
        match fixed::outline_trace(wide, trace) {
            Some(outline) => figures.extend(outline),
            None => {
                let points: Vec<(i32, i32)> = trace.points.iter().map(|p| ((p.0 + 8).div_euclid(16), (p.1 + 8).div_euclid(16))).collect();
                outline(pen, &points, trace.closed, cover);
            }
        }
    }
    for (y, x0, x1) in fixed::fill(&figures) {
        cover.add_span(y, x0, x1);
    }
    true
}

/// Paint what a pen covers with its brush.
pub fn paint(target: &mut Target<'_>, pen: &PenDraw, cover: &Coverage) {
    target.fill_spans(&cover.spans(), &pen.fill, pen.mode, pen.origin, pen.mono);
}

/// The pixels a region pen covers along a polyline.
pub fn outline(pen: &PenDraw, points: &[(i32, i32)], close: bool, cover: &mut Coverage) {
    if pen.null || points.len() < 2 {
        return;
    }
    let mut dash = Dasher::new(&pen.dashes);
    if pen.width <= 1 {
        let mut each = |x: i32, y: i32, mark: bool| {
            if mark {
                cover.add_point(x, y);
            }
        };
        walk_thin(points, close, &mut dash, &mut each);
        return;
    }
    let mut wide = Wide::new(pen, cover);
    if pen.dashes.is_empty() {
        wide.lines(points, close);
    } else {
        wide.dashed(points, close, &mut dash);
    }
}

/// A solid wide polyline as Windows widens it (#1032): its outline in
/// sixteenths of a pixel, filled by the pixel-corner rule. False when
/// it has no length (the old geometry draws its dot).
fn widen_fixed(pen: &PenDraw, points: &[fixed::P16], close: bool, cover: &mut Coverage) -> bool {
    if !pen.widens_fixed() {
        return false;
    }
    let closed = close && points.len() > 2;
    let figures = if pen.dash_units.is_empty() {
        let Some(figures) = fixed::outline(widen_pen(pen), points, closed) else { return false };
        figures
    } else {
        fixed::outline_dashed(widen_pen(pen), &fixed::Trace { points: points.to_vec(), closed, ..fixed::Trace::default() }, &pen.dash_units)
    };
    for (y, x0, x1) in fixed::fill(&figures) {
        cover.add_span(y, x0, x1);
    }
    true
}

/// The pen as the 28.4 widener takes it: its device size and radii, its
/// caps and joins.
pub fn widen_pen(pen: &PenDraw) -> fixed::Pen {
    let cap = match pen.endcap {
        PS_ENDCAP_SQUARE => fixed::Cap::Square,
        PS_ENDCAP_FLAT => fixed::Cap::Flat,
        _ => fixed::Cap::Round,
    };
    let join = match pen.join {
        PS_JOIN_BEVEL => fixed::Join::Bevel,
        PS_JOIN_MITER => fixed::Join::Miter,
        _ => fixed::Join::Round,
    };
    let (size, radius, unit) = if pen.nib.0 > 1 || pen.nib.1 > 1 { (pen.nib, pen.radius, pen.unit) } else { ((pen.width, pen.width), (8 * pen.width, 8 * pen.width), if pen.dash_units.is_empty() { (1.0, 1.0) } else { pen.unit }) };
    fixed::Pen { size, radius, unit, turn: pen.turn, skew: pen.skew, cap, join, miter: pen.miter }
}

/// A one-pixel solid pen's polyline through points in sixteenths that
/// are not all whole pixels (a world transform's fractions), as Windows
/// draws it (#1079, [`fixed::thin_pixels`]); false, drawing nothing, for
/// a wide, dashed or styled pen.
pub fn thin_fixed(target: &mut Target<'_>, pen: &PenDraw, points: &[fixed::P16]) -> bool {
    if pen.null {
        return true;
    }
    if pen.region || !pen.dashes.is_empty() || pen.gap.is_some() {
        return false;
    }
    let color = match pen.fill {
        Fill::Solid(c) => c,
        _ => pen.fill.sample(0, 0, pen.origin, pen.mono).unwrap_or(0),
    };
    for (x, y) in fixed::thin_pixels(points) {
        target.plot(x, y, color, pen.mode);
    }
    true
}

/// A one-pixel cosmetic pen: plotted pixel by pixel.
fn thin(target: &mut Target<'_>, pen: &PenDraw, points: &[(i32, i32)], close: bool) {
    let color = match pen.fill {
        Fill::Solid(c) => c,
        _ => pen.fill.sample(0, 0, pen.origin, pen.mono).unwrap_or(0),
    };
    let mut dash = Dasher::new(&pen.dashes);
    let mut each = |x: i32, y: i32, mark: bool| {
        if mark {
            target.plot(x, y, color, pen.mode);
        } else if let Some(gap) = pen.gap {
            target.plot(x, y, gap, pen.mode);
        }
    };
    walk_thin(points, close, &mut dash, &mut each);
}

/// Each pixel of a one-pixel polyline (each line without its end point),
/// with whether the dash pattern is on there.
fn walk_thin(points: &[(i32, i32)], close: bool, dash: &mut Dasher<'_>, each: &mut impl FnMut(i32, i32, bool)) {
    let n = points.len();
    let lines = if close { n } else { n - 1 };
    for i in 0..lines {
        let (a, b) = (points[i], points[(i + 1) % n]);
        for (x, y) in gfx::line_points(a.0, a.1, b.0, b.1, false) {
            each(x, y, dash.pos.mark);
            dash.skip(1);
        }
    }
}

/// A side of a wide line's band at one of its ends: from `start` to
/// `end` across the line, with the line's direction.
#[derive(Clone, Copy, Debug, Default)]
struct Face {
    start: (i32, i32),
    end: (i32, i32),
    dx: i32,
    dy: i32,
}

/// Half away from zero, as Wine's `round` macro.
fn round(v: f64) -> i32 {
    v.round() as i32
}

struct Wide<'p, 'c> {
    pen: &'p PenDraw,
    cover: &'c mut Coverage,
    /// The round cap and join (CreateEllipticRgn around the origin).
    round: Option<Region>,
}

impl<'p, 'c> Wide<'p, 'c> {
    fn new(pen: &'p PenDraw, cover: &'c mut Coverage) -> Wide<'p, 'c> {
        let w = pen.width;
        let round = (pen.join == PS_JOIN_ROUND || pen.endcap == PS_ENDCAP_ROUND).then(|| {
            let (l, t, r, b) = (-(w / 2), -(w / 2), (w + 1) / 2 + 1, (w + 1) / 2 + 1);
            Region::round_rect(l, t, r, b, r - l, b - t)
        });
        Wide { pen, cover, round }
    }

    fn add_round(&mut self, pt: (i32, i32)) {
        if let Some(round) = &self.round {
            self.cover.add_region(round, pt.0, pt.1);
        }
    }

    fn cap(&mut self, pt: (i32, i32)) {
        // A square cap lengthens the end segment; a flat one is nothing.
        if self.pen.endcap != PS_ENDCAP_SQUARE && self.pen.endcap != PS_ENDCAP_FLAT {
            self.add_round(pt);
        }
    }

    /// The mitre of two faces meeting at `pt`, if it is within the limit.
    fn miter(&self, pt: (i32, i32), f1: Face, f2: Face) -> Option<[(i32, i32); 5]> {
        let (mut f1, mut f2) = (f1, f2);
        let mut det = f1.dx as i64 * f2.dy as i64 - f1.dy as i64 * f2.dx as i64;
        if det == 0 {
            return None;
        }
        if det < 0 {
            core::mem::swap(&mut f1, &mut f2);
            det = -det;
        }
        let (p1, p2) = (f1.start, f2.end);
        let a = (p2.0 as i64 * f2.dy as i64 - p2.1 as i64 * f2.dx as i64) as f64 / det as f64;
        let b = (p1.0 as i64 * f1.dy as i64 - p1.1 as i64 * f1.dx as i64) as f64 / det as f64;
        let x = a * f1.dx as f64 - b * f2.dx as f64;
        let y = a * f1.dy as f64 - b * f2.dy as f64;
        let (ex, ey) = (x - pt.0 as f64, y - pt.1 as f64);
        let limit = self.pen.miter as f64 * self.pen.width as f64;
        if (ex * ex + ey * ey) * 4.0 > limit * limit {
            return None;
        }
        Some([f2.start, f1.start, (round(x), round(y)), f2.end, f1.end])
    }

    fn join(&mut self, pt: (i32, i32), f1: Face, f2: Face) {
        match self.pen.join {
            PS_JOIN_MITER | PS_JOIN_BEVEL => {
                let mitre = if self.pen.join == PS_JOIN_MITER { self.miter(pt, f1, f2) } else { None };
                match mitre {
                    Some(points) => self.cover.add_polygon(&points),
                    None => self.cover.add_polygon(&[f1.start, f2.end, f1.end, f2.start]),
                }
            }
            _ => self.add_round(pt),
        }
    }

    /// One segment's band from `p1` to `p2` in direction (dx, dy), with
    /// square caps where asked; its faces at either end. None for no
    /// length.
    fn segment(&mut self, p1: (i32, i32), p2: (i32, i32), dx: i32, dy: i32, cap1: bool, cap2: bool) -> Option<(Face, Face)> {
        let w = self.pen.width;
        let sq1 = cap1 && self.pen.endcap == PS_ENDCAP_SQUARE;
        let sq2 = cap2 && self.pen.endcap == PS_ENDCAP_SQUARE;
        if dx == 0 && dy == 0 {
            return None;
        }
        let (mut f1, mut f2) = (Face::default(), Face::default());
        if dy == 0 {
            let top = p1.1 - w / 2;
            let mut r = Rect::new(p1.0.min(p2.0), top, p1.0.max(p2.0), top + w);
            if (sq1 && dx > 0) || (sq2 && dx < 0) {
                r.left -= w / 2;
            }
            if (sq2 && dx > 0) || (sq1 && dx < 0) {
                r.right += w / 2;
            }
            self.cover.add_rect(r);
            if dx > 0 {
                f1.start = (r.left, r.bottom);
                f1.end = (r.left, r.top);
                f2.start = (r.right - 1, r.top);
                f2.end = (r.right - 1, r.bottom);
            } else {
                f1.start = (r.right, r.top);
                f1.end = (r.right, r.bottom);
                f2.start = (r.left + 1, r.bottom);
                f2.end = (r.left + 1, r.top);
            }
        } else if dx == 0 {
            let left = p1.0 - w / 2;
            let mut r = Rect::new(left, p1.1.min(p2.1), left + w, p1.1.max(p2.1));
            if (sq1 && dy > 0) || (sq2 && dy < 0) {
                r.top -= w / 2;
            }
            if (sq2 && dy > 0) || (sq1 && dy < 0) {
                r.bottom += w / 2;
            }
            self.cover.add_rect(r);
            if dy > 0 {
                f1.start = (r.left, r.top);
                f1.end = (r.right, r.top);
                f2.start = (r.right, r.bottom - 1);
                f2.end = (r.left, r.bottom - 1);
            } else {
                f1.start = (r.right, r.bottom);
                f1.end = (r.left, r.bottom);
                f2.start = (r.left, r.top + 1);
                f2.end = (r.right, r.top + 1);
            }
        } else {
            let len = (dx as f64).hypot(dy as f64);
            let width_x = w as f64 * dy.abs() as f64 / len;
            let width_y = w as f64 * dx.abs() as f64 / len;
            let mut narrow = (round(width_x / 2.0), round(width_y / 2.0));
            let mut wide = (round((width_x + 1.0) / 2.0), round((width_y + 1.0) / 2.0));
            if dx < 0 {
                wide.1 = -wide.1;
                narrow.1 = -narrow.1;
            }
            if dy < 0 {
                core::mem::swap(&mut narrow, &mut wide);
                wide.0 = -wide.0;
                narrow.0 = -narrow.0;
            }
            let mut pts = [
                (p1.0 - narrow.0, p1.1 + narrow.1),
                (p1.0 + wide.0, p1.1 - wide.1),
                (p2.0 + wide.0, p2.1 - wide.1),
                (p2.0 - narrow.0, p2.1 + narrow.1),
            ];
            if sq1 {
                for p in &mut pts[0..2] {
                    p.0 -= narrow.1;
                    p.1 -= narrow.0;
                }
            }
            if sq2 {
                for p in &mut pts[2..4] {
                    p.0 += wide.1;
                    p.1 += wide.0;
                }
            }
            self.cover.add_polygon(&pts);
            f1.start = pts[0];
            f1.end = pts[1];
            f2.start = pts[2];
            f2.end = pts[3];
        }
        f1.dx = dx;
        f2.dx = dx;
        f1.dy = dy;
        f2.dy = dy;
        Some((f1, f2))
    }

    /// `count` segments of `points` from index `start` (wrapping round),
    /// the first starting at `first` and the last ending at `last`
    /// (where a dash starts and ends), joined, and capped unless closed.
    #[allow(clippy::too_many_arguments)]
    fn segments(&mut self, points: &[(i32, i32)], close: bool, start: usize, count: usize, first: (i32, i32), last: (i32, i32)) {
        let n = points.len();
        if count == 0 || n < 2 {
            return;
        }
        if !close {
            self.cap(first);
            self.cap(last);
        }
        let dir = |i: usize| {
            let (a, b) = (points[i % n], points[(i + 1) % n]);
            (b.0 - a.0, b.1 - a.1)
        };
        if count == 1 {
            let (dx, dy) = dir(start);
            self.segment(first, last, dx, dy, true, true);
            return;
        }
        let (dx, dy) = dir(start);
        let begin = self.segment(first, points[(start + 1) % n], dx, dy, !close, false);
        let first_face = begin.map(|f| f.0);
        let mut previous = begin.map(|f| f.1);
        for i in 1..count - 1 {
            let p1 = points[(start + i) % n];
            let p2 = points[(start + i + 1) % n];
            if let Some((f1, f2)) = self.segment(p1, p2, p2.0 - p1.0, p2.1 - p1.1, false, false) {
                if let Some(prev) = previous {
                    self.join(p1, prev, f1);
                }
                previous = Some(f2);
            }
        }
        let p1 = points[(start + count - 1) % n];
        let (dx, dy) = dir(start + count - 1);
        if let Some((f1, f2)) = self.segment(p1, last, dx, dy, false, !close) {
            if let Some(prev) = previous {
                self.join(p1, prev, f1);
            }
            if close {
                if let Some(first_face) = first_face {
                    self.join(last, f2, first_face);
                }
            }
        }
    }

    /// A solid wide polyline.
    fn lines(&mut self, points: &[(i32, i32)], close: bool) {
        let points = skip_empty_ends(points);
        let n = points.len();
        if close {
            self.segments(points, true, 0, n, points[0], points[0]);
        } else {
            self.segments(points, false, 0, n - 1, points[0], points[n - 1]);
        }
    }

    /// A dashed wide polyline: each dash a polyline of its own.
    fn dashed(&mut self, points: &[(i32, i32)], close: bool, dash: &mut Dasher<'_>) {
        let pts = skip_empty_ends(points);
        let n = pts.len();
        let lines = if close { n } else { n - 1 };
        let (mut start, mut cur_len) = (0usize, 0i64);
        // The first dash of a closed figure waits to be joined to its last.
        let mut initial: i64 = 0;
        let mut initial_point = (0, 0);
        let mut start_point = pts[0];
        let mut i = 0usize;
        while i < lines {
            let p1 = pts[i];
            let p2 = pts[if close && i == n - 1 { 0 } else { i + 1 }];
            let (mut dx, mut dy) = (p2.0 - p1.0, p2.1 - p1.1);
            if dx == 0 && dy == 0 {
                i += 1;
                continue;
            }
            let left = dash.pos.left as i64;
            if dy == 0 || dx == 0 {
                let length = (dx.abs() + dy.abs()) as i64;
                if length - cur_len < left {
                    dash.skip((length - cur_len) as u32);
                    cur_len = 0;
                    i += 1;
                    continue;
                }
                cur_len += left;
                if dy == 0 {
                    dx = if dx > 0 { cur_len as i32 } else { -cur_len as i32 };
                } else {
                    dy = if dy > 0 { cur_len as i32 } else { -cur_len as i32 };
                }
            } else {
                let len = (dx as f64).hypot(dy as f64);
                if len - (cur_len as f64) < left as f64 {
                    dash.skip((len - cur_len as f64) as u32);
                    cur_len = 0;
                    i += 1;
                    continue;
                }
                cur_len += left;
                dx = ((dx as i64 * cur_len) as f64 / len) as i32;
                dy = ((dy as i64 * cur_len) as f64 / len) as i32;
            }
            let end_point = (p1.0 + dx, p1.1 + dy);
            if dash.pos.mark {
                if initial == 0 && close {
                    initial = (i - start + 1) as i64;
                    initial_point = end_point;
                } else {
                    self.segments(pts, false, start, i - start + 1, start_point, end_point);
                }
            }
            if initial == 0 {
                initial = -1;
            }
            dash.skip(dash.pos.left);
            start_point = end_point;
            start = i;
            // The same segment again, from the dash's end.
        }
        if dash.pos.mark {
            let (count, end) = if initial > 0 {
                (n - start + initial as usize, initial_point)
            } else if close {
                (n - start, pts[0])
            } else {
                (n - start - 1, pts[n - 1])
            };
            self.segments(pts, false, start, count, start_point, end);
        } else if initial > 0 {
            self.segments(pts, false, 0, initial as usize, pts[0], initial_point);
        }
    }
}

// ── Ellipses and arcs as points (#316) ───────────────────────────────────
//
// Windows draws Ellipse, RoundRect, Arc, ArcTo, Chord and Pie as a
// polyline through the pixels of the ellipse, with whatever pen is
// selected: a one-pixel pen plots them, a wide or geometric pen builds
// its region along them with its caps, joins and dashes, as for any
// polyline. Wine's dibdrv (graphics.c: `ellipse_first_quadrant`,
// `get_arc_points`, `dibdrv_RoundRect`, `draw_arc`) traces them the same
// way, an integer ellipse after Alois Zingl, the trace CreateRoundRectRgn
// and CreateEllipticRgn use as well.

/// The first quadrant of an ellipse `width` by `height`, counterclockwise
/// from the x axis, relative to its bounding box's top left: from
/// (width - 1, height / 2) to x = width / 2.
pub fn ellipse_first_quadrant(width: i32, height: i32) -> Vec<(i32, i32)> {
    // (A point a step: an ellipse of the program's size, ±1e9, was a
    // quarter of 2e9 points, and its squares overflowed i64, #350. Its
    // error terms are 8 a² b: 2^18 a side keeps them in an i64.)
    let largest = 1 << 18;
    let (width, height) = (width.min(largest), height.min(largest));
    let (a, b) = (width as i64 - 1, height as i64 - 1);
    let (asq, bsq) = (8 * a * a, 8 * b * b);
    let mut dx = 4 * b * b * (1 - a);
    let mut dy = 4 * a * a * (1 + b % 2);
    let mut err = dx + dy + a * a * (b % 2);
    let mut pt = (a as i32, height / 2);
    let mut out = Vec::new();
    while pt.0 >= width / 2 {
        let e2 = 2 * err;
        out.push(pt);
        if e2 >= dx {
            pt.0 -= 1;
            dx += bsq;
            err += dx;
        }
        if e2 <= dy {
            pt.1 += 1;
            dy += asq;
            err += dy;
        }
    }
    out
}

/// Where the ray from an ellipse's centre through (x, y) meets the
/// quadrant `points` (relative to the centre), as an index into the four
/// quadrants laid end to end (Wine's `find_intersection`).
fn find_intersection(points: &[(i32, i32)], x: i32, y: i32) -> usize {
    let count = points.len();
    let (x, y) = (x as i64, y as i64);
    let p = |i: usize| (points[i].0 as i64, points[i].1 as i64);
    if y >= 0 {
        if x >= 0 {
            return (0..count).find(|&i| p(i).0 * y <= p(i).1 * x).unwrap_or(count);
        }
        let i = (0..count).find(|&i| p(i).0 * y < p(i).1 * -x).unwrap_or(count);
        return 2 * count - i;
    }
    if x >= 0 {
        let i = (0..count).find(|&i| p(i).0 * -y <= p(i).1 * x).unwrap_or(count);
        return 4 * count - i;
    }
    2 * count + (0..count).find(|&i| p(i).0 * -y < p(i).1 * -x).unwrap_or(count)
}

/// The pixels of the arc of the ellipse in `rect` from the ray through
/// `start` to the ray through `end` (both relative to the centre,
/// `rect.left + width / 2`, `rect.top + height / 2`), the way
/// SetArcDirection says (`clockwise`: AD_CLOCKWISE). The same ray twice
/// is the whole ellipse.
pub fn arc_points(clockwise: bool, rect: Rect, start: (i32, i32), end: (i32, i32)) -> Vec<(i32, i32)> {
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    if width <= 0 || height <= 0 {
        return Vec::new();
    }
    let mut q = ellipse_first_quadrant(width, height);
    for p in &mut q {
        p.0 -= width / 2;
        p.1 -= height / 2;
    }
    let count = q.len();
    let (mut start, mut end) = (start, end);
    if !clockwise {
        start.1 = -start.1;
        end.1 = -end.1;
    }
    let start_pos = find_intersection(&q, start.0, start.1);
    let mut end_pos = find_intersection(&q, end.0, end.1);
    if end_pos <= start_pos {
        end_pos += 4 * count;
    }
    let (cx, cy) = (rect.left + width / 2, rect.top + height / 2);
    let (rx, by) = (rect.right - 1 - width / 2, rect.bottom - 1 - height / 2);
    (start_pos..end_pos)
        .map(|i| {
            let (j, k) = (q[i % count], q[count - 1 - i % count]);
            match ((i / count) % 4, clockwise) {
                (0, true) => (cx + j.0, cy + j.1),
                (1, true) => (rx - k.0, cy + k.1),
                (2, true) => (rx - j.0, by - j.1),
                (3, true) => (cx + k.0, by - k.1),
                (0, false) => (cx + j.0, by - j.1),
                (1, false) => (rx - k.0, by - k.1),
                (2, false) => (rx - j.0, cy + j.1),
                _ => (cx + k.0, cy + k.1),
            }
        })
        .collect()
}

/// The closed outline of a rectangle with corners of ellipses `ew` by
/// `eh` (more than 2 each, at most the rectangle's size), starting on the
/// right side and going round the way SetArcDirection says, as Wine's
/// `dibdrv_RoundRect` builds it: the top right corner's quadrant, then it
/// mirrored left to right and that top to bottom. `Ellipse` is the case
/// of corners the size of the rectangle.
pub fn round_rect_points(rect: Rect, ew: i32, eh: i32, clockwise: bool) -> Vec<(i32, i32)> {
    let q = ellipse_first_quadrant(ew, eh);
    let mut count = q.len();
    let mut points = vec![(0, 0); 4 * count + 4];
    for (i, p) in q.iter().enumerate() {
        points[i] = if clockwise { (rect.right - ew + p.0, rect.bottom - eh + p.1) } else { (rect.right - ew + p.0, rect.top + eh - 1 - p.1) };
    }
    // Left to right; the middle point once where the ellipse is the
    // rectangle's whole odd width.
    let mut end = 2 * count - 1;
    if ew % 2 == 1 && ew == rect.right - rect.left {
        end -= 1;
    }
    for i in 0..count {
        points[end - i] = (rect.left + rect.right - 1 - points[i].0, points[i].1);
    }
    count = end + 1;
    // Top to bottom.
    let mut end = 2 * count - 1;
    if eh % 2 == 1 && eh == rect.bottom - rect.top {
        end -= 1;
    }
    for i in 0..count {
        points[end - i] = (points[i].0, rect.top + rect.bottom - 1 - points[i].1);
    }
    points.truncate(end + 1);
    points
}

/// A polyline without repeated points at its ends (at least two kept).
fn skip_empty_ends(points: &[(i32, i32)]) -> &[(i32, i32)] {
    let mut p = points;
    while p.len() > 2 && p[0] == p[1] {
        p = &p[1..];
    }
    while p.len() > 2 && p[p.len() - 1] == p[p.len() - 2] {
        p = &p[..p.len() - 1];
    }
    p
}

pub mod fixed;

#[cfg(test)]
mod tests;
