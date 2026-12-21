//! Lines and shapes drawn with the pen and the brush: polylines, rectangles, ellipses, round rectangles and arcs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Stroke a polyline of surface points with the DC pen: its width,
/// dashes, caps, joins and brush (`gdipen`).
pub fn stroke_polyline(target: &mut Target<'_>, ctx: &DrawCtx, points: &[(i32, i32)], closed: bool) {
    gdipen::stroke(target, &ctx.pen, points, closed);
}

/// [`stroke_polyline`] of logical points. In GM_ADVANCED a solid wide
/// pen widens them where the world transform puts them, fractions kept
/// in sixteenths, as Windows does (#1036: from 2,4 under twice the size
/// and a quarter over, a 2-wide line is rows 8 and 9); GM_COMPATIBLE
/// rounds them to device pixels first (in a 0.75 mapping, 2,4 is 2,3).
/// A one-pixel solid pen there draws between the fractional points too
/// (#1079, #1104, [`gdipen::thin_fixed`]).
pub fn stroke_logical(target: &mut Target<'_>, ctx: &DrawCtx, logical: &[(i32, i32)], closed: bool) {
    stroke_logical_as(target, ctx, logical, closed, false);
}

/// [`stroke_logical`]; `line_to` for LineTo, whose ends under a world
/// transform that only moves are its whole pixels (the move's fraction
/// cut off towards minus infinity; measured, caps1081-world and
/// caps1104-line `move1104`: Polyline, PolylineTo and a stroked path
/// keep it).
pub(super) fn stroke_logical_as(target: &mut Target<'_>, ctx: &DrawCtx, logical: &[(i32, i32)], closed: bool, line_to: bool) {
    if ctx.attrs.advanced && !ctx.attrs.mirrored() && logical.len() >= 2 {
        let to16 = |(x, y): (i32, i32)| {
            let (dx, dy) = ctx.attrs.lp_to_dp_exact(x, y);
            (((dx + ctx.origin.0 as f64) * 16.0 + 0.5).floor() as i32, ((dy + ctx.origin.1 as f64) * 16.0 + 0.5).floor() as i32)
        };
        if ctx.pen.region && ctx.pen.width > 1 && ctx.pen.dashes.is_empty() {
            let points: Vec<gdipen::fixed::P16> = logical
                .iter()
                .map(|&(x, y)| {
                    let (dx, dy) = ctx.attrs.lp_to_dp_exact(x, y);
                    (((dx + ctx.origin.0 as f64) * 16.0).round() as i32, ((dy + ctx.origin.1 as f64) * 16.0).round() as i32)
                })
                .collect();
            if gdipen::stroke_fixed(target, &ctx.pen, &points, closed) {
                return;
            }
        } else if !ctx.pen.region {
            let w = &ctx.attrs.world;
            let moves_only = w[0] == 1.0 && w[1] == 0.0 && w[2] == 0.0 && w[3] == 1.0;
            let mut points: Vec<gdipen::fixed::P16> = logical.iter().map(|&p| to16(p)).collect();
            if line_to && moves_only {
                points = points.into_iter().map(|(x, y)| (x.div_euclid(16) * 16, y.div_euclid(16) * 16)).collect();
            }
            if points.iter().any(|p| p.0 % 16 != 0 || p.1 % 16 != 0) {
                if closed {
                    points.push(points[0]);
                }
                if gdipen::thin_fixed(target, &ctx.pen, &points) {
                    return;
                }
            } else if line_to && moves_only {
                // Whole pixels, the move's fraction cut off, not rounded:
                // moved a half, 1,16 is still pixel 1,16 (#1104).
                let device: Vec<(i32, i32)> = points.iter().map(|p| (p.0 >> 4, p.1 >> 4)).collect();
                return stroke_polyline(target, ctx, &device, closed);
            }
        }
    }
    let device: Vec<(i32, i32)> = logical.iter().map(|&(x, y)| ctx.pt(x, y)).collect();
    stroke_polyline(target, ctx, &device, closed);
}

/// Rectangle with a pen drawn through a region (geometric or wide) that
/// `gdipath::draw_wide_rect` does not draw (dashed pens, a mirrored DC, a
/// played metafile), as Wine's dibdrv_Rectangle does: the outline is the four
/// sides joined as the pen joins them (a wide plain pen's corners are
/// round), going round the way SetArcDirection says, and the brush
/// fills what is inside it and not under the pen.
fn draw_rect_region(target: &mut Target<'_>, ctx: &DrawCtx, rect: Rect) {
    let pen = &ctx.pen;
    let mut rect = rect.normalized();
    if rect.is_empty() {
        return;
    }
    if pen.style == gdipen::PS_INSIDEFRAME {
        rect.left += pen.width / 2;
        rect.top += pen.width / 2;
        rect.right -= (pen.width - 1) / 2;
        rect.bottom -= (pen.width - 1) / 2;
    }
    rect.right -= 1;
    rect.bottom -= 1;
    let (l, t, r, b) = (rect.left, rect.top, rect.right, rect.bottom);
    // AD_CLOCKWISE from the bottom right, else anticlockwise from the
    // top right.
    let points = if ctx.attrs.arc_direction == 2 { [(r, b), (l, b), (l, t), (r, t)] } else { [(r, t), (l, t), (l, b), (r, b)] };
    let mut outline = gdipen::Coverage::default();
    gdipen::outline(pen, &points, true, &mut outline);
    if !ctx.fill.is_null() {
        let inside = outline.outside_in(Rect::new(l, t, r, b));
        target.fill_spans(&inside, &ctx.fill, ctx.attrs.rop2, ctx.brush_origin(), ctx.mono);
    }
    gdipen::paint(target, pen, &outline);
}

/// The screen's size in millimetres for `pixels` at 96 DPI, rounded
/// (HORZSIZE and VERTSIZE: 1024 x 768 is 271 x 203 on Windows, #1039).
pub fn screen_mm(pixels: i32) -> i32 {
    (pixels * 254 + 480) / 960
}

/// The same in micrometres, cut down (an enhanced metafile's
/// szlMicrometers: 1024 x 768 is 270933 x 203200 on Windows, #1039).
pub fn screen_um(pixels: i32) -> u32 {
    (pixels.max(0) as u32 * 25400) / 96
}

/// An extended cosmetic pen: always one pixel wide.
pub(super) fn cosmetic_ext(pen: &Pen) -> bool {
    pen.ext.is_some() && pen.style & gdipen::PS_TYPE_MASK != gdipen::PS_GEOMETRIC
}

/// A Rectangle with the null pen (#1036), measured in caps1032b
/// `world` and the #658 clipboard pictures. Its corners are transformed
/// without rounding and kept in sixteenths:
///
/// - GM_ADVANCED: filled as a path is, a pixel in when its top left
///   corner is (under twice the size (2,2,15,11) fills 4..29 by 4..21,
///   under 0.75 times 2..11 by 2..8);
/// - a played enhanced metafile (GM_ADVANCED for its transform, the
///   records GM_COMPATIBLE's): the same of (l, t, r - 1, b - 1) (at half
///   the size from 8,6 9..14 by 7..10; at 16/31 by 12/23 10..15 by
///   8..11);
/// - GM_COMPATIBLE in a mapping: the right and bottom a device pixel in,
///   each side rounded to the nearest pixel, halves up (31 x 23 onto
///   48 x 24: 3..21 by 2..10, its bottom 11.5 less 1 rounding to 11).
pub(super) fn null_pen_rect(target: &mut Target<'_>, ctx: &DrawCtx, r: [i32; 4]) {
    if ctx.fill.is_null() {
        return;
    }
    let corner = |x: i32, y: i32| {
        let (dx, dy) = ctx.attrs.lp_to_dp_exact(x, y);
        (((dx + ctx.origin.0 as f64) * 16.0).round() as i32, ((dy + ctx.origin.1 as f64) * 16.0).round() as i32)
    };
    let spans = if ctx.attrs.advanced {
        let (mut l, mut t, mut rt, mut bt) = (r[0].min(r[2]), r[1].min(r[3]), r[0].max(r[2]), r[1].max(r[3]));
        if ctx.attrs.compat_shapes {
            rt -= 1;
            bt -= 1;
        }
        if rt < l || bt < t {
            (l, t, rt, bt) = (0, 0, 0, 0);
        }
        gdipen::fixed::fill(&[vec![corner(l, t), corner(rt, t), corner(rt, bt), corner(l, bt)]])
    } else {
        let (a, b) = (corner(r[0], r[1]), corner(r[2], r[3]));
        let px = |v: i32| (v + 8).div_euclid(16);
        let rect = Rect::new(px(a.0.min(b.0)), px(a.1.min(b.1)), px(a.0.max(b.0) - 16), px(a.1.max(b.1) - 16));
        (rect.top..rect.bottom).filter(|_| rect.right > rect.left).map(|y| (y, rect.left, rect.right)).collect()
    };
    target.fill_spans(&spans, &ctx.fill, ctx.attrs.rop2, ctx.brush_origin(), ctx.mono);
}

pub(super) fn draw_rect_shape(target: &mut Target<'_>, ctx: &DrawCtx, rect: Rect) {
    if ctx.pen.region && !ctx.pen.null {
        draw_rect_region(target, ctx, rect);
        return;
    }
    let rect = rect.normalized();
    let w = if ctx.stroke.is_null() {
        0
    } else {
        ctx.stroke.width
    };
    if !ctx.fill.is_null() {
        let inner = if w > 0 {
            rect.inflate(
                -(w / 2).max(if w == 1 { 1 } else { 0 }),
                -(w / 2).max(if w == 1 { 1 } else { 0 }),
            )
        } else {
            rect
        };
        let inner = if w == 0 {
            Rect::new(rect.left, rect.top, rect.right - 1, rect.bottom - 1)
        } else {
            inner
        };
        target.fill_rect(
            inner,
            &ctx.fill,
            ctx.attrs.rop2,
            ctx.brush_origin(),
            ctx.mono,
        );
    }
    if w == 0 {
        return;
    }
    // A one-pixel cosmetic pen (wider ones are drawn through a region):
    // round the way SetArcDirection says, as its dashes show.
    let (l, t, r, b) = (rect.left, rect.top, rect.right - 1, rect.bottom - 1);
    let points = if ctx.attrs.arc_direction == 2 { [(r, b), (l, b), (l, t), (r, t)] } else { [(r, t), (l, t), (l, b), (r, b)] };
    stroke_polyline(target, ctx, &points, true);
}

/// A shape's rectangle as its outline is drawn (Wine's
/// `get_pen_device_rect`): None if it has no width or height; a
/// PS_INSIDEFRAME pen's outline is moved in by half its width.
fn pen_device_rect(ctx: &DrawCtx, rect: Rect) -> Option<Rect> {
    let mut rect = rect.normalized();
    if rect.left == rect.right || rect.top == rect.bottom {
        return None;
    }
    let w = ctx.pen.width;
    if ctx.pen.style == gdipen::PS_INSIDEFRAME {
        rect.left += w / 2;
        rect.top += w / 2;
        rect.right -= (w - 1) / 2;
        rect.bottom -= (w - 1) / 2;
    }
    Some(rect)
}

/// A region's spans, row by row.
fn region_spans(region: &Region) -> Vec<(i32, i32, i32)> {
    let mut spans = Vec::new();
    for r in &region.rects {
        for y in r.top.max(-gfx::ROWS_LARGEST)..r.bottom.min(gfx::ROWS_LARGEST) {
            spans.push((y, r.left, r.right));
        }
    }
    spans
}

/// Paint a shape as Wine's dibdrv does: `points` as a polyline of the DC
/// pen (closed or not) and `interior` with the brush. A pen drawn
/// through a region takes its pixels from the interior, and each is
/// painted once; any other pen draws over the painted interior.
fn paint_shape(target: &mut Target<'_>, ctx: &DrawCtx, points: &[(i32, i32)], close: bool, interior: Option<Vec<(i32, i32, i32)>>) {
    paint_figures(target, ctx, &[points], close, interior, false);
}

/// `paint_shape` of several polylines with one interior (PolyPolygon),
/// a wide pen's outline as Windows widens a polygon (#1032).
pub(super) fn paint_shapes(target: &mut Target<'_>, ctx: &DrawCtx, figures: &[&[(i32, i32)]], close: bool, interior: Option<Vec<(i32, i32, i32)>>) {
    paint_figures(target, ctx, figures, close, interior, true);
}

fn paint_figures(target: &mut Target<'_>, ctx: &DrawCtx, figures: &[&[(i32, i32)]], close: bool, interior: Option<Vec<(i32, i32, i32)>>, widened: bool) {
    let pen = &ctx.pen;
    let interior = interior.filter(|_| !ctx.fill.is_null());
    if pen.region && !pen.null {
        let mut outline = gdipen::Coverage::default();
        for points in figures {
            if widened {
                gdipen::outline_widened(pen, points, close, &mut outline);
            } else {
                gdipen::outline(pen, points, close, &mut outline);
            }
        }
        if let Some(interior) = interior {
            target.fill_spans(&outline.uncovered(&interior), &ctx.fill, ctx.attrs.rop2, ctx.brush_origin(), ctx.mono);
        }
        gdipen::paint(target, pen, &outline);
    } else {
        if let Some(interior) = interior {
            target.fill_spans(&interior, &ctx.fill, ctx.attrs.rop2, ctx.brush_origin(), ctx.mono);
        }
        for points in figures {
            gdipen::stroke(target, pen, points, close);
        }
    }
}

pub(super) fn draw_ellipse(target: &mut Target<'_>, ctx: &DrawCtx, rect: Rect) {
    // RoundRect with corners the size of the rectangle (dibdrv_Ellipse).
    let rect = rect.normalized();
    draw_round_rect(target, ctx, rect, rect.width(), rect.height());
}

/// RoundRect (and Ellipse) as Windows draws them (#316, Wine's
/// `dibdrv_RoundRect`): the outline is the ellipse trace of
/// `gdipen::round_rect_points` drawn as a closed polyline of the pen, so
/// a wide or geometric pen gives it its caps, joins and dashes; the
/// brush fills CreateRoundRectRgn's region of the same rectangle. Corners
/// of 2 pixels or less are a Rectangle.
pub(super) fn draw_round_rect(target: &mut Target<'_>, ctx: &DrawCtx, rect: Rect, ew: i32, eh: i32) {
    let Some(pen_rect) = pen_device_rect(ctx, rect) else { return };
    let ew = ew.abs().min(pen_rect.width());
    let eh = eh.abs().min(pen_rect.height());
    if ew <= 2 || eh <= 2 {
        draw_rect_shape(target, ctx, rect);
        return;
    }
    let r = pen_rect;
    let points = gdipen::round_rect_points(r, ew, eh, ctx.attrs.arc_direction == 2);
    let interior = region_spans(&Region::round_rect(r.left, r.top, r.right + 1, r.bottom + 1, ew, eh));
    paint_shape(target, ctx, &points, true, Some(interior));
}

/// What Arc, ArcTo, Chord and Pie draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ArcKind {
    /// From the current position to the arc, then the arc.
    To,
    Arc,
    /// Closed by a line, and filled.
    Chord,
    /// Closed through the centre, and filled.
    Pie,
}

/// Arc, ArcTo, Chord and Pie as Windows draws them (#316, Wine's
/// `draw_arc`): the arc's pixels of the ellipse in `rect` from the ray
/// through `start` to the ray through `end` (surface points), the way
/// SetArcDirection says, drawn as a polyline of the pen (with the line
/// from `from` for ArcTo, closed for Chord and Pie, through the centre
/// for Pie), and the brush filling the closed ones' polygon (WINDING).
pub(super) fn draw_arc(target: &mut Target<'_>, ctx: &DrawCtx, rect: Rect, start: (i32, i32), end: (i32, i32), kind: ArcKind, from: (i32, i32)) {
    let Some(r) = pen_device_rect(ctx, rect) else { return };
    let (cx, cy) = (r.left + r.width() / 2, r.top + r.height() / 2);
    let mut points = Vec::new();
    if kind == ArcKind::To {
        points.push(from);
    }
    points.extend(gdipen::arc_points(ctx.attrs.arc_direction == 2, r, (start.0 - cx, start.1 - cy), (end.0 - cx, end.1 - cy)));
    if kind == ArcKind::Pie {
        points.push((cx, cy));
    }
    if points.len() < 2 {
        return;
    }
    let closed = matches!(kind, ArcKind::Chord | ArcKind::Pie);
    let interior = closed.then(|| gfx::polygon_spans(&points, true));
    paint_shape(target, ctx, &points, closed, interior);
}

/// Where ArcTo leaves the current position: on the ellipse of the
/// logical rectangle, on the ray to `end` (Wine's NtGdiArcInternal).
pub fn arc_end(left: i32, top: i32, right: i32, bottom: i32, end: (i32, i32)) -> Option<(i32, i32)> {
    let (width, height) = ((right - left).abs() as f64, (bottom - top).abs() as f64);
    if width == 0.0 || height == 0.0 {
        return None;
    }
    let (xr, yr) = (width / 2.0, height / 2.0);
    let xc = if right > left { left as f64 + xr } else { right as f64 + xr };
    let yc = if bottom > top { top as f64 + yr } else { bottom as f64 + yr };
    let angle = ((end.1 as f64 - yc) / height).atan2((end.0 as f64 - xc) / width);
    Some((gdi_round(xc + angle.cos() * xr), gdi_round(yc + angle.sin() * yr)))
}

/// GDI_ROUND: to the nearest, halves up.
fn gdi_round(v: f64) -> i32 {
    (v + 0.5).floor() as i32
}

/// AngleArc's start and sweep angles (degrees): on the stack from 32-bit
/// and x64 code (the fifth and sixth parameters), in S0 and S1 from ARM64
/// code.
pub fn angle_arc_floats(memory: &mut dyn GuestMemory, args: &[u32]) -> (f32, f32) {
    let arg = |i: usize| f32::from_bits(args.get(i).copied().unwrap_or(0));
    if memory.ptr_size() == 8 && memory.is_arm64() {
        (f32::from_bits(memory.xmm(0) as u32), f32::from_bits(memory.xmm(1) as u32))
    } else {
        (arg(4), arg(5))
    }
}

/// AngleArc's arc: where it starts and ends on the circle of `radius`
/// round `center` (logical units, GDI_ROUND), as Wine's nulldrv_AngleArc
/// works them out for the ArcTo it draws.
pub fn angle_arc_points(center: (i32, i32), radius: u32, start: f32, sweep: f32) -> ((i32, i32), (i32, i32)) {
    let at = |deg: f64| {
        let a = deg * core::f64::consts::PI / 180.0;
        (gdi_round(center.0 as f64 + a.cos() * radius as f64), gdi_round(center.1 as f64 - a.sin() * radius as f64))
    };
    (at(start as f64), at((start + sweep) as f64))
}
