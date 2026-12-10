//! GDI paths and world transforms.
//!
//! Between BeginPath and EndPath a DC's drawing calls (lines, Béziers,
//! polygons, rectangles, ellipses and text) add figures to its path
//! instead of drawing; FillPath, StrokePath and StrokeAndFillPath then
//! draw the path with the DC's brush and pen, PathToRegion and
//! SelectClipPath make a region of it, GetPath reads it. Text in a path is
//! its glyphs' TrueType outlines (`ttfont`), which is how programs draw
//! outlined or filled text.
//!
//! Points are kept in device units (as floats, so glyph outlines keep
//! their shape), transformed when they are added: the world transform
//! (SetWorldTransform, ModifyWorldTransform; in GM_ADVANCED), then the
//! mapping mode.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::{
    kernel::pe::ImportName,
    win32::{
        dwrite::{outline_figures, Segment},
        gdi::{self, DcAttrs, GdiObject, IDENTITY},
        gdipen,
        gfx::Region,
        ApiContext, ApiOutcome, GuestMemory,
    },
};

pub const PT_CLOSEFIGURE: u8 = 1;
pub const PT_LINETO: u8 = 2;
pub const PT_BEZIERTO: u8 = 4;
pub const PT_MOVETO: u8 = 6;
/// GetLastError after a path call with no finished path.
pub const ERROR_CAN_NOT_COMPLETE: u32 = 1003;

/// Every DC's path.
#[derive(Debug, Default)]
pub struct State {
    pub paths: HashMap<u32, Path>,
}

/// A DC's path: its points (device units) with their PT_* types.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    /// Between BeginPath and EndPath.
    pub open: bool,
    pub points: Vec<(f32, f32, u8)>,
    /// The next line starts a figure (after MoveToEx or CloseFigure).
    new_figure: bool,
}

impl Path {
    fn begin(&mut self, at: (f32, f32)) {
        self.points.push((at.0, at.1, PT_MOVETO));
        self.new_figure = false;
    }

    /// Before a line or curve from the current position: a figure starts
    /// there if none is open.
    fn from_current(&mut self, at: (f32, f32)) {
        let closed = self.points.last().is_none_or(|p| p.2 & PT_CLOSEFIGURE != 0);
        if self.new_figure || closed {
            self.begin(at);
        }
    }

    fn line(&mut self, to: (f32, f32)) {
        self.points.push((to.0, to.1, PT_LINETO));
    }

    fn bezier(&mut self, c1: (f32, f32), c2: (f32, f32), to: (f32, f32)) {
        for p in [c1, c2, to] {
            self.points.push((p.0, p.1, PT_BEZIERTO));
        }
    }

    fn close(&mut self) {
        if let Some(last) = self.points.last_mut() {
            if last.2 != PT_MOVETO {
                last.2 |= PT_CLOSEFIGURE;
            }
        }
        self.new_figure = true;
    }

    /// The figures as polygons (Béziers flattened), each with whether it
    /// was closed.
    pub fn polygons(&self) -> Vec<(Vec<(f32, f32)>, bool)> {
        let mut out: Vec<(Vec<(f32, f32)>, bool)> = Vec::new();
        let mut i = 0;
        while i < self.points.len() {
            let (x, y, kind) = self.points[i];
            match kind & !PT_CLOSEFIGURE {
                PT_MOVETO => out.push((vec![(x, y)], false)),
                PT_LINETO => {
                    if out.is_empty() {
                        out.push((Vec::new(), false));
                    }
                    out.last_mut().unwrap().0.push((x, y));
                }
                PT_BEZIERTO if i + 2 < self.points.len() => {
                    if out.is_empty() {
                        out.push((vec![(x, y)], false));
                    }
                    let figure = &mut out.last_mut().unwrap().0;
                    let from = *figure.last().unwrap();
                    let (c1, c2, to) = ((x, y), (self.points[i + 1].0, self.points[i + 1].1), (self.points[i + 2].0, self.points[i + 2].1));
                    flatten(from, c1, c2, to, figure);
                    i += 2;
                }
                _ => {}
            }
            if self.points[i].2 & PT_CLOSEFIGURE != 0 {
                if let Some(figure) = out.last_mut() {
                    figure.1 = true;
                }
            }
            i += 1;
        }
        out
    }

    /// Béziers replaced by lines.
    fn flattened(&self) -> Path {
        let mut path = Path { open: self.open, points: Vec::new(), new_figure: self.new_figure };
        for (polygon, closed) in self.polygons() {
            for (k, p) in polygon.iter().enumerate() {
                path.points.push((p.0, p.1, if k == 0 { PT_MOVETO } else { PT_LINETO }));
            }
            if closed {
                path.close();
            }
        }
        path
    }
}

// ── WidenPath (#315) ─────────────────────────────────────────────────────

/// A pen as WidenPath sees it: its whole style, its width (the width it
/// was made with: logical units, not scaled to the device) and the DC's
/// mitre limit.
#[derive(Clone, Copy, Debug)]
pub struct WidenPen {
    pub style: u32,
    pub width: i32,
    pub miter: f32,
}

/// Half away from zero (Wine's `round` in path.c).
fn round_away(v: f64) -> i32 {
    v.round() as i32
}

/// A Bézier's points for part of an arc in the box `corners` from angle
/// `from` to `to` (a quarter turn at most), with its start if `with_start`
/// (Wine's `PATH_DoArcPart`).
fn arc_part(out: &mut Vec<(i32, i32)>, corners: [(f64, f64); 2], from: f64, to: f64, with_start: bool) {
    let half = (to - from) / 2.0;
    let (mut xs, mut ys) = ([from.cos(); 4], [from.sin(); 4]);
    if half.abs() > 1e-8 {
        let a = 4.0 / 3.0 * (1.0 - half.cos()) / half.sin();
        xs[1] = xs[0] - a * ys[0];
        ys[1] = ys[0] + a * xs[0];
        xs[3] = to.cos();
        ys[3] = to.sin();
        xs[2] = xs[3] + a * ys[3];
        ys[2] = ys[3] - a * xs[3];
    }
    let scale = |x: f64, y: f64| {
        let gx = corners[0].0 + (corners[1].0 - corners[0].0) * 0.5 * (x + 1.0);
        let gy = corners[0].1 + (corners[1].1 - corners[0].1) * 0.5 * (y + 1.0);
        ((gx + 0.5).floor() as i32, (gy + 0.5).floor() as i32)
    };
    for i in usize::from(!with_start)..4 {
        out.push(scale(xs[i], ys[i]));
    }
}

/// The outline a pen would paint along a flattened path's figures
/// (device points with PT_* types), as WidenPath makes it: for each
/// figure, one side (its start cap, the outer or inner corner points of
/// each vertex and its end cap) then the other side back; a closed
/// figure is two figures, its outer and inner sides. None if the path
/// is not made of figures that each start with a move.
///
/// This is Wine's `PATH_WidenPath` (dlls/win32u/path.c), but for one
/// thing: Wine puts a square cap's corners ahead of the line's end
/// (at 45 degrees either side of the line's direction), so a square cap
/// came out shorter than a flat one; they are behind it here, half the
/// pen's width out, as the cap is drawn. Like Wine, the corners' and
/// round caps' Bézier points become points of lines, every point but a
/// figure's first is a PT_LINETO, and the pen's dashes are not followed.
pub fn widen(points: &[(i32, i32, u8)], pen: WidenPen) -> Option<Vec<(i32, i32, u8)>> {
    use core::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI, SQRT_2};
    let endcap = pen.style & gdipen::PS_ENDCAP_MASK;
    let join = pen.style & gdipen::PS_JOIN_MASK;
    let width_in = pen.width / 2;
    let width_out = pen.width - width_in;
    let (inw, outw) = (width_in as f64, width_out as f64);
    // The figures.
    let mut strokes: Vec<Vec<(i32, i32, u8)>> = Vec::new();
    for (i, &p) in points.iter().enumerate() {
        if (i == 0 || points[i - 1].2 & PT_CLOSEFIGURE != 0) && p.2 != PT_MOVETO {
            return None;
        }
        match p.2 {
            PT_MOVETO => strokes.push(vec![p]),
            PT_LINETO | 3 => strokes.last_mut()?.push(p),
            _ => return None,
        }
    }
    let mut out = Vec::new();
    for stroke in strokes.iter().filter(|s| s.len() >= 2) {
        let n = stroke.len();
        let closed = stroke[n - 1].2 & PT_CLOSEFIGURE != 0;
        let pt = |i: usize| (stroke[i].0 as f64, stroke[i].1 as f64);
        let (mut up, mut down): (Vec<(i32, i32)>, Vec<(i32, i32)>) = (Vec::new(), Vec::new());
        for j in 0..n {
            if !closed && (j == 0 || j == n - 1) {
                let ((xo, yo), (xa, ya)) = if j == 0 { (pt(0), pt(1)) } else { (pt(j), pt(j - 1)) };
                let theta = (ya - yo).atan2(xa - xo);
                let at = |r: f64, angle: f64| (xo as i32 + round_away(r * angle.cos()), yo as i32 + round_away(r * angle.sin()));
                match endcap {
                    gdipen::PS_ENDCAP_SQUARE => {
                        up.push(at(SQRT_2 * outw, theta + 3.0 * FRAC_PI_4));
                        up.push(at(SQRT_2 * inw, theta - 3.0 * FRAC_PI_4));
                    }
                    gdipen::PS_ENDCAP_FLAT => {
                        up.push(at(outw, theta + FRAC_PI_2));
                        up.push((xo as i32 - round_away(inw * (theta + FRAC_PI_2).cos()), yo as i32 - round_away(inw * (theta + FRAC_PI_2).sin())));
                    }
                    _ => {
                        let corners = [(xo - inw, yo - inw), (xo + outw, yo + outw)];
                        arc_part(&mut up, corners, theta + FRAC_PI_2, theta + 3.0 * FRAC_PI_4, j == 0);
                        arc_part(&mut up, corners, theta + 3.0 * FRAC_PI_4, theta + PI, false);
                        arc_part(&mut up, corners, theta + PI, theta + 5.0 * FRAC_PI_4, false);
                        arc_part(&mut up, corners, theta + 5.0 * FRAC_PI_4, theta + 3.0 * FRAC_PI_2, false);
                    }
                }
                continue;
            }
            // A vertex: the points of the corner, the inner side's and the
            // outer side's.
            let (previous, next) = if j > 0 && j < n - 1 {
                (j - 1, j + 1)
            } else if j == 0 {
                (n - 1, 1)
            } else {
                (j - 1, 0)
            };
            let ((xo, yo), (xa, ya), (xb, yb)) = (pt(j), pt(previous), pt(next));
            let theta = (yo - ya).atan2(xo - xa);
            let mut alpha = (yb - yo).atan2(xb - xo) - theta;
            if alpha > 0.0 {
                alpha -= PI;
            } else {
                alpha += PI;
            }
            let mut joint = join;
            if joint == gdipen::PS_JOIN_MITER && (pen.miter as f64) < (1.0 / (alpha / 2.0).sin()).abs() {
                joint = gdipen::PS_JOIN_BEVEL;
            }
            if alpha == 0.0 {
                continue;
            }
            let (o, s) = (xo as i32, yo as i32);
            // +1 where Wine adds, -1 where it takes away, for alpha > 0.
            let k = if alpha > 0.0 { 1 } else { -1 };
            let off = |r: f64, angle: f64| (round_away(r * angle.cos()), round_away(r * angle.sin()));
            let (inside, outside) = if alpha > 0.0 { (&mut up, &mut down) } else { (&mut down, &mut up) };
            let a = off(inw, theta + FRAC_PI_2);
            inside.push((o - k * a.0, s - k * a.1));
            let b = off(inw, FRAC_PI_2 + alpha + theta);
            inside.push((o + k * b.0, s + k * b.1));
            match joint {
                gdipen::PS_JOIN_MITER => {
                    let miter_width = (outw / (FRAC_PI_2 - alpha.abs() / 2.0).cos()).abs();
                    let m = off(miter_width, theta + alpha / 2.0);
                    outside.push((o + m.0, s + m.1));
                }
                _ => {
                    let a = off(outw, theta + FRAC_PI_2);
                    let b = off(outw, FRAC_PI_2 + alpha + theta);
                    outside.push((o + k * a.0, s + k * a.1));
                    if joint != gdipen::PS_JOIN_BEVEL {
                        let m = off(outw, theta + alpha / 2.0);
                        outside.push((o + m.0, s + m.1));
                    }
                    outside.push((o - k * b.0, s - k * b.1));
                }
            }
        }
        for (i, p) in up.iter().enumerate() {
            out.push((p.0, p.1, if i == 0 { PT_MOVETO } else { PT_LINETO }));
        }
        for (i, p) in down.iter().rev().enumerate() {
            out.push((p.0, p.1, if i == 0 && closed { PT_MOVETO } else { PT_LINETO }));
        }
    }
    Some(out)
}

/// A cubic Bézier as lines (the points after `from`).
fn flatten(from: (f32, f32), c1: (f32, f32), c2: (f32, f32), to: (f32, f32), out: &mut Vec<(f32, f32)>) {
    let length = |a: (f32, f32), b: (f32, f32)| ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
    let n = ((length(from, c1) + length(c1, c2) + length(c2, to)) / 2.0).ceil().clamp(1.0, 64.0) as usize;
    for k in 1..=n {
        let t = k as f32 / n as f32;
        let u = 1.0 - t;
        let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
        out.push((a * from.0 + b * c1.0 + c * c2.0 + d * to.0, a * from.1 + b * c1.1 + c * c2.1 + d * to.1));
    }
}

/// Spans `(y, x0, x1)` (half-open) of the pixels whose centres are
/// inside polygons, by the even-odd rule or (`winding`) the nonzero one.
pub fn spans(polygons: &[Vec<(f32, f32)>], winding: bool) -> Vec<(i32, i32, i32)> {
    let mut edges = Vec::new();
    for polygon in polygons.iter().filter(|p| p.len() >= 2) {
        for k in 0..polygon.len() {
            let (a, b) = (polygon[k], polygon[(k + 1) % polygon.len()]);
            if a.1 != b.1 {
                edges.push((a, b));
            }
        }
    }
    let mut out = Vec::new();
    if edges.is_empty() {
        return out;
    }
    let low = edges.iter().map(|(a, b)| a.1.min(b.1)).fold(f32::MAX, f32::min).floor().max(-16384.0) as i32;
    let high = edges.iter().map(|(a, b)| a.1.max(b.1)).fold(f32::MIN, f32::max).ceil().min(16384.0) as i32;
    for y in low..high {
        let centre = y as f32 + 0.5;
        let mut crossings: Vec<(f32, i32)> = edges
            .iter()
            .filter(|(a, b)| (a.1 <= centre && centre < b.1) || (b.1 <= centre && centre < a.1))
            .map(|(a, b)| (a.0 + (centre - a.1) * (b.0 - a.0) / (b.1 - a.1), if b.1 > a.1 { 1 } else { -1 }))
            .collect();
        crossings.sort_by(|p, q| p.0.total_cmp(&q.0));
        let mut inside = 0;
        let mut start = 0.0;
        for (x, direction) in crossings {
            let was = if winding { inside != 0 } else { inside % 2 != 0 };
            inside += if winding { direction } else { 1 };
            let now = if winding { inside != 0 } else { inside % 2 != 0 };
            if !was && now {
                start = x;
            } else if was && !now {
                let (x0, x1) = ((start - 0.5).ceil() as i32, (x - 0.5).ceil() as i32);
                if x1 > x0 {
                    out.push((y, x0, x1));
                }
            }
        }
    }
    out
}

// ── Transforms ───────────────────────────────────────────────────────────

/// `a` then `b` (XFORMs, as CombineTransform).
pub fn combine(a: &[f32; 6], b: &[f32; 6]) -> [f32; 6] {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

/// Page space to device units (the mapping mode).
fn page_to_device(attrs: &DcAttrs, x: f32, y: f32) -> (f32, f32) {
    let (wo, vo) = (attrs.window_org, attrs.viewport_org);
    if attrs.map_mode == 1 {
        return (x - wo.0 as f32 + vo.0 as f32, y - wo.1 as f32 + vo.1 as f32);
    }
    let we = (if attrs.window_ext.0 == 0 { 1 } else { attrs.window_ext.0 }, if attrs.window_ext.1 == 0 { 1 } else { attrs.window_ext.1 });
    (
        (x - wo.0 as f32) * attrs.viewport_ext.0 as f32 / we.0 as f32 + vo.0 as f32,
        (y - wo.1 as f32) * attrs.viewport_ext.1 as f32 / we.1 as f32 + vo.1 as f32,
    )
}

/// A logical point in device units (relative to the DC), unrounded.
pub fn to_device(attrs: &DcAttrs, x: f32, y: f32) -> (f32, f32) {
    let w = &attrs.world;
    page_to_device(attrs, x * w[0] + y * w[2] + w[4], x * w[1] + y * w[3] + w[5])
}

/// The linear part of logical to device units, as (xx, yx, xy, yy): a
/// logical vector (x, y) is (xx·x + xy·y, yx·x + yy·y) on the device.
pub fn linear(attrs: &DcAttrs) -> [f32; 4] {
    let o = to_device(attrs, 0.0, 0.0);
    let x = to_device(attrs, 1.0, 0.0);
    let y = to_device(attrs, 0.0, 1.0);
    [x.0 - o.0, x.1 - o.1, y.0 - o.0, y.1 - o.1]
}

fn read_xform<M: GuestMemory + ?Sized>(memory: &mut M, va: u32) -> Option<[f32; 6]> {
    if va == 0 {
        return None;
    }
    let bytes = memory.read_bytes(va, 24)?;
    let mut xform = [0.0; 6];
    for (i, value) in xform.iter_mut().enumerate() {
        *value = f32::from_le_bytes([bytes[i * 4], bytes[i * 4 + 1], bytes[i * 4 + 2], bytes[i * 4 + 3]]);
    }
    Some(xform)
}

fn write_xform<M: GuestMemory + ?Sized>(memory: &mut M, va: u32, xform: &[f32; 6]) -> bool {
    let bytes: Vec<u8> = xform.iter().flat_map(|v| v.to_le_bytes()).collect();
    va != 0 && memory.write_bytes(va, &bytes).is_some()
}

// ── The API ──────────────────────────────────────────────────────────────

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "BeginPath" | "EndPath" | "AbortPath" | "CloseFigure" | "FillPath" | "StrokePath" | "StrokeAndFillPath" | "FlattenPath"
        | "PathToRegion" | "GetGraphicsMode" | "WidenPath" => 1,
        "SelectClipPath" | "SetWorldTransform" | "GetWorldTransform" => 2,
        "ModifyWorldTransform" | "CombineTransform" => 3,
        "GetPath" => 4,
        _ => return None,
    })
}

fn attrs(ctx: &ApiContext, hdc: u32) -> Option<DcAttrs> {
    ctx.shared.borrow().gdi.dcs.get(&hdc).map(|dc| dc.attrs.clone())
}

/// The DC's finished path, taken (FillPath and the like use it up).
fn take_closed(ctx: &ApiContext, hdc: u32) -> Option<Path> {
    let mut shared = ctx.shared.borrow_mut();
    match shared.gdipath.paths.get(&hdc) {
        Some(path) if !path.open => shared.gdipath.paths.remove(&hdc),
        _ => None,
    }
}

pub fn dispatch<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let hdc = args[0];
    let value = match name {
        "BeginPath" => {
            if attrs(ctx, hdc).is_none() {
                return Some(ApiOutcome::new(0, count));
            }
            ctx.shared.borrow_mut().gdipath.paths.insert(hdc, Path { open: true, points: Vec::new(), new_figure: true });
            1
        }
        "EndPath" => match ctx.shared.borrow_mut().gdipath.paths.get_mut(&hdc) {
            Some(path) if path.open => {
                path.open = false;
                1
            }
            _ => 0,
        },
        "AbortPath" => {
            ctx.shared.borrow_mut().gdipath.paths.remove(&hdc);
            u32::from(attrs(ctx, hdc).is_some())
        }
        "CloseFigure" => match ctx.shared.borrow_mut().gdipath.paths.get_mut(&hdc) {
            Some(path) if path.open && !path.points.is_empty() => {
                path.close();
                1
            }
            _ => 0,
        },
        "FlattenPath" => {
            let mut shared = ctx.shared.borrow_mut();
            match shared.gdipath.paths.get_mut(&hdc) {
                Some(path) if !path.open => {
                    *path = path.flattened();
                    1
                }
                _ => {
                    shared.last_error = ERROR_CAN_NOT_COMPLETE;
                    0
                }
            }
        }
        // The path replaced by the outline the DC's pen would paint along
        // it (#315). Not for a cosmetic pen from ExtCreatePen, nor without
        // a finished path (ERROR_CAN_NOT_COMPLETE, as Wine's path.c tests
        // show Windows does).
        "WidenPath" => {
            let mut shared = ctx.shared.borrow_mut();
            let shared = &mut *shared;
            let pen = shared.gdi.dcs.get(&hdc).map(|dc| {
                let pen = match shared.gdi.objects.get(&dc.attrs.pen) {
                    Some(GdiObject::Pen(pen)) => pen.clone(),
                    _ => gdi::Pen::plain(0, 1, 0),
                };
                let cosmetic_ext = pen.ext.is_some() && pen.style & gdipen::PS_TYPE_MASK != gdipen::PS_GEOMETRIC;
                (!cosmetic_ext).then_some(WidenPen { style: pen.style, width: pen.width, miter: dc.attrs.miter_limit })
            });
            let widened = match (shared.gdipath.paths.get(&hdc), pen) {
                (Some(path), Some(Some(pen))) if !path.open => {
                    let flat: Vec<(i32, i32, u8)> = path.flattened().points.iter().map(|&(x, y, t)| (x.round() as i32, y.round() as i32, t)).collect();
                    widen(&flat, pen).map(|points| Path { open: false, points: points.into_iter().map(|(x, y, t)| (x as f32, y as f32, t)).collect(), new_figure: true })
                }
                _ => {
                    shared.last_error = ERROR_CAN_NOT_COMPLETE;
                    None
                }
            };
            match widened {
                Some(path) => {
                    shared.gdipath.paths.insert(hdc, path);
                    1
                }
                None => 0,
            }
        }
        "FillPath" | "StrokePath" | "StrokeAndFillPath" => {
            let Some(path) = take_closed(ctx, hdc) else { return Some(ApiOutcome::new(0, count)) };
            let polygons = path.polygons();
            let (fill, stroke) = (name != "StrokePath", name != "FillPath");
            gdi::with_dc(ctx, memory, hdc, |target, dctx| {
                let (ox, oy) = (dctx.origin.0 as f32, dctx.origin.1 as f32);
                if fill && !dctx.fill.is_null() {
                    let shifted: Vec<Vec<(f32, f32)>> = polygons.iter().map(|(p, _)| p.iter().map(|&(x, y)| (x + ox, y + oy)).collect()).collect();
                    let spans = spans(&shifted, dctx.attrs.poly_fill == 2);
                    target.fill_spans(&spans, &dctx.fill, dctx.attrs.rop2, dctx.brush_origin(), dctx.mono);
                }
                if stroke && !dctx.pen.null {
                    for (polygon, closed) in &polygons {
                        let points: Vec<(i32, i32)> = polygon.iter().map(|&(x, y)| ((x + ox).round() as i32, (y + oy).round() as i32)).collect();
                        // A filled figure is closed; a stroked one only if
                        // CloseFigure closed it. Each figure is a polyline
                        // of the pen's, joined and capped (#304).
                        gdi::stroke_polyline(target, dctx, &points, (*closed || fill) && points.len() > 2);
                    }
                }
            });
            1
        }
        "PathToRegion" | "SelectClipPath" => {
            let Some(path) = take_closed(ctx, hdc) else { return Some(ApiOutcome::new(0, count)) };
            let winding = attrs(ctx, hdc).is_some_and(|a| a.poly_fill == 2);
            let polygons: Vec<Vec<(f32, f32)>> = path.polygons().into_iter().map(|(p, _)| p).collect();
            let region = Region::from_spans(&spans(&polygons, winding));
            let handle = ctx.shared.borrow_mut().gdi.insert(GdiObject::Region(region));
            if name == "PathToRegion" {
                handle
            } else {
                let kind = crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName("ExtSelectClipRgn".into()), &[hdc, handle, args[1]], 0)
                    .map_or(0, |o| o.value);
                ctx.shared.borrow_mut().gdi.objects.remove(&handle);
                u32::from(kind != 0)
            }
        }
        "GetPath" => {
            let (points, attrs) = {
                let shared = ctx.shared.borrow();
                match (shared.gdipath.paths.get(&hdc), shared.gdi.dcs.get(&hdc)) {
                    (Some(path), Some(dc)) if !path.open => (path.points.clone(), dc.attrs.clone()),
                    _ => return Some(ApiOutcome::new(u32::MAX, count)),
                }
            };
            let (apt, aj, wanted) = (args[1], args[2], args[3]);
            if wanted == 0 {
                points.len() as u32
            } else if (wanted as usize) < points.len() {
                u32::MAX
            } else {
                for (i, &(x, y, kind)) in points.iter().enumerate() {
                    let (lx, ly) = attrs.dp_to_lp(x.round() as i32, y.round() as i32);
                    let _ = memory.write_u32(apt + i as u32 * 8, lx as u32);
                    let _ = memory.write_u32(apt + i as u32 * 8 + 4, ly as u32);
                    let _ = memory.write_bytes(aj + i as u32, &[kind]);
                }
                points.len() as u32
            }
        }
        "GetGraphicsMode" => attrs(ctx, hdc).map_or(0, |a| if a.advanced { 2 } else { 1 }),
        "SetWorldTransform" | "ModifyWorldTransform" => {
            let xform = read_xform(memory, args[1]);
            let mode = if name == "SetWorldTransform" { 4 } else { args[2] };
            let mut shared = ctx.shared.borrow_mut();
            let Some(dc) = shared.gdi.dcs.get_mut(&hdc) else { return Some(ApiOutcome::new(0, count)) };
            // Only in GM_ADVANCED.
            if !dc.attrs.advanced {
                0
            } else {
                let world = dc.attrs.world;
                let next = match (mode, xform) {
                    (1, _) => Some(IDENTITY),
                    // MWT_LEFTMULTIPLY: the new transform first.
                    (2, Some(x)) => Some(combine(&x, &world)),
                    (3, Some(x)) => Some(combine(&world, &x)),
                    // MWT_SET.
                    (4, Some(x)) => Some(x),
                    _ => None,
                };
                match next {
                    Some(next) if next.iter().all(|v| v.is_finite()) => {
                        dc.attrs.world = next;
                        1
                    }
                    _ => 0,
                }
            }
        }
        "GetWorldTransform" => match attrs(ctx, hdc) {
            Some(a) => u32::from(write_xform(memory, args[1], &a.world)),
            None => 0,
        },
        "CombineTransform" => match (read_xform(memory, args[1]), read_xform(memory, args[2])) {
            (Some(a), Some(b)) => u32::from(write_xform(memory, args[0], &combine(&a, &b))),
            _ => 0,
        },
        _ => return None,
    };
    Some(ApiOutcome::new(value, count))
}

/// Drawing calls on a DC whose path is open: they add to the path and
/// draw nothing. None for anything else.
pub fn intercept<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = match name {
        "LineTo" | "Polyline" | "PolylineTo" | "PolyBezier" | "PolyBezierTo" | "Polygon" => 3,
        "MoveToEx" | "PolyPolygon" | "PolyDraw" => 4,
        "Rectangle" | "Ellipse" | "TextOutA" | "TextOutW" => 5,
        "ExtTextOutA" | "ExtTextOutW" => 8,
        _ => return None,
    };
    let hdc = *args.first()?;
    if args.len() < count || !ctx.shared.borrow().gdipath.paths.get(&hdc).is_some_and(|p| p.open) {
        return None;
    }
    let attrs = attrs(ctx, hdc)?;
    let a = |i: usize| args[i] as i32;
    let dev = |x: i32, y: i32| to_device(&attrs, x as f32, y as f32);
    let points = |memory: &mut M, va: u32, n: u32| -> Vec<(f32, f32)> {
        let bytes = memory.read_bytes(va, n.min(1 << 16) as usize * 8).unwrap_or_default();
        bytes
            .chunks_exact(8)
            .map(|c| dev(i32::from_le_bytes([c[0], c[1], c[2], c[3]]), i32::from_le_bytes([c[4], c[5], c[6], c[7]])))
            .collect()
    };
    let read_logical = |memory: &mut M, va: u32, n: u32| -> Vec<(i32, i32)> {
        let bytes = memory.read_bytes(va, n.min(1 << 16) as usize * 8).unwrap_or_default();
        bytes.chunks_exact(8).map(|c| (i32::from_le_bytes([c[0], c[1], c[2], c[3]]), i32::from_le_bytes([c[4], c[5], c[6], c[7]]))).collect()
    };
    let current = dev(attrs.pos.0, attrs.pos.1);
    let mut new_pos = None;
    let mut added = Path::default();
    // Glyph outlines of text, worked out before the path is borrowed.
    let mut text_figures = None;
    match name {
        "TextOutA" | "TextOutW" | "ExtTextOutA" | "ExtTextOutW" => {
            let wide = name.ends_with('W');
            let (options, text_va, length, dx_va) = if name.starts_with("TextOut") { (0, args[3], args[4], 0) } else { (args[3], args[5], args[6], args[7]) };
            let length = length.min(8192);
            let units: Vec<u16> = if wide {
                memory.read_bytes(text_va, length as usize * 2).unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
            } else {
                crate::win32::unicode::ansi_to_wide(&memory.read_bytes(text_va, length as usize).unwrap_or_default())
            };
            let pdy = options & crate::win32::ttfont::ETO_PDY != 0;
            let dx: Option<Vec<i32>> = (dx_va != 0).then(|| {
                let n = length as usize * if pdy { 2 } else { 1 };
                memory.read_bytes(dx_va, n * 4).unwrap_or_default().chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
            });
            let run = crate::win32::ttfont::run_contours(ctx, hdc, &attrs, a(1), a(2), &units, options & crate::win32::ttfont::ETO_GLYPH_INDEX != 0, dx.as_deref(), pdy);
            if let Some(run) = run {
                new_pos = run.end;
                text_figures = Some(run.contours);
            }
        }
        _ => {}
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        let path = shared.gdipath.paths.get_mut(&hdc)?;
        std::mem::swap(path, &mut added);
    }
    let path = &mut added;
    match name {
        "MoveToEx" => {
            if args[3] != 0 {
                let _ = memory.write_u32(args[3], attrs.pos.0 as u32);
                let _ = memory.write_u32(args[3] + 4, attrs.pos.1 as u32);
            }
            path.new_figure = true;
            new_pos = Some((a(1), a(2)));
        }
        "LineTo" => {
            path.from_current(current);
            path.line(dev(a(1), a(2)));
            new_pos = Some((a(1), a(2)));
        }
        "Polyline" | "Polygon" | "PolyBezier" => {
            let p = points(memory, args[1], args[2]);
            if p.len() >= 2 {
                path.begin(p[0]);
                if name == "PolyBezier" {
                    for c in p[1..].chunks_exact(3) {
                        path.bezier(c[0], c[1], c[2]);
                    }
                } else {
                    for &q in &p[1..] {
                        path.line(q);
                    }
                }
                if name == "Polygon" {
                    path.close();
                }
            }
        }
        "PolylineTo" | "PolyBezierTo" => {
            let logical = read_logical(memory, args[1], args[2]);
            let p: Vec<(f32, f32)> = logical.iter().map(|&(x, y)| dev(x, y)).collect();
            path.from_current(current);
            if name == "PolyBezierTo" {
                for c in p.chunks_exact(3) {
                    path.bezier(c[0], c[1], c[2]);
                }
            } else {
                for &q in &p {
                    path.line(q);
                }
            }
            new_pos = logical.last().copied();
        }
        "PolyPolygon" => {
            let counts: Vec<u32> = memory
                .read_bytes(args[2], args[3].min(1 << 14) as usize * 4)
                .unwrap_or_default()
                .chunks_exact(4)
                .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect();
            let all = points(memory, args[1], counts.iter().sum());
            let mut at = 0usize;
            for n in counts {
                let polygon = &all[at.min(all.len())..(at + n as usize).min(all.len())];
                at += n as usize;
                if polygon.len() >= 2 {
                    path.begin(polygon[0]);
                    for &q in &polygon[1..] {
                        path.line(q);
                    }
                    path.close();
                }
            }
        }
        "PolyDraw" => {
            let logical = read_logical(memory, args[1], args[3]);
            let kinds = memory.read_bytes(args[2], logical.len()).unwrap_or_default();
            let mut i = 0;
            while i < logical.len() {
                let (x, y) = logical[i];
                let kind = kinds.get(i).copied().unwrap_or(PT_LINETO);
                match kind & !PT_CLOSEFIGURE {
                    PT_MOVETO => path.begin(dev(x, y)),
                    PT_BEZIERTO if i + 2 < logical.len() => {
                        path.from_current(current);
                        path.bezier(dev(x, y), dev(logical[i + 1].0, logical[i + 1].1), dev(logical[i + 2].0, logical[i + 2].1));
                        i += 2;
                    }
                    _ => {
                        path.from_current(current);
                        path.line(dev(x, y));
                    }
                }
                if kinds.get(i).is_some_and(|k| k & PT_CLOSEFIGURE != 0) {
                    path.close();
                }
                new_pos = Some(logical[i]);
                i += 1;
            }
        }
        "Rectangle" => {
            // GM_COMPATIBLE leaves out the right and bottom edges.
            let shrink = if attrs.advanced { 0 } else { 1 };
            let (l, t, r, b) = (a(1).min(a(3)), a(2).min(a(4)), a(1).max(a(3)) - shrink, a(2).max(a(4)) - shrink);
            let corners = if attrs.arc_direction == 2 { [(l, t), (r, t), (r, b), (l, b)] } else { [(r, t), (l, t), (l, b), (r, b)] };
            path.begin(dev(corners[0].0, corners[0].1));
            for &(x, y) in &corners[1..] {
                path.line(dev(x, y));
            }
            path.close();
        }
        "Ellipse" => {
            let (l, t, r, b) = (a(1).min(a(3)) as f32, a(2).min(a(4)) as f32, a(1).max(a(3)) as f32, a(2).max(a(4)) as f32);
            let (cx, cy, rx, ry) = ((l + r) / 2.0, (t + b) / 2.0, (r - l) / 2.0, (b - t) / 2.0);
            let k = 0.552_284_8;
            let d = |x: f32, y: f32| to_device(&attrs, x, y);
            path.begin(d(r, cy));
            // Counterclockwise on the screen: right, top, left, bottom.
            path.bezier(d(r, cy - k * ry), d(cx + k * rx, t), d(cx, t));
            path.bezier(d(cx - k * rx, t), d(l, cy - k * ry), d(l, cy));
            path.bezier(d(l, cy + k * ry), d(cx - k * rx, b), d(cx, b));
            path.bezier(d(cx + k * rx, b), d(r, cy + k * ry), d(r, cy));
            path.close();
        }
        _ => {
            for figure in outline_figures(&text_figures.unwrap_or_default(), |x, y| (x, y)) {
                path.begin(figure.start);
                for segment in figure.segments {
                    match segment {
                        Segment::Line(p) => path.line(p),
                        Segment::Bezier(c1, c2, p) => path.bezier(c1, c2, p),
                    }
                }
                path.close();
            }
        }
    }
    let mut shared = ctx.shared.borrow_mut();
    if let Some(slot) = shared.gdipath.paths.get_mut(&hdc) {
        std::mem::swap(slot, &mut added);
    }
    if let (Some(pos), Some(dc)) = (new_pos, shared.gdi.dcs.get_mut(&hdc)) {
        dc.attrs.pos = pos;
    }
    Some(ApiOutcome::new(1, count))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::{gdi::DcTarget, nt6::testing::Sparse};

    fn gdi(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
        crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0)
            .unwrap_or_else(|| panic!("{name} not handled"))
            .value
    }

    fn put_points(memory: &mut Sparse, va: u32, points: &[(i32, i32)]) {
        for (i, &(x, y)) in points.iter().enumerate() {
            memory.write_u32(va + i as u32 * 8, x as u32);
            memory.write_u32(va + i as u32 * 8 + 4, y as u32);
        }
    }

    #[test]
    fn a_path_records_figures_and_draws_nothing_until_filled() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let hdc = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Info);
        assert_eq!(gdi(&ctx, &mut memory, "BeginPath", &[hdc]), 1);
        gdi(&ctx, &mut memory, "MoveToEx", &[hdc, 10, 10, 0]);
        gdi(&ctx, &mut memory, "LineTo", &[hdc, 20, 10]);
        gdi(&ctx, &mut memory, "LineTo", &[hdc, 20, 20]);
        assert_eq!(gdi(&ctx, &mut memory, "CloseFigure", &[hdc]), 1);
        // GetPath needs a finished path.
        assert_eq!(gdi(&ctx, &mut memory, "GetPath", &[hdc, 0, 0, 0]), u32::MAX);
        assert_eq!(gdi(&ctx, &mut memory, "EndPath", &[hdc]), 1);
        assert_eq!(gdi(&ctx, &mut memory, "GetPath", &[hdc, 0, 0, 0]), 3);
        assert_eq!(gdi(&ctx, &mut memory, "GetPath", &[hdc, 0x1000, 0x2000, 3]), 3);
        assert_eq!(memory.read_bytes(0x2000, 3).unwrap(), vec![PT_MOVETO, PT_LINETO, PT_LINETO | PT_CLOSEFIGURE]);
        assert_eq!(memory.read_u32(0x1000 + 8).unwrap(), 20);
        assert_eq!(memory.read_u32(0x1000 + 20).unwrap(), 20);
        // The current position moved, as when drawing.
        assert_eq!(ctx.shared.borrow().gdi.dcs[&hdc].attrs.pos, (20, 20));
    }

    #[test]
    fn a_rectangle_path_becomes_its_region() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let hdc = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Info);
        ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc).unwrap().attrs.advanced = true;
        gdi(&ctx, &mut memory, "BeginPath", &[hdc]);
        gdi(&ctx, &mut memory, "Rectangle", &[hdc, 2, 3, 12, 8]);
        gdi(&ctx, &mut memory, "EndPath", &[hdc]);
        let region = gdi(&ctx, &mut memory, "PathToRegion", &[hdc]);
        let shared = ctx.shared.borrow();
        let Some(GdiObject::Region(region)) = shared.gdi.objects.get(&region) else { panic!("no region") };
        assert_eq!(region.bounds(), crate::win32::gfx::Rect::new(2, 3, 12, 8));
        // The path is used up.
        assert!(!shared.gdipath.paths.contains_key(&hdc));
    }

    /// The DC's path after WidenPath of `points` (a polyline) with a
    /// black pen `width` wide: a geometric one of `style` from
    /// ExtCreatePen, or CreatePen's (round ends and joins) for style 0.
    fn widened(style: u32, width: u32, points: &[(i32, i32)]) -> Vec<(i32, i32, u8)> {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let hdc = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Info);
        let pen = if style == 0 {
            gdi(&ctx, &mut memory, "CreatePen", &[0, width, 0])
        } else {
            for i in 0..3 {
                memory.write_u32(0x2000 + i * 4, 0);
            }
            gdi(&ctx, &mut memory, "ExtCreatePen", &[gdipen::PS_GEOMETRIC | style, width, 0x2000, 0, 0])
        };
        gdi(&ctx, &mut memory, "SelectObject", &[hdc, pen]);
        put_points(&mut memory, 0x1000, points);
        gdi(&ctx, &mut memory, "BeginPath", &[hdc]);
        gdi(&ctx, &mut memory, "Polyline", &[hdc, 0x1000, points.len() as u32]);
        gdi(&ctx, &mut memory, "EndPath", &[hdc]);
        assert_eq!(gdi(&ctx, &mut memory, "WidenPath", &[hdc]), 1);
        let n = gdi(&ctx, &mut memory, "GetPath", &[hdc, 0, 0, 0]);
        gdi(&ctx, &mut memory, "GetPath", &[hdc, 0x3000, 0x4000, n]);
        let kinds = memory.read_bytes(0x4000, n as usize).unwrap();
        (0..n).map(|i| (memory.read_u32(0x3000 + i * 8).unwrap() as i32, memory.read_u32(0x3004 + i * 8).unwrap() as i32, kinds[i as usize])).collect()
    }

    #[test]
    fn widen_path_outlines_a_corner_with_its_mitre_and_flat_ends() {
        // Width 4: 2 each side.
        let path = widened(gdipen::PS_ENDCAP_FLAT | gdipen::PS_JOIN_MITER, 4, &[(10, 10), (20, 10), (20, 20)]);
        // One side: the start's (10,12) (10,8), the outer corner's mitre
        // 2/cos(45°) out at -45° (22,8), the end's (22,20) (18,20); then
        // the inner side back: the second line's offset (18,10), the
        // first's (20,12). Wine's PATH_WidenPath gives the same points.
        let (m, l) = (PT_MOVETO, PT_LINETO);
        assert_eq!(path, [(10, 12, m), (10, 8, l), (22, 8, l), (22, 20, l), (18, 20, l), (18, 10, l), (20, 12, l)]);
    }

    #[test]
    fn widen_path_puts_a_square_cap_behind_the_end() {
        let path = widened(gdipen::PS_ENDCAP_SQUARE, 4, &[(10, 10), (20, 10)]);
        let (m, l) = (PT_MOVETO, PT_LINETO);
        // Half the width (2) past each end: 2√2 at 135° and -135° from
        // the line's direction.
        assert_eq!(path, [(8, 12, m), (8, 8, l), (22, 8, l), (22, 12, l)]);
        // A round cap is four quarter-turn Béziers each end, their points
        // kept as lines: 13 for the first (with its start), 12 for the
        // second; it starts a half width out on the left.
        let path = widened(0, 4, &[(10, 10), (20, 10)]);
        assert_eq!(path.len(), 25);
        assert_eq!(path[0], (10, 12, m));
        assert!(path[1..].iter().all(|p| p.2 == l));
        assert!(path.iter().all(|p| (8..=22).contains(&p.0) && (8..=12).contains(&p.1)), "{path:?}");
    }

    #[test]
    fn widen_path_needs_a_finished_path_and_not_a_cosmetic_extended_pen() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let hdc = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Info);
        let failed = |memory: &mut Sparse, name: &str| {
            ctx.shared.borrow_mut().last_error = 0;
            let value = gdi(&ctx, memory, name, &[hdc]);
            (value, ctx.shared.borrow().last_error)
        };
        // No path, or one still open: ERROR_CAN_NOT_COMPLETE.
        assert_eq!(failed(&mut memory, "WidenPath"), (0, ERROR_CAN_NOT_COMPLETE));
        assert_eq!(failed(&mut memory, "FlattenPath"), (0, ERROR_CAN_NOT_COMPLETE));
        gdi(&ctx, &mut memory, "BeginPath", &[hdc]);
        gdi(&ctx, &mut memory, "LineTo", &[hdc, 100, 100]);
        assert_eq!(failed(&mut memory, "WidenPath"), (0, ERROR_CAN_NOT_COMPLETE));
        gdi(&ctx, &mut memory, "EndPath", &[hdc]);
        // A cosmetic pen from ExtCreatePen can't be widened.
        memory.write_u32(0x2000, 0);
        memory.write_u32(0x2004, 0);
        memory.write_u32(0x2008, 0);
        let cosmetic = gdi(&ctx, &mut memory, "ExtCreatePen", &[0, 1, 0x2000, 0, 0]);
        let old = gdi(&ctx, &mut memory, "SelectObject", &[hdc, cosmetic]);
        assert_eq!(failed(&mut memory, "WidenPath"), (0, ERROR_CAN_NOT_COMPLETE));
        gdi(&ctx, &mut memory, "SelectObject", &[hdc, old]);
        // The default pen (one pixel, CreatePen's kind) widens it.
        assert_eq!(gdi(&ctx, &mut memory, "WidenPath", &[hdc]), 1);
        assert!(gdi(&ctx, &mut memory, "GetPath", &[hdc, 0, 0, 0]) > 2);
        // An empty finished path widens to an empty one.
        gdi(&ctx, &mut memory, "BeginPath", &[hdc]);
        gdi(&ctx, &mut memory, "EndPath", &[hdc]);
        assert_eq!(gdi(&ctx, &mut memory, "WidenPath", &[hdc]), 1);
        assert_eq!(gdi(&ctx, &mut memory, "GetPath", &[hdc, 0, 0, 0]), 0);
    }

    #[test]
    fn polygons_fill_by_their_fill_mode() {
        // Two nested squares: alternate leaves a hole, winding does not.
        let outer = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        let inner = vec![(3.0, 3.0), (7.0, 3.0), (7.0, 7.0), (3.0, 7.0)];
        let both = [outer, inner];
        let row = |spans: &[(i32, i32, i32)], y: i32| -> Vec<(i32, i32)> { spans.iter().filter(|s| s.0 == y).map(|s| (s.1, s.2)).collect() };
        assert_eq!(row(&spans(&both, false), 5), vec![(0, 3), (7, 10)]);
        assert_eq!(row(&spans(&both, true), 5), vec![(0, 10)]);
        assert_eq!(row(&spans(&both, false), 1), vec![(0, 10)]);
    }

    #[test]
    fn world_transforms_combine_in_gm_advanced_only() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let hdc = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Info);
        let xform = |memory: &mut Sparse, va: u32, x: [f32; 6]| {
            memory.write_bytes(va, &x.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
        };
        xform(&mut memory, 0x1000, [2.0, 0.0, 0.0, 3.0, 5.0, 7.0]);
        assert_eq!(gdi(&ctx, &mut memory, "SetWorldTransform", &[hdc, 0x1000]), 0);
        assert_eq!(gdi(&ctx, &mut memory, "SetGraphicsMode", &[hdc, 2]), 1);
        assert_eq!(gdi(&ctx, &mut memory, "SetWorldTransform", &[hdc, 0x1000]), 1);
        assert_eq!(ctx.shared.borrow().gdi.dcs[&hdc].attrs.lp_to_dp(1, 1), (7, 10));
        assert_eq!(ctx.shared.borrow().gdi.dcs[&hdc].attrs.dp_to_lp(7, 10), (1, 1));
        // A translation applied after it (MWT_RIGHTMULTIPLY).
        xform(&mut memory, 0x1000, [1.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        assert_eq!(gdi(&ctx, &mut memory, "ModifyWorldTransform", &[hdc, 0x1000, 3]), 1);
        assert_eq!(gdi(&ctx, &mut memory, "GetWorldTransform", &[hdc, 0x2000]), 1);
        assert_eq!(read_xform(&mut memory, 0x2000).unwrap(), [2.0, 0.0, 0.0, 3.0, 6.0, 8.0]);
        // Not back to GM_COMPATIBLE until it is reset.
        assert_eq!(gdi(&ctx, &mut memory, "SetGraphicsMode", &[hdc, 1]), 0);
        assert_eq!(gdi(&ctx, &mut memory, "ModifyWorldTransform", &[hdc, 0, 1]), 1);
        assert_eq!(gdi(&ctx, &mut memory, "SetGraphicsMode", &[hdc, 1]), 2);
        assert_eq!(gdi(&ctx, &mut memory, "GetGraphicsMode", &[hdc]), 1);
    }

    #[test]
    fn a_filled_path_paints_with_the_brush() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let hdc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        let bitmap = gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[hdc, 16, 16]);
        gdi(&ctx, &mut memory, "SelectObject", &[hdc, bitmap]);
        gdi(&ctx, &mut memory, "PatBlt", &[hdc, 0, 0, 16, 16, 0x00FF_0062]);
        let black = gdi(&ctx, &mut memory, "GetStockObject", &[4]);
        gdi(&ctx, &mut memory, "SelectObject", &[hdc, black]);
        gdi(&ctx, &mut memory, "BeginPath", &[hdc]);
        put_points(&mut memory, 0x1000, &[(2, 2), (12, 2), (12, 12), (2, 12)]);
        gdi(&ctx, &mut memory, "Polygon", &[hdc, 0x1000, 4]);
        gdi(&ctx, &mut memory, "EndPath", &[hdc]);
        assert_eq!(gdi(&ctx, &mut memory, "FillPath", &[hdc]), 1);
        assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[hdc, 5, 5]), 0);
        assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[hdc, 13, 5]), 0xFFFFFF);
        // No path is left to fill.
        assert_eq!(gdi(&ctx, &mut memory, "FillPath", &[hdc]), 0);
    }
}
