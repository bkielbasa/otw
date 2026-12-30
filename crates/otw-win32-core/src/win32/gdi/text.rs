//! Text: runs drawn and measured, and DrawText.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Draw a run of text at surface position `(x, y)` (top-left of the cell)
/// honouring the background mode. Returns the width drawn.
pub fn text_run(
    target: &mut Target<'_>,
    ctx: &DrawCtx,
    x: i32,
    y: i32,
    text: &[u8],
    dx: Option<&[i32]>,
) -> i32 {
    text_run_rising(target, ctx, x, y, text, dx, &[])
}

/// ExtTextOut's lpDx as read (`pdy`: ETO_PDY's pairs): the x of each
/// character, and how far up the pen moves after each (empty without
/// ETO_PDY).
pub fn split_pdy(read: Option<Vec<i32>>, pdy: bool) -> (Option<Vec<i32>>, Vec<i32>) {
    match read {
        Some(pairs) if pdy => (Some(pairs.iter().step_by(2).copied().collect()), pairs.iter().skip(1).step_by(2).copied().collect()),
        other => (other, Vec::new()),
    }
}

/// `text_run`, the pen moved up by `rises[i]` after character i
/// (ExtTextOut's ETO_PDY; y up).
#[allow(clippy::too_many_arguments)]
pub fn text_run_rising(
    target: &mut Target<'_>,
    ctx: &DrawCtx,
    x: i32,
    y: i32,
    text: &[u8],
    dx: Option<&[i32]>,
    rises: &[i32],
) -> i32 {
    text_run_cell(target, ctx, (x, y), text, dx, rises, None)
}

/// `text_run_rising` with its OPAQUE cell `cell` wide where lpDx's places
/// say (`placed_cell`), else its width.
pub fn text_run_cell(target: &mut Target<'_>, ctx: &DrawCtx, (x, y): (i32, i32), text: &[u8], dx: Option<&[i32]>, rises: &[i32], cell: Option<i32>) -> i32 {
    let face = ctx.face;
    let width = match dx {
        Some(widths) => widths.iter().take(text.len()).sum(),
        None => run_width(ctx, text),
    };
    let steps = dx.map(|steps| &steps[..steps.len().min(text.len())]);
    let cell = cell.or_else(|| dx.is_none().then(|| run_reach(ctx, text)));
    raster_background(target, ctx, face, (x, y), width, steps, text.last().map_or(0, |b| face.advance(*b)), cell);
    let extras = ctx.raster.extra_steps(ctx.attrs.char_extra, text.len());
    let mut pen_x = x;
    let mut lift = 0;
    for (index, byte) in text.iter().enumerate() {
        gfx::draw_text(target, face, pen_x, y - lift, &[*byte], ctx.text_color(), false);
        lift += rises.get(index).copied().unwrap_or(0);
        pen_x += match dx {
            Some(widths) => widths.get(index).copied().unwrap_or(face.advance(*byte)),
            // (The advance alone where the extra leaves it nothing or
            // less, as `run_steps`: MS Sans Serif's "Hello" with -2 puts
            // its 'o' 14 right, round 1512b.)
            None => {
                let advance = face.advance(*byte);
                if advance + extras[index] > 0 { advance + extras[index] } else { advance }
            }
        };
    }
    raster_lines(target, ctx, face, (x, y), width);
    width
}

/// The OPAQUE background of a raster run in `face` drawn from device
/// `(x, y)` (its cell's top left), `width` its steps' sum: ExtTextOutA's
/// and ExtTextOutW's alike (`text_run_cell`, `mixed::draw_placed`, #1503).
/// None but with OPAQUE and a width (an empty run has none; ETO_OPAQUE's
/// rectangle is filled too). To its cell (`cell`: where lpDx's places
/// size it, else `width`) and tmOverhang (hfont1255.c round ita1476,
/// #1476: past the right end of the extent TA_RIGHT puts at the anchor);
/// with lpDx (`steps`, on the device; `last`: the last glyph's own
/// advance) `dx_reach`'s (round ovh1486, #1486, #1495). One wider on a
/// mirrored or flipping DC, as Windows: #828, #1360.
#[allow(clippy::too_many_arguments)]
pub fn raster_background(target: &mut Target<'_>, ctx: &DrawCtx, face: &FontFace, (x, y): (i32, i32), width: i32, steps: Option<&[i32]>, last: i32, cell: Option<i32>) {
    if ctx.attrs.bk_mode != 2 || width <= 0 {
        return;
    }
    let raster = ctx.raster.font.raster();
    let (overhang, shear) = if raster { (face.overhang(), face.shear_overhang()) } else { (0, 0) };
    let cell = cell.unwrap_or(width);
    let reach = match steps {
        Some(steps) => dx_reach(steps, last, cell, (overhang, shear)),
        None => cell + overhang,
    };
    target.fill_rect(Rect::new(x, y, x + reach + mirror::opaque_extra(&ctx.attrs), y + face.height), &Fill::Solid(ctx.bk_color()), gfx::R2_COPYPEN, (0, 0), ctx.mono);
}

/// A raster run's underline and strikeout, `width` long from device
/// `(x, y)`, the DC's font's, in `face`: an italic face's strikeout
/// sheared as its strike's row (#1476). ExtTextOutA's and ExtTextOutW's
/// alike (#1503).
pub fn raster_lines(target: &mut Target<'_>, ctx: &DrawCtx, face: &FontFace, (x, y): (i32, i32), width: i32) {
    let lines = [(ctx.font.underline, face.underline_rows()), (ctx.font.strike, face.strikeout_rows(ctx.font.stretch().map_or(0, |s| s.strike.internal)))];
    for row in lines.into_iter().filter(|line| line.0).flat_map(|line| line.1) {
        let slant = face.line_slant(row);
        for px in x + slant..x + slant + width {
            target.plot(px, y + row, ctx.text_color(), gfx::R2_COPYPEN);
        }
    }
}

/// A raster run's width on the device without lpDx, as TA_RIGHT and
/// TA_CENTER place it: `run_sixteenths` to the nearest pixel, halves up.
pub fn run_width(ctx: &DrawCtx, text: &[u8]) -> i32 {
    (run_sixteenths(ctx, text) + 8).div_euclid(16) as i32
}

/// A raster run's length on the device without lpDx in sixteenths of a
/// pixel: its advances and SetTextCharacterExtra's extra after each
/// character (`DeviceFont::extra_sixteenths`). Measured (cell1360.c
/// rounds 1502 and 1512, #1512): where a logical unit is not a whole
/// number of sixteenths, TA_RIGHT places the run by its nearest pixel
/// (halves up, `run_width`), the OPAQUE cell reaches the pixel it ends in
/// (`run_reach`), TA_UPDATECP moves the position by it exactly
/// (`cp::Along::Sixteenths`): MS Sans Serif's "Hello" (24 pixels) with an
/// extra of 3 on MM_LOMETRIC is 29.625 pixels: placed by 30, its cell 30,
/// the position 77 (429); "Hi" 12.25: 12, 13, 32 (412). GetTextExtentPoint32
/// scales it back as a whole (`extent_of`).
pub fn run_sixteenths(ctx: &DrawCtx, text: &[u8]) -> i64 {
    run_steps(ctx, text).iter().map(|&(step, _)| i64::from(step)).sum()
}

/// Each character's step along a raster run without lpDx and its own
/// advance, in sixteenths of a device pixel: the advance and the extra,
/// or the advance alone where they come to nothing or less
/// (`extent_steps`; cell1360.c round 1512: MS Sans Serif's "Hi" (8 2)
/// with an extra of -2 at a world scale of 1.5 by 1 moves TA_UPDATECP's
/// position 7 pixels, 4 units, not 4 pixels).
fn run_steps(ctx: &DrawCtx, text: &[u8]) -> Vec<(i32, i32)> {
    let advances: Vec<i32> = text.iter().map(|&b| 16 * ctx.face.advance(b)).collect();
    let extras = vec![ctx.raster.extra_sixteenths(ctx.attrs.char_extra) as i32; text.len()];
    extent_steps(&advances, &extras, false).into_iter().zip(advances).collect()
}

/// How far right of its start a raster run without lpDx fills its
/// OPAQUE cell: to the pixel its exact length (`run_sixteenths`) or a
/// character's own advance from its place, whichever is further, ends in
/// (round 1512: "Hello" (32 pixels) at a world scale of 1.25 with an
/// extra of -2, 19.5 pixels, fills 22, its 'o' of 8 placed at 14).
pub fn run_reach(ctx: &DrawCtx, text: &[u8]) -> i32 {
    let (mut place, mut reach) = (0i64, 0i64);
    for (step, advance) in run_steps(ctx, text) {
        reach = reach.max(place + i64::from(advance));
        place += i64::from(step);
        reach = reach.max(place);
    }
    (reach + 15).div_euclid(16) as i32
}

/// GetTextExtentPoint32's step of each character with
/// SetTextCharacterExtra's extra (`extras`, on the device, as drawn), from
/// its advance there (`advances`, in any unit the extras are in): the
/// advance and the extra where that is more than nothing, else the
/// advance alone; the extra taken off where the transform flips x
/// (`against`, `extra_against`). Measured (cell1360.c round 1502, #1502):
/// MS Sans Serif's "Hello" (8 6 2 2 6) with an extra of 3 under a world
/// transform of (-1, 1) is 15 (5 3 2 2 3), with 5 9 (3 1 2 2 1), with
/// -2 34; unflipped with -2 18 (6 4 2 2 4); DejaVu Sans' the same where a
/// device pixel is two units, its sums halved (12 9 3 3 10 with 3: 6 3 3
/// 3 4, 19, 10). ExtTextOut draws the extra whole, along the run.
pub fn extent_steps(advances: &[i32], extras: &[i32], against: bool) -> Vec<i32> {
    advances
        .iter()
        .zip(extras.iter().chain(core::iter::repeat(&0)))
        .map(|(&advance, &extra)| {
            let step = advance + if against { -extra } else { extra };
            if step > 0 { step } else { advance }
        })
        .collect()
}

/// Whether GetTextExtentPoint32 takes SetTextCharacterExtra's extra off
/// each character (`extent_steps`): the mapping or world transform flips
/// x (a mapping of -1 by 1 in either graphics mode, a world transform of
/// (-1, 1) or (-1, -1)), not a mirrored DC nor a flip of y alone
/// (cell1360.c round 1502, #1502).
pub fn extra_against(attrs: &DcAttrs) -> bool {
    let [xx, ..] = crate::win32::gdipath::linear(attrs);
    (if attrs.mirrored() { -xx } else { xx }) < 0.0
}

/// How far right of its start a raster run drawn with lpDx (`steps`, in
/// pixels) fills its OPAQUE background: its cell (`cell`, the steps'
/// sum where lpDx alone places it) or the last glyph (`last`: its
/// advance) from its place to the shear's reach (`shear`) where that is
/// further; then the emboldening's column (`overhang` less `shear`).
/// Measured: hfont1255.c round ovh1486, #1486: MS Sans Serif 13 italic's
/// "Hello" with lpDx its widths 2 more, 34, is 38 (the 'o' placed at 26,
/// 6 wide, sheared 6), 2 less, 14, is 22, the last 20 more, 44, is 44;
/// bold's 40, 22 and 50; an upright regular face's 2 less, 14, is 16 (the
/// 'o' at 10, 6 wide: #1495). lpDx at least as wide as each glyph keeps
/// the cell.
pub fn dx_reach(steps: &[i32], last: i32, cell: i32, (overhang, shear): (i32, i32)) -> i32 {
    let placed = steps.iter().rev().skip(1).sum::<i32>() + last + shear;
    let reach = if steps.is_empty() { cell } else { cell.max(placed) };
    reach + overhang - shear
}

/// The device box (from the DC's origin) an OPAQUE background fills
/// behind an upright run, as Windows does (cell1360.c, #1360): its cell,
/// widened to the logically first and last glyphs' black boxes where they
/// overhang it (an italic 'f', `mirror::overhangs`, #1407), a column
/// more at each end in CLEARTYPE_QUALITY, and one more at the right where
/// the DC flips x or y (`mirror::opaque_extra`).
/// None where the run has no width (an empty string has none).
pub fn background(run: &crate::win32::ttfont::Run, attrs: &DcAttrs) -> Option<(i32, i32, i32, i32)> {
    let (mut l, t, mut r, b, _) = run.cell?;
    if let Some((bl, br)) = run.black {
        (l, r) = (l.min(bl), r.max(br));
    }
    if l >= r {
        return None;
    }
    let wider = i32::from(run.font.cleartype);
    Some((l - wider, t, r + wider + mirror::opaque_extra(attrs), b))
}

/// Where ExtTextOut's lpDx puts a run's glyphs on a DC where a logical
/// unit is `scale` device pixels along it (`dx_places`), in device
/// pixels from the reference point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DxPlaces {
    /// The run's start: its cell's left and its first glyph's place.
    pub start: i32,
    /// Each glyph's place.
    pub glyphs: Vec<i32>,
    /// How far right of each glyph's place its black box's right edge
    /// counts in the cell (its place from the start, rounded up, less
    /// where it is drawn).
    pub lifts: Vec<i32>,
    /// The run's end: its length from the start, rounded up.
    pub end: i32,
}

/// lpDx's places (TA_LEFT, or TA_RIGHT where `right`) where a logical
/// unit is `scale` device pixels along the run, as Windows places them
/// (cell1360.c round 1391, #1391): each glyph's place along the run is
/// the running logical sum of the lpDx before it, scaled, in sixteenths
/// of a pixel (nearest), so the error does not build up (MM_LOMETRIC's
/// 10s at 3.78 pixels: 0, 4, 8, 11, 15, not 4 each); the run as long as
/// the whole sum so taken. TA_RIGHT starts that length before the point:
/// where the DC flips (`from_fraction`: MM_LOMETRIC, MM_LOENGLISH,
/// MM_TWIPS, a mapping of 2 by -3) at that fraction of a pixel, the start
/// and each glyph rounded to the pixel there, halves up; elsewhere (3 by
/// 2, 2 by 3, a world scale of 1.25) the start is the point less the
/// length rounded, halves up, and each glyph that start plus its own
/// place rounded. The cell runs from the start to the length rounded up,
/// widened to the glyphs' right edges each taken at its place from the
/// start rounded up: a pixel right of the ink where a glyph's place was
/// rounded down (MS Sans Serif's "Hello" with lpDx of 10 on MM_LOMETRIC:
/// the 'o' drawn at 15 for 15.12, its 6 wide box to 22, not 21).
pub fn dx_places(dx: &[i32], scale: f64, right: bool, from_fraction: bool) -> DxPlaces {
    let fix = |logical: i64| (logical as f64 * scale * 16.0 + 0.5).floor() as i64;
    let px = |f: i64| (f + 8).div_euclid(16) as i32;
    let up = |f: i64| (f + 15).div_euclid(16) as i32;
    let mut sum = 0i64;
    let rels: Vec<i64> = dx
        .iter()
        .map(|&d| {
            let rel = fix(sum);
            sum += i64::from(d);
            rel
        })
        .collect();
    let total = fix(sum);
    let x0 = if right { -total } else { 0 };
    let start = if from_fraction { px(x0) } else { -px(-x0) };
    let glyphs: Vec<i32> = rels.iter().map(|&r| if from_fraction { px(x0 + r) } else { start + px(r) }).collect();
    let lifts = rels.iter().zip(&glyphs).map(|(&r, &g)| start + up(r) - g).collect();
    DxPlaces { start, glyphs, lifts, end: start + up(total) }
}

/// `dx_places` for a raster font's run on the DC (`across`: device
/// pixels a logical unit along it), TA_LEFT or TA_RIGHT where a unit is
/// not a whole pixel; none with ETO_PDY (`pdy`), TA_CENTER, TA_UPDATECP
/// or on a mirrored DC (not measured), whose lpDx stays
/// `DeviceFont::device_advances`'.
pub fn raster_places(attrs: &DcAttrs, across: f64, align: u32, dx: &[i32], pdy: bool) -> Option<DxPlaces> {
    let [xx, _, _, yy] = crate::win32::gdipath::linear(attrs);
    let placeable = !pdy && align & 6 != 6 && align & 1 == 0 && !attrs.mirrored() && across.fract() != 0.0;
    placeable.then(|| dx_places(dx, across, align & 6 == 2, xx < 0.0 || yy < 0.0))
}

/// Each character's step from lpDx's places (`dx_places`): to the next
/// one's place, the last's to the run's end.
pub fn placed_steps(places: &DxPlaces) -> Vec<i32> {
    let at = &places.glyphs;
    (0..at.len()).map(|i| at.get(i + 1).copied().unwrap_or(places.end.max(at[i])) - at[i]).collect()
}

/// The width of a run's cell from its start where lpDx placed it: to its
/// end, or to a piece's right edge (`pieces`: its first character and
/// its advance) at its place rounded up if that is further (`dx_places`).
pub fn placed_cell(places: &DxPlaces, pieces: &[(usize, i32)]) -> i32 {
    let edge = |&(unit, advance): &(usize, i32)| places.glyphs.get(unit).map_or(i32::MIN, |at| at + advance + places.lifts[unit]);
    pieces.iter().map(edge).fold(places.end, i32::max) - places.start
}

/// Text extent of `text` in the DC's font: as TrueType when the font
/// names a TrueType family (`ttfont::names_truetype`), else in its bitmap
/// face; the height TEXTMETRIC's (the line's: DrawText's, TabbedTextOut's).
pub fn text_extent(ctx: &ApiContext, hdc: u32, text: &[u8]) -> (i32, i32) {
    extent_of(ctx, hdc, text, false)
}

/// GetTextExtentPoint32's: `text_extent` with a bitmap face's height the
/// cell scaled back as an extent (`DeviceFont::extent_height`: 20 where
/// TEXTMETRIC's is 19, ext1454.c round 1441, #1472).
pub fn text_extent_point(ctx: &ApiContext, hdc: u32, text: &[u8]) -> (i32, i32) {
    extent_of(ctx, hdc, text, true)
}

fn extent_of(ctx: &ApiContext, hdc: u32, text: &[u8], extent_height: bool) -> (i32, i32) {
    if crate::win32::ttfont::is_truetype(ctx, hdc) {
        if let Some((advances, height)) = crate::win32::ttfont::linked_advances(ctx, hdc, &crate::win32::unicode::ansi_to_wide(text)) {
            return (advances.iter().sum(), height);
        }
    }
    let shared = ctx.shared.borrow();
    let attrs = shared
        .gdi
        .dcs
        .get(&hdc)
        .map(|dc| dc.attrs.clone())
        .unwrap_or_default();
    // (On a scaled DC the device face's width scaled back as a whole:
    // MS Sans Serif's 74 of "Hello, World" 37 where two device pixels
    // are a logical unit, 25 at three; hfont1255.c, #1255.)
    let font = shared.gdi.dc_raster(&attrs);
    let height = if extent_height { font.extent_height() } else { font.cell().0 };
    // (Where SetTextCharacterExtra's extra is taken off or leaves a
    // character nothing, each character's step on the device,
    // `extent_steps`, the line scaled back as a whole: #1502. On a scaled
    // DC the extra goes to the device in sixteenths of a pixel each,
    // `DeviceFont::extra_sixteenths`: on MM_LOMETRIC MS Sans Serif's
    // "Hello World" (55 pixels) with an extra of 1 is 59.125 pixels, 156,
    // not 146 and 11, #1512.)
    let advances: Vec<i32> = text.iter().map(|&b| 16 * font.face.advance(b)).collect();
    let extras = vec![font.extra_sixteenths(attrs.char_extra) as i32; text.len()];
    let against = extra_against(&attrs);
    if !against && font.across == 1.0 && advances.iter().zip(&extras).all(|(a, e)| *e == 0 || a + e > 0) {
        return (font.text_width(text) + attrs.char_extra * text.len() as i32, height);
    }
    (font.logical_x_sixteenths(extent_steps(&advances, &extras, against).iter().map(|&s| i64::from(s)).sum()), height)
}

/// tmOverhang of the DC's font: its raster font's (`DeviceFont::overhang`),
/// 0 for a TrueType font. GetTextExtentPoint (not ...32) and DT_CALCRECT
/// count it once in a line's width (hfont1255.c round ita1476, #1476).
pub fn dc_overhang(ctx: &ApiContext, hdc: u32) -> i32 {
    raster_of_dc(ctx, hdc).map_or(0, |font| font.overhang())
}

/// The part of `dc_overhang` an italic raster font's shear makes, which
/// GetCharABCWidths adds to each B and takes off each C (MS Sans Serif
/// 13's 'H', 0 8 0 upright, is 0 14 -6 italic and 0 15 -6 bold italic:
/// round ita1476, #1476).
pub fn dc_shear(ctx: &ApiContext, hdc: u32) -> i32 {
    raster_of_dc(ctx, hdc).map_or(0, |font| if font.font.raster() { font.logical_x(font.face.shear_overhang()) } else { 0 })
}

/// The DC's font as a raster font on the device; None for TrueType.
fn raster_of_dc(ctx: &ApiContext, hdc: u32) -> Option<DeviceFont> {
    if crate::win32::ttfont::is_truetype(ctx, hdc) {
        return None;
    }
    let shared = ctx.shared.borrow();
    let attrs = shared.gdi.dcs.get(&hdc).map(|dc| dc.attrs.clone()).unwrap_or_default();
    Some(shared.gdi.dc_raster(&attrs))
}

/// A line of text drawn at a logical point (the top left of its cell) in
/// the DC's font, by USER's text functions: as TrueType (an ExtTextOut,
/// clipped to `clip` when given) or in the bitmap face.
pub fn text_line(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, units: &[u16], clip: Option<Rect>) {
    text_line_dir(ctx, memory, hdc, x, y, units, clip, false);
}

/// `text_line` in a paragraph right to left when `rtl` (DrawText's
/// DT_RTLREADING: its lines drawn as ExtTextOut with ETO_RTLREADING).
#[allow(clippy::too_many_arguments)]
pub fn text_line_dir(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, units: &[u16], clip: Option<Rect>, rtl: bool) {
    // (A mirrored DC's line is a right-to-left paragraph, and
    // DT_RTLREADING turns it back: `rtlrun`, #843.)
    let mirrored = ctx.shared.borrow().gdi.dcs.get(&hdc).is_some_and(|dc| dc.attrs.mirrored());
    let reordered = rtlrun::line(mirrored, rtl, units);
    let rtl = rtlrun::reading(mirrored, rtl, units);
    let units = reordered.as_deref().unwrap_or(units);
    if let Some((_, mut attrs)) = crate::win32::ttfont::truetype_dc(ctx, hdc) {
        // From the cell's top left, the current position left alone.
        attrs.text_align = 0;
        let mut options = if clip.is_some() { crate::win32::ttfont::ETO_CLIPPED } else { 0 };
        if rtl {
            options |= crate::win32::lpk::ETO_RTLREADING;
        }
        crate::win32::ttfont::text_out(ctx, memory, hdc, &attrs, x, y, options, clip, units, None);
        return;
    }
    if crate::win32::ttfont::bitmap_goes_wide(units, rtl) {
        // The bitmap face, and TrueType for what it lacks.
        mixed::line_dir(ctx, memory, hdc, x, y, units, clip, rtl);
        return;
    }
    let bytes = crate::win32::unicode::wide_to_ansi(units);
    let reach = |dctx: &DrawCtx| {
        let along = dctx.raster_run_along(bytes.iter().map(|&b| dctx.face.advance(b)), None, 1.0);
        dctx.raster_text_reach(dctx.face, (x, y), along, 0, crate::win32::ttfont::ETO_CLIPPED, clip)
    };
    with_dc_in(ctx, memory, hdc, reach, |target, dctx| {
        let device_clip = clip.map(|r| target.clip.intersect_rect(&dctx.rect(r.left, r.top, r.right, r.bottom)));
        let clip = device_clip.unwrap_or_else(|| target.clip.clone());
        let mut sub = Target { surface: target.surface, clip: &clip };
        // (On a mirrored DC the run ends at the mirrored point, as
        // ExtTextOut's, #811: from it, it ran off the DC's right edge.)
        let width = run_width(dctx, &bytes);
        let (sx, sy) = dctx.text_left(x, y, 0, width);
        text_run(&mut sub, dctx, sx, sy, &bytes, None);
    });
}

/// How DrawText measures its lines: the DC's TrueType font, or its
/// bitmap face.
enum LineFont {
    /// The face on the device, and the DC (for text past it, `mixed`).
    Bitmap(DeviceFont, u32),
    TrueType(crate::win32::ttfont::Font, DcAttrs),
}

/// SCRIPT_CONTROL's fMergeNeutralItems, which DrawText and an edit
/// control shape their lines with: the punctuation, spaces and digits of
/// a left-to-right line are in its letters' item, and the font's
/// kerning reaches them (#964; Windows Server 2025 and 2022, run
/// 50497184524, scripts/windows-oracle/text964.c: DT_CALCRECT's width
/// and an edit's places are ScriptStringAnalyse's with it for each of 33
/// texts, "Ty." 19 where it is 21 without).
pub const MERGE_NEUTRAL_ITEMS: u32 = 1 << 24;

impl LineFont {
    pub(super) fn of(ctx: &ApiContext, hdc: u32) -> LineFont {
        if let Some((font, attrs)) = crate::win32::ttfont::truetype_dc(ctx, hdc) {
            return LineFont::TrueType(font, attrs);
        }
        let shared = ctx.shared.borrow();
        let attrs = shared.gdi.dcs.get(&hdc).map(|dc| dc.attrs.clone()).unwrap_or_default();
        LineFont::Bitmap(shared.gdi.dc_raster(&attrs), hdc)
    }

    /// Each code unit's advance.
    pub(super) fn advances(&self, ctx: &ApiContext, units: &[u16]) -> Vec<i32> {
        match self {
            LineFont::Bitmap(_, hdc) if crate::win32::ttfont::beyond_bitmap(units) => {
                mixed::advances_on_dc(ctx, *hdc, units).map(|(advances, _)| advances).unwrap_or_else(|| vec![0; units.len()])
            }
            LineFont::Bitmap(font, _) => crate::win32::unicode::wide_to_ansi(units).iter().map(|&b| font.advance(b)).collect(),
            LineFont::TrueType(font, attrs) => {
                let linked = crate::win32::ttfont::link_on_dc(ctx, attrs, font, units);
                crate::win32::ttfont::unit_advances(&linked, attrs, units)
            }
        }
    }

    pub(super) fn width(&self, ctx: &ApiContext, units: &[u16]) -> i32 {
        match self {
            LineFont::Bitmap(font, _) if !crate::win32::ttfont::beyond_bitmap(units) => font.text_width(&crate::win32::unicode::wide_to_ansi(units)),
            _ => match self.line(ctx, units, None, false) {
                Some(line) => line.width(),
                None => self.advances(ctx, units).iter().sum(),
            },
        }
    }

    /// A line as DrawText draws and measures it in a TrueType font: every
    /// line shaped as Uniscribe's ScriptStringAnalyse(SSA_GLYPHS |
    /// SSA_FALLBACK) shapes it with SCRIPT_CONTROL's fMergeNeutralItems
    /// (`MERGE_NEUTRAL_ITEMS`), plain Latin text too, with the font's
    /// kerning and ligatures; the prefixed character (`prefix`, its
    /// place in `units`) with a hidden '&' before it as SSA_HOTKEY has
    /// one (`prefixed`). None on a bitmap face, with
    /// SetTextCharacterExtra's spacing, or when no shaper is registered:
    /// then a character after another, as TextOut.
    ///
    /// Measured on Windows (#853, run 50334625634, scripts/windows-oracle/
    /// uspprobe.c's `kern` lines): in DejaVu Sans DrawTextW of "File",
    /// with DT_NOPREFIX or without, is not TextOutW's pixels (ink
    /// 11..48 against 11..50) but ScriptStringOut's, and DT_CALCRECT
    /// gives 39 where GetTextExtentPoint32W gives 41 (F kerned to i);
    /// "AV" 30 for 32, "To" 25 for 29; "office" is drawn with the ffi
    /// ligature, and in Carlito is 73 wide for 74. In Tahoma, which
    /// kerns none of these, and in the System font, DrawTextW's pixels
    /// are TextOutW's.
    pub(super) fn line(&self, ctx: &ApiContext, units: &[u16], prefix: Option<usize>, rtl: bool) -> Option<crate::win32::lpk::Line> {
        let LineFont::TrueType(font, attrs) = self else { return None };
        if units.is_empty() || attrs.char_extra != 0 {
            return None;
        }
        // (A mirrored DC's plain text is a right-to-left paragraph, and
        // DT_RTLREADING turns it back: #843, `rtlrun::paragraph`.)
        let rtl = rtlrun::paragraph(attrs.mirrored(), rtl, units);
        let (text, hidden) = prefixed(units, prefix);
        let linked = crate::win32::ttfont::link_on_dc(ctx, attrs, font, &text);
        let how = crate::win32::lpk::Shaping { rtl, force: true, hidden: hidden.as_deref(), control: MERGE_NEUTRAL_ITEMS, ..Default::default() };
        crate::win32::lpk::shape_with(&linked, &text, &how)
    }

    /// A line as DrawText draws it (`text_line_dir`) when it is shaped
    /// (`lpk`): its glyphs from the left, the cluster (first code unit)
    /// each is of and its advance. None when it is drawn a character
    /// after another in logical order.
    pub(super) fn shaped(&self, ctx: &ApiContext, units: &[u16], rtl: bool) -> Option<(Vec<usize>, Vec<i32>)> {
        let options = if rtl { crate::win32::lpk::ETO_RTLREADING } else { 0 };
        match self {
            LineFont::Bitmap(_, hdc) if crate::win32::ttfont::bitmap_goes_wide(units, rtl) => {
                let (mixed, _) = mixed::layout_on_dc_dir(ctx, *hdc, units, Some(rtl))?;
                mixed.shaped.is_some().then_some((mixed.starts, mixed.advances))
            }
            LineFont::Bitmap(..) => None,
            LineFont::TrueType(font, attrs) => {
                let mut attrs = attrs.clone();
                attrs.text_align = 0;
                let linked = crate::win32::ttfont::link_on_dc(ctx, &attrs, font, units);
                let line = crate::win32::ttfont::shaped_line(&linked, &attrs, units, options, None)?;
                Some((line.owners, line.advances))
            }
        }
    }

    /// tmOverhang: a raster font's (`DeviceFont::overhang`), 0 for a
    /// TrueType font.
    pub(super) fn overhang(&self) -> i32 {
        match self {
            LineFont::Bitmap(font, _) => font.overhang(),
            LineFont::TrueType(..) => 0,
        }
    }

    /// tmAveCharWidth: where DrawText's tabs stop (`tab_pieces`).
    pub(super) fn ave_char_width(&self) -> i32 {
        match self {
            LineFont::Bitmap(font, _) => {
                let bytes = super::font::textmetric_bytes_on(font);
                i32::from_le_bytes([bytes[20], bytes[21], bytes[22], bytes[23]])
            }
            LineFont::TrueType(font, _) => font.text_metrics().average_width,
        }
    }

    /// The line height and the ascent.
    pub(super) fn cell(&self) -> (i32, i32) {
        match self {
            LineFont::Bitmap(font, _) => font.cell(),
            LineFont::TrueType(font, _) => {
                let tm = font.text_metrics();
                (tm.height, tm.ascent)
            }
        }
    }
}

/// A DrawText line with its prefix put back: a '&' before the prefixed
/// character (`prefix`, its place in `units`), and which code units are
/// that hidden prefix (none without one).
pub fn prefixed(units: &[u16], prefix: Option<usize>) -> (Vec<u16>, Option<Vec<bool>>) {
    match prefix.filter(|&p| p < units.len()) {
        Some(p) => {
            let mut text = units.to_vec();
            text.insert(p, u16::from(b'&'));
            let mut hidden = vec![false; text.len()];
            hidden[p] = true;
            (text, Some(hidden))
        }
        None => (units.to_vec(), None),
    }
}

/// Where DrawText's prefix underline goes in a shaped line whose
/// hidden prefix is code unit `prefix` (`prefixed`): its left, from the
/// line's, and width. From the prefix's leading edge to the prefixed
/// character's trailing one, as Uniscribe's SSA_HOTKEY underlines
/// (Windows, #853 and #850, run 50334625634: ScriptStringOut with
/// SSA_HOTKEY draws DrawTextW's very pixels for every string tried),
/// and for a right-to-left letter a pixel to the right
/// (`lpk::underline_span`).
pub fn prefix_underline(line: &crate::win32::lpk::Line, text: &[u16], prefix: usize) -> Option<(i32, i32)> {
    let (a, b) = (line.edges.get(prefix)?.0, line.edges.get(prefix + 1)?.1);
    let code = crate::win32::fontlink::code_points(&text[prefix + 1..]).first().map_or(0, |p| p.1);
    Some(crate::win32::lpk::underline_span((a.min(b), (a - b).abs()), code))
}

/// Win32 `DrawTextA`, shared with USER32. Returns the text height.
pub fn draw_text_api(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hdc: u32,
    text: &[u8],
    rect_va: u32,
    format: u32,
) -> i32 {
    draw_text_wide(ctx, memory, hdc, &crate::win32::unicode::ansi_to_wide(text), rect_va, format)
}

/// Win32 `DrawTextW`: the lines measured and drawn in the DC's font (as
/// TrueType when it names a TrueType family, else in its bitmap face).
/// Returns the text height.
pub fn draw_text_wide(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hdc: u32,
    text: &[u16],
    rect_va: u32,
    format: u32,
) -> i32 {
    draw_text_modify(ctx, memory, hdc, text, u64::from(rect_va), format).0
}

/// What DT_MODIFYSTRING writes over a DrawText's text, in order: each
/// cut line's code units from its `place` on, then a NUL.
pub type Modified = Vec<(usize, Vec<u16>)>;

/// `draw_text_wide`, and with DT_MODIFYSTRING and an ellipsis the lines it
/// cut, which Windows writes over the caller's string at their places
/// (dtell1496.c: "First line here\nSecond line here" cut to 31 in Tahoma
/// is "First line here\nSec...": DT_END_ELLIPSIS cuts the last line
/// alone; DT_WORD_ELLIPSIS each, so the string is "F...", its NUL after
/// the first line's dots, #1496). `rect_va` whole: a 64-bit program's
/// RECT may be above 4 GiB (#2063).
pub fn draw_text_modify(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hdc: u32,
    text: &[u16],
    rect_va: u64,
    format: u32,
) -> (i32, Modified) {
    const DT_TABSTOP: u32 = 0x80;
    let tab_count = if format & DT_TABSTOP != 0 { match (format >> 8) & 0xFF { 0 => 8, n => n as i32 } } else { 8 };
    let format = if format & DT_TABSTOP != 0 { format & !0xFF00 } else { format };
    let (height, modified) = draw_text_lines(ctx, memory, hdc, text, rect_va, format, tab_count);
    // (The last line's first: the first line's NUL stays where it is,
    // "First line he..." over Segoe UI's two lines cut, #1496.)
    (height, if format & super::ellipsis::DT_MODIFYSTRING != 0 { modified.into_iter().rev().collect() } else { Vec::new() })
}

fn draw_text_lines(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hdc: u32,
    text: &[u16],
    rect_va: u64,
    format: u32,
    tab_count: i32,
) -> (i32, Modified) {
    use super::ellipsis::Ellipsis;
    const DT_CENTER: u32 = 0x1;
    const DT_RIGHT: u32 = 0x2;
    const DT_VCENTER: u32 = 0x4;
    const DT_BOTTOM: u32 = 0x8;
    const DT_WORDBREAK: u32 = 0x10;
    const DT_SINGLELINE: u32 = 0x20;
    const DT_EXPANDTABS: u32 = 0x40;
    const DT_NOCLIP: u32 = 0x100;
    const DT_CALCRECT: u32 = 0x400;
    const DT_NOPREFIX: u32 = 0x800;
    // The paragraph right to left (each line as ExtTextOut with
    // ETO_RTLREADING draws it); DT_LEFT, DT_CENTER and DT_RIGHT place
    // the lines as they say whatever the reading order.
    const DT_RTLREADING: u32 = 0x20000;
    const NL: u16 = b'\n' as u16;
    const CR: u16 = b'\r' as u16;
    const SPACE: u16 = b' ' as u16;
    let Some(rect) = read_rect_at(memory, rect_va) else {
        return (0, Vec::new());
    };
    // No text over several lines is no lines: a height of 1, and an empty
    // rectangle measured (Windows, #1405; with an ellipsis dtell1496.c,
    // #1496; drawn, with DT_WORDBREAK and DT_EXTERNALLEADING ctl2261.c,
    // #2261). So too with DT_WORDBREAK and an ellipsis in a rectangle of
    // no width.
    let ellipsis = Ellipsis::of(format);
    if text.is_empty() && format & DT_SINGLELINE == 0 {
        if format & DT_CALCRECT != 0 {
            let mut empty = rect;
            (empty.right, empty.bottom) = (rect.left, rect.top);
            let _ = write_rect_at(memory, rect_va, empty);
        }
        return (1, Vec::new());
    }
    if ellipsis.is_some() && format & DT_WORDBREAK != 0 && format & DT_SINGLELINE == 0 && rect.width() <= 0 {
        return (1, Vec::new());
    }
    let font = LineFont::of(ctx, hdc);
    // A tab under DT_EXPANDTABS goes to the next multiple of 8 times
    // tmAveCharWidth from the line's start; DT_TABSTOP's count (bits 8-15,
    // 0 is 8) for the 8, and those bits are then no flags (Windows,
    // dtell1496.c `tab` lines, #1497).
    let tab_stop = (format & DT_EXPANDTABS != 0).then(|| font.ave_char_width() * tab_count);
    let measure = |units: &[u16]| tabbed_width(ctx, &font, units, tab_stop);
    // (A tab not expanded, and a line feed on a single line, are nothing
    // in a raster face: MS Sans Serif's "\tX" ends where "X" does;
    // dtell1496.c `tab` and `dt` lines, #1497.)
    let raster = matches!(font, LineFont::Bitmap(..));
    // Split into lines, honouring prefixes and word breaks; each line's
    // place in `text` (its first code unit's) for DT_MODIFYSTRING.
    let mut lines: Vec<(Vec<u16>, Option<usize>)> = Vec::new();
    let mut modified: Modified = Vec::new();
    let raw_lines: Vec<&[u16]> = if format & DT_SINGLELINE != 0 {
        vec![text]
    } else {
        text.split(|unit| *unit == NL).collect()
    };
    let max_width = rect.width().max(1);
    let raw_count = raw_lines.len();
    let mut raw_start = 0;
    for (number, raw) in raw_lines.into_iter().enumerate() {
        let start = raw_start;
        raw_start += raw.len() + 1;
        let mut raw: Vec<u16> = raw.iter().copied().filter(|unit| *unit != CR).collect();
        let last = number + 1 == raw_count;
        let word_break = format & DT_WORDBREAK != 0 && format & DT_SINGLELINE == 0;
        // The last line too wide for the rectangle is cut by the
        // ellipsis, measured as drawn (its prefix hidden; a raster font's
        // tmOverhang not counted: MS Sans Serif bold italic's "Hello
        // World" is "He..." in 29); the others are drawn whole
        // (`ellipsis`, #1496).
        let no_prefix = format & DT_NOPREFIX != 0;
        // (A start that ends inside a "&&" is measured with its '&': the
        // cut keeps the half pair only where the '&' fits. Tahoma's
        // "&File &Open && Save" in 65 is "&File &Open &...", MS Sans
        // Serif's in 57 "&File &Open ...", where a lone prefix costs
        // nothing: "&File &..." in Tahoma's 32; dtell1496.c.)
        let amp = u16::from(b'&');
        let width = |c: &[u16]| {
            let split = ellipsis != Some(Ellipsis::Path) && raw.get(c.len()) == Some(&amp);
            let lone = !no_prefix && split && c.iter().rev().take_while(|&&u| u == amp).count() % 2 == 1;
            let c = if lone { [c, &[amp]].concat() } else { c.to_vec() };
            measure(&strip_prefix(&c, no_prefix, (raster, tab_stop.is_some())).0)
        };
        if let Some(cut) = ellipsis.filter(|&e| (last || e == Ellipsis::Word) && !word_break).and_then(|e| e.cut(&raw, rect.width(), width)) {
            modified.push((start, cut.clone()));
            raw = cut;
        }
        let (clean, underline, places) = strip_prefix(&raw, format & DT_NOPREFIX != 0, (raster, tab_stop.is_some()));
        if word_break {
            let mut current: Vec<u16> = Vec::new();
            let (mut line_start, mut word_start) = (0, 0);
            for word in clean.split(|unit| *unit == SPACE) {
                let candidate = if current.is_empty() {
                    word.to_vec()
                } else {
                    [current.as_slice(), &[SPACE], word].concat()
                };
                // (A raster font's line fits with its tmOverhang: MS Sans
                // Serif 13 bold's "Hello World", 66, breaks in 66 and not
                // in 67; italic, 55, not in 61. hfont1255.c round
                // ovh1486, #1486.)
                if measure(&candidate) + font.overhang() > max_width && !current.is_empty() {
                    lines.push((std::mem::take(&mut current), None));
                    current = word.to_vec();
                    line_start = word_start;
                } else {
                    current = candidate;
                }
                word_start += word.len() + 1;
            }
            if let Some(cut) = ellipsis.filter(|_| last).and_then(|e| e.cut(&current, rect.width(), |c| measure(c))) {
                modified.push((start + places.get(line_start).copied().unwrap_or(raw.len()), cut.clone()));
                current = cut;
            }
            lines.push((current, underline));
        } else {
            lines.push((clean, underline));
        }
    }
    let (line_height, ascent) = font.cell();
    let total_height = line_height * lines.len().max(1) as i32;
    // The answer: from the rectangle's top to the text's bottom, which a
    // single line at the middle or the bottom of the rectangle has further
    // down (DrawText's documentation; ctl2261.c `draw`, #2261: 33 and 50
    // of a line 16 high in 50, DT_CALCRECT's rectangle as high).
    let y = rect.top
        + match format & (DT_SINGLELINE | DT_VCENTER | DT_BOTTOM) {
            at if at & DT_SINGLELINE == 0 => 0,
            at if at & DT_VCENTER != 0 => (rect.height() - line_height) / 2,
            at if at & DT_BOTTOM != 0 => rect.height() - line_height,
            _ => 0,
        };
    let reached = y - rect.top + total_height;
    if format & DT_CALCRECT != 0 {
        // (A raster font's line is tmOverhang wider than its extent: MS
        // Sans Serif 13's "Hello", 24, is 30 italic, bold 29 is 30,
        // hfont1255.c round ita1476, #1476.)
        let width = lines
            .iter()
            .map(|(line, _)| if line.is_empty() && format & DT_SINGLELINE == 0 { 0 } else { measure(line) + font.overhang() })
            .max()
            .unwrap_or(0);
        let mut out = rect;
        out.right = out.left + width;
        out.bottom = out.top + reached;
        let _ = write_rect_at(memory, rect_va, out);
        return (reached, modified);
    }
    // DT_CENTER and DT_RIGHT place a raster font's line by its extent
    // and tmOverhang, as DT_CALCRECT measures it (MS Sans Serif 13 bold's
    // "Hello", 29, ends 30 left of the right; centred in 201 it starts 85
    // in, as a bold label in a button 101 wide: hfont1255.c round ovh1486,
    // #1486).
    let overhang = font.overhang();
    let x_of = |width: i32| {
        let width = width + overhang;
        if format & DT_CENTER != 0 {
            rect.left + (rect.width() - width) / 2
        } else if format & DT_RIGHT != 0 {
            rect.right - width
        } else {
            rect.left
        }
    };
    // Where a prefixed character's underline goes: its left and width.
    // In a shaped line (a complex script, or DT_RTLREADING's right to
    // left runs), under its cluster's glyphs where they are drawn (#820).
    // (Plain text on a mirrored DC is not the language pack's: `rtlrun`.)
    let rtl = format & DT_RTLREADING != 0;
    let dc_mirrored = ctx.shared.borrow().gdi.dcs.get(&hdc).is_some_and(|dc| dc.attrs.mirrored());
    let underline_at = |line: &[u16], position: usize| -> Option<(i32, i32)> {
        if position >= line.len() {
            return None;
        }
        // A TrueType font's line: shaped with its hidden prefix.
        if let Some(shaped) = font.line(ctx, line, Some(position), rtl) {
            let (text, _) = prefixed(line, Some(position));
            return prefix_underline(&shaped, &text, position);
        }
        if let Some((owners, advances)) = font.shaped(ctx, line, rtlrun::reading(dc_mirrored, rtl, line)) {
            let code = crate::win32::fontlink::code_points(&line[position..]).first().map_or(0, |p| p.1);
            return crate::win32::lpk::cluster_span(&owners, &advances, position).map(|span| crate::win32::lpk::underline_span(span, code));
        }
        let advances = font.advances(ctx, line);
        Some((advances[..position].iter().sum(), advances[position]))
    };
    // On a metafile DC each line is an ExtTextOut, clipped to the
    // rectangle unless DT_NOCLIP, and a prefixed letter's underline a
    // line of a pen, as Wine's DrawTextExW writes them (#301).
    if crate::win32::emfdc::is_recording(ctx, hdc) {
        let clip = (format & DT_NOCLIP == 0).then_some([rect.left, rect.top, rect.right, rect.bottom]);
        let mut line_y = y;
        for (line, underline) in &lines {
            let x = x_of(font.width(ctx, line));
            crate::win32::emfdc::record_text_line(ctx, memory, hdc, x, line_y, clip, &crate::win32::unicode::wide_to_ansi(line));
            if let Some((left, width)) = underline.and_then(|p| underline_at(line, p)) {
                crate::win32::emfdc::record_underline(ctx, memory, hdc, x + left, x + left + width, line_y + ascent + 1);
            }
            line_y += line_height;
        }
        return (reached, modified);
    }
    let clip = (format & DT_NOCLIP == 0).then_some(rect);
    // (On a mirrored DC a line is the exact mirror image of an unmirrored
    // DC's, where TextOut alone is one to the left: as Windows, #828.)
    let mirror_shift = ctx.shared.borrow().gdi.dcs.get(&hdc).map_or(0, |dc| mirror::draw_text_shift(&dc.attrs));
    let mut line_y = y;
    for (whole, whole_underline) in &lines {
        // (A line with expanded tabs: each piece between them drawn at
        // its tab stop, placed as a whole by its width.)
        let pieces = tab_pieces(ctx, &font, whole, tab_stop);
        let whole_x = (pieces.len() > 1).then(|| x_of(measure(whole)));
        for (offset, range) in pieces {
            let line = &whole[range.clone()];
            let underline = whole_underline.filter(|p| range.contains(p) || (range.end == whole.len() && *p == range.end)).map(|p| p - range.start);
            let underline = &underline;
            // A TrueType font's line as Uniscribe shapes it (`LineFont::line`),
            // its prefix hidden in it; else as TextOut draws it.
            let shaped = font.line(ctx, line, underline.filter(|&p| p < line.len()), rtl);
            let line_width = shaped.as_ref().map_or_else(|| font.width(ctx, line), |l| l.width());
            let x = whole_x.map_or_else(|| x_of(line_width), |x| x + offset) + mirror_shift;
            match (&shaped, &font) {
                (Some(shaped), LineFont::TrueType(_, attrs)) => {
                    // From the cell's top left, the current position left alone.
                    let mut attrs = attrs.clone();
                    attrs.text_align = 0;
                    let run = crate::win32::ttfont::layout_shaped(shaped, &attrs, x, line_y);
                    let options = if clip.is_some() { crate::win32::ttfont::ETO_CLIPPED } else { 0 };
                    crate::win32::ttfont::draw_run(ctx, memory, hdc, options, clip, &run);
                }
                _ => text_line_dir(ctx, memory, hdc, x, line_y, line, clip, rtl),
            }
            let under = underline.and_then(|p| match &shaped {
                Some(shaped) if p < line.len() => prefix_underline(shaped, &prefixed(line, Some(p)).0, p),
                _ => underline_at(line, p),
            });
            if let Some((left, width)) = under {
                // (Under the letter where a mirrored DC draws it: its
                // glyphs are not reflected, the line's run starts at its
                // device left, #811.)
                let place = |dctx: &DrawCtx| {
                    let (run_left, sy) = dctx.text_left(x, line_y + ascent + 1, 0, line_width);
                    Rect::sized(run_left + left, sy, width.max(0), 1)
                };
                with_dc_in(ctx, memory, hdc, |dctx| Some(Reach::inside(place(dctx))), |target, dctx| {
                    let device_clip = match clip {
                        Some(r) => target.clip.intersect_rect(&dctx.rect(r.left, r.top, r.right, r.bottom)),
                        None => target.clip.clone(),
                    };
                    let mut sub = Target { surface: target.surface, clip: &device_clip };
                    let under = place(dctx);
                    for px in under.left..under.right {
                        sub.plot(px, under.top, dctx.text_color(), gfx::R2_COPYPEN);
                    }
                });
            }
        }
        line_y += line_height;
    }
    (reached, modified)
}

/// The pieces of a DrawText line between its tabs, each with its place
/// from the line's left: a tab goes to the next multiple of `stop`
/// (None: tabs not expanded, the line one piece).
fn tab_pieces(ctx: &ApiContext, font: &LineFont, units: &[u16], stop: Option<i32>) -> Vec<(i32, core::ops::Range<usize>)> {
    const TAB: u16 = b'\t' as u16;
    let Some(stop) = stop.filter(|&s| s > 0 && units.contains(&TAB)) else {
        return vec![(0, 0..units.len())];
    };
    let (mut pieces, mut x, mut start) = (Vec::new(), 0, 0);
    for (index, &unit) in units.iter().enumerate() {
        if unit == TAB {
            pieces.push((x, start..index));
            x = ((x + font.width(ctx, &units[start..index])) / stop + 1) * stop;
            start = index + 1;
        }
    }
    pieces.push((x, start..units.len()));
    pieces
}

/// A DrawText line's width with its tabs expanded to multiples of
/// `stop` (`tab_pieces`).
fn tabbed_width(ctx: &ApiContext, font: &LineFont, units: &[u16], stop: Option<i32>) -> i32 {
    let pieces = tab_pieces(ctx, font, units, stop);
    let (x, range) = pieces.last().cloned().unwrap_or((0, 0..0));
    x + font.width(ctx, &units[range])
}

/// A DrawText line's prefixes taken out ('&&' is one '&', a lone '&'
/// marks the next character, the last such kept), and on a raster face
/// (`raster`) its line feeds and its tabs but those expanded
/// (`keep_tabs`), which are nothing there: the line, the marked character's place in it, and each
/// of its code units' place in `raw`.
fn strip_prefix(raw: &[u16], no_prefix: bool, (raster, keep_tabs): (bool, bool)) -> (Vec<u16>, Option<usize>, Vec<usize>) {
    const AMP: u16 = b'&' as u16;
    const TAB: u16 = b'\t' as u16;
    const NL: u16 = b'\n' as u16;
    let (mut clean, mut places, mut underline) = (Vec::new(), Vec::new(), None);
    let mut index = 0;
    while index < raw.len() {
        let unit = raw[index];
        if unit == AMP && !no_prefix {
            if raw.get(index + 1) == Some(&AMP) {
                clean.push(AMP);
                places.push(index);
                index += 2;
                continue;
            }
            underline = Some(clean.len());
            index += 1;
            continue;
        }
        if !(raster && (unit == NL || unit == TAB && !keep_tabs)) {
            clean.push(unit);
            places.push(index);
        }
        index += 1;
    }
    (clean, underline, places)
}

/// The width of one line as DrawTextW(DT_SINGLELINE | DT_NOPREFIX |
/// DT_CALCRECT) measures it in the font selected into `hdc`: a TrueType
/// font's with its kerning and ligatures (`LineFont::line`), which
/// GetTextExtentPoint32W's (`ttfont::wide_text_width`) has not. What a
/// control that draws its label with DrawText sizes it by (#866).
pub fn draw_text_line_width(ctx: &ApiContext, hdc: u32, units: &[u16]) -> i32 {
    if units.is_empty() {
        return 0;
    }
    LineFont::of(ctx, hdc).width(ctx, units)
}

/// `draw_text_line_width` in a font by its handle, on no DC: None when
/// the handle names no TrueType font (a bitmap face's line is TextOut's).
pub fn font_draw_text_width(ctx: &ApiContext, handle: u32, units: &[u16]) -> Option<i32> {
    let font = crate::win32::ttfont::handle_font(&ctx.shared.borrow(), handle)?;
    Some(draw_text_width_in(ctx, handle, &font, units))
}

/// `font_draw_text_width` in the TrueType font `font` that `handle` names
/// (a control that keeps its font realised).
pub fn draw_text_width_in(ctx: &ApiContext, handle: u32, font: &crate::win32::ttfont::Font, units: &[u16]) -> i32 {
    if units.is_empty() {
        return 0;
    }
    let attrs = DcAttrs { font: handle, ..DcAttrs::default() };
    LineFont::TrueType(font.clone(), attrs).width(ctx, units)
}

/// One line drawn as DrawTextW(DT_SINGLELINE | DT_NOPREFIX) draws it in
/// the font selected into `hdc`, its top left at (x, y), in a colour
/// (COLORREF) on a transparent background, cut at `clip` when one is
/// given: a control's label that Windows draws with DrawText where
/// `ttfont::draw_text_in` is TextOut's (#866). In a TrueType font the
/// line is Uniscribe's (kerned, with ligatures); in a bitmap face the
/// two are the same.
#[allow(clippy::too_many_arguments)]
pub fn draw_text_line(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, units: &[u16], color: u32, clip: Option<Rect>) {
    let saved = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(dc) = shared.gdi.dcs.get_mut(&hdc) else { return };
        let saved = (dc.attrs.text_color, dc.attrs.bk_mode, mirror::draw_text_shift(&dc.attrs));
        dc.attrs.text_color = color;
        dc.attrs.bk_mode = 1;
        saved
    };
    if !draw_text_line_as_set(ctx, memory, hdc, x + saved.2, y, units, clip) {
        crate::win32::ttfont::draw_text_in(ctx, memory, hdc, x, y, units, color, clip);
    }
    if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
        dc.attrs.text_color = saved.0;
        dc.attrs.bk_mode = saved.1;
    }
}

/// `draw_text_line` in the DC's own text colour and background mode
/// (TabbedTextOutW's pieces). False when the line is not a shaped one (a
/// bitmap face, SetTextCharacterExtra's spacing): nothing is drawn then,
/// it is TextOut's. On a mirrored DC the line is where TextOut has it,
/// one left of DrawText's (Windows, MIRROR guest: "TabbedTextOut as
/// TextOut").
pub fn draw_text_line_as_set(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, units: &[u16], clip: Option<Rect>) -> bool {
    let font = LineFont::of(ctx, hdc);
    let (Some(shaped), LineFont::TrueType(_, attrs)) = (font.line(ctx, units, None, false), &font) else { return false };
    // From the cell's top left, the current position left alone.
    let mut attrs = attrs.clone();
    attrs.text_align = 0;
    let run = crate::win32::ttfont::layout_shaped(&shaped, &attrs, x, y);
    let options = if clip.is_some() { crate::win32::ttfont::ETO_CLIPPED } else { 0 };
    crate::win32::ttfont::draw_run(ctx, memory, hdc, options, clip, &run);
    true
}
