//! Text laid out and drawn with TrueType faces: the linked fonts of a run
//! (`link_text`), its glyphs placed on a DC (`layout_linked`,
//! `layout_placed`) and drawn smoothed (`text_out`, `draw_run`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

#[allow(unused_imports)]
use super::*;

/// A run of glyphs laid out on a DC: their outlines in device units (y
/// down, from the DC's origin) and the logical position after them.
pub struct Run {
    pub contours: Vec<Vec<(f32, f32, bool)>>,
    pub end: Option<(i32, i32)>,
    /// The cell (device units) when nothing transforms it: left, top,
    /// right, bottom and the baseline.
    pub cell: Option<(i32, i32, i32, i32, i32)>,
    pub font: Font,
    /// The pixels of an upright run (device units) and how much of each
    /// the text covers (1 to 255, `smoothed_coverage`; drawn by
    /// `text_alpha`): each glyph's as Windows' rasteriser makes them
    /// (`Font::pixels`), at its place.
    pub pixels: Option<Vec<(i32, i32, u8)>>,
    /// The glyphs drawn by their subpixels (`Font::subpixels`): each
    /// pixel's red, green and blue shares of `subpixel::ACROSS * ROWS`.
    pub subpixels: Vec<(i32, i32, [u8; 3])>,
    /// Drawn upside down (`device_flip`): the cell's underline and
    /// strikeout lie above its baseline.
    pub flipped: bool,
    /// The device columns where it is drawn upright of the logically first
    /// glyph's black box' left and the last's right (`mirror::overhangs`):
    /// an OPAQUE background covers them where they overhang the cell.
    pub black: Option<(i32, i32)>,
}

/// A glyph of linked text: the font it comes from (an index into
/// `Linked::fonts`, 0 the DC's own), the glyph, and whether it is drawn
/// at all (a joiner or variation selector no font has is not).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkedGlyph {
    pub font: usize,
    pub glyph: u16,
    pub visible: bool,
}

/// Text by character as glyphs of the DC's font and of the fonts linked
/// to it.
pub struct Linked {
    pub fonts: Vec<Font>,
    pub glyphs: Vec<LinkedGlyph>,
    /// The code unit each glyph starts at.
    pub starts: Vec<usize>,
}

/// A linked font for `base`: the LOGFONT's weight and italic in family
/// `name`, at the base font's em; None when there is no such family.
fn linked_font(db: &fonts::FontDb, state: &State, lf: &LogFont, base: &Font, name: &str) -> Option<Font> {
    let mut lf = lf.clone();
    lf.face = name.as_bytes().to_vec();
    let mut font = Font::realize_in(db, state, &lf)?;
    let named = |text: &str| text.eq_ignore_ascii_case(name);
    if !(named(&font.face.family) || named(&font.face.win_family)) {
        return None;
    }
    font.ppem = base.ppem;
    font.metric = (base.ppem as f64 * 65536.0 / font.upem().max(1.0) as f64 + 0.5) as i32;
    font.x_scale = base.x_scale;
    font.width_metric = 0;
    (font.across, font.up, font.stretched) = (base.across, base.up, base.stretched);
    font.vdmx = None;
    font.fitted_em = None;
    Some(font)
}

/// UTF-16 text as glyphs: each character from `base` when it has it,
/// else from the first of its linked fonts that has (`fontlink`), else
/// `base`'s missing glyph.
pub fn link_text(db: &fonts::FontDb, state: &State, lf: &LogFont, base: &Font, units: &[u16]) -> Linked {
    link_text_as(db, state, lf, base, units, false)
}

/// `link_text`; with `stand_in` the base font stands in for another face
/// (a bitmap face's characters past it, `gdi::mixed`) and gives only what
/// it would give as a linked font (`fontlink::covers`: not DejaVu Sans'
/// emoji, which are Noto Emoji's), unless no linked font has the
/// character.
pub fn link_text_as(db: &fonts::FontDb, state: &State, lf: &LogFont, base: &Font, units: &[u16], stand_in: bool) -> Linked {
    let names = fontlink::links(&base.face.family, base.face.symbol);
    // Each linked family's font, realised when first needed.
    let mut realized: Vec<Option<Option<usize>>> = vec![None; names.len()];
    let mut fonts = vec![base.clone()];
    let mut glyphs: Vec<LinkedGlyph> = Vec::with_capacity(units.len());
    let mut starts = Vec::with_capacity(units.len());
    for (start, code) in fontlink::code_points(units) {
        starts.push(start);
        let own = base.glyph(code);
        if own != 0 && (!stand_in || fontlink::covers(&base.face.family, &base.data, code)) {
            glyphs.push(LinkedGlyph { font: 0, glyph: own, visible: true });
            continue;
        }
        if fontlink::invisible(code) {
            // With the text before it; not drawn when that font lacks it.
            let previous = glyphs.last().map_or(0, |g| g.font);
            let glyph = fonts[previous].data.glyph_index(code);
            glyphs.push(LinkedGlyph { font: previous, glyph, visible: glyph != 0 });
            continue;
        }
        let mut found = None;
        for (k, name) in names.iter().enumerate() {
            let index = *realized[k].get_or_insert_with(|| {
                linked_font(db, state, lf, base, name).map(|font| {
                    fonts.push(font);
                    fonts.len() - 1
                })
            });
            if let Some(index) = index {
                if fontlink::covers(name, &fonts[index].data, code) {
                    found = Some((index, fonts[index].data.glyph_index(code)));
                    break;
                }
            }
        }
        let (font, glyph) = found.unwrap_or((0, own));
        glyphs.push(LinkedGlyph { font, glyph, visible: true });
    }
    Linked { fonts, glyphs, starts }
}

/// The DC's font linked for `units`. The linked families a character
/// needs are read and parsed first (once, for every process) without the
/// process's lock: Droid Sans Fallback is megabytes.
pub fn link_on_dc(ctx: &ApiContext, attrs: &DcAttrs, base: &Font, units: &[u16]) -> Linked {
    let lf = ctx.shared.borrow().gdi.dc_font(attrs);
    link_with(ctx, &lf, base, units, false)
}

/// `units` as glyphs of `base` (realised from `lf`) and of the fonts
/// linked to it, the linked families read first without the process's
/// lock (`link_on_dc`).
pub fn link_with(ctx: &ApiContext, lf: &LogFont, base: &Font, units: &[u16], stand_in: bool) -> Linked {
    let db = fonts::db();
    let own = |c: u32| base.glyph(c) != 0 && (!stand_in || fontlink::covers(&base.face.family, &base.data, c));
    let missing: Vec<u32> = fontlink::code_points(units).into_iter().map(|(_, c)| c).filter(|&c| !fontlink::invisible(c) && !own(c)).collect();
    if !missing.is_empty() {
        let (weight, style) = (if lf.weight <= 0 { 400 } else { lf.weight as u32 }, if lf.italic { 2 } else { 0 });
        let mut left = missing;
        for name in fontlink::links(&base.face.family, base.face.symbol) {
            let Some(face) = db.family_index(name).and_then(|f| db.best_match(f, weight, 5, style)) else { continue };
            let data = db.cached_face_data(face).unwrap_or_else(|| crate::win32::slow::blocking(ctx, || db.face_data(face)));
            left.retain(|&c| !fontlink::covers(name, &data, c));
            if left.is_empty() {
                break;
            }
        }
    }
    let shared = ctx.shared.borrow();
    link_text_as(db, &shared.ttfont, lf, base, units, stand_in)
}

/// Per-glyph advances from per-code-unit ones (ExtTextOut's lpDx): a
/// glyph of two code units (a surrogate pair) takes both.
pub fn glyph_dx(dx: &[i32], starts: &[usize], units: usize, pdy: bool) -> Vec<i32> {
    let mut out = Vec::with_capacity(starts.len() * if pdy { 2 } else { 1 });
    for (k, &start) in starts.iter().enumerate() {
        let end = starts.get(k + 1).copied().unwrap_or(units);
        if pdy {
            let (mut x, mut y) = (0, 0);
            for u in start..end {
                x += dx.get(u * 2).copied().unwrap_or(0);
                y += dx.get(u * 2 + 1).copied().unwrap_or(0);
            }
            out.extend([x, y]);
        } else {
            out.push((start..end).map(|u| dx.get(u).copied().unwrap_or(0)).sum());
        }
    }
    out
}

/// Text (characters or glyph indices, ExtTextOut's `options` say) laid
/// out as ExtTextOut would draw it on this DC: characters with the fonts
/// linked to the DC's, a line with a complex script shaped as the
/// language pack shapes it (`lpk`).
#[allow(clippy::too_many_arguments)]
pub fn run_contours(ctx: &ApiContext, hdc: u32, attrs: &DcAttrs, x: i32, y: i32, text: &[u16], options: u32, dx: Option<&[i32]>) -> Option<Run> {
    let (font, _) = dc_font(ctx, hdc)?;
    let pdy = options & ETO_PDY != 0;
    if options & ETO_GLYPH_INDEX != 0 {
        return Some(layout(&font, attrs, x, y, text, dx, pdy));
    }
    let linked = link_on_dc(ctx, attrs, &font, text);
    if let Some(line) = shaped_line(&linked, attrs, text, options, dx) {
        return Some(layout_shaped(&line, attrs, x, y));
    }
    let dx = dx.map(|dx| glyph_dx(dx, &linked.starts, text.len(), pdy));
    let mut attrs = attrs.clone();
    attrs.logical_ends = attrs.logical_ends.map(|ends| gdi::mirror::glyph_ends(ends, &linked.starts));
    Some(layout_linked(&linked.fonts, &attrs, x, y, &linked.glyphs, dx.as_deref(), pdy))
}

/// Linked text shaped as the language pack shapes it, when it has a
/// complex script and ExtTextOut's options (and the DC's alignment) let
/// it be (`lpk::direction`). With ETO_PDY lpDx's pairs give the
/// clusters their widths (the x of each) and move the pen up after each
/// cluster by the sum of its characters' y (`Line::set_rises`).
pub fn shaped_line(linked: &Linked, attrs: &DcAttrs, text: &[u16], options: u32, dx: Option<&[i32]>) -> Option<lpk::Line> {
    // (Plain text on a mirrored DC is `gdi::rtlrun`'s, not ordered here
    // too: #843, #817.)
    let rtl = gdi::rtlrun::reading(attrs.mirrored(), lpk::direction(options, attrs.text_align)?, text);
    if options & ETO_PDY != 0 {
        if let Some(pairs) = dx {
            let xs: Vec<i32> = pairs.iter().step_by(2).copied().collect();
            let ys: Vec<i32> = pairs.iter().skip(1).step_by(2).copied().collect();
            let mut line = lpk::shape(linked, text, rtl, Some(&xs))?;
            line.set_rises(&ys);
            return Some(line);
        }
    }
    lpk::shape(linked, text, rtl, dx)
}

/// A shaped line laid out on a DC as ScriptStringOut draws it: its
/// glyphs at their advances, each moved by its GOFFSET.
pub fn layout_shaped(line: &lpk::Line, attrs: &DcAttrs, x: i32, y: i32) -> Run {
    let ((sx, sy), dx) = line.pdy();
    layout_linked(&line.fonts, attrs, x + sx, y + sy, &line.glyphs, Some(&dx), true)
}

pub fn layout(font: &Font, attrs: &DcAttrs, x: i32, y: i32, glyphs: &[u16], dx: Option<&[i32]>, pdy: bool) -> Run {
    let glyphs: Vec<LinkedGlyph> = glyphs.iter().map(|&glyph| LinkedGlyph { font: 0, glyph, visible: true }).collect();
    layout_linked(core::slice::from_ref(font), attrs, x, y, &glyphs, dx, pdy)
}

/// Glyphs of several fonts laid out on one baseline, the first font's
/// (the DC's): its cell, ascent and descent place the run.
pub fn layout_linked(fonts: &[Font], dc_attrs: &DcAttrs, x: i32, y: i32, glyphs: &[LinkedGlyph], dx: Option<&[i32]>, pdy: bool) -> Run {
    layout_placed(fonts, dc_attrs, x, y, glyphs, dx, pdy, false)
}

/// (`flips`: drawn upright for a DC that flips, its lpDx so placed: `gdi::dx_places`.)
#[allow(clippy::too_many_arguments)]
fn layout_placed(fonts: &[Font], dc_attrs: &DcAttrs, x: i32, y: i32, glyphs: &[LinkedGlyph], dx: Option<&[i32]>, pdy: bool, flips: bool) -> Run {
    // A mirrored DC's text is laid out left to right where its run lies
    // mirrored (#805): on the DC unmirrored, from the point moved there.
    let (frame, x, y) = dc_attrs.text_frame(x, y);
    let attrs = &frame;
    let font = &fonts[0];
    let (mirrored, flipped) = device_flip(attrs);
    // (And GM_ADVANCED's mirrored DC: `mirror::mirrors_text`; GM_COMPATIBLE's flips upright, unmirrored: `mirror::flips_upright`.)
    let mirrored = mirrored != gdi::mirror::mirrors_text(dc_attrs);
    if (mirrored || flipped || gdi::mirror::flips_upright(attrs, font.scaled())) && font.angle == 0.0 {
        // Drawn as on the DC that does not flip, then mirrored about the
        // device point it is drawn at (hfont1254.c round 1354, #1354:
        // the pictures of "Hello" under world transforms of (2, -1) and
        // (-2, 1) are (2, 1)'s mirrored about the origin to the pixel).
        let at = if attrs.text_align & 1 != 0 { attrs.pos } else { (x, y) };
        let (cx, cy) = gdipath::to_device(attrs, at.0 as f32, at.1 as f32);
        let (cx, cy) = (cx.round() as i32, cy.round() as i32);
        let [xx, _, _, yy] = gdipath::linear(attrs);
        // (That point the logical origin of a DC scaling as this one
        // does, unflipped.)
        let mut upright = frame.clone();
        (upright.map_mode, upright.advanced) = (1, true);
        (upright.window_org, upright.viewport_org, upright.window_ext, upright.viewport_ext, upright.pos) = ((0, 0), (cx, cy), (1, 1), (1, 1), (0, 0));
        upright.world = [xx.abs(), 0.0, 0.0, yy.abs(), 0.0, 0.0];
        let mut run = layout_placed(fonts, &upright, 0, 0, glyphs, dx, pdy, true);
        // (TA_CENTER where it flips: half an odd run rounded down, a pixel right of upright's, #1386; mirrored, it is.)
        let n = match run.cell { Some((l, _, r, _, _)) if !mirrored && attrs.text_align & 6 == 6 => (r - l) & 1, _ => 0 };
        let (mx, my) = (|v: f32| if mirrored { 2.0 * cx as f32 - v } else { v + n as f32 }, |v: f32| if flipped { 2.0 * cy as f32 - v } else { v });
        for point in run.contours.iter_mut().flatten() {
            (point.0, point.1) = (mx(point.0), my(point.1));
        }
        if let Some(pixels) = run.pixels.as_mut() {
            for p in pixels.iter_mut() {
                (p.0, p.1) = (if mirrored { 2 * cx - 1 - p.0 } else { p.0 + n }, if flipped { 2 * cy - 1 - p.1 } else { p.1 });
            }
        }
        run.cell = run.cell.map(|(l, t, r, b, baseline)| {
            let (l, r) = if mirrored { (2 * cx - r, 2 * cx - l) } else { (l + n, r + n) };
            let (t, b, baseline) = if flipped { (2 * cy - b, 2 * cy - t, 2 * cy - baseline) } else { (t, b, baseline) };
            (l, t, r, b, baseline)
        });
        run.black = run.black.map(|(l, r)| if mirrored { (2 * cx - r, 2 * cx - l) } else { (l + n, r + n) });
        run.flipped = flipped;
        // (TA_UPDATECP: `gdi::cp`; turned, moved from the DC's own position as far.)
        let end = run.end.and(gdi::cp::truetype_end(dc_attrs, fonts, glyphs, dx, pdy));
        run.end = end.or(run.end.map(|(ex, ey)| (dc_attrs.pos.0 + ex, dc_attrs.pos.1 + ey)));
        return run;
    }
    let advances: Vec<(f32, f32)> = glyphs
        .iter()
        .enumerate()
        .map(|(i, g)| match dx {
            Some(dx) if pdy => (dx.get(i * 2).copied().unwrap_or(0) as f32, dx.get(i * 2 + 1).copied().unwrap_or(0) as f32),
            Some(dx) => (dx.get(i).copied().unwrap_or(0) as f32, 0.0),
            None if !g.visible => (0.0, 0.0),
            // SetTextCharacterExtra's space after each character.
            // (On a scaled DC the device font's advances, unrounded in
            // logical units: the glyphs at their device places.)
            // (The advance alone where the extra leaves it nothing or
            // less: `cp::truetype_steps`, #1512.)
            None => {
                let advance = fonts[g.font].advance_exact(g.glyph);
                (if advance + attrs.char_extra as f32 > 0.0 { advance + attrs.char_extra as f32 } else { advance }, 0.0)
            }
        })
        .collect();
    let total: f32 = advances.iter().map(|a| a.0).sum();
    let (sin, cos) = font.angle.sin_cos();
    // Along the baseline and down from it, in logical units (y down).
    let along = (cos, -sin);
    let down = (sin, cos);
    let align = attrs.text_align;
    let update = align & 1 != 0;
    let (mut ox, mut oy) = if update { (attrs.pos.0 as f32, attrs.pos.1 as f32) } else { (x as f32, y as f32) };
    let lin = gdipath::linear(attrs);
    // A font made on a scaled DC's device (`Font::realize_scaled_in`) is
    // drawn there as MM_TEXT draws it, upright where y is flipped too
    // (but where GM_ADVANCED flips it, above):
    // its device glyphs at their device places, the cell its device
    // cell (Windows draws DejaVu Sans with no height where two device
    // pixels are a logical unit as its 16 pixel em in MM_TEXT, to the
    // pixel; hfont1254.c, #1254).
    let on_device = font.scaled() && font.angle == 0.0 && lin[0] > 0.0 && lin[1] == 0.0 && lin[2] == 0.0;
    let plain = (lin == [1.0, 0.0, 0.0, 1.0] || on_device) && font.angle == 0.0;
    let shift = gdi::mirror::run_shift(align, total, plain.then_some(lin[0]), dc_attrs.mirrored());
    // (lpDx where a logical unit is not a whole pixel along it, #1391.)
    let places = dx.filter(|_| on_device && !pdy && !update && align & 6 != 6 && !dc_attrs.mirrored()).map(|dx| gdi::dx_places(dx, f64::from(lin[0]), align & 6 == 2, flips || lin[3] < 0.0));
    let point = gdipath::to_device(attrs, ox, oy).0.round() as i32;
    (ox, oy) = (ox + along.0 * shift, oy + along.1 * shift);
    let (ascent, descent) = font.device_cell();
    // (Device pixels down the page a logical unit down it is: for a font
    // made on the device but drawn through the transform, its cell's
    // pixels up the page.)
    let pixel = if on_device { lin[3] } else { font.up };
    let drop = match align & 24 {
        24 => 0.0,
        8 => -(descent as f32) / pixel,
        _ => ascent as f32 / pixel,
    };
    ox += down.0 * drop;
    oy += down.1 * drop;
    let matrices: Vec<[f32; 4]> = fonts.iter().map(|f| f.matrix(true)).collect();
    let mut contours = Vec::new();
    let mut pixels = plain.then(Vec::new);
    let mut subpixels: Vec<(i32, i32, [u8; 3])> = Vec::new();
    let (mut black, ends): ((Option<i32>, Option<i32>), _) = ((None, None), gdi::mirror::overhangs(dc_attrs, glyphs.len()));
    let cells: Vec<(i32, i32)> = fonts.iter().map(Font::device_cell).collect();
    let (mut pen_x, mut pen_y) = (0.0f32, 0.0f32);
    for (i, (g, advance)) in glyphs.iter().zip(&advances).enumerate() {
        // (A font too thin to draw draws nothing, #1440.)
        if !g.visible || fonts[g.font].thin {
            pen_x += advance.0;
            pen_y += advance.1;
            continue;
        }
        let m = matrices[g.font];
        let lx = ox + along.0 * pen_x + down.0 * -pen_y;
        let ly = oy + along.1 * pen_x + down.1 * -pen_y;
        let (mut gx, mut gy) = gdipath::to_device(attrs, lx, ly);
        if plain {
            gx = places.as_ref().and_then(|p| p.glyphs.get(i)).map_or(gx.round(), |&at| (point + at) as f32);
            gy = gy.round();
        }
        // Upright and unscaled: the outline the font's instructions fit
        // to the grid.
        let fitted = if plain { fonts[g.font].fitted(g.glyph) } else { None };
        let glyph: Vec<Vec<(f32, f32, bool)>> = match &fitted {
            Some(outline) => fitted_contours(outline).into_iter().map(|contour| contour.into_iter().map(|(u, v, on)| (gx + u, gy - v, on)).collect()).collect(),
            None => outline_or_box(&fonts[g.font], g.glyph)
                .into_iter()
                .map(|contour| {
                    contour
                        .into_iter()
                        .map(|(u, v, on)| {
                            let (mx, my) = apply(m, u, v);
                            let (dx, dy) = apply(lin, mx, -my);
                            (gx + dx, gy + dy, on)
                        })
                        .collect()
                })
                .collect(),
        };
        // ClearType's glyphs by their subpixels (not where the run is
        // drawn flipped or mirrored).
        let font = &fonts[g.font];
        if let Some(sub) = pixels.as_ref().filter(|_| !flips).and_then(|_| font.subpixels(g.glyph, cells[g.font])) {
            // The ink: the pixels the outline's samples are in, not those
            // the filter spreads them to (Windows' opaque box of a
            // ClearType "f", cell_tests: a blue subpixel alone at the left
            // edge, a red one at the right, is ink of the next pixel and
            // the one before, #1775).
            let inked = |c: &usize| (0..sub.height).any(|row| sub.levels[row * sub.width + c] != 0);
            if let (Some(first), Some(last)) = ((0..sub.width).find(inked), (0..sub.width).rev().find(inked)) {
                let (first, last) = (sub.left + first as i32, sub.left + last as i32);
                let (l, r) = (gx as i32 + (first + 1).div_euclid(3), gx as i32 + (last - 1).div_euclid(3) + 1 + places.as_ref().and_then(|p| p.lifts.get(i)).copied().unwrap_or(0));
                black = (if i == ends.0 { Some(l) } else { black.0 }, if i == ends.1 { Some(r) } else { black.1 });
            }
            for row in 0..sub.height {
                for column in 0..sub.width {
                    let level = sub.levels[row * sub.width + column];
                    if level == 0 {
                        continue;
                    }
                    let j = sub.left + column as i32;
                    let (px, py) = (gx as i32 + j.div_euclid(3), gy as i32 + row as i32 - sub.top);
                    let channel = j.rem_euclid(3) as usize;
                    // (A glyph's subpixels come column by column: a pixel's
                    // are together, or start a new one.)
                    match subpixels.last_mut() {
                        Some((x, y, shares)) if (*x, *y) == (px, py) && shares[channel] == 0 => shares[channel] = level,
                        _ => {
                            let mut shares = [0u8; 3];
                            shares[channel] = level;
                            subpixels.push((px, py, shares));
                        }
                    }
                }
            }
        } else if let Some(pixels) = pixels.as_mut() {
            if let Some(levels) = font.drawn_pixels(g.glyph, font.parts(), cells[g.font]) {
                if levels.width > 0 {
                    let (l, r) = (gx as i32 + levels.left, gx as i32 + levels.left + levels.width as i32 + places.as_ref().and_then(|p| p.lifts.get(i)).copied().unwrap_or(0));
                    black = (if i == ends.0 { Some(l) } else { black.0 }, if i == ends.1 { Some(r) } else { black.1 });
                }
                let full = levels.full;
                // (A sixteenth covered is drawn in neither direction.)
                pixels.extend(levels.pixels().filter(|p| smoothed_alpha(p.2, full) != 0).map(|(px, py, level)| (gx as i32 + px, gy as i32 + py, smoothed_coverage(level, full))));
            }
        }
        if fonts[g.font].bold {
            // A logical unit along the baseline, on the device (a
            // device pixel for a font made there).
            contours.extend(embolden(glyph, if on_device { (1.0, 0.0) } else { apply(lin, along.0, along.1) }));
        } else {
            contours.extend(glyph);
        }
        pen_x += advance.0;
        pen_y += advance.1;
    }
    let end = update.then(|| gdi::cp::truetype_end(dc_attrs, fonts, glyphs, dx, pdy)).flatten().or_else(|| update.then(|| {
        // (`gdi::updated_pos`: TA_RIGHT leaves it at the text's start.)
        let moved = match dc_attrs.text_align & 6 {
            0 => total,
            2 => -total,
            _ => 0.0,
        };
        ((dc_attrs.pos.0 as f32 + moved).round() as i32, dc_attrs.pos.1)
    }));
    let cell = plain.then(|| {
        let (left, baseline) = gdipath::to_device(attrs, ox, oy);
        let (left, baseline) = (left.round() as i32, baseline.round() as i32);
        let total = if on_device { total * lin[0] } else { total };
        // (Where SetTextCharacterExtra's extra is not a whole pixel on the
        // device or leaves a glyph nothing, the cell reaches the pixel the
        // run's exact length or a glyph's black box ends in:
        // `cp::truetype_reach`, #1512.)
        let extra = gdi::cp::extra_sixteenths(attrs);
        let kept = || gdi::cp::truetype_steps(attrs, fonts, glyphs).iter().any(|&(step, advance)| step == advance);
        let reach = if dx.is_none() && extra != 0 && ((on_device && extra % 16 != 0) || kept()) {
            gdi::cp::truetype_reach(attrs, fonts, glyphs)
        } else {
            total.round() as i32
        };
        (left, baseline - ascent, left + reach, baseline + descent, baseline)
    });
    let cell = cell.map(|c| places.as_ref().map_or(c, |p| (point + p.start, c.1, point + p.end, c.3, c.4)));
    let black = cell.filter(|_| black != (None, None)).map(|(l, _, r, _, _)| (black.0.unwrap_or(l), black.1.unwrap_or(r)));
    Run { contours, end, cell, font: font.clone(), pixels, subpixels, flipped: false, black }
}

/// ExtTextOut (or TextOut) with the DC's TrueType font: glyph indices
/// (ETO_GLYPH_INDEX), or characters with the fonts linked to it; smoothed
/// unless the font asked for NONANTIALIASED_QUALITY. `args` are
/// ExtTextOut's, whole (a 64-bit program's text, RECT and advances may
/// be above 4 GiB, #2064).
pub fn text_out_glyphs(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u64]) -> u32 {
    let (hdc, x, y, options, rect_va, text_va, length, dx_va) = (args[0] as u32, args[1] as i32, args[2] as i32, args[3] as u32, args[4], args[5], (args[6] as u32).min(8192), args[7]);
    let glyphs: Vec<u16> = read_u16s(memory, text_va, length);
    text_out_read(ctx, memory, hdc, x, y, options, rect_va, &glyphs, dx_va)
}

/// ExtTextOutA's text by character with the DC's TrueType font: the
/// code page's characters (one byte each), and their lpDx.
pub fn text_out_ansi(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u64]) -> u32 {
    let (hdc, x, y, options, rect_va, text_va, length, dx_va) = (args[0] as u32, args[1] as i32, args[2] as i32, args[3] as u32, args[4], args[5], (args[6] as u32).min(8192), args[7]);
    let bytes = memory.read_bytes_at(text_va, length as usize).unwrap_or_default();
    text_out_read(ctx, memory, hdc, x, y, options, rect_va, &unicode::ansi_to_wide(&bytes), dx_va)
}

#[allow(clippy::too_many_arguments)]
fn text_out_read(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, options: u32, rect_va: u64, units: &[u16], dx_va: u64) -> u32 {
    let Some((_, attrs)) = dc_font(ctx, hdc) else { return 0 };
    let pdy = options & ETO_PDY != 0;
    let dx: Option<Vec<i32>> = (dx_va != 0).then(|| {
        let n = units.len() * if pdy { 2 } else { 1 };
        memory.read_bytes_at(dx_va, n * 4).unwrap_or_default().chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
    });
    let rect = gdi::read_rect_at(memory, rect_va);
    text_out(ctx, memory, hdc, &attrs, x, y, options, rect, units, dx.as_deref())
}

/// Text (characters, or glyph indices with ETO_GLYPH_INDEX) drawn with
/// the DC's TrueType font as ExtTextOut draws it, `attrs` the DC's (its
/// alignment, colours, background mode and transform).
#[allow(clippy::too_many_arguments)]
pub fn text_out(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, attrs: &DcAttrs, x: i32, y: i32, options: u32, rect: Option<crate::win32::gfx::Rect>, glyphs: &[u16], dx: Option<&[i32]>) -> u32 {
    let indices = options & ETO_GLYPH_INDEX != 0;
    let Some(run) = run_contours(ctx, hdc, attrs, x, y, glyphs, options, dx) else { return 0 };
    if std::env::var_os("OTW_TRACE_GDI").is_some() {
        let what = if indices { format!("glyphs {glyphs:?}") } else { format!("text {:?}", String::from_utf16_lossy(glyphs)) };
        eprintln!("[gdi] ExtTextOut {what} hdc={hdc:#x} at ({x},{y}) opts={options:#x} face={:?} ppem={}", run.font.face.full_name, run.font.ppem);
    }
    draw_run(ctx, memory, hdc, options, rect, &run)
}

/// The rows (from the DC's origin) of an upright run's underline and
/// strikeout.
fn line_rows(run: &Run) -> Vec<core::ops::Range<i32>> {
    let Some((_, _, _, _, baseline)) = run.cell else { return Vec::new() };
    let font = &run.font;
    let post = font.data.table(b"post");
    let mut lines = Vec::new();
    // (In device pixels: the font's size there.)
    let sy = |v: f32| super::measure(v * font.scale());
    if font.underline {
        let position = post.map_or(-(font.upem() / 10.0), |t| be16(t, 8) as i16 as f32);
        let size = post.map_or(font.upem() / 20.0, |t| be16(t, 10) as i16 as f32);
        lines.push((-sy(position), sy(size).max(1)));
    }
    if font.strike {
        lines.push((-sy(font.os2(28) as i16 as f32), sy(font.os2(26) as i16 as f32).max(1)));
    }
    // (No thicker than the em, whatever the font says.)
    let em = (font.ppem.ceil() as i32).max(1);
    let rows = |(offset, size): (i32, i32)| {
        let size = size.min(em);
        // (Upside down, `device_flip`: the upright rows mirrored about
        // the baseline's pixel edge, above it.)
        let top = if run.flipped { baseline - offset - size } else { baseline + offset };
        top..top + size
    };
    lines.into_iter().map(rows).collect()
}

/// Where on the surface [`draw_run`] draws: the run's pixels, its
/// background's cell, its lines (`line_rows`' `lines`) and ETO_OPAQUE's
/// rectangle, the rest kept to it with ETO_CLIPPED.
fn run_reach(dctx: &gdi::DrawCtx, options: u32, rect: Option<crate::win32::gfx::Rect>, run: &Run, lines: &[core::ops::Range<i32>]) -> Option<gdi::Reach> {
    use crate::win32::gfx::Rect;
    let whole = |x: i32, y: i32| (f64::from(x), f64::from(y));
    let pixels = run.pixels.iter().flatten().map(|&(x, y, _)| whole(x, y));
    let subpixels = run.subpixels.iter().map(|&(x, y, _)| whole(x, y));
    // (Drawn where there are no pixels.)
    let contours = run.contours.iter().flatten().filter(|_| run.pixels.is_none()).map(|&(x, y, _)| (f64::from(x), f64::from(y)));
    let cell = gdi::background(run, &dctx.attrs).filter(|_| dctx.attrs.bk_mode == 2).into_iter().flat_map(|(l, t, r, b)| [whole(l, t), whole(r, b)]);
    let lined = run.cell.into_iter().flat_map(|(l, _, r, _, _)| lines.iter().flat_map(move |rows| [whole(l, rows.start), whole(r, rows.end)]));
    let origin = whole(dctx.origin.0, dctx.origin.1);
    let all = pixels.chain(subpixels).chain(contours).chain(cell).chain(lined).map(|(x, y)| (x + origin.0, y + origin.1));
    let text = gdi::reach::around(all, 1.0)?;
    let on = |r: Rect| dctx.rect_rounded(r.left, r.top, r.right, r.bottom);
    let text = rect.filter(|_| options & ETO_CLIPPED != 0).map_or(text, |r| text.within(on(r)));
    Some(rect.filter(|_| options & ETO_OPAQUE != 0).map_or(text, |r| text.and(on(r))))
}

/// A run laid out on a DC (`layout_linked`) drawn as ExtTextOut draws
/// it: ETO_OPAQUE's rectangle and an OPAQUE background's cell, the
/// glyphs clipped to the rectangle with ETO_CLIPPED, smoothed in the
/// DC's text colour, underline and strikeout; the current position
/// moved with TA_UPDATECP. Uniscribe draws its glyph runs so (#718).
pub fn draw_run(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, options: u32, rect: Option<crate::win32::gfx::Rect>, run: &Run) -> u32 {
    let lines = line_rows(run);
    gdi::with_dc_in(ctx, memory, hdc, |dctx| run_reach(dctx, options, rect, run, &lines), |target, dctx| {
        let (ox, oy) = dctx.origin;
        if let Some(r) = rect.filter(|_| options & ETO_OPAQUE != 0) {
            let device = dctx.rect_rounded(r.left, r.top, r.right, r.bottom);
            target.fill_rect(device, &crate::win32::gfx::Fill::Solid(dctx.bk_color()), crate::win32::gfx::R2_COPYPEN, (0, 0), dctx.mono);
        }
        // (OPAQUE fills the cell with ETO_OPAQUE's rectangle too: where
        // the text leaves the rectangle, so does its background.)
        if dctx.attrs.bk_mode == 2 {
            if let Some((l, t, r, b)) = gdi::background(run, &dctx.attrs) {
                // ETO_CLIPPED clips it with the glyphs (DrawText's
                // DT_LEFT box on a mirrored DC ends at its rectangle).
                let mut cell = crate::win32::gfx::Rect::new(l + ox, t + oy, r + ox, b + oy);
                if let Some(r) = rect.filter(|_| options & ETO_CLIPPED != 0) {
                    let to = dctx.rect_rounded(r.left, r.top, r.right, r.bottom);
                    cell = crate::win32::gfx::Rect::new(cell.left.max(to.left), cell.top.max(to.top), cell.right.min(to.right), cell.bottom.min(to.bottom));
                }
                if cell.left < cell.right && cell.top < cell.bottom {
                    target.fill_rect(cell, &crate::win32::gfx::Fill::Solid(dctx.bk_color()), crate::win32::gfx::R2_COPYPEN, (0, 0), dctx.mono);
                }
            }
        }
        let clip = match rect.filter(|_| options & ETO_CLIPPED != 0) {
            Some(r) => target.clip.intersect_rect(&dctx.rect_rounded(r.left, r.top, r.right, r.bottom)),
            None => target.clip.clone(),
        };
        let color = dctx.text_color();
        // `tabled`: a rasterised glyph's pixel, blended as Windows'
        // standard smoothing does (`text_alpha`); else (turned text's
        // coverage) by its share.
        // `sub`: ClearType's shares of red, green and blue
        // (`subpixel::cleartype_blend`).
        // (Each channel's blends worked out once a run: `subpixel::Blender`.)
        let mut blender = (!run.subpixels.is_empty()).then(|| subpixel::Blender::new(color, subpixel::ACROSS as u8));
        let mut blend = |x: i32, y: i32, alpha: u8, tabled: bool, sub: Option<[u8; 3]>| {
            if let (Some(shares), Some(blender)) = (sub, blender.as_mut()) {
                if !clip.contains(x, y) {
                    return;
                }
                let Some(under) = target.surface.get(x, y) else { return };
                target.surface.put(x, y, blender.pixel(under, shares));
                return;
            }
            if alpha == 0 || !clip.contains(x, y) {
                return;
            }
            let value = if !run.font.antialias || alpha == 255 {
                if !run.font.antialias && alpha < 128 {
                    return;
                }
                color
            } else {
                let Some(under) = target.surface.get(x, y) else { return };
                let mix = |shift: u32| {
                    let (text, back) = ((color >> shift) & 0xFF, (under >> shift) & 0xFF);
                    let a = u32::from(if tabled { text_alpha(alpha, text > back) } else { alpha });
                    ((text * a + back * (255 - a) + 127) / 255) << shift
                };
                mix(16) | mix(8) | mix(0)
            };
            target.surface.put(x, y, value);
        };
        // The glyphs, from the surface's corner: their pixels, or what
        // their outlines cover.
        match &run.pixels {
            Some(pixels) => pixels.iter().for_each(|&(x, y, alpha)| blend(x + ox, y + oy, alpha, true, None)),
            None => each_coverage(&run.contours, |x, y, alpha| blend(x + ox, y + oy, alpha, false, None)),
        }
        run.subpixels.iter().for_each(|&(x, y, shares)| blend(x + ox, y + oy, 0, true, Some(shares)));
        // Underline and strikeout, along an upright run.
        if let Some((l, _, r, _, _)) = run.cell {
            for rows in &lines {
                for y in rows.clone() {
                    for x in l..r {
                        blend(x + ox, y + oy, 255, false, None);
                    }
                }
            }
        }
    });
    if let Some(end) = run.end {
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.pos = end;
        }
    }
    1
}

/// Each pixel the outlines (device units, y down) cover, with how much
/// of it (0 to 255).
pub fn each_coverage(contours: &[Vec<(f32, f32, bool)>], mut pixel: impl FnMut(i32, i32, u8)) {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for &(x, y, _) in contours.iter().flatten() {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    // (Nor what is nowhere near a surface.)
    let near = [x0, y0, x1, y1].iter().all(|v| v.abs() <= 16_777_216.0);
    if !(near && x0 <= x1 && y0 <= y1 && x1 - x0 < 8192.0 && y1 - y0 < 4096.0) {
        return;
    }
    let (left, top) = (x0.floor() as i32, y0.floor() as i32);
    let (w, h) = ((x1.ceil() as i32 - left + 1) as usize, (y1.ceil() as i32 - top + 1) as usize);
    let shifted: Vec<Vec<(f32, f32, bool)>> = contours.iter().map(|c| c.iter().map(|&(x, y, on)| (x - left as f32, y - top as f32, on)).collect()).collect();
    let coverage = crate::win32::fonts::coverage(&shifted, w, h);
    for row in 0..h {
        for col in 0..w {
            pixel(left + col as i32, top + row as i32, coverage[row * w + col]);
        }
    }
}

/// A grid-fitted outline's contours in pixels (y up, from the glyph's
/// origin).
pub fn fitted_contours(outline: &crate::win32::tthint::Outline) -> Vec<Vec<(f32, f32, bool)>> {
    outline.contours().into_iter().map(|contour| contour.into_iter().map(|(x, y, on)| (x as f32 / 64.0, y as f32 / 64.0, on)).collect()).collect()
}

/// A glyph's outline in font units (y up). The missing glyph (0), drawn
/// for a character no font has, is a box where the font leaves it empty
/// (Selawik's, Segoe UI's stand-in, is): Windows draws Segoe UI's as a
/// box, never as nothing or '?' (#708).
pub fn outline_or_box(font: &Font, glyph: u16) -> Vec<Vec<(f32, f32, bool)>> {
    let contours = font.data.outline(glyph);
    if glyph != 0 || !contours.is_empty() {
        return contours;
    }
    let upem = font.upem();
    let advance = match f32::from(font.data.horizontal(0).0) {
        a if a > 0.0 => a,
        _ => upem / 2.0,
    };
    let (left, right, bottom, top) = (advance * 0.12, advance * 0.88, 0.0, upem * 0.7);
    // A line of at least a pixel.
    let stroke = (upem / 16.0).max(upem / font.ppem.max(1.0));
    let (l, r, b, t) = (left + stroke, right - stroke, bottom + stroke, top - stroke);
    // Outside clockwise, the hole the other way.
    vec![
        vec![(left, bottom, true), (left, top, true), (right, top, true), (right, bottom, true)],
        vec![(l, b, true), (r, b, true), (r, t, true), (l, t, true)],
    ]
}

/// A glyph's outline on the device, upright and unscaled by any
/// transform: its origin on the baseline at (x, baseline), emboldened as
/// the font asks.
pub fn glyph_at(font: &Font, glyph: u16, x: f32, baseline: f32) -> Vec<Vec<(f32, f32, bool)>> {
    let m = font.matrix(true);
    let contours: Vec<Vec<(f32, f32, bool)>> = match font.fitted(glyph) {
        Some(outline) => fitted_contours(&outline).into_iter().map(|contour| contour.into_iter().map(|(u, v, on)| (x + u, baseline - v, on)).collect()).collect(),
        None => outline_or_box(font, glyph)
            .into_iter()
            .map(|contour| {
                contour
                    .into_iter()
                    .map(|(u, v, on)| {
                        let (mx, my) = apply(m, u, v);
                        (x + mx, baseline - my, on)
                    })
                    .collect()
            })
            .collect(),
    };
    if font.bold {
        embolden(contours, (1.0, 0.0))
    } else {
        contours
    }
}
