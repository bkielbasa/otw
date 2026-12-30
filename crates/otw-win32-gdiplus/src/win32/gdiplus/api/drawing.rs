//! Shapes stroked and filled on a graphics, and text drawn and measured.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Shapes ───────────────────────────────────────────────────────────────

/// Record a drawing call when the graphics draws into a metafile being
/// recorded: None when it draws pixels.
pub(super) fn record_on(ctx: &ApiContext, g: &Graphics, change: impl FnOnce(&mut metafile::Recording)) -> Option<u32> {
    let Target::Image(img) = g.target else { return None };
    let mut shared = ctx.shared.borrow_mut();
    let Some(Object::Image(b)) = shared.ext.get_mut::<super::super::State>().objects.get_mut(&img) else { return None };
    let rec = b.metafile.as_mut()?.recording.as_mut()?;
    change(rec);
    Some(OK)
}

pub(super) fn stroke(ctx: &ApiContext, memory: &mut dyn GuestMemory, g: u32, pen: u32, path: Path) -> u32 {
    let (Some(g), Some(pen)) = (graphics_of(ctx, g), pen_of(ctx, pen)) else { return INVALID_PARAMETER };
    if let Some(s) = record_on(ctx, &g, |rec| rec.draw(&g, &path, &pen)) {
        return s;
    }
    let r = Render::of(&g);
    let polys = r.stroke_polys(&path, &pen);
    on_canvas_around(ctx, memory, r.target, Some(&polys.concat()), |canvas| r.fill_polys(canvas, &polys, true, r.smooth, &pen.brush, None))
}

pub(super) fn fill(ctx: &ApiContext, memory: &mut dyn GuestMemory, g: u32, brush: u32, path: Path) -> u32 {
    let (Some(g), Some(brush)) = (graphics_of(ctx, g), brush_of(ctx, brush)) else { return INVALID_PARAMETER };
    if let Some(s) = record_on(ctx, &g, |rec| rec.fill(&g, &path, &brush)) {
        return s;
    }
    let r = Render::of(&g);
    let polys = r.path_polys(&path);
    on_canvas_around(ctx, memory, r.target, Some(&polys.concat()), |canvas| r.fill_polys(canvas, &polys, path.winding, r.smooth, &brush, None))
}

pub(super) fn drawing(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args, int: bool) -> Option<u32> {
    let n = |i: usize| if int { a.i(i) as f32 } else { a.f(i) };
    // (The graphics, the pen or brush, and the path or region after
    // them, whole: one above 4 GiB is none of OTW's, not the object at
    // its low half, #2225.)
    let (g, tool) = (a.h(0), a.h(1));
    let mut path = Path::new(false);
    let pen = name.starts_with("GdipDraw");
    match name {
        "GdipDrawLine" | "GdipDrawLineI" => path.add_lines(&[(n(2), n(3)), (n(4), n(5))]),
        "GdipDrawLines" | "GdipDrawLinesI" => {
            if a.u(3) < 2 {
                return Some(INVALID_PARAMETER);
            }
            path.add_lines(&read_points(memory, a.p(2), a.u(3), int));
        }
        "GdipDrawRectangle" | "GdipDrawRectangleI" | "GdipFillRectangle" | "GdipFillRectangleI" => path.add_rectangle(RectF::new(n(2), n(3), n(4), n(5))),
        "GdipDrawRectangles" | "GdipDrawRectanglesI" | "GdipFillRectangles" | "GdipFillRectanglesI" => {
            let p = read_points(memory, a.p(2), a.u(3) * 2, int);
            for r in p.chunks_exact(2) {
                path.add_rectangle(RectF::new(r[0].0, r[0].1, r[1].0, r[1].1));
            }
        }
        "GdipDrawEllipse" | "GdipDrawEllipseI" | "GdipFillEllipse" | "GdipFillEllipseI" => path.add_ellipse(RectF::new(n(2), n(3), n(4), n(5))),
        "GdipDrawArc" | "GdipDrawArcI" => path.add_arc(RectF::new(n(2), n(3), n(4), n(5)), a.f(6), a.f(7)),
        "GdipDrawPie" | "GdipDrawPieI" | "GdipFillPie" | "GdipFillPieI" => path.add_pie(RectF::new(n(2), n(3), n(4), n(5)), a.f(6), a.f(7)),
        "GdipDrawBezier" | "GdipDrawBezierI" => path.add_beziers(&[(n(2), n(3)), (n(4), n(5)), (n(6), n(7)), (n(8), n(9))]),
        "GdipDrawBeziers" | "GdipDrawBeziersI" => path.add_beziers(&read_points(memory, a.p(2), a.u(3), int)),
        "GdipDrawPolygon" | "GdipDrawPolygonI" | "GdipFillPolygon2" | "GdipFillPolygon2I" => path.add_polygon(&read_points(memory, a.p(2), a.u(3), int)),
        "GdipFillPolygon" | "GdipFillPolygonI" => {
            path.winding = a.u(4) == 1;
            path.add_polygon(&read_points(memory, a.p(2), a.u(3), int));
        }
        "GdipDrawCurve" | "GdipDrawCurveI" | "GdipDrawCurve2" | "GdipDrawCurve2I" => {
            let tension = if name.contains("Curve2") { a.f(4) } else { 0.5 };
            path.add_curve(&read_points(memory, a.p(2), a.u(3), int), tension);
        }
        // (g, pen, points, count, offset, segments, tension)
        "GdipDrawCurve3" | "GdipDrawCurve3I" => {
            let points = read_points(memory, a.p(2), a.u(3), int);
            let (offset, segments) = (a.u(4) as usize, a.u(5) as usize);
            if points.len() < 2 || offset + segments >= points.len() + usize::from(segments == 0) {
                return Some(INVALID_PARAMETER);
            }
            let bez = geom::curve_beziers(&points, a.f(6), false);
            path.add_beziers(&bez[offset * 3..(offset + segments) * 3 + 1]);
        }
        "GdipDrawClosedCurve" | "GdipDrawClosedCurveI" | "GdipDrawClosedCurve2" | "GdipDrawClosedCurve2I" | "GdipFillClosedCurve"
        | "GdipFillClosedCurveI" | "GdipFillClosedCurve2" | "GdipFillClosedCurve2I" => {
            let tension = if name.contains("Curve2") { a.f(4) } else { 0.5 };
            if name.starts_with("GdipFillClosedCurve2") {
                path.winding = a.u(5) == 1;
            }
            path.add_closed_curve(&read_points(memory, a.p(2), a.u(3), int), tension);
        }
        "GdipDrawPath" | "GdipFillPath" => match path_of(ctx, a.h(2)) {
            Some(p) => path = p,
            None => return Some(INVALID_PARAMETER),
        },
        "GdipFillRegion" => {
            let (Some(gr), Some(brush), Some(region)) = (graphics_of(ctx, g), brush_of(ctx, tool), region_of(ctx, a.h(2))) else { return Some(INVALID_PARAMETER) };
            if let Some(s) = record_on(ctx, &gr, |rec| rec.fill_region(&gr, &region, &brush)) {
                return Some(s);
            }
            let r = Render::of(&gr);
            return Some(on_canvas(ctx, memory, r.target, |canvas| {
                let mut mask = region.mask(&r.raster, canvas.bounds());
                if let Some(clip) = r.clip_mask(mask.bounds()) {
                    mask = mask.clipped(&clip);
                }
                paint_mask(canvas, &mask, &brush, &r.to_world, r.copy, r.origin);
            }));
        }
        _ => return None,
    }
    Some(if pen { stroke(ctx, memory, g, tool, path) } else { fill(ctx, memory, g, tool, path) })
}

// ── Text ─────────────────────────────────────────────────────────────────

/// A font's em in a graphics' world units.
pub(super) fn em_world(font: &FontObj, page_factor: f32) -> f32 {
    if font.unit == UNIT_WORLD {
        font.size
    } else {
        font.size * unit_pixels(font.unit) / page_factor.max(1e-6)
    }
}

/// Lay a string out: (graphics, string, length, font, layout rect,
/// format) as DrawString and MeasureString take them.
fn layout_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &Args) -> Result<(Graphics, text::TextFont, text::Layout, Vec<u16>), u32> {
    let g = graphics_of(ctx, a.h(0)).ok_or(INVALID_PARAMETER)?;
    let Some(Object::Font(font)) = get(ctx, a.h(3)) else { return Err(INVALID_PARAMETER) };
    if a.p(1) == 0 || a.p(4) == 0 {
        return Err(INVALID_PARAMETER);
    }
    let units = read_text(memory, a.p(1), a.i(2));
    let rect = read_rect(memory, a.p(4), false);
    let format = format_of(ctx, a.h(5));
    let em = em_world(&font, g.page_factor());
    let shared = ctx.shared.borrow();
    let tf = text::realize(&shared.ttfont, &font.family, font.style, em).ok_or(FONT_FAMILY_NOT_FOUND)?;
    let layout = text::layout(&shared.ttfont, &tf, &units, rect, &format);
    Ok((g, tf, layout, units))
}

/// A driver string ready to draw or measure.
struct DriverCall {
    g: Graphics,
    font: text::TextFont,
    glyphs: Vec<text::Placed>,
    matrix: Option<Matrix>,
}

/// (graphics, text, length, font, .., positions, flags, matrix, ..): the
/// positions are the argument `at`, the flags and the matrix after it.
fn driver_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &Args, at: usize) -> Result<DriverCall, u32> {
    let g = graphics_of(ctx, a.h(0)).ok_or(INVALID_PARAMETER)?;
    let Some(Object::Font(font)) = get(ctx, a.h(3)) else { return Err(INVALID_PARAMETER) };
    let (string, positions, options) = (a.p(1), a.p(at), a.u(at + 1));
    if string == 0 || positions == 0 {
        return Err(INVALID_PARAMETER);
    }
    let matrix = match a.h(at + 2) {
        0 => None,
        handle => Some(matrix_of(ctx, handle).ok_or(INVALID_PARAMETER)?),
    };
    let mut codes = read_text(memory, string, a.i(2));
    codes.truncate(driver::MOST);
    let points = read_points(memory, positions, driver::positions_of(codes.len(), options) as u32, false);
    let em = em_world(&font, g.page_factor());
    let font = text::realize(&ctx.shared.borrow().ttfont, &font.family, font.style, em).ok_or(FONT_FAMILY_NOT_FOUND)?;
    let glyphs = driver::place(&font, &codes, &points, options);
    Ok(DriverCall { g, font, glyphs, matrix })
}

fn fill_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, g: &Graphics, path: Path, brush: &Brush, clip: Option<RectF>) -> u32 {
    if let Some(s) = record_on(ctx, g, |rec| rec.fill_within(g, &path, brush, clip)) {
        return s;
    }
    let r = Render::of(g);
    let polys = r.path_polys(&path);
    on_canvas_around(ctx, memory, r.target, Some(&polys.concat()), |canvas| {
        let extra = clip.map(|rc| Region::Rect(rc).mask(&r.raster, canvas.bounds()));
        r.fill_polys(canvas, &polys, path.winding, r.text_smooth, brush, extra.as_ref());
    })
}

pub(super) fn strings(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args) -> Option<u32> {
    Some(match name {
        // (g, text, length, font, brush, positions, flags, matrix)
        "GdipDrawDriverString" => {
            let Some(brush) = brush_of(ctx, a.h(4)) else { return Some(INVALID_PARAMETER) };
            let call = match driver_call(ctx, memory, a, 5) {
                Ok(v) => v,
                Err(e) => return Some(e),
            };
            let layout = text::Layout { fonts: vec![call.font.base.clone()], glyphs: call.glyphs, ..Default::default() };
            let mut path = text::outline(&call.font, &layout);
            if let Some(m) = call.matrix {
                path.transform(&m);
            }
            fill_text(ctx, memory, &call.g, path, &brush, None)
        }
        // (g, text, length, font, positions, flags, matrix, &box)
        "GdipMeasureDriverString" => {
            let call = match driver_call(ctx, memory, a, 4) {
                Ok(v) => v,
                Err(e) => return Some(e),
            };
            if a.p(7) == 0 {
                return Some(INVALID_PARAMETER);
            }
            let mut b = driver::bounds(&call.font, &call.glyphs);
            if let Some(m) = call.matrix {
                let [first, rest @ ..] = [(b.x, b.y), (b.right(), b.y), (b.x, b.bottom()), (b.right(), b.bottom())].map(|p| m.apply(p));
                let (mut low, mut high) = (first, first);
                for p in rest {
                    low = (low.0.min(p.0), low.1.min(p.1));
                    high = (high.0.max(p.0), high.1.max(p.1));
                }
                b = RectF::new(low.0, low.1, high.0 - low.0, high.1 - low.1);
            }
            write_rect(memory, a.p(7), b, false);
            OK
        }
        // (g, string, length, font, rect, format, brush)
        "GdipDrawString" => {
            let Some(brush) = brush_of(ctx, a.h(6)) else { return Some(INVALID_PARAMETER) };
            let (g, tf, layout, _) = match layout_call(ctx, memory, a) {
                Ok(v) => v,
                Err(e) => return Some(e),
            };
            let path = text::outline(&tf, &layout);
            fill_text(ctx, memory, &g, path, &brush, layout.clip)
        }
        // (g, string, length, font, rect, format, &box, &fitted, &lines)
        "GdipMeasureString" => {
            let (_, _, layout, _) = match layout_call(ctx, memory, a) {
                Ok(v) => v,
                Err(e) => return Some(e),
            };
            if a.p(6) == 0 {
                return Some(INVALID_PARAMETER);
            }
            write_rect(memory, a.p(6), layout.bounds, false);
            write_u32(memory, a.p(7), layout.fitted as u32);
            write_u32(memory, a.p(8), layout.lines as u32);
            OK
        }
        // (g, string, length, font, rect, format, count, regions)
        "GdipMeasureCharacterRanges" => {
            let format = format_of(ctx, a.h(5));
            let (_, _, layout, _) = match layout_call(ctx, memory, a) {
                Ok(v) => v,
                Err(e) => return Some(e),
            };
            if (a.u(6) as usize) < format.ranges.len() {
                return Some(INVALID_PARAMETER);
            }
            let size = u64::from(memory.ptr_size());
            for (i, &(first, length)) in format.ranges.iter().enumerate() {
                // (A region above 4 GiB is none of OTW's, #2225.)
                let handle = own(read_pointer(memory, a.p(7) + i as u64 * size));
                let (start, end) = if length < 0 { ((first + length).max(0), first) } else { (first, first + length) };
                let mut region = Region::Empty;
                for u in start.max(0) as usize..(end.max(0) as usize).min(layout.boxes.len()) {
                    if let Some(b) = layout.boxes[u] {
                        region = region.combine(region::UNION, Region::Rect(b)).unwrap_or(Region::Empty);
                    }
                }
                edit(ctx, handle, |o| match o {
                    Object::Region(r) => {
                        *r = region;
                        Some(OK)
                    }
                    _ => None,
                });
            }
            OK
        }
        _ => return None,
    })
}
