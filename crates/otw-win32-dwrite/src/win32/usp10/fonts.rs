//! The fonts of a DC and of a SCRIPT_CACHE, the bitmap faces and SCRIPT_FONTPROPERTIES.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Fonts ────────────────────────────────────────────────────────────────

/// The DC's font and LOGFONT.
pub(super) fn dc_font(ctx: &ApiContext, hdc: u32) -> Option<(Font, LogFont)> {
    let (font, attrs) = ttfont::dc_font(ctx, hdc)?;
    let lf = ctx.shared.borrow().gdi.dc_font(&attrs);
    Some((font, lf))
}

/// The font of a SCRIPT_CACHE (`psc`), made from the DC's when it has
/// none yet (E_PENDING without a DC). Once made, the cache's font is the
/// one it measures with, whatever DC it is given (`Cache`, #1376).
pub(super) fn cache_font(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, psc: u64) -> Result<Font, u32> {
    if psc == 0 {
        return Err(E_INVALIDARG);
    }
    let token = read_ptr(memory, psc) as u32;
    if token != 0 {
        if let Some(cache) = ctx.shared.borrow().ext.get::<State>().caches.get(&token) {
            return Ok(cache.font.clone());
        }
    }
    if hdc == 0 {
        return Err(E_PENDING);
    }
    let (font, _) = dc_font(ctx, hdc).ok_or(E_INVALIDARG)?;
    let raster = if ttfont::is_truetype(ctx, hdc) { None } else { gdi::mixed::raster_on_dc(ctx, hdc) };
    let token = alloc(ctx, 16);
    let mut shared = ctx.shared.borrow_mut();
    let state = shared.ext.get_mut::<State>();
    let default = raster.as_ref().map(|face| shared_default(state, &face.font));
    state.caches.insert(token, Cache { font: font.clone(), raster, default });
    drop(shared);
    write_ptr(memory, psc, u64::from(token));
    Ok(font)
}

/// The raster font (System, MS Sans Serif: a bitmap face) the item
/// chain's calls measure with (#799), as realized on the DC the cache
/// was first used on (#1376: not the DC given now, which may have
/// another mapping or font); with no cache yet, `hdc`'s. None for a
/// TrueType font.
pub(super) fn cache_raster(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, psc: u64) -> Option<gdi::DeviceFont> {
    let token = if psc != 0 { read_ptr(memory, psc) as u32 } else { 0 };
    if let Some(cache) = ctx.shared.borrow().ext.get::<State>().caches.get(&token) {
        return cache.raster.clone();
    }
    dc_raster(ctx, hdc).then(|| gdi::mixed::raster_on_dc(ctx, hdc)).flatten()
}

/// Whether the DC's font is a raster one: ScriptTextOut draws with the
/// DC's font as it is, a raster font's glyphs as its bytes (#1442), whatever
/// the cache was made for (#1376: an Arial cache's glyphs 36 69 3 70 71
/// drawn on MS Sans Serif's DC as those characters).
pub(super) fn dc_raster(ctx: &ApiContext, hdc: u32) -> bool {
    hdc != 0 && ctx.shared.borrow().gdi.dcs.contains_key(&hdc) && !ttfont::is_truetype(ctx, hdc)
}

/// An item's SCRIPT_ANALYSIS at `psa` (0: none) as the chain's calls use
/// it: with fNoGlyphIndex when the cache's font (with none yet, the DC's)
/// is a raster one, whatever the caller's says (Windows does not set it
/// there, #829).
pub(super) fn item_analysis(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, psc: u64, psa: u64) -> Analysis {
    let raster = cache_raster(ctx, memory, hdc, psc).is_some();
    analysis_with(memory, psa, raster)
}

/// The SCRIPT_ANALYSIS at `psa`, with fNoGlyphIndex when `raster`.
pub(super) fn analysis_with(memory: &mut dyn GuestMemory, psa: u64, raster: bool) -> Analysis {
    let analysis = Analysis(if psa != 0 { read_u32(memory, psa) } else { 0 });
    if !analysis.no_glyph_index() && raster {
        return analysis.with(15, true);
    }
    analysis
}

/// What a raster face's default glyph is kept by (`shared_default`): the
/// face's name (lower case), Terminal's 8 pixel strike apart from its
/// others (usp1289.exe 1457 runs 200 to 207, #1457: its cache kept
/// changes no other strike's, nor theirs it).
fn face_key(font: &gdi::LogFont) -> (String, bool) {
    let name = crate::win32::unicode::ansi_to_string(&font.face).trim().to_ascii_lowercase();
    (name, gdi::mixed::terminal_strike(font) == Some(8))
}

/// The default glyph a SCRIPT_CACHE made now for the raster font `font`
/// gives (wgDefault, ScriptGetCMap's and ScriptShape's glyph of a
/// character the face lacks): Uniscribe keeps one per face name, the
/// one of the strike first realized while another cache of that face
/// lives or for good once ScriptStringAnalyse has analysed a string in
/// it (measured: usp1289.exe 1457, #1457, runs 51200127147, 51201046040
/// and 51202013905, Server 2025 and 2022 alike: Terminal at 0 with a
/// SCRIPT_CACHE not freed, or a ScriptStringAnalyse even freed, makes
/// -12, -18, -24 and -32 give 96, its own; -12's kept makes the others
/// give 288, -18's 31; but for the 8 pixel strike, `face_key`; another
/// face's has no effect, nor a freed cache, nor ScriptPlace and
/// ScriptTextOut; GetGlyphIndicesW and TEXTMETRIC keep the strike's
/// own). Else the face's own (`raster_default`).
pub(super) fn shared_default(state: &State, font: &gdi::LogFont) -> u16 {
    let key = face_key(font);
    let live = state.caches.values().find_map(|cache| cache.raster.as_ref().zip(cache.default).filter(|(face, _)| face_key(&face.font) == key).map(|(_, default)| default));
    live.or_else(|| state.kept_defaults.iter().find(|(name, _)| *name == key).map(|&(_, default)| default)).unwrap_or_else(|| raster_default(font))
}

/// The default glyph of the raster font `font` as the SCRIPT_CACHE at
/// `psc` gives it (`shared_default`; with no cache, as one made now).
pub(super) fn cache_default(ctx: &ApiContext, memory: &mut dyn GuestMemory, psc: u64, font: &gdi::LogFont) -> u16 {
    let token = if psc != 0 { read_ptr(memory, psc) as u32 } else { 0 };
    let shared = ctx.shared.borrow();
    let state = shared.ext.get::<State>();
    state.caches.get(&token).and_then(|cache| cache.default).unwrap_or_else(|| shared_default(state, font))
}

/// ScriptStringAnalyse on a DC with the raster font `font`: Uniscribe
/// keeps the face's default glyph from then on (`shared_default`).
pub(super) fn keep_default(ctx: &ApiContext, font: &gdi::LogFont) {
    let mut shared = ctx.shared.borrow_mut();
    let state = shared.ext.get_mut::<State>();
    let key = face_key(font);
    if !state.kept_defaults.iter().any(|(name, _)| *name == key) {
        let default = shared_default(state, font);
        state.kept_defaults.push((key, default));
    }
}

/// A raster font's SCRIPT_FONTPROPERTIES (usp1289.exe 1397, #1397, run
/// 51117631924: the same on Server 2025 and 2022, each bitmap face at
/// lfHeight 0, -8 to -32): wgBlank and wgInvalid the space, no kashida,
/// wgDefault the glyph ScriptGetCMap gives the face's default character
/// (`default`: `cache_default`).
pub fn raster_font_properties(default: u16) -> [u16; 4] {
    [0x20, default, 0x20, 0xFFFF]
}

/// The glyph a bitmap face draws a character it lacks as
/// (`gdi::mixed::bitmap_default`, #1423).
pub fn raster_default(font: &gdi::LogFont) -> u16 {
    gdi::mixed::bitmap_default(font)
}

/// ScriptGetCMap's glyph of a character in a bitmap face and whether it
/// is the default glyph (S_FALSE): its byte (`gdi::mixed::bitmap_glyph`,
/// U+2022 149), the default glyph (`default`: `cache_default`) for one
/// the face lacks. A character whose byte is the default glyph is
/// S_FALSE too (on Windows, #1442: U+0081 in MS Sans Serif, 129, where
/// the other faces give it S_OK).
pub(super) fn raster_cmap(font: &gdi::LogFont, code: u32, default: u16) -> (u16, bool) {
    let glyph = gdi::mixed::bitmap_glyph(font, code).unwrap_or(default);
    (glyph, glyph == default)
}

/// The character a bitmap face's glyph advances as in ScriptPlace and
/// ScriptGetGlyphABCWidth (`gdi::mixed::bitmap_glyph_char`): one of 256
/// or more as the space (on Windows, #1442: glyphs 256 to 65535 advance
/// the space's width, 3 in MS Sans Serif, where the default glyph they
/// are drawn as is 4 wide).
pub(super) fn raster_placed_char(font: &gdi::LogFont, glyph: u16) -> u16 {
    gdi::mixed::bitmap_glyph_char(font, glyph).unwrap_or(0x20)
}
/// Whether ScriptShape refuses an item of this script on a raster font
/// (USP_E_SCRIPT_NOT_IN_FONT): Windows does Hebrew's and Arabic's on the
/// System font (#829, run 50312675457; an item of ALM alone too), so
/// that the program takes another font. The control characters' items
/// are shaped (blank).
pub(super) fn raster_lacks_script(s: u16) -> bool {
    s != script::CONTROL && has_engine(s)
}

/// The glyph ScriptShape gives a raster font's character (#829, the
/// System font on Windows): ScriptGetCMap's (`raster_cmap`: its byte,
/// U+2022 149, #1442; the face's default glyph for one the face has
/// not, an isolate, U+2067: 128 on the System font, Helv 129, Terminal's
/// by strike, #1423), the blank (32) for one of no width (LRM, an
/// embedding code) and, in a face other than Terminal, for a C1 control
/// character (on Windows, #1442: U+0081 and U+008D are 32 there and
/// their bytes in Terminal, where U+0007 is the default glyph or 7).
pub(super) fn raster_glyph(font: &gdi::LogFont, code: u16, zero_width: bool, default: u16) -> u16 {
    if zero_width || ((0x80..=0x9F).contains(&code) && !gdi::mixed::bitmap_oem(font)) {
        0x20
    } else {
        raster_cmap(font, u32::from(code), default).0
    }
}

/// SCRIPT_FONTPROPERTIES of a font: (wgBlank, wgDefault, wgInvalid,
/// wgKashida), as Windows gives them for a TrueType font.
pub fn font_properties(font: &Font) -> [u16; 4] {
    let blank = font.glyph(0x20);
    let invalid = [0xF71B, 0x200B, 0x20].into_iter().map(|c| font.glyph(c)).find(|&g| g != 0).unwrap_or(0);
    let kashida = match font.glyph(0x640) {
        0 => 0xFFFF,
        g => g,
    };
    [blank, 0, invalid, kashida]
}

/// A font's kashida glyph and its advance (None: the font has none).
pub fn font_kashida(font: &Font) -> Option<(u16, i32)> {
    let glyph = font_properties(font)[3];
    (glyph != 0xFFFF).then(|| (glyph, font.advance(glyph))).filter(|k| k.1 > 0)
}

/// Justified glyphs as ScriptTextOut and ScriptStringOut draw them, in
/// visual order: each as (the glyph's index, its advance), a kashida
/// glyph as (None, its advance). A glyph of `takes` whose justified
/// advance is at least a kashida's `width` more than its own has
/// kashidas drawn before it (`lpk::kashida_fill_drawn`) and keeps its
/// own advance; any other glyph has the justified advance.
///
/// As Windows draws them (measured, #849, run 50470916569, `drawn6`:
/// ScriptTextOut with piJustify, each glyph of four Arabic words in
/// turn 1 to 30 wider, DejaVu Sans and Tahoma: under a kashida's width
/// the picture is the one with the glyph at the left of a wider cell;
/// from it on, the one with kashida glyphs before the glyph, whatever
/// its uJustification — ScriptTextOut is given none. Latin's "abc" is
/// always the wider cell). #931, run 50481723269, `drawn60`: of three
/// kashidas or more the narrower one is the last but one, and an Arabic
/// item's space (a blank glyph, not of `takes`) is only a wider cell
/// however wide, in both fonts.
pub fn with_kashidas(justified: &[i32], natural: &[i32], takes: &[bool], width: i32) -> Vec<(Option<usize>, i32)> {
    let mut out = Vec::with_capacity(justified.len());
    for (g, &advance) in justified.iter().enumerate() {
        let own = natural.get(g).copied().unwrap_or(advance);
        let fill = if takes.get(g).copied().unwrap_or(false) { crate::win32::lpk::kashida_fill_drawn(advance - own, width) } else { Vec::new() };
        if fill.is_empty() {
            out.push((Some(g), advance));
        } else {
            out.extend(fill.into_iter().map(|f| (None, f)));
            out.push((Some(g), own));
        }
    }
    out
}

/// A glyph's advance as ScriptPlace gives it, the one GDI draws.
pub(super) fn glyph_advance(font: &Font, glyph: u16) -> i32 {
    font.advance(glyph)
}

/// A TrueType glyph's ABC widths as ScriptGetGlyphABCWidth gives them
/// (`uniscribe_abc`), from the device glyph GDI's ABC widths come from.
pub(super) fn glyph_abc(font: &Font, glyph: u16) -> (i32, i32, i32) {
    let m = font.glyph_metrics(glyph, None, false);
    uniscribe_abc(m.origin.0, m.black.0, m.increment.0, f64::from(font.across))
}

/// Uniscribe's ABC of a glyph whose device ink starts `left` pixels from
/// its origin and is `black` pixels wide, advancing `device_advance`
/// pixels, `across` device pixels to a logical unit: A and C are the
/// device bearings (GetCharABCWidthsFloatW's) each scaled back on its
/// own, halves up, and then a negative one is a pixel less negative; B
/// is the rest of the device advance scaled back, rounded down. Not
/// GetCharABCWidthsI's: Arial -16's 'f' in MM_TEXT is 0 4 0 beside GDI's
/// -1 6 -1, Times New Roman italic -32's 'y' -2 16 0 beside -3 17 0,
/// and under a world transform of 2 Arial -16's 'f' (device 1 10 -1,
/// advancing 10) 1 4 0 beside 1 5 -1. On Windows Server 2025
/// (usp1289.exe 1413, #1413) so in 1676 of 1680 glyphs in MM_TEXT and
/// 1632, 1491 and 1342 where a unit is 3/2 or 2/3 of a pixel or 2 by a
/// world transform; most of the others round a half the other way, as
/// nothing in these numbers says (Arial -16's 'f' where a unit is 2/3
/// of a pixel, device 1 4 -1, is 1 5 0).
pub(super) fn uniscribe_abc(left: i32, black: u32, device_advance: i32, across: f64) -> (i32, i32, i32) {
    let across = if across > 0.0 && across.is_finite() { across } else { 1.0 };
    let back = |pixels: i32| f64::from(pixels) / across;
    let half_up = |v: f64| (v + 0.5 + 1e-6).floor() as i32;
    let inward = |v: i32| if v < 0 { v + 1 } else { v };
    let a = inward(half_up(back(left)));
    let c = inward(half_up(back(device_advance - left - black as i32)));
    let advance = (back(device_advance) + 1e-6).floor() as i32;
    (a, advance - a - c, c)
}
