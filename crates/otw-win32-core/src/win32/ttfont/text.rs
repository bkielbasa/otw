//! Text by character in a TrueType font or past a bitmap face: which
//! text goes to TrueType (`is_truetype`, `beyond_bitmap`), its advances
//! and widths, and tabbed text.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

#[allow(unused_imports)]
use super::*;

/// Whether wide text is past what GDI's bitmap faces draw (Latin-1):
/// such text is drawn and measured with the TrueType font.
pub fn beyond_bitmap(units: &[u16]) -> bool {
    units.iter().any(|&u| u > 0xFF)
}

/// Whether wide text on a bitmap face's DC goes the wide way
/// (`gdi::mixed`): it is past the face (`beyond_bitmap`), or its
/// paragraph is right to left (`rtl`: ETO_RTLREADING, the DC's
/// TA_RTLREADING, DT_RTLREADING) and may be ordered differently
/// (`lpk::rtl_paragraph_reorders`; #817: Windows draws "abc." as ".abc"
/// on the System font too, run 50312675457).
pub fn bitmap_goes_wide(units: &[u16], rtl: bool) -> bool {
    beyond_bitmap(units) || (rtl && lpk::rtl_paragraph_reorders(units))
}

/// Whether the language pack orders `units` on the DC as a
/// right-to-left paragraph: `flag` (ETO_RTLREADING, DT_RTLREADING) or
/// the DC's TA_RTLREADING, and not plain text on a mirrored DC, whose
/// paragraph is `gdi::rtlrun`'s (#843).
pub(super) fn dc_reads_rtl(ctx: &ApiContext, hdc: u32, flag: bool, units: &[u16]) -> bool {
    let shared = ctx.shared.borrow();
    let Some(dc) = shared.gdi.dcs.get(&hdc) else { return false };
    gdi::rtlrun::reading(dc.attrs.mirrored(), flag || dc.attrs.text_align & lpk::TA_RTLREADING != 0, units)
}

/// DrawText's DT_RTLREADING (`format`) as the language pack sees it for
/// `units` on the DC. The DC's TA_RTLREADING is not DrawText's.
pub(super) fn dc_reads_rtl_draw_text(ctx: &ApiContext, hdc: u32, format: u32, units: &[u16]) -> bool {
    let mirrored = ctx.shared.borrow().gdi.dcs.get(&hdc).is_some_and(|dc| dc.attrs.mirrored());
    gdi::rtlrun::reading(mirrored, format & 0x2_0000 != 0, units)
}

/// Whether the DC's font names a TrueType family (`names_truetype`):
/// GDI measures and draws its text by character as TrueType.
pub fn is_truetype(ctx: &ApiContext, hdc: u32) -> bool {
    let shared = ctx.shared.borrow();
    let Some(dc) = shared.gdi.dcs.get(&hdc) else { return false };
    names_truetype(fonts::db(), &shared.ttfont, &shared.gdi.font(dc.attrs.font))
}

/// GetGlyphIndices on a bitmap face: the character's byte in the code
/// page (`gdi::mixed::bitmap_glyph`), for a character the face lacks
/// GDI's default character, the low byte of its default glyph (on
/// Windows, #1442: U+2591 129 in MS Sans Serif, 32 and 31 in Terminal's
/// 12 and 18 pixel strikes), or with GGI_MARK_NONEXISTING_GLYPHS 0xFFFF.
pub fn bitmap_glyph_index(font: &LogFont, code: u32, mark: bool) -> u16 {
    gdi::mixed::bitmap_glyph(font, code).filter(|&g| g <= u16::from(gdi::mixed::bitmap_last(font))).unwrap_or(if mark { 0xFFFF } else { gdi::mixed::bitmap_default(font) & 0xFF })
}

/// GetCharWidthI and GetCharABCWidthsI on a bitmap face: each glyph's
/// character's advance in the face as realized on the DC, no overhangs
/// (on Windows A and C were 0 throughout, and a glyph of 256 or more
/// is the default character's width, #1442).
pub(super) fn bitmap_widths(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], font: &LogFont, abc: bool) -> u32 {
    let Some(face) = gdi::mixed::raster_on_dc(ctx, args[0]) else { return 0 };
    // (The glyphs' array and the out whole, #2064.)
    let arg = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let chars: Vec<u16> = glyph_list(memory, args[1], args[2], arg(3)).into_iter().map(|g| gdi::mixed::bitmap_drawn_char(font, g)).collect();
    let widths = gdi::mixed::each_advance_in(ctx, &face, &chars);
    let out: Vec<u8> = widths.iter().flat_map(|&w| if abc { vec![0, w, 0] } else { vec![w] }).flat_map(i32::to_le_bytes).collect();
    u32::from(arg(4) != 0 && memory.write_bytes_at(arg(4), &out).is_some())
}

/// The DC's TrueType font when its LOGFONT names a TrueType family.
pub fn truetype_dc(ctx: &ApiContext, hdc: u32) -> Option<(Font, DcAttrs)> {
    if !is_truetype(ctx, hdc) {
        return None;
    }
    dc_font(ctx, hdc)
}

/// Text by character as the DC's font and the fonts linked to it lay it
/// out: each code unit's advance (with SetTextCharacterExtra's space; the
/// second of a surrogate pair adds nothing, as GetTextExtentExPoint
/// reports them).
/// A line with a complex script (`lpk`) takes its clusters' logical
/// widths, as the language pack measures it.
pub fn unit_advances(linked: &Linked, attrs: &DcAttrs, text: &[u16]) -> Vec<i32> {
    let units = text.len();
    if let Some(line) = shaped_line(linked, attrs, text, 0, None) {
        return line.widths;
    }
    let mut advances = vec![0; units];
    // (On a scaled DC the device font's, scaled back as the line goes:
    // `Font::logical_advances`.)
    let pixels: Vec<i32> = linked.glyphs.iter().map(|g| if g.visible { linked.fonts[g.font].device_sixteenths(g.glyph) } else { 0 }).collect();
    let logical = linked.fonts[0].logical_advances(&pixels);
    for ((g, &start), advance) in linked.glyphs.iter().zip(&linked.starts).zip(logical) {
        advances[start] = if g.visible { advance + attrs.char_extra } else { 0 };
    }
    advances
}

/// The width of a line of text in a GDI font, as TextOutW draws it on a
/// DC with that font: in its TrueType font and the fonts linked to it,
/// or in its bitmap face (with TrueType for what that lacks,
/// `gdi::mixed`). A control's labels are measured so.
pub fn font_text_width(ctx: &ApiContext, handle: u32, units: &[u16]) -> i32 {
    let (lf, font) = {
        let shared = ctx.shared.borrow();
        (shared.gdi.font(handle), handle_font(&shared, handle))
    };
    if let Some(font) = font {
        let linked = link_with(ctx, &lf, &font, units, false);
        return unit_advances(&linked, &DcAttrs::default(), units).iter().sum();
    }
    let face = lf.face();
    if beyond_bitmap(units) {
        return gdi::mixed::layout(ctx, face, &lf, 0, units).width();
    }
    face.text_width(&unicode::wide_to_ansi(units))
}

/// A line of a control's UTF-16 text in one of OTW's bitmap faces, laid
/// out before the control paints (laying it out reads the font state a
/// painter holds borrowed): the face's bytes when it has every character,
/// else the face with what it lacks linked per character (`gdi::mixed`),
/// as TextOutW draws it (#717).
pub enum FaceLine {
    Bytes(Vec<u8>),
    Mixed(gdi::mixed::Mixed),
}

impl FaceLine {
    /// `units` in `face`.
    pub fn new(ctx: &ApiContext, face: &crate::win32::gfx::FontFace, units: &[u16]) -> Self {
        if !beyond_bitmap(units) {
            return Self::Bytes(unicode::wide_to_ansi(units));
        }
        Self::Mixed(gdi::mixed::layout(ctx, face, &Self::logfont(face), 0, units))
    }

    /// `new` by code holding the process's state (a window's frame,
    /// painted under its lock: its caption, #727).
    pub fn new_in(shared: &crate::win32::SharedState, face: &crate::win32::gfx::FontFace, units: &[u16]) -> Self {
        if !beyond_bitmap(units) {
            return Self::Bytes(unicode::wide_to_ansi(units));
        }
        Self::Mixed(gdi::mixed::layout_in(shared, face, &Self::logfont(face), 0, units))
    }

    fn logfont(face: &crate::win32::gfx::FontFace) -> LogFont {
        LogFont { height: face.height, width: 0, escapement: 0, weight: if face.bold { 700 } else { 400 }, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: Vec::new() }
    }

    /// Its width in `face` (what it was laid out in).
    pub fn width(&self, face: &crate::win32::gfx::FontFace) -> i32 {
        match self {
            Self::Bytes(bytes) => face.text_width(bytes),
            Self::Mixed(mixed) => mixed.width(),
        }
    }
}

/// The width of a control's UTF-16 text in TrueType `font` (its
/// handle `handle`): each character's advance when the font has them all
/// (no shared state read), else with the fonts linked to it, as
/// GetTextExtentPoint32W measures it (#717).
pub fn truetype_text_width(ctx: &ApiContext, handle: u32, font: &Font, units: &[u16]) -> i32 {
    let points = fontlink::code_points(units);
    if points.iter().all(|&(_, code)| font.glyph(code) != 0) {
        return points.iter().map(|&(_, code)| font.char_advance(code)).sum();
    }
    font_text_width(ctx, handle, units)
}

/// The TrueType font a GDI font handle's LOGFONT names
/// (`names_truetype`), for a control drawing in it; None when the font
/// keeps OTW's bitmap faces.
pub fn handle_font(shared: &crate::win32::SharedState, handle: u32) -> Option<Font> {
    let lf = shared.gdi.font(handle);
    if !names_truetype(fonts::db(), &shared.ttfont, &lf) {
        return None;
    }
    Font::realize(&shared.ttfont, &lf)
}

impl Font {
    /// A character's advance, as GetTextExtentPoint32 adds it up.
    pub fn char_advance(&self, code: u32) -> i32 {
        self.advance(self.glyph(code))
    }

    /// The width of text in the process's code page, as
    /// GetTextExtentPoint32A measures it in this font.
    pub fn ansi_width(&self, bytes: &[u8]) -> i32 {
        unicode::ansi_to_wide(bytes).iter().map(|&u| self.char_advance(u as u32)).sum()
    }
}

/// Text drawn in the TrueType font selected into a DC, its top-left at
/// (x, y), in a colour (COLORREF) on a transparent background: a control
/// drawing its text as ExtTextOut would. The DC's colour, background mode
/// and alignment are as they were afterwards.
pub fn draw_text_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, units: &[u16], color: u32) {
    draw_text_in(ctx, memory, hdc, x, y, units, color, None);
}

/// `draw_text_at`, clipped to a rectangle (ExtTextOut's ETO_CLIPPED) when
/// one is given: a control's text cut at its cell, a column of a list.
#[allow(clippy::too_many_arguments)]
pub fn draw_text_in(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, units: &[u16], color: u32, clip: Option<crate::win32::gfx::Rect>) {
    let saved = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(dc) = shared.gdi.dcs.get_mut(&hdc) else { return };
        let saved = (dc.attrs.text_color, dc.attrs.bk_mode, dc.attrs.text_align);
        dc.attrs.text_color = color;
        dc.attrs.bk_mode = 1;
        dc.attrs.text_align = 0;
        (saved, dc.attrs.clone())
    };
    let ((color, mode, align), attrs) = saved;
    // (On a mirrored DC at the exact mirror image, as DrawText puts a
    // control's text there: #828.)
    let x = x + gdi::mirror::draw_text_shift(&attrs);
    if is_truetype(ctx, hdc) {
        let options = if clip.is_some() { ETO_CLIPPED } else { 0 };
        text_out(ctx, memory, hdc, &attrs, x, y, options, clip, units, None);
    } else {
        // A bitmap face, with TrueType for what it lacks (`gdi::mixed`).
        gdi::text_line(ctx, memory, hdc, x, y, units, clip);
    }
    if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
        dc.attrs.text_color = color;
        dc.attrs.bk_mode = mode;
        dc.attrs.text_align = align;
    }
}

/// The advances of text by character in the DC's font and the fonts
/// linked to it, and the font's height; None without a TrueType font.
pub fn linked_advances(ctx: &ApiContext, hdc: u32, units: &[u16]) -> Option<(Vec<i32>, i32)> {
    let (font, attrs) = dc_font(ctx, hdc)?;
    let linked = link_on_dc(ctx, &attrs, &font, units);
    Some((unit_advances(&linked, &attrs, units), font.text_metrics().height))
}

/// `linked_advances` as GetTextExtentPoint32 measures them: where
/// SetTextCharacterExtra's extra is taken off each character (the
/// transform flips x) or leaves a glyph nothing, each glyph's device
/// advance and the extra there as `gdi::extent_steps` takes them, the
/// line scaled back as a whole (cell1360.c round 1502, #1502: DejaVu
/// Sans' "Hello" with an extra of 3 under a world transform of (-1, 1)
/// is 25, of 40); on a scaled DC always (#1512).
pub fn extent_advances(ctx: &ApiContext, hdc: u32, units: &[u16]) -> Option<(Vec<i32>, i32)> {
    let (font, attrs) = dc_font(ctx, hdc)?;
    let linked = link_on_dc(ctx, &attrs, &font, units);
    let plain = || Some((unit_advances(&linked, &attrs, units), font.text_metrics().height));
    if attrs.char_extra == 0 || shaped_line(&linked, &attrs, units, 0, None).is_some() {
        return plain();
    }
    let first = &linked.fonts[0];
    let extra = (f64::from(attrs.char_extra) * f64::from(first.across.abs()) * 16.0).round() as i32;
    let pixels: Vec<i32> = linked.glyphs.iter().map(|g| if g.visible { linked.fonts[g.font].device_sixteenths(g.glyph) } else { 0 }).collect();
    let extras: Vec<i32> = linked.glyphs.iter().map(|g| if g.visible { extra } else { 0 }).collect();
    let against = gdi::extra_against(&attrs);
    // (On a scaled DC the extra's sixteenths too, the line scaled back as
    // a whole: on MM_LOMETRIC DejaVu Sans' "Hi" (7 pixels) with an extra
    // of 2 is 8.5 pixels, 22, not 19 and 4, #1512.)
    if !against && first.across.abs() == 1.0 && pixels.iter().zip(&extras).all(|(p, e)| *e == 0 || p + e > 0) {
        return plain();
    }
    let logical = first.logical_advances(&gdi::extent_steps(&pixels, &extras, against));
    let mut advances = vec![0; units.len()];
    for ((g, &start), advance) in linked.glyphs.iter().zip(&linked.starts).zip(logical) {
        advances[start] = if g.visible { advance } else { 0 };
    }
    Some((advances, font.text_metrics().height))
}

/// Each code unit's advance and the cell height of text as TextOut
/// draws it on the DC: in its TrueType font and the fonts linked to it,
/// or (wide text past what the bitmap faces have) in its bitmap face with
/// TrueType for the rest (`gdi::mixed`); None for text the bitmap face
/// draws alone, which `gdi` measures.
pub fn wide_advances(ctx: &ApiContext, hdc: u32, units: &[u16], wide: bool) -> Option<(Vec<i32>, i32)> {
    if is_truetype(ctx, hdc) {
        return linked_advances(ctx, hdc, units);
    }
    if !wide || !beyond_bitmap(units) {
        return None;
    }
    gdi::mixed::advances_on_dc(ctx, hdc, units)
}

/// `wide_advances` as GDI's own text extents measure a line: in a raster
/// font, a line GDI does not link has the default character's advance
/// for each character the face lacks (`gdi::mixed::gdi_links`, #1290).
pub(super) fn gdi_wide_advances(ctx: &ApiContext, hdc: u32, units: &[u16], wide: bool) -> Option<(Vec<i32>, i32)> {
    if wide && beyond_bitmap(units) && !is_truetype(ctx, hdc) {
        return gdi::mixed::gdi_advances_on_dc(ctx, hdc, units);
    }
    wide_advances(ctx, hdc, units, wide)
}

/// The width of wide text on a DC, as GetTextExtentPoint32W measures it
/// and TextOutW draws it.
pub fn wide_text_width(ctx: &ApiContext, hdc: u32, units: &[u16]) -> i32 {
    match wide_advances(ctx, hdc, units, true) {
        Some((advances, _)) => advances.iter().sum(),
        None => gdi::text_extent(ctx, hdc, &unicode::wide_to_ansi(units)).0,
    }
}

/// `count` INTs at `va`, a whole address (#2064).
pub(super) fn i32s(memory: &mut dyn GuestMemory, va: u64, count: usize) -> Vec<i32> {
    memory.read_bytes_at(va, count * 4).unwrap_or_default().chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

/// A string argument of an A or W text function as UTF-16, at its whole
/// address (#2064).
pub(super) fn text_units(memory: &mut dyn GuestMemory, va: u64, length: u32, wide: bool) -> Vec<u16> {
    if wide {
        read_u16s(memory, va, length.min(8192))
    } else {
        unicode::ansi_to_wide(&memory.read_bytes_at(va, length.min(8192) as usize).unwrap_or_default())
    }
}

/// Each character of `first..=last` (of an A or W function) alone: its
/// glyph in the DC's font or a font linked to it.
pub(super) fn char_range(ctx: &ApiContext, font: &Font, attrs: &DcAttrs, first: u32, last: u32, wide: bool) -> (Linked, Vec<usize>) {
    let mut units = Vec::new();
    let mut at = Vec::new();
    for code in first..=last {
        at.push(units.len());
        let code = code_point(code, wide);
        match char::from_u32(code) {
            Some(c) => units.extend(c.encode_utf16(&mut [0; 2]).iter()),
            None => units.push(code as u16),
        }
    }
    let linked = link_on_dc(ctx, attrs, font, &units);
    // The glyph each character starts with.
    let glyph_of: Vec<usize> = at.iter().map(|&u| linked.starts.iter().position(|&s| s >= u).unwrap_or(0)).collect();
    (linked, glyph_of)
}

/// TabbedTextOut's and GetTabbedTextExtent's work on UTF-16 text (the W
/// functions', and the A functions' in a TrueType font): each piece
/// between tabs measured, placed by the tab stops (`user::tab_offsets`)
/// and, with a place `at`, drawn there; the line's width and height as
/// the functions return them.
pub fn tabbed_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, units: &[u16], tabs: &[i32], at: Option<(i32, i32)>) -> u32 {
    let pieces: Vec<&[u16]> = units.split(|&u| u == u16::from(b'\t')).collect();
    let widths: Vec<i32> = pieces.iter().map(|piece| if is_truetype(ctx, hdc) { gdi::draw_text_line_width(ctx, hdc, piece) } else { wide_text_width(ctx, hdc, piece) }).collect();
    let (offsets, width) = crate::win32::user::tab_offsets(&widths, tabs, crate::win32::user::tab_default(ctx, hdc));
    let (_, height) = gdi::text_extent(ctx, hdc, b"X");
    if let Some((x, y)) = at {
        for (offset, piece) in offsets.iter().zip(&pieces) {
            if !gdi::draw_text_line_as_set(ctx, memory, hdc, x + offset, y, piece, None) {
                gdi::text_line(ctx, memory, hdc, x + offset, y, piece, None);
            }
        }
    }
    crate::win32::user::make_long(width, height)
}
