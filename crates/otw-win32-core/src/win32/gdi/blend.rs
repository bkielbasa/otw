//! AlphaBlend and GradientFill.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// BI_BITFIELDS masks of a 32-bit pixel laid out as BI_RGB's.
pub(super) const STANDARD_MASKS: (u32, u32, u32) = (0xFF_0000, 0xFF00, 0xFF);

/// `GdiAlphaBlend` (MSIMG32's `AlphaBlend`): the source rectangle `src`
/// stretched (nearest pixel) onto `dest` and blended into it by the
/// BLENDFUNCTION `function` (BlendOp, BlendFlags, SourceConstantAlpha,
/// AlphaFormat from the low byte up), each pixel by [`gfx::blend_pixel`].
///
/// As Windows (Wine's tests of it) it fails, drawing nothing, for a
/// BlendOp other than AC_SRC_OVER (0), an AlphaFormat other than 0 or
/// AC_SRC_ALPHA (1), negative extents (it does not mirror), a source
/// rectangle not inside the source's surface, overlapping rectangles on
/// one DC, and AC_SRC_ALPHA with a source that is not 32 bits a pixel (a
/// DIB section of another depth, a monochrome bitmap; colour DDBs are
/// the display's 32 bits, as on Windows).
///
/// The source's alpha is its pixels' top byte when its surface keeps
/// alpha (a 32-bit DIB section or bitmap); other sources count as opaque
/// (255). Into a destination that keeps alpha its pixels' alpha is
/// blended too; the pixels not drawn keep theirs.
#[allow(clippy::too_many_arguments)]
pub(super) fn alpha_blend(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hdc: u32,
    dest: (i32, i32, i32, i32),
    src_dc: u32,
    src: (i32, i32, i32, i32),
    function: u32,
) -> bool {
    let (op, constant, format) = (function as u8, (function >> 16) as u8, (function >> 24) as u8);
    if op != 0 || format & !1 != 0 || dest.2 < 0 || dest.3 < 0 || src.2 < 0 || src.3 < 0 {
        return false;
    }
    let blend = gfx::Blend { constant, per_pixel: format & 1 != 0 };
    let source_alpha = {
        let shared = ctx.shared.borrow();
        let (Some(d), Some(s)) = (resolve(&shared, hdc), resolve(&shared, src_dc)) else {
            return false;
        };
        let Some((width, height, bpp)) = surface_size(&shared, s.key) else {
            return false;
        };
        let (sx, sy) = s.ctx.pt(src.0, src.1);
        // (A source its mapping flips fails too: Windows, #1035.)
        let (sw, sh) = s.ctx.extent(src.0, src.1, src.2, src.3);
        if sx < 0 || sy < 0 || sw < 0 || sh < 0 || sx + sw > width || sy + sh > height {
            return false;
        }
        if hdc == src_dc {
            let (dx, dy) = d.ctx.pt(dest.0, dest.1);
            let (dw, dh) = d.ctx.extent(dest.0, dest.1, dest.2, dest.3);
            if !Rect::new(sx, sy, sx + sw, sy + sh).intersect(&Rect::new(dx, dy, dx + dw, dy + dh).normalized()).is_empty() {
                return false;
            }
        }
        let source_section = s.dib.and_then(|handle| section_of(&shared, handle));
        // OTW makes colour DDBs other than 32-bit ones 24-bit surfaces;
        // on Windows they are the display's 32 bits. A DIB section's own
        // count is exact.
        let bpp = source_section.as_ref().map_or(if bpp == 1 { 1 } else { 32 }, |section| section.bpp);
        if blend.per_pixel && bpp != 32 {
            return false;
        }
        // The source alpha bytes that count: all of them with
        // AC_SRC_ALPHA; without it not a BI_BITFIELDS section's (as
        // Windows, its alpha is taken as 255 for the destination's).
        source_section.is_none_or(|section| blend.per_pixel || section.masks.is_none())
    };
    // Where on the destination the picture goes, turned round where its
    // right is left of its left. (Its extents from its mapped corners,
    // signed: a flipped one placed as StretchBlt's and its picture
    // reflected, #1035.) None: nowhere.
    let place = |dst: &DrawCtx, info: &DrawCtx| {
        let (px, py) = dst.pt(dest.0, dest.1);
        let (dw, dh) = dst.extent(dest.0, dest.1, dest.2, dest.3);
        let (sw, sh) = info.extent(src.0, src.1, src.2, src.3);
        (dw != 0 && dh != 0 && sw > 0 && sh > 0).then(|| mirror::stretch_rects((px, py, dw, dh), (0, 0, sw, sh)).0)
    };
    let reach = |dst: &DrawCtx, info: Option<&DrawCtx>| Some(Reach::inside(place(dst, info?).unwrap_or_default()));
    with_two_surfaces(ctx, memory, hdc, Some(src_dc), src, reach, |surface, clip, dst, source| {
        let Some((source, info)) = source else { return };
        let Some(to) = place(dst, info) else { return };
        let (sx, sy) = info.pt(src.0, src.1);
        let (sw, sh) = info.extent(src.0, src.1, src.2, src.3);
        let (flip_x, flip_y) = (to.right < to.left, to.bottom < to.top);
        let to = to.normalized();
        let (dx, dy, dw, dh) = (to.left, to.top, to.width(), to.height());
        // Each destination pixel takes the source pixel under its centre,
        // growing or shrinking (Windows, #1035): a reflected axis is
        // walked from its far end.
        let centre = |j: i32, n: i32, m: i32, flip: bool| {
            let j = if flip { m - 1 - j } else { j };
            ((2 * j as i64 + 1) * n as i64 / (2 * m as i64)) as i32
        };
        let source_alpha = source_alpha && source.alpha;
        let region = clip.intersect_rect(&to.intersect(&surface.bounds()));
        for band in &region.rects {
            for y in band.top..band.bottom {
                let source_y = sy + centre(y - dy, sh, dh, flip_y);
                for x in band.left..band.right {
                    let source_x = sx + centre(x - dx, sw, dw, flip_x);
                    let Some(colour) = source.get(source_x, source_y) else { continue };
                    let alpha = if source_alpha { (colour >> 24) as u8 } else { 255 };
                    let below = surface.pixels[(y * surface.width + x) as usize];
                    let (blended, blended_alpha) = gfx::blend_pixel(below & 0xFF_FFFF, (below >> 24) as u8, colour & 0xFF_FFFF, alpha, blend);
                    // (A destination without alpha drops it.)
                    surface.put(x, y, blended | (blended_alpha as u32) << 24);
                }
            }
        }
    })
}

/// `GdiGradientFill` (MSIMG32's `GradientFill`): the rectangles or
/// triangles of `mesh` (GRADIENT_RECTs or GRADIENT_TRIANGLEs, `mesh.1` of
/// them, indices into the `vertices.1` TRIVERTEXes at `vertices.0`),
/// each shaded between its vertices' colours as [`gradient::fill`] does,
/// the vertices moved through the DC's mapping mode and transform and
/// the pixels clipped to the DC's clip.
///
/// As Windows (Wine's gdi32 GdiGradientFill and NtGdiGradientFill, and
/// its tests of Windows): not a DC, no vertices or no mesh, or a mode
/// past GRADIENT_FILL_TRIANGLE fail with ERROR_INVALID_PARAMETER; an
/// index past the vertices fails without setting an error. A triangle
/// without area that has pixels to draw makes the call fail but the
/// others are drawn; rectangles never fail.
///
/// Into a 32-bit BI_RGB destination the alpha is interpolated and
/// written; into one made with BI_BITFIELDS it is 0 ("Windows bug: no
/// alpha on a8r8g8b8 created with bitfields", Wine's dibdrv). 16-bit
/// destinations are dithered to 5 bits a channel, paletted ones to the
/// nearest palette entry of 27 colours.
pub(super) fn gradient_fill(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hdc: u32,
    vertices: (u32, u32),
    mesh: (u32, u32),
    mode: u32,
) -> bool {
    const ERROR_INVALID_PARAMETER: u32 = 87;
    // More than Windows could allocate for one call.
    const LIMIT: u32 = 1 << 24;
    let invalid = || {
        ctx.shared.borrow_mut().last_error = ERROR_INVALID_PARAMETER;
        false
    };
    if !ctx.shared.borrow().gdi.dcs.contains_key(&hdc) {
        return invalid();
    }
    let Some(mode) = gradient::Mode::from_raw(mode).filter(|_| vertices.0 != 0 && vertices.1 != 0 && mesh.0 != 0 && mesh.1 != 0) else {
        return invalid();
    };
    if vertices.1 > LIMIT || mesh.1 > LIMIT {
        return false;
    }
    let Some(raw) = memory.read_bytes(mesh.0, mesh.1 as usize * mode.indices() * 4) else {
        return false;
    };
    let indices: Vec<usize> = raw.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize).collect();
    if indices.iter().any(|&index| index >= vertices.1 as usize) {
        return false;
    }
    let Some(raw) = memory.read_bytes(vertices.0, vertices.1 as usize * 16) else {
        return false;
    };
    let mut points: Vec<gradient::Vertex> = raw.chunks_exact(16).map(gradient::Vertex::from_bytes).collect();
    // What the destination's pixels are: a DIB section's own format, else
    // a window's, the screen's and colour bitmaps' 8 bits a channel.
    let (format, no_alpha) = {
        let shared = ctx.shared.borrow();
        let section = resolve(&shared, hdc).and_then(|d| d.dib).and_then(|handle| section_of(&shared, handle));
        match section {
            Some(section) if section.bpp <= 8 => (gradient::Format::Paletted, false),
            Some(section) if section.bpp == 16 => (gradient::Format::Rgb555, false),
            Some(section) => (gradient::Format::Argb, section.masks.is_some()),
            None => (gradient::Format::Argb, false),
        }
    };
    if no_alpha {
        points.iter_mut().for_each(|point| point.alpha = 0);
    }
    let mut drawn = true;
    // (Between the vertices the mesh has: some may be of no shape.)
    let corners: Vec<(i32, i32)> = indices.iter().map(|&index| (points[index].x, points[index].y)).collect();
    let reach = |dst: &DrawCtx, _: Option<&DrawCtx>| {
        let at = |&(x, y): &(i32, i32)| {
            let (x, y) = dst.pt(x, y);
            (f64::from(x), f64::from(y))
        };
        reach::around(corners.iter().map(at), 1.0)
    };
    let done = with_two_surfaces(ctx, memory, hdc, None, (0, 0, 0, 0), reach, |surface, clip, dst, _| {
        for point in &mut points {
            (point.x, point.y) = dst.pt(point.x, point.y);
        }
        // A monochrome bitmap is a paletted one of black and white.
        let format = if surface.is_mono() { gradient::Format::Paletted } else { format };
        let mono = surface.is_mono();
        let area = clip.intersect_rect(&surface.bounds());
        for shape in indices.chunks_exact(mode.indices()) {
            let (v, bounds) = match mode {
                gradient::Mode::Triangle => {
                    let (v, bounds) = gradient::triangle_vertices([points[shape[0]], points[shape[1]], points[shape[2]]]);
                    (v.to_vec(), bounds)
                }
                _ => {
                    let (v, bounds) = gradient::rect_vertices(points[shape[0]], points[shape[1]], mode);
                    (v.to_vec(), bounds)
                }
            };
            drawn &= gradient::fill(&v, mode, bounds, &area, format, |x, y, value| {
                let colour = match format {
                    gradient::Format::Argb => value,
                    gradient::Format::Rgb555 => gradient::expand_555(value),
                    gradient::Format::Paletted if mono => [0, 0xFF_FFFF][nearest_index(&[0, 0xFF_FFFF], value)],
                    gradient::Format::Paletted => value,
                };
                surface.put(x, y, colour);
            });
        }
    });
    done && drawn
}
