//! What fills the pixels: GDI+'s brushes (solid, hatch, linear gradient,
//! path gradient, texture) sampled at a pixel, and compositing a colour
//! over a pixel by its coverage (source over, or source copy).
//!
//! Colours are ARGB (0xAARRGGBB, not premultiplied).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::geom::{Matrix, Pt, RectF, IDENTITY};
use super::image::Bitmap;

/// WrapMode.
pub const WRAP_TILE: u32 = 0;
pub const WRAP_FLIP_X: u32 = 1;
pub const WRAP_FLIP_Y: u32 = 2;
pub const WRAP_FLIP_XY: u32 = 3;
pub const WRAP_CLAMP: u32 = 4;

/// A linear gradient: colours along t, which is 0 at the start and 1 at
/// the end (`to_t` takes a point of the brush's space to t as x).
#[derive(Clone, Debug, PartialEq)]
pub struct Linear {
    pub rect: RectF,
    pub colors: [u32; 2],
    pub to_t: Matrix,
    pub wrap: u32,
    pub transform: Matrix,
    /// Blend: positions and the share of the end colour there.
    pub blend: Vec<(f32, f32)>,
    /// Preset colours (InterpolationColors): positions and colours.
    pub preset: Vec<(f32, u32)>,
    pub gamma: bool,
}

/// A path gradient: the centre colour fading to the surround colours of
/// the boundary's points.
#[derive(Clone, Debug, PartialEq)]
pub struct PathGradient {
    pub points: Vec<Pt>,
    /// A path's figures flattened, each point with its place among the
    /// path's points (fractional between them); empty: `points` are the
    /// boundary.
    pub boundary: Vec<Vec<(Pt, f32)>>,
    pub center: Pt,
    pub center_color: u32,
    pub surround: Vec<u32>,
    pub wrap: u32,
    pub transform: Matrix,
    pub blend: Vec<(f32, f32)>,
    pub preset: Vec<(f32, u32)>,
    pub focus: (f32, f32),
    pub gamma: bool,
}

#[derive(Clone, Debug)]
pub enum Brush {
    Solid(u32),
    Hatch { style: u32, fore: u32, back: u32 },
    Linear(Linear),
    PathGradient(PathGradient),
    Texture { image: Bitmap, wrap: u32, transform: Matrix },
}

/// BrushType.
impl Brush {
    pub fn kind(&self) -> u32 {
        match self {
            Brush::Solid(_) => 0,
            Brush::Hatch { .. } => 1,
            Brush::Texture { .. } => 2,
            Brush::PathGradient(_) => 3,
            Brush::Linear(_) => 4,
        }
    }

    /// The colour when it is one (a solid brush's).
    pub fn solid(&self) -> Option<u32> {
        match self {
            Brush::Solid(c) => Some(*c),
            _ => None,
        }
    }

    /// The colour at pixel (`x`, `y`); `to_world` takes the pixel's centre
    /// (device pixels) to world coordinates.
    pub fn sample(&self, x: i32, y: i32, to_world: &Matrix) -> u32 {
        match self {
            Brush::Solid(c) => *c,
            Brush::Hatch { style, fore, back } => {
                let row = hatch_rows(*style)[(y.rem_euclid(8)) as usize];
                if row & (0x80 >> x.rem_euclid(8)) != 0 {
                    *fore
                } else {
                    *back
                }
            }
            Brush::Linear(l) => {
                let world = to_world.apply((x as f32 + 0.5, y as f32 + 0.5));
                let local = l.transform.invert().unwrap_or(IDENTITY).apply(world);
                let t = wrap_t(l.to_t.apply(local).0, l.wrap);
                gradient_color(t, l.colors[0], l.colors[1], &l.blend, &l.preset)
            }
            Brush::PathGradient(g) => {
                let world = to_world.apply((x as f32 + 0.5, y as f32 + 0.5));
                let local = g.transform.invert().unwrap_or(IDENTITY).apply(world);
                path_gradient_color(g, local)
            }
            Brush::Texture { image, wrap, transform } => {
                let world = to_world.apply((x as f32 + 0.5, y as f32 + 0.5));
                let (u, v) = transform.invert().unwrap_or(IDENTITY).apply(world);
                texel(image, u.floor() as i32, v.floor() as i32, *wrap)
            }
        }
    }

    /// Is every pixel the same, opaque colour?
    pub fn is_opaque_solid(&self) -> bool {
        matches!(self, Brush::Solid(c) if c >> 24 == 0xFF)
    }
}

/// A texture's pixel at (u, v) under its wrap mode (clamp: transparent
/// outside).
pub fn texel(image: &Bitmap, u: i32, v: i32, wrap: u32) -> u32 {
    let (w, h) = (image.width as i32, image.height as i32);
    if w == 0 || h == 0 {
        return 0;
    }
    let fold = |c: i32, n: i32, flip: bool| -> i32 {
        let tile = c.div_euclid(n);
        let r = c.rem_euclid(n);
        if flip && tile % 2 != 0 {
            n - 1 - r
        } else {
            r
        }
    };
    let (x, y) = match wrap {
        WRAP_CLAMP => {
            if u < 0 || v < 0 || u >= w || v >= h {
                return 0;
            }
            (u, v)
        }
        WRAP_FLIP_X => (fold(u, w, true), fold(v, h, false)),
        WRAP_FLIP_Y => (fold(u, w, false), fold(v, h, true)),
        WRAP_FLIP_XY => (fold(u, w, true), fold(v, h, true)),
        _ => (fold(u, w, false), fold(v, h, false)),
    };
    image.pixels[(y * w + x) as usize]
}

/// t past [0, 1] under a gradient's wrap mode.
pub fn wrap_t(t: f32, wrap: u32) -> f32 {
    if !t.is_finite() {
        return 0.0;
    }
    match wrap {
        WRAP_FLIP_X | WRAP_FLIP_Y | WRAP_FLIP_XY => {
            let r = t.rem_euclid(2.0);
            if r > 1.0 {
                2.0 - r
            } else {
                r
            }
        }
        WRAP_CLAMP => t.clamp(0.0, 1.0),
        _ => {
            if (0.0..=1.0).contains(&t) {
                t
            } else {
                t.rem_euclid(1.0)
            }
        }
    }
}

/// Linear interpolation between ARGB colours.
pub fn lerp_color(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let mut out = 0;
    for shift in [24, 16, 8, 0] {
        let (ca, cb) = ((a >> shift & 0xFF) as f32, (b >> shift & 0xFF) as f32);
        out |= ((ca + (cb - ca) * t).round() as u32 & 0xFF) << shift;
    }
    out
}

/// Piecewise-linear lookup of (position, value) pairs.
fn lookup(points: &[(f32, f32)], t: f32) -> f32 {
    let Some(first) = points.first() else { return t };
    if t <= first.0 {
        return first.1;
    }
    for w in points.windows(2) {
        if t <= w[1].0 {
            let span = w[1].0 - w[0].0;
            return if span <= 0.0 { w[1].1 } else { w[0].1 + (w[1].1 - w[0].1) * (t - w[0].0) / span };
        }
    }
    points.last().unwrap().1
}

/// The gradient's colour at t: preset colours when there are, else the
/// two colours mixed by the blend.
pub fn gradient_color(t: f32, start: u32, end: u32, blend: &[(f32, f32)], preset: &[(f32, u32)]) -> u32 {
    if preset.len() >= 2 {
        if t <= preset[0].0 {
            return preset[0].1;
        }
        for w in preset.windows(2) {
            if t <= w[1].0 {
                let span = w[1].0 - w[0].0;
                return lerp_color(w[0].1, w[1].1, if span <= 0.0 { 1.0 } else { (t - w[0].0) / span });
            }
        }
        return preset.last().unwrap().1;
    }
    lerp_color(start, end, if blend.is_empty() { t } else { lookup(blend, t) })
}

/// Blend of SetLineSigmaBlend / SetPathGradientSigmaBlend: a bell (the
/// normal distribution's cumulative curve) rising to `scale` at `focus`.
pub fn sigma_blend(focus: f32, scale: f32) -> Vec<(f32, f32)> {
    let erf = |x: f32| {
        // Abramowitz and Stegun 7.1.26.
        let s = x.signum();
        let x = x.abs();
        let t = 1.0 / (1.0 + 0.327_591_1 * x);
        let y = 1.0 - (((((1.061_405_4 * t - 1.453_152_1) * t) + 1.421_413_7) * t - 0.284_496_74) * t + 0.254_829_6) * t * (-x * x).exp();
        s * y
    };
    let n = 32;
    let mut out = Vec::new();
    for i in 0..=n {
        let t = i as f32 / n as f32;
        let f = if focus <= 0.0 {
            // Falling from the start.
            scale * (1.0 - (1.0 + erf((t - 0.5) * 4.0)) / 2.0)
        } else if t <= focus {
            scale * (1.0 + erf((t / focus - 0.5) * 4.0)) / 2.0
        } else if focus >= 1.0 {
            scale
        } else {
            scale * (1.0 - (1.0 + erf(((t - focus) / (1.0 - focus) - 0.5) * 4.0)) / 2.0)
        };
        out.push((t, f));
    }
    out
}

/// Blend of SetLineLinearBlend: a triangle rising to `scale` at `focus`.
pub fn linear_blend(focus: f32, scale: f32) -> Vec<(f32, f32)> {
    let focus = focus.clamp(0.0, 1.0);
    if focus <= 0.0 {
        vec![(0.0, scale), (1.0, 0.0)]
    } else if focus >= 1.0 {
        vec![(0.0, 0.0), (1.0, scale)]
    } else {
        vec![(0.0, 0.0), (focus, scale), (1.0, 0.0)]
    }
}

/// The t of a linear gradient from `p1` to `p2`: lines across the
/// gradient are perpendicular to it.
pub fn t_between(p1: Pt, p2: Pt) -> Matrix {
    let (dx, dy) = (p2.0 - p1.0, p2.1 - p1.1);
    let l2 = (dx * dx + dy * dy).max(1e-12);
    Matrix([dx / l2, 0.0, dy / l2, 0.0, -(p1.0 * dx + p1.1 * dy) / l2, 0.0])
}

/// The t of a gradient over `rect` at `angle` degrees (clockwise from
/// the x axis); scalable, the angle is taken in the rectangle as a unit
/// square, so 45° runs corner to corner.
pub fn t_at_angle(rect: RectF, angle: f32, scalable: bool) -> Matrix {
    let (s, c) = angle.to_radians().sin_cos();
    if scalable {
        let ends = [0.0, c, s, c + s];
        let (lo, hi) = (ends.iter().cloned().fold(f32::MAX, f32::min), ends.iter().cloned().fold(f32::MIN, f32::max));
        let range = (hi - lo).max(1e-12);
        // u = (x - rx)/w, v = (y - ry)/h; t = (u c + v s - lo)/range.
        let (w, h) = (if rect.w == 0.0 { 1.0 } else { rect.w }, if rect.h == 0.0 { 1.0 } else { rect.h });
        let (a, b) = (c / w / range, s / h / range);
        Matrix([a, 0.0, b, 0.0, -(rect.x * a + rect.y * b) - lo / range, 0.0])
    } else {
        let ends: Vec<f32> = rect.corners().iter().map(|p| p.0 * c + p.1 * s).collect();
        let (lo, hi) = (ends.iter().cloned().fold(f32::MAX, f32::min), ends.iter().cloned().fold(f32::MIN, f32::max));
        let range = (hi - lo).max(1e-12);
        Matrix([c / range, 0.0, s / range, 0.0, -lo / range, 0.0])
    }
}

fn path_gradient_color(g: &PathGradient, p: Pt) -> u32 {
    let n = g.points.len();
    if n < 2 {
        return g.center_color;
    }
    let c = g.center;
    let d = (p.0 - c.0, p.1 - c.1);
    let own;
    let figures: &[Vec<(Pt, f32)>] = if g.boundary.is_empty() {
        own = [g.points.iter().enumerate().map(|(i, &q)| (q, i as f32)).collect::<Vec<_>>()];
        &own
    } else {
        &g.boundary
    };
    let surround = |i: usize| g.surround.get(i % n).or(g.surround.last()).copied().unwrap_or(0xFFFF_FFFF);
    // A surround colour at a place among the points, between them mixed.
    let at = |tag: f32| {
        let i = tag.floor().max(0.0);
        lerp_color(surround(i as usize), surround(i as usize + 1), tag - i)
    };
    // Inside the boundary (alternate rule), and where the ray from the
    // centre through p leaves the part of it p is in: the first crossing
    // at or past p.
    let mut crossings = 0;
    let mut best: Option<(f32, u32)> = None;
    for figure in figures {
        let m = figure.len();
        for k in 0..m {
            let ((a, ta), (b, tb)) = (figure[k], figure[(k + 1) % m]);
            if (a.1 <= p.1) != (b.1 <= p.1) && a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0) > p.0 {
                crossings += 1;
            }
            let e = (b.0 - a.0, b.1 - a.1);
            let den = d.0 * e.1 - d.1 * e.0;
            if d == (0.0, 0.0) {
                continue;
            }
            if den.abs() < 1e-12 {
                continue;
            }
            let ac = (a.0 - c.0, a.1 - c.1);
            let s = (ac.0 * e.1 - ac.1 * e.0) / den;
            let u = (ac.0 * d.1 - ac.1 * d.0) / den;
            if s >= 1.0 - 1e-4 && (-1e-6..=1.0 + 1e-6).contains(&u) && best.is_none_or(|(bs, _)| s < bs) {
                best = Some((s, lerp_color(at(ta), at(tb), u.clamp(0.0, 1.0))));
            }
        }
    }
    if crossings % 2 == 0 {
        return 0;
    }
    if d == (0.0, 0.0) {
        return g.center_color;
    }
    let Some((s, edge_color)) = best else { return 0 };
    // 0 at the boundary, 1 at the centre.
    let t = 1.0 - 1.0 / s;
    // Focus scales: the centre colour covers that share around the centre.
    let focus = g.focus.0.max(g.focus.1).clamp(0.0, 0.999);
    let t = if focus > 0.0 { (t / (1.0 - focus)).min(1.0) } else { t };
    gradient_color(t, edge_color, g.center_color, &g.blend, &g.preset)
}

/// Composite `src` over `dst` by `cov` (0-255). `copy`: source copy (the
/// pixel becomes the source, mixed only at partly covered edges).
pub fn blend(dst: u32, src: u32, cov: u8, copy: bool) -> u32 {
    if cov == 0 {
        return dst;
    }
    if copy {
        return if cov == 255 { src } else { lerp_color(dst, src, cov as f32 / 255.0) };
    }
    let sa = (src >> 24) * cov as u32;
    if sa == 0 {
        return dst;
    }
    if sa == 255 * 255 {
        return src;
    }
    let sa = sa as f32 / (255.0 * 255.0);
    let da = (dst >> 24) as f32 / 255.0;
    let oa = sa + da * (1.0 - sa);
    if oa <= 0.0 {
        return 0;
    }
    let ch = |shift: u32| {
        let (s, d) = ((src >> shift & 0xFF) as f32, (dst >> shift & 0xFF) as f32);
        (((s * sa + d * da * (1.0 - sa)) / oa).round() as u32).min(255)
    };
    ((oa * 255.0).round() as u32) << 24 | ch(16) << 16 | ch(8) << 8 | ch(0)
}

/// The 8×8 patterns of HatchStyle, a byte a row, 0x80 the leftmost pixel.
pub fn hatch_rows(style: u32) -> [u8; 8] {
    match style {
        0 => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff],         // Horizontal
        1 => [0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80],         // Vertical
        2 => [0x80, 0x40, 0x20, 0x10, 0x08, 0x04, 0x02, 0x01],         // ForwardDiagonal
        3 => [0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80],         // BackwardDiagonal
        4 => [0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0xff],         // Cross
        5 => [0x81, 0x42, 0x24, 0x18, 0x18, 0x24, 0x42, 0x81],         // DiagonalCross
        6 => [0x80, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00],         // 05Percent
        7 => [0x80, 0x00, 0x08, 0x00, 0x80, 0x00, 0x08, 0x00],         // 10Percent
        8 => [0x88, 0x00, 0x22, 0x00, 0x88, 0x00, 0x22, 0x00],         // 20Percent
        9 => [0x88, 0x22, 0x88, 0x22, 0x88, 0x22, 0x88, 0x22],         // 25Percent
        10 => [0x88, 0x55, 0x22, 0x55, 0x88, 0x55, 0x22, 0x55],        // 30Percent
        11 => [0x8a, 0x55, 0xa2, 0x55, 0x8a, 0x55, 0xa2, 0x55],        // 40Percent
        12 => [0xaa, 0x55, 0xaa, 0x55, 0xaa, 0x55, 0xaa, 0x55],        // 50Percent
        13 => [0xbb, 0x55, 0xee, 0x55, 0xbb, 0x55, 0xee, 0x55],        // 60Percent
        14 => [0xdd, 0x77, 0xdd, 0x77, 0xdd, 0x77, 0xdd, 0x77],        // 70Percent
        15 => [0xff, 0xdd, 0xff, 0x77, 0xff, 0xdd, 0xff, 0x77],        // 75Percent
        16 => [0xff, 0xff, 0x77, 0xff, 0xff, 0xff, 0x77, 0xff],        // 80Percent
        17 => [0xff, 0xff, 0xff, 0xf7, 0xff, 0xff, 0xff, 0x7f],        // 90Percent
        18 => [0x88, 0x44, 0x22, 0x11, 0x88, 0x44, 0x22, 0x11],        // LightDownwardDiagonal
        19 => [0x11, 0x22, 0x44, 0x88, 0x11, 0x22, 0x44, 0x88],        // LightUpwardDiagonal
        20 => [0xcc, 0x66, 0x33, 0x99, 0xcc, 0x66, 0x33, 0x99],        // DarkDownwardDiagonal
        21 => [0x33, 0x66, 0xcc, 0x99, 0x33, 0x66, 0xcc, 0x99],        // DarkUpwardDiagonal
        22 => [0xc1, 0x83, 0x07, 0x0e, 0x1c, 0x38, 0x70, 0xe0],        // WideDownwardDiagonal
        23 => [0x83, 0xc1, 0xe0, 0x70, 0x38, 0x1c, 0x0e, 0x07],        // WideUpwardDiagonal
        24 => [0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88],        // LightVertical
        25 => [0x00, 0x00, 0xff, 0x00, 0x00, 0x00, 0xff, 0x00],        // LightHorizontal
        26 => [0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa],        // NarrowVertical
        27 => [0x00, 0xff, 0x00, 0xff, 0x00, 0xff, 0x00, 0xff],        // NarrowHorizontal
        28 => [0xcc, 0xcc, 0xcc, 0xcc, 0xcc, 0xcc, 0xcc, 0xcc],        // DarkVertical
        29 => [0x00, 0x00, 0xff, 0xff, 0x00, 0x00, 0xff, 0xff],        // DarkHorizontal
        30 => [0x88, 0x44, 0x22, 0x11, 0x00, 0x00, 0x00, 0x00],        // DashedDownwardDiagonal
        31 => [0x11, 0x22, 0x44, 0x88, 0x00, 0x00, 0x00, 0x00],        // DashedUpwardDiagonal
        32 => [0x00, 0x00, 0x00, 0xf0, 0x00, 0x00, 0x00, 0x0f],        // DashedHorizontal
        33 => [0x80, 0x80, 0x80, 0x80, 0x08, 0x08, 0x08, 0x08],        // DashedVertical
        34 => [0x80, 0x00, 0x08, 0x00, 0x40, 0x00, 0x04, 0x00],        // SmallConfetti
        35 => [0x98, 0x19, 0x81, 0x89, 0x19, 0x18, 0x91, 0x98],        // LargeConfetti
        36 => [0x18, 0x24, 0x42, 0x81, 0x18, 0x24, 0x42, 0x81],        // ZigZag
        37 => [0x00, 0x30, 0x49, 0x06, 0x00, 0x30, 0x49, 0x06],        // Wave
        38 => [0x84, 0x48, 0x30, 0x0c, 0x02, 0x01, 0x80, 0x40],        // DiagonalBrick
        39 => [0xff, 0x80, 0x80, 0x80, 0xff, 0x08, 0x08, 0x08],        // HorizontalBrick
        40 => [0x81, 0x42, 0x24, 0x18, 0x81, 0x42, 0x24, 0x18],        // Weave
        41 => [0xff, 0x88, 0x88, 0x88, 0xff, 0x88, 0x88, 0x88],        // Plaid
        42 => [0x80, 0x40, 0x20, 0x00, 0x02, 0x04, 0x08, 0x00],        // Divot
        43 => [0xaa, 0x00, 0x80, 0x00, 0x80, 0x00, 0x80, 0x00],        // DottedGrid
        44 => [0x80, 0x00, 0x22, 0x00, 0x08, 0x00, 0x22, 0x00],        // DottedDiamond
        45 => [0x80, 0x80, 0x40, 0x30, 0x0f, 0x10, 0x20, 0x40],        // Shingle
        46 => [0x88, 0x00, 0x22, 0x00, 0x88, 0x00, 0x22, 0x00],        // Trellis
        47 => [0x77, 0x89, 0x8f, 0x8f, 0x77, 0x98, 0xf8, 0xf8],        // Sphere
        48 => [0xff, 0x88, 0x88, 0x88, 0xff, 0x88, 0x88, 0x88],        // SmallGrid
        49 => [0x88, 0x55, 0x22, 0x55, 0x88, 0x55, 0x22, 0x55],        // SmallCheckerBoard
        50 => [0xf0, 0xf0, 0xf0, 0xf0, 0x0f, 0x0f, 0x0f, 0x0f],        // LargeCheckerBoard
        51 => [0x41, 0x22, 0x14, 0x08, 0x14, 0x22, 0x41, 0x80],        // OutlinedDiamond
        52 => [0x10, 0x38, 0x7c, 0xfe, 0x7c, 0x38, 0x10, 0x00],        // SolidDiamond
        _ => [0x00; 8],
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;

    #[test]
    fn source_over_mixes_by_alpha_and_coverage() {
        assert_eq!(blend(0xFF00_0000, 0xFFFF_FFFF, 255, false), 0xFFFF_FFFF);
        assert_eq!(blend(0xFF00_0000, 0x80FF_FFFF, 255, false), 0xFF80_8080);
        assert_eq!(blend(0xFF00_0000, 0xFFFF_FFFF, 128, false), 0xFF80_8080);
        // Over a transparent pixel: the source as it is.
        assert_eq!(blend(0, 0x80FF_0000, 255, false), 0x80FF_0000);
        // Copy: the source's alpha replaces the pixel's.
        assert_eq!(blend(0xFF00_0000, 0x40FF_0000, 255, true), 0x40FF_0000);
        assert_eq!(blend(0xFF12_3456, 0x0000_0000, 0, true), 0xFF12_3456);
    }

    #[test]
    fn a_horizontal_gradient_runs_across_its_rectangle() {
        let rect = RectF::new(10.0, 0.0, 100.0, 50.0);
        let l = Linear { rect, colors: [0xFF00_0000, 0xFFFF_FFFF], to_t: t_at_angle(rect, 0.0, true), wrap: WRAP_TILE, transform: IDENTITY, blend: vec![], preset: vec![], gamma: false };
        let brush = Brush::Linear(l.clone());
        // Pixel 59's centre is 59.5: t = 0.495.
        assert_eq!(brush.sample(59, 20, &IDENTITY), 0xFF7E_7E7E);
        assert_eq!(brush.sample(10, 0, &IDENTITY) & 0xFF, 1);
        // Vertical at 90°.
        let v = Brush::Linear(Linear { to_t: t_at_angle(rect, 90.0, true), ..l.clone() });
        assert_eq!(v.sample(30, 0, &IDENTITY) & 0xFF, 3);
        assert_eq!(v.sample(30, 49, &IDENTITY) & 0xFF, 252);
        // Forward diagonal: the other diagonal is the middle.
        let d = Brush::Linear(Linear { to_t: t_at_angle(rect, 45.0, true), ..l.clone() });
        let mid = d.sample(109, 0, &IDENTITY) & 0xFF;
        assert!((120..136).contains(&mid), "{mid}");
        // Points: perpendicular lines, t 0 to 1 between them.
        let p = Brush::Linear(Linear { to_t: t_between((0.0, 0.0), (0.0, 100.0)), ..l });
        assert_eq!(p.sample(77, 49, &IDENTITY) & 0xFF, 126);
    }

    #[test]
    fn blends_and_presets_shape_the_gradient() {
        // A blend holding the start colour to the middle.
        let blend = [(0.0, 0.0), (0.5, 0.0), (1.0, 1.0)];
        assert_eq!(gradient_color(0.4, 0xFF00_0000, 0xFFFF_FFFF, &blend, &[]), 0xFF00_0000);
        assert_eq!(gradient_color(0.75, 0xFF00_0000, 0xFFFF_FFFF, &blend, &[]), 0xFF80_8080);
        let preset = [(0.0, 0xFFFF_0000), (0.5, 0xFF00_FF00), (1.0, 0xFF00_00FF)];
        assert_eq!(gradient_color(0.5, 0, 0, &[], &preset), 0xFF00_FF00);
        assert_eq!(gradient_color(0.25, 0, 0, &[], &preset), 0xFF80_8000);
        assert_eq!(linear_blend(0.5, 1.0), vec![(0.0, 0.0), (0.5, 1.0), (1.0, 0.0)]);
        let sigma = sigma_blend(0.5, 1.0);
        assert!(lookup(&sigma, 0.5) > 0.95 && lookup(&sigma, 0.0) < 0.05);
    }

    #[test]
    fn wrap_modes_repeat_or_mirror() {
        assert!((wrap_t(1.25, WRAP_TILE) - 0.25).abs() < 1e-6);
        assert!((wrap_t(1.25, WRAP_FLIP_XY) - 0.75).abs() < 1e-6);
        assert_eq!(wrap_t(1.0, WRAP_TILE), 1.0);
        let image = Bitmap::new(2, 1, super::super::image::FORMAT_32BPP_ARGB, vec![0xFFFF_0000, 0xFF00_00FF]);
        assert_eq!(texel(&image, 2, 0, WRAP_TILE), 0xFFFF_0000);
        assert_eq!(texel(&image, 2, 0, WRAP_FLIP_X), 0xFF00_00FF);
        assert_eq!(texel(&image, 2, 0, WRAP_CLAMP), 0);
        assert_eq!(texel(&image, -1, 5, WRAP_TILE), 0xFF00_00FF);
    }

    #[test]
    fn hatches_are_eight_by_eight_patterns() {
        let cross = Brush::Hatch { style: 4, fore: 0xFF00_0000, back: 0xFFFF_FFFF };
        assert_eq!(cross.sample(0, 3, &IDENTITY), 0xFF00_0000, "the vertical line");
        assert_eq!(cross.sample(3, 7, &IDENTITY), 0xFF00_0000, "the horizontal line");
        assert_eq!(cross.sample(3, 3, &IDENTITY), 0xFFFF_FFFF);
        assert_eq!(cross.sample(8, 11, &IDENTITY), 0xFF00_0000, "repeats");
        let diag = Brush::Hatch { style: 2, fore: 1, back: 2 };
        assert_eq!(diag.sample(5, 5, &IDENTITY), 1);
        assert_eq!(diag.sample(5, 4, &IDENTITY), 2);
    }

    #[test]
    fn a_path_gradient_fades_from_the_centre() {
        let g = PathGradient {
            points: vec![(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)],
            boundary: vec![],
            center: (50.0, 50.0),
            center_color: 0xFFFF_FFFF,
            surround: vec![0xFF00_0000],
            wrap: WRAP_CLAMP,
            transform: IDENTITY,
            blend: vec![],
            preset: vec![],
            focus: (0.0, 0.0),
            gamma: false,
        };
        let brush = Brush::PathGradient(g);
        assert!(brush.sample(49, 49, &IDENTITY) & 0xFF >= 250);
        let mid = brush.sample(74, 49, &IDENTITY) & 0xFF;
        assert!((120..136).contains(&mid), "{mid}");
        assert!(brush.sample(99, 49, &IDENTITY) & 0xFF < 8);
        assert_eq!(brush.sample(150, 49, &IDENTITY), 0, "outside");
    }
}
