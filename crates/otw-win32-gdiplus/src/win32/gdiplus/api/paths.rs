//! Paths: figures added, flattened, widened, transformed and measured.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Paths ────────────────────────────────────────────────────────────────

fn edit_path(ctx: &ApiContext, h: u32, change: impl FnOnce(&mut Path)) -> u32 {
    edit(ctx, h, |o| match o {
        Object::Path(p) => {
            change(p);
            Some(OK)
        }
        _ => None,
    })
}

pub(super) fn paths(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args, int: bool) -> Option<u32> {
    let n = |i: usize| if int { a.i(i) as f32 } else { a.f(i) };
    let h = a.h(0);
    Some(match name {
        "GdipCreatePath" => {
            let handle = add(ctx, Object::Path(Path::new(a.u(0) == 1)));
            write_handle(memory, a.p(1), handle)
        }
        // (points, types, count, fill mode, &path)
        "GdipCreatePath2" | "GdipCreatePath2I" => {
            let count = a.u(2);
            let points = read_points(memory, a.p(0), count, int);
            let types = memory.read_bytes_at(a.p(1), count as usize).unwrap_or_default();
            if points.len() != types.len() {
                return Some(INVALID_PARAMETER);
            }
            let mut path = Path::new(a.u(3) == 1);
            path.points = points;
            path.types = types;
            path.new_figure = path.types.last().is_none_or(|t| t & CLOSE != 0);
            let handle = add(ctx, Object::Path(path));
            write_handle(memory, a.p(4), handle)
        }
        "GdipClonePath" => match path_of(ctx, h) {
            Some(p) => {
                let handle = add(ctx, Object::Path(p));
                write_handle(memory, a.p(1), handle)
            }
            None => INVALID_PARAMETER,
        },
        "GdipDeletePath" => status(matches!(remove(ctx, h), Some(Object::Path(_)))),
        "GdipResetPath" => edit_path(ctx, h, |p| *p = Path::new(p.winding)),
        "GdipGetPointCount" | "GdipGetPathFillMode" => match path_of(ctx, h) {
            Some(p) => {
                write_u32(memory, a.p(1), if name == "GdipGetPointCount" { p.points.len() as u32 } else { u32::from(p.winding) });
                OK
            }
            None => INVALID_PARAMETER,
        },
        "GdipSetPathFillMode" => edit_path(ctx, h, |p| p.winding = a.u(1) == 1),
        "GdipGetPathTypes" | "GdipGetPathPoints" | "GdipGetPathPointsI" => match path_of(ctx, h) {
            Some(p) => {
                if (a.u(2) as usize) < p.points.len() || a.p(1) == 0 {
                    return Some(INSUFFICIENT_BUFFER);
                }
                if name == "GdipGetPathTypes" {
                    let _ = memory.write_bytes_at(a.p(1), &p.types);
                } else {
                    write_points(memory, a.p(1), &p.points, int);
                }
                OK
            }
            None => INVALID_PARAMETER,
        },
        // (path, PathData*): Count, Points*, Types*.
        "GdipGetPathData" => match path_of(ctx, h) {
            Some(p) => {
                let size = u64::from(memory.ptr_size());
                let points = read_pointer(memory, a.p(1) + size);
                let types = read_pointer(memory, a.p(1) + 2 * size);
                write_u32(memory, a.p(1), p.points.len() as u32);
                if points != 0 && types != 0 {
                    write_points(memory, points, &p.points, false);
                    let _ = memory.write_bytes_at(types, &p.types);
                }
                OK
            }
            None => INVALID_PARAMETER,
        },
        "GdipStartPathFigure" => edit_path(ctx, h, Path::start_figure),
        "GdipClosePathFigure" => edit_path(ctx, h, Path::close_figure),
        "GdipClosePathFigures" => edit_path(ctx, h, Path::close_all),
        "GdipSetPathMarker" => edit_path(ctx, h, |p| {
            if let Some(t) = p.types.last_mut() {
                *t |= geom::MARKER;
            }
        }),
        "GdipClearPathMarkers" => edit_path(ctx, h, |p| p.types.iter_mut().for_each(|t| *t &= !geom::MARKER)),
        "GdipReversePath" => edit_path(ctx, h, Path::reverse),
        "GdipGetPathLastPoint" => match path_of(ctx, h).and_then(|p| p.points.last().copied()) {
            Some(pt) => {
                write_points(memory, a.p(1), &[pt], false);
                OK
            }
            None => INVALID_PARAMETER,
        },
        "GdipAddPathLine" | "GdipAddPathLineI" => edit_path(ctx, h, |p| p.add_lines(&[(n(1), n(2)), (n(3), n(4))])),
        "GdipAddPathLine2" | "GdipAddPathLine2I" | "GdipAddPathBeziers" | "GdipAddPathBeziersI" | "GdipAddPathPolygon"
        | "GdipAddPathPolygonI" | "GdipAddPathCurve" | "GdipAddPathCurveI" | "GdipAddPathClosedCurve" | "GdipAddPathClosedCurveI"
        | "GdipAddPathCurve2" | "GdipAddPathCurve2I" | "GdipAddPathClosedCurve2" | "GdipAddPathClosedCurve2I" => {
            let points = read_points(memory, a.p(1), a.u(2), int);
            if points.is_empty() {
                return Some(INVALID_PARAMETER);
            }
            let tension = if name.contains("Curve2") { a.f(3) } else { 0.5 };
            edit_path(ctx, h, |p| {
                if name.contains("Line2") {
                    p.add_lines(&points)
                } else if name.contains("Beziers") {
                    p.add_beziers(&points)
                } else if name.contains("Polygon") {
                    p.add_polygon(&points)
                } else if name.contains("ClosedCurve") {
                    p.add_closed_curve(&points, tension)
                } else {
                    p.add_curve(&points, tension)
                }
            })
        }
        // (path, points, count, offset, segments, tension)
        "GdipAddPathCurve3" | "GdipAddPathCurve3I" => {
            let points = read_points(memory, a.p(1), a.u(2), int);
            let (offset, segments) = (a.u(3) as usize, a.u(4) as usize);
            if points.len() < 2 || segments == 0 || offset + segments >= points.len() {
                return Some(INVALID_PARAMETER);
            }
            let bez = geom::curve_beziers(&points, a.f(5), false);
            edit_path(ctx, h, |p| p.add_beziers(&bez[offset * 3..(offset + segments) * 3 + 1]))
        }
        "GdipAddPathRectangle" | "GdipAddPathRectangleI" => edit_path(ctx, h, |p| p.add_rectangle(RectF::new(n(1), n(2), n(3), n(4)))),
        "GdipAddPathRectangles" | "GdipAddPathRectanglesI" => {
            let p = read_points(memory, a.p(1), a.u(2) * 2, int);
            edit_path(ctx, h, |path| {
                for r in p.chunks_exact(2) {
                    path.add_rectangle(RectF::new(r[0].0, r[0].1, r[1].0, r[1].1));
                }
            })
        }
        "GdipAddPathEllipse" | "GdipAddPathEllipseI" => edit_path(ctx, h, |p| p.add_ellipse(RectF::new(n(1), n(2), n(3), n(4)))),
        "GdipAddPathArc" | "GdipAddPathArcI" => edit_path(ctx, h, |p| p.add_arc(RectF::new(n(1), n(2), n(3), n(4)), a.f(5), a.f(6))),
        "GdipAddPathPie" | "GdipAddPathPieI" => edit_path(ctx, h, |p| p.add_pie(RectF::new(n(1), n(2), n(3), n(4)), a.f(5), a.f(6))),
        "GdipAddPathBezier" | "GdipAddPathBezierI" => edit_path(ctx, h, |p| p.add_beziers(&[(n(1), n(2)), (n(3), n(4)), (n(5), n(6)), (n(7), n(8))])),
        "GdipAddPathPath" => match path_of(ctx, a.h(1)) {
            Some(other) => edit_path(ctx, h, |p| p.add_path(&other, a.u(2) != 0)),
            None => INVALID_PARAMETER,
        },
        // (path, string, length, family, style, em size, rect, format)
        "GdipAddPathString" | "GdipAddPathStringI" => {
            let Some(Object::Family(family)) = get(ctx, a.h(3)) else { return Some(INVALID_PARAMETER) };
            let units = read_text(memory, a.p(1), a.i(2));
            let rect = read_rect(memory, a.p(6), int);
            let format = format_of(ctx, a.h(7));
            let outline = {
                let shared = ctx.shared.borrow();
                let Some(tf) = text::realize(&shared.ttfont, &family, a.u(4), a.f(5)) else { return Some(FONT_FAMILY_NOT_FOUND) };
                let layout = text::layout(&shared.ttfont, &tf, &units, rect, &format);
                text::outline(&tf, &layout)
            };
            edit_path(ctx, h, |p| {
                p.new_figure = true;
                p.add_path(&outline, false);
            })
        }
        // (path, matrix, flatness)
        "GdipFlattenPath" => {
            let m = matrix_of(ctx, a.h(1)).unwrap_or(IDENTITY);
            let tolerance = if a.f(2) > 0.0 { a.f(2) } else { 0.25 };
            edit_path(ctx, h, |p| *p = p.flattened(&m, tolerance))
        }
        // (path, matrix, flatness): the border of what its figures cover.
        "GdipWindingModeOutline" => {
            let m = matrix_of(ctx, a.h(1)).unwrap_or(IDENTITY);
            let tolerance = if a.f(2) > 0.0 { a.f(2) } else { 0.25 };
            edit_path(ctx, h, |p| *p = super::super::outline::outlined(p, &m, tolerance))
        }
        // (path, pen, matrix, flatness)
        "GdipWidenPath" => {
            let Some(pen) = pen_of(ctx, a.h(1)) else { return Some(INVALID_PARAMETER) };
            let m = matrix_of(ctx, a.h(2)).unwrap_or(IDENTITY);
            let tolerance = if a.f(3) > 0.0 { a.f(3) } else { 0.25 };
            edit_path(ctx, h, |p| {
                let figures = p.flatten(&m, tolerance);
                let polys = geom::widen(&figures, &pen.stroke);
                let mut out = Path::new(true);
                for poly in polys {
                    out.add_polygon(&poly);
                }
                *p = out;
            })
        }
        "GdipTransformPath" => match matrix_of(ctx, a.h(1)) {
            Some(m) => edit_path(ctx, h, |p| p.transform(&m)),
            None => edit_path(ctx, h, |_| {}),
        },
        // (path, bounds, matrix, pen)
        "GdipGetPathWorldBounds" | "GdipGetPathWorldBoundsI" => match path_of(ctx, h) {
            Some(p) => {
                let m = matrix_of(ctx, a.h(2)).unwrap_or(IDENTITY);
                // Of the points, the Béziers' control points too, as GDI+ gives
                // them (GraphicsPath.GetBounds is known to be loose for curves).
                let mut b = RectF::bounding(p.points.iter().map(|&q| m.apply(q)));
                if let Some(pen) = pen_of(ctx, a.h(3)) {
                    let half = pen.stroke.width * m.scale_factor() / 2.0;
                    b = RectF::new(b.x - half, b.y - half, b.w + 2.0 * half, b.h + 2.0 * half);
                }
                write_rect(memory, a.p(1), b, int);
                OK
            }
            None => INVALID_PARAMETER,
        },
        // (path, x, y, graphics, &result)
        "GdipIsVisiblePathPoint" | "GdipIsVisiblePathPointI" => match path_of(ctx, h) {
            Some(p) => {
                let polys: Vec<Vec<Pt>> = p.flatten(&IDENTITY, 0.25).into_iter().map(|(p, _)| p).collect();
                put_bool(memory, a.p(4), geom::polygons_contain(&polys, p.winding, (n(1), n(2))))
            }
            None => INVALID_PARAMETER,
        },
        // (path, x, y, pen, graphics, &result)
        "GdipIsOutlineVisiblePathPoint" | "GdipIsOutlineVisiblePathPointI" => match (path_of(ctx, h), pen_of(ctx, a.h(3))) {
            (Some(p), Some(pen)) => {
                let polys = geom::widen(&p.flatten(&IDENTITY, 0.25), &Stroke { width: pen.stroke.width.max(1.0), ..pen.stroke });
                put_bool(memory, a.p(5), geom::polygons_contain(&polys, true, (n(1), n(2))))
            }
            _ => INVALID_PARAMETER,
        },
        _ => return None,
    })
}
