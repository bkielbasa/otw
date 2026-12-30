//! Wide text in a bitmap face that lacks some of its characters (#708).
//!
//! OTW's bitmap faces (the System font, MS Sans Serif: the stock fonts
//! but DEFAULT_GUI_FONT, `gfx`) have the code page's characters alone. A line of
//! TextOutW, ExtTextOutW or DrawTextW with others in it ("Żółw ąę 😀 漢字")
//! keeps the face for every character it has, and takes the rest one by
//! one from TrueType fonts, as Windows' font linking does: DejaVu Sans
//! first (the bitmap faces past 13, 16 and 20 pixels are rendered from
//! it), then the fonts linked to it (`fontlink`: Droid Sans Fallback,
//! Nanum Gothic, Noto Emoji), sized to the face's cell and set on its
//! baseline. A character no font has is DejaVu Sans' missing glyph (a
//! box), never '?'. The shell draws its own text the same way
//! (src/shell/glyphs.rs).
//!
//! What is measured is what is drawn: GetTextExtentPoint32W,
//! GetTextExtentExPointW, GetCharacterPlacementW and DrawTextW's lines
//! take each character's advance from the font it is drawn in, and
//! ExtTextOutW's lpDx places the characters of both kinds.
//!
//! On a DC that scales (a mapping mode or a world transform) the line is
//! the raster font's on the device (#1255): laid out and drawn in the
//! face MM_TEXT picks at the device height, the rest in TrueType at that
//! face's cell, at device places; measured in logical units, the device
//! places scaled back. Windows' linked run scales with the mode so too:
//! its ink is about MM_TEXT's at the device height, its extents logical
//! (scripts/windows-oracle/hfont1270.c, #1270).
//!
//! GDI's own TextOutW, ExtTextOutW and text extents (not DrawTextW, not
//! Uniscribe) in one of Windows' raster fonts link a line only when it
//! has a character of `links::LINKING` (CJK, symbols, complex scripts);
//! otherwise each character the face lacks, Greek and Cyrillic among
//! them, is the face's default character (`gdi_links`, `DEFAULT_BYTE`,
//! raster1290.c, #1290). OTW's own text (`ttfont::FaceLine`, window
//! captions) always links, and with the fonts that are TrueType on
//! Windows takes from TrueType too what the face has only as its default
//! character's bar (`face_byte`, #1989: a caption's U+2022).
//!
//! A line with a complex script (Arabic, Hebrew, combining marks: `lpk`)
//! is shaped as the language pack shapes it, in the TrueType fonts: its
//! runs in visual order, Arabic joined, marks on their bases. A character
//! the face has that shaping leaves alone (a cluster of itself, its own
//! glyph, not moved) stays the face's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{
    fontlink,
    gdi::{self, DcAttrs, DeviceFont, LogFont},
    lpk,
    gfx::{self, FontFace, Rect, Target},
    ttfont::{self, Font},
    unicode, ApiContext, GuestMemory,
};

/// The family the characters a bitmap face lacks are drawn in first.
pub const FIRST: &str = "DejaVu Sans";

/// The bitmap faces' byte for a character, when they have it: the code
/// page's characters, which come back from their byte as themselves.
pub fn bitmap_byte(code: u32) -> Option<u8> {
    if code > 0xFFFF || code == 0xFEFF {
        return None;
    }
    let byte = unicode::ansi_byte(code as u16);
    (unicode::ansi_to_wide(&[byte]) == [code as u16]).then_some(byte)
}

/// A bitmap face's glyphs, as Uniscribe and GDI's glyph calls number
/// them: a glyph is a byte of the face in the ANSI code page (1252),
/// Terminal's too although its charset is OEM_CHARSET (usp1289.exe 1442,
/// #1442, run 51157603371: the runner's OEM code page was 437, and every
/// glyph under 256 drew as TextOutW of its byte read in 1252, never in
/// 437; U+2022 is 149). `bitmap_glyph` and `bitmap_glyph_char` are the
/// two ways across, for every caller.
fn face_name(font: &LogFont) -> String {
    let name: Vec<u8> = font.face.iter().copied().take_while(|&b| b != 0).collect();
    String::from_utf8_lossy(&name).to_ascii_lowercase()
}

/// Terminal's strike for the LOGFONT (`LogFont::fixed_stretch`, the one
/// Windows' mapper gives): its cell as drawn, the strike's times the
/// stretch up; None for another face.
pub fn terminal_strike(font: &LogFont) -> Option<i32> {
    terminal(font).map(|(_, stretch)| stretch.strike.cell * stretch.up)
}

/// Terminal's strike and stretch for the LOGFONT; None for another face.
fn terminal(font: &LogFont) -> Option<(&'static super::fixed::TerminalStrike, super::strikes::Stretch)> {
    if face_name(font) != "terminal" {
        return None;
    }
    let stretch = font.fixed_stretch().unwrap_or_else(|| super::fixed::pick_terminal(font.height, font.width, font.weight >= 600, font.quality != 2));
    Some((super::fixed::terminal_strike(stretch.strike), stretch))
}

/// Terminal's TEXTMETRICA first, last, default and break characters for
/// the LOGFONT (`fixed::TERMINAL`: 0 255 96 0 in its strikes of 6, 8 and
/// 16, 1 254 32 32 in its 12 by 8 and the strikes of their file, 0 255 31
/// 31 in its 12 by 5 and 7 and its 18; round def1395 and fix1455b).
fn terminal_chars(font: &LogFont) -> Option<[u8; 4]> {
    terminal(font).map(|(t, _)| t.chars)
}

/// The glyph a bitmap face draws a character it lacks as, the face's
/// tmDefaultChar's: MS Sans Serif's is its byte 0x81 (129), System's,
/// MS Serif's, Courier's, Fixedsys' and Small Fonts' their 0x80 (128;
/// their tmDefaultChar is the euro sign, U+20AC, ScriptGetCMap giving
/// it 128 and S_FALSE). Terminal's is its own at each strike
/// (`terminal_chars`): 96, 31, or 288 (the space, 32, and 256) where
/// TEXTMETRIC gives 32 (#1423; GDI's default character is its low byte).
/// Courier's strike of 25 has '@' (64: raster1290.c round def1395,
/// #1395, at lfHeight 25; its 13, 16 and 20 have 128).
pub fn bitmap_default(font: &LogFont) -> u16 {
    match terminal_chars(font) {
        Some([_, _, 32, _]) => 288,
        Some([_, _, default, _]) => u16::from(default),
        None if matches!(face_name(font).as_str(), "ms sans serif" | "helv") => 129,
        None if face_name(font) == "courier" && font.fixed_stretch().is_some_and(|s| s.strike.cell == 25) => 64,
        None => 128,
    }
}

/// TEXTMETRIC's tmBreakChar of a bitmap face: the space, but Terminal's
/// own (`terminal_chars`).
pub(crate) fn bitmap_break(font: &LogFont) -> u8 {
    terminal_chars(font).map_or(0x20, |c| c[3])
}

/// The first byte a bitmap face has (tmFirstChar): Terminal's 0, 1 in
/// its 12 by 8 and the strikes of their file; the ANSI faces' the space.
pub(crate) fn bitmap_first(font: &LogFont) -> u8 {
    terminal_chars(font).map_or(0x20, |c| c[0])
}

/// The last byte GDI draws of a bitmap face: 254 in Terminal's 12 by 8
/// and the strikes of their file (on Windows, #1442: at 12 pixels
/// GetGlyphIndicesW marks U+00FF missing and glyph 255 draws as the
/// default character, the blank, although Uniscribe's ScriptGetCMap gives
/// it 255), 255 in the others.
pub(crate) fn bitmap_last(font: &LogFont) -> u8 {
    terminal_chars(font).map_or(0xFF, |c| c[1])
}

/// Whether the face is Terminal, the OEM one.
pub fn bitmap_oem(font: &LogFont) -> bool {
    terminal_strike(font).is_some()
}

/// A character's glyph in a bitmap face: its byte, None where the face
/// lacks it (not in the code page, or under the face's first byte: on
/// Windows U+0007 is missing in the ANSI faces and glyph 7 in Terminal,
/// #1442). ScriptGetCMap, ScriptShape and GetGlyphIndicesW give it.
pub fn bitmap_glyph(font: &LogFont, code: u32) -> Option<u16> {
    bitmap_byte(code).filter(|&b| b >= bitmap_first(font)).map(u16::from)
}

/// The character a bitmap face's glyph under 256 draws and measures as
/// (`bitmap_glyph` back): the byte's in the code page, or the face's
/// default character for a byte it has no glyph of (under its first
/// byte, or one the code page leaves undefined in an ANSI face: glyphs
/// 0, 7, 31, 129 and 141 drew and advanced as the default glyph on
/// Windows, #1442). None for a glyph of 256 or more, which no face has:
/// Windows draws it as the default character (`bitmap_drawn_char`) but
/// ScriptPlace advances it by the space's width.
pub fn bitmap_glyph_char(font: &LogFont, glyph: u16) -> Option<u16> {
    let byte = u8::try_from(glyph).ok()?;
    let lacks = byte < bitmap_first(font) || byte > bitmap_last(font) || (!bitmap_oem(font) && matches!(byte, 0x81 | 0x8D | 0x8F | 0x90 | 0x9D));
    let byte = if lacks { bitmap_default(font) as u8 } else { byte };
    // (MS Sans Serif's default glyph is drawn as its 0x95, the same
    // pixels: its byte 0x81 draws nothing, #1513.)
    let byte = if byte == DEFAULT_BYTE && !bitmap_oem(font) { 0x95 } else { byte };
    unicode::ansi_to_wide(&[byte]).first().copied()
}

/// The character any glyph of a bitmap face draws as (ScriptTextOut,
/// ExtTextOutW with ETO_GLYPH_INDEX) and GetCharWidthI measures: one of
/// 256 or more is the face's default character (on Windows glyphs 256,
/// 288, 300, 1000, 8226 and 65535 drew as it in every face, #1442).
pub fn bitmap_drawn_char(font: &LogFont, glyph: u16) -> u16 {
    bitmap_glyph_char(font, glyph).or_else(|| bitmap_glyph_char(font, bitmap_default(font) & 0xFF)).unwrap_or(0x20)
}

/// Whether wide text has a character the bitmap faces lack.
pub fn lacks(units: &[u16]) -> bool {
    fontlink::code_points(units).into_iter().any(|(_, code)| bitmap_byte(code).is_none())
}

/// The byte `face` draws a character as in a line of `lf`, None where the
/// line takes it from TrueType: a character the bitmap faces lack, or,
/// where `lf` is no raster font on Windows (OTW's own text, `FaceLine`:
/// captions, the menu bar), one the face
/// draws as its default character. Those fonts are TrueType on Windows
/// and have the character: the caption font, Segoe UI, has U+2022
/// (bmp1980.cpp, #1980: GetGlyphIndicesW 0x0087), which OTW's regular
/// faces keep at 0x95 as MS Sans Serif's bar (`gfx::default_glyph`; the
/// faces of 16 and 20 have the bar at ƒ, ˆ and ˜ too), and the System
/// face draws most of 0x80-0x9F so (#1989).
pub fn face_byte(face: &FontFace, lf: &LogFont, code: u32) -> Option<u8> {
    let byte = bitmap_byte(code)?;
    if !(0x80..=0x9F).contains(&byte) || lf.raster() {
        return Some(byte);
    }
    let (glyph, default) = (face.glyph(byte), face.default_glyph());
    (glyph.advance != default.advance || glyph.bits != default.bits).then_some(byte)
}

/// Whether a line of `lf` in `face` takes a character from TrueType
/// (`face_byte`).
fn face_lacks(face: &FontFace, lf: &LogFont, units: &[u16]) -> bool {
    fontlink::code_points(units).into_iter().any(|(_, code)| face_byte(face, lf, code).is_none())
}

/// The bitmap faces' default character: what GDI draws a character a
/// raster font lacks as where it does not link the line (`gdi_links`).
/// OTW's faces have it at 0x81, a byte Windows-1252 leaves undefined
/// (Wine's MS Sans Serif and System draw a bar there): 3 pixels wide in
/// the 13 pixel face and 4 in the System font's, as Windows' MS Sans
/// Serif and System draw theirs (raster1290.c, #1290; Windows' MS Sans
/// Serif's is its 0x81, System's, Courier's, MS Serif's and Fixedsys'
/// their 0x80). The byte the glyph is drawn at in `FontFace::as_default`;
/// in the face itself it is `FontFace::default_glyph`, the byte 0x81
/// drawing nothing as on Windows (#1513).
pub const DEFAULT_BYTE: u8 = 0x81;

/// Whether TextOutW, ExtTextOutW (with `options`) and the text extents
/// link a line in this font: take the characters it lacks from the fonts
/// linked to it (`layout`) rather than draw each as the default character
/// (`layout_unlinked`). Measured on Windows (raster1290.c, #1290, runs
/// 51070809830, 51071462571 and 51071833975, Server 2025 and 2022): a
/// raster font (System, MS Sans Serif, Courier, MS Serif, Fixedsys)
/// links a line only when it has a character of `links::LINKING` (CJK,
/// arrows, most symbols, the complex scripts, the controls), and then
/// every character it lacks, Greek and Cyrillic too ("Ab αβγ cd" in MS
/// Sans Serif's cell of 16: 9 8 3 4 4 4 3 7 8, the alphas the default
/// character; "Ab α 漢 cd": the alpha 9, linked); with
/// ETO_IGNORELANGUAGE never, nor with ETO_PDY (which Windows draws as
/// ETO_IGNORELANGUAGE, #829), nor in Terminal. A font that is TrueType on
/// Windows always links.
pub fn gdi_links(lf: &LogFont, units: &[u16], options: u32) -> bool {
    if !lf.raster() {
        return true;
    }
    if options & (lpk::ETO_IGNORELANGUAGE | ttfont::ETO_PDY) != 0 || unicode::ansi_to_string(&lf.face).trim().eq_ignore_ascii_case("Terminal") {
        return false;
    }
    fontlink::code_points(units).into_iter().any(|(_, code)| links::links(code))
}

/// `units` in `face` with each character it lacks as its default
/// character (`DEFAULT_BYTE`), as GDI lays out a raster font's line it
/// does not link (`gdi_links`): a surrogate pair is one.
pub fn layout_unlinked(face: &FontFace, char_extra: i32, units: &[u16]) -> Mixed {
    let mut mixed = Mixed { fonts: Vec::new(), pieces: Vec::new(), starts: Vec::new(), advances: Vec::new(), units: units.len(), shaped: None, rises: Vec::new() };
    for (start, code) in fontlink::code_points(units) {
        mixed.starts.push(start);
        match bitmap_byte(code) {
            Some(byte) => {
                mixed.pieces.push(Piece::Bitmap(byte));
                mixed.advances.push(face.advance(byte) + char_extra);
            }
            None => {
                mixed.pieces.push(Piece::Default);
                mixed.advances.push(face.default_glyph().advance + char_extra);
            }
        }
    }
    mixed
}

/// What a character of the line is drawn with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece {
    /// The bitmap face's glyph of this byte.
    Bitmap(u8),
    /// The bitmap face's default glyph (`FontFace::default_glyph`), what a
    /// character it lacks is drawn as: not any byte's, for the bytes
    /// Windows leaves undefined draw nothing (#1513).
    Default,
    /// A TrueType glyph: of `Mixed::fonts[font]`.
    Outline { font: usize, glyph: u16 },
    /// Nothing (a joiner or selector no font draws).
    Nothing,
}

/// A line laid out: each character's piece, the code unit it starts at
/// and its advance (SetTextCharacterExtra's space included). A shaped
/// line's pieces are its glyphs from left to right, each starting at its
/// cluster's first code unit.
pub struct Mixed {
    pub fonts: Vec<Font>,
    pub pieces: Vec<Piece>,
    pub starts: Vec<usize>,
    pub advances: Vec<i32>,
    /// The code units laid out.
    pub units: usize,
    /// A shaped line's: each piece's GOFFSET (du, dv up), and each code
    /// unit's logical width.
    pub shaped: Option<(Vec<(i32, i32)>, Vec<i32>)>,
    /// ExtTextOut's ETO_PDY: how far up the pen moves after each piece
    /// (empty: nowhere).
    pub rises: Vec<i32>,
}

impl Mixed {
    pub fn width(&self) -> i32 {
        self.advances.iter().sum()
    }

    /// Each code unit's advance (the second of a surrogate pair: none), as
    /// GetTextExtentExPoint and GetCharacterPlacement report them.
    pub fn unit_advances(&self) -> Vec<i32> {
        if let Some((_, widths)) = &self.shaped {
            return widths.clone();
        }
        let mut out = vec![0; self.units];
        for (&start, &advance) in self.starts.iter().zip(&self.advances) {
            out[start] = advance;
        }
        out
    }
}

/// The TrueType font the characters `face` lacks start from: DejaVu Sans,
/// its cell the face's, upright or italic and bold as the font asks.
pub fn fallback_logfont(face: &FontFace, lf: &LogFont) -> LogFont {
    LogFont {
        height: face.height,
        width: 0,
        escapement: 0,
        weight: if face.bold || face.heavy || lf.weight >= 600 { 700 } else { 400 },
        italic: lf.italic,
        underline: false,
        strike: false,
        charset: 0,
        pitch: 0,
        quality: lf.quality,
        orientation: 0,
        out_precision: 0,
        clip_precision: 0,
        face: FIRST.as_bytes().to_vec(),
    }
}

/// `units` laid out in `face`, what it lacks from TrueType (`FIRST` and
/// the fonts linked to it).
pub fn layout(ctx: &ApiContext, face: &FontFace, lf: &LogFont, char_extra: i32, units: &[u16]) -> Mixed {
    layout_as(ctx, face, lf, char_extra, units, true)
}

/// `layout`; unless `shape`, a line with a complex script is left as it is
/// (ETO_IGNORELANGUAGE: characters in their order, a glyph each).
pub fn layout_as(ctx: &ApiContext, face: &FontFace, lf: &LogFont, char_extra: i32, units: &[u16], shape: bool) -> Mixed {
    layout_dir(ctx, face, lf, char_extra, units, shape.then_some(false))
}

/// `layout` in a paragraph of this direction (`Some(true)`: right to
/// left, ETO_RTLREADING); None: unshaped (`layout_as`).
pub fn layout_dir(ctx: &ApiContext, face: &FontFace, lf: &LogFont, char_extra: i32, units: &[u16], dir: Option<bool>) -> Mixed {
    layout_dir_dx(ctx, face, lf, char_extra, units, dir, None)
}

/// `layout_dir` with ExtTextOut's lpDx (each code unit's advance), given
/// to a shaped line's clusters (a glyph the face keeps at lpDx's width
/// too, not the face's advance).
#[allow(clippy::too_many_arguments)]
pub fn layout_dir_dx(ctx: &ApiContext, face: &FontFace, lf: &LogFont, char_extra: i32, units: &[u16], dir: Option<bool>, dx: Option<&[i32]>) -> Mixed {
    layout_linked(face, lf, char_extra, units, dir, dx, |fallback| {
        let base = Font::realize(&ctx.shared.borrow().ttfont, fallback)?;
        Some(ttfont::link_with(ctx, fallback, &base, units, true))
    })
}

/// `layout` by code that holds the process's state (a window frame
/// painted under its lock, #727): the linked fonts read while holding it.
pub fn layout_in(shared: &crate::win32::SharedState, face: &FontFace, lf: &LogFont, char_extra: i32, units: &[u16]) -> Mixed {
    layout_linked(face, lf, char_extra, units, Some(false), None, |fallback| {
        let base = Font::realize(&shared.ttfont, fallback)?;
        Some(ttfont::link_text_as(crate::win32::fonts::db(), &shared.ttfont, fallback, &base, units, true))
    })
}

#[allow(clippy::too_many_arguments)]
fn layout_linked(face: &FontFace, lf: &LogFont, char_extra: i32, units: &[u16], dir: Option<bool>, dx: Option<&[i32]>, link: impl FnOnce(&LogFont) -> Option<ttfont::Linked>) -> Mixed {
    let points = fontlink::code_points(units);
    let mut mixed = Mixed { fonts: Vec::new(), pieces: Vec::new(), starts: Vec::new(), advances: Vec::new(), units: units.len(), shaped: None, rises: Vec::new() };
    let fallback = fallback_logfont(face, lf);
    // (A right-to-left paragraph of the face's own characters is ordered
    // too when it has one that is no letter, #817: `lpk::needs_line`.)
    let reorders = dir == Some(true) && lpk::rtl_paragraph_reorders(units);
    let linked = (face_lacks(face, lf, units) || reorders).then(|| link(&fallback)).flatten();
    if let Some(linked) = &linked {
        mixed.fonts = linked.fonts.clone();
        if let Some(line) = dir.and_then(|rtl| lpk::shape(linked, units, rtl, dx)) {
            return shaped(face, lf, char_extra, units, linked, line, dx.is_some());
        }
    }
    for (k, &(start, code)) in points.iter().enumerate() {
        mixed.starts.push(start);
        if let Some(byte) = face_byte(face, lf, code).or_else(|| bitmap_byte(code).filter(|_| linked.is_none())) {
            mixed.pieces.push(Piece::Bitmap(byte));
            mixed.advances.push(face.advance(byte) + char_extra);
            continue;
        }
        let Some(g) = linked.as_ref().map(|l| l.glyphs[k]) else {
            // No TrueType font at all: the face's '?' cell.
            mixed.pieces.push(Piece::Bitmap(b'?'));
            mixed.advances.push(face.advance(b'?') + char_extra);
            continue;
        };
        if !g.visible {
            mixed.pieces.push(Piece::Nothing);
            mixed.advances.push(0);
            continue;
        }
        mixed.pieces.push(Piece::Outline { font: g.font, glyph: g.glyph });
        mixed.advances.push(mixed.fonts[g.font].advance(g.glyph) + char_extra);
    }
    mixed
}

/// A shaped line (`lpk`) as pieces: a cluster of one character the face
/// has, still its own glyph and not moved, the face's byte at the face's
/// advance (`given`: lpDx's, the line's); every other glyph TrueType's,
/// where shaping put it.
#[allow(clippy::too_many_arguments)]
fn shaped(face: &FontFace, lf: &LogFont, char_extra: i32, units: &[u16], linked: &ttfont::Linked, line: lpk::Line, given: bool) -> Mixed {
    let mut widths = line.widths.clone();
    let mut mixed = Mixed { fonts: line.fonts.clone(), pieces: Vec::new(), starts: line.owners.clone(), advances: Vec::new(), units: units.len(), shaped: None, rises: line.rises.clone() };
    let points = fontlink::code_points(units);
    for (g, (&glyph, &owner)) in line.glyphs.iter().zip(&line.owners).enumerate() {
        // The cluster's code units: to the next cluster's first.
        let end = line.owners.iter().copied().filter(|&o| o > owner).min().unwrap_or(units.len());
        let alone = line.owners.iter().filter(|&&o| o == owner).count() == 1;
        let point = points.iter().position(|&(start, _)| start == owner);
        let own = point.filter(|&k| {
            let next = points.get(k + 1).map_or(units.len(), |p| p.0);
            alone && next == end && line.offsets[g] == (0, 0)
        });
        match own.and_then(|k| own_code(linked, k, points[k].1, glyph)).and_then(|code| face_byte(face, lf, code)) {
            Some(byte) => {
                let advance = if given { line.advances[g] } else { face.advance(byte) + char_extra };
                widths[owner] = advance;
                mixed.pieces.push(Piece::Bitmap(byte));
                mixed.advances.push(advance);
            }
            None if !glyph.visible => {
                mixed.pieces.push(Piece::Nothing);
                mixed.advances.push(line.advances[g]);
            }
            None => {
                mixed.pieces.push(Piece::Outline { font: glyph.font, glyph: glyph.glyph });
                mixed.advances.push(line.advances[g]);
            }
        }
    }
    mixed.shaped = Some((line.offsets, widths));
    mixed
}

/// The character a shaped line's glyph of character `k` (`code`) still
/// is: the character itself, or the bracket a right-to-left run mirrors
/// it to (the face draws that one: Windows' System font draws "(abc)"
/// of a right-to-left paragraph as "(abc)", run 50315332375); None for
/// any other glyph.
fn own_code(linked: &ttfont::Linked, k: usize, code: u32, glyph: ttfont::LinkedGlyph) -> Option<u32> {
    let was = *linked.glyphs.get(k)?;
    if was == glyph {
        return Some(code);
    }
    let mirror = mirror_of(code)?;
    (glyph.font == was.font && linked.fonts.get(glyph.font)?.glyph(mirror) == glyph.glyph).then_some(mirror)
}

/// The bracket of the bitmap faces' characters a right-to-left run
/// draws in place of this one.
pub fn mirror_of(code: u32) -> Option<u32> {
    const PAIRS: [(u32, u32); 5] = [(0x28, 0x29), (0x3C, 0x3E), (0x5B, 0x5D), (0x7B, 0x7D), (0xAB, 0xBB)];
    PAIRS.iter().find_map(|&(a, b)| if code == a { Some(b) } else if code == b { Some(a) } else { None })
}

/// The DC's raster font on the device (`LogFont::on_device`, #1255: its
/// bitmap face the one MM_TEXT picks at the device height) and the DC's
/// attributes. A line is laid out and drawn there in device pixels, the
/// characters the face lacks in TrueType made at the face's device cell
/// (`fallback_logfont`), and measured in logical units by scaling the
/// device places back (`logical`). Where a logical unit is a pixel it
/// is the DC's font as it was.
fn dc_face(ctx: &ApiContext, hdc: u32) -> Option<(DeviceFont, DcAttrs)> {
    let shared = ctx.shared.borrow();
    let attrs = shared.gdi.dcs.get(&hdc)?.attrs.clone();
    Some((shared.gdi.dc_raster(&attrs), attrs))
}

/// SetTextCharacterExtra's logical space in device pixels.
fn device_extra(raster: &DeviceFont, char_extra: i32) -> i32 {
    raster.device_advances(&[char_extra])[0]
}

/// A line laid out on the device (`dc_face`) in logical units: each
/// place along it the device place scaled back, halves up, so its width
/// is the device width scaled back as a whole, as GetTextExtentPoint32
/// gives a raster font's line (#1255) and Windows the line with a linked
/// run (hfont1270.c, #1270: MS Sans Serif with no height where two
/// device pixels are a logical unit, "Ab 漢字 cd" 34 of MM_TEXT's 68).
fn logical(raster: &DeviceFont, mut mixed: Mixed) -> Mixed {
    mixed.advances = raster.logical_advances(&mixed.advances);
    if let Some((_, widths)) = &mut mixed.shaped {
        *widths = raster.logical_advances(widths);
    }
    mixed
}

/// `units` laid out in the DC's bitmap face, in logical units, and the
/// face on the device.
pub fn layout_on_dc(ctx: &ApiContext, hdc: u32, units: &[u16]) -> Option<(Mixed, DeviceFont)> {
    layout_on_dc_as(ctx, hdc, units, true)
}

/// `layout_on_dc`, shaped or not (`layout_as`).
pub fn layout_on_dc_as(ctx: &ApiContext, hdc: u32, units: &[u16], shape: bool) -> Option<(Mixed, DeviceFont)> {
    layout_on_dc_dir(ctx, hdc, units, shape.then_some(false))
}

/// `layout_on_dc` in a paragraph of this direction (`layout_dir`).
pub fn layout_on_dc_dir(ctx: &ApiContext, hdc: u32, units: &[u16], dir: Option<bool>) -> Option<(Mixed, DeviceFont)> {
    let (raster, attrs) = dc_face(ctx, hdc)?;
    let mixed = layout_dir(ctx, raster.face, &raster.font, device_extra(&raster, attrs.char_extra), units, dir);
    Some((logical(&raster, mixed), raster))
}

/// The DC's bitmap face as the DC realizes it now (on its device, at
/// its mapping): what a SCRIPT_CACHE first used on the DC keeps and
/// measures with from then on, whatever DC, state or font it is used
/// with (usp1289.exe 1376, #1376).
pub fn raster_on_dc(ctx: &ApiContext, hdc: u32) -> Option<DeviceFont> {
    dc_face(ctx, hdc).map(|(raster, _)| raster)
}

/// Each code unit's advance in a realized bitmap face (`raster_on_dc`),
/// unshaped, each device advance scaled back to logical units on its
/// own, halves up (not the line's places, `logical`): what ScriptPlace
/// gives a raster font's glyphs on a scaled DC (usp1289.c, #1289: MS
/// Sans Serif's "Ab cd" where two device pixels are a unit 5 4 2 4 4, of
/// 9 8 3 7 8), then their places snapped to the device's pixels
/// (`DeviceFont::snapped_advances`, #1366: where a unit is 2/3 of a
/// pixel the same "Ab cd" is 14 12 6 10 12, of 14 12 5 11 12). With no
/// SetTextCharacterExtra: ScriptPlace leaves it out (#1376, "Ab cd" 9 8
/// 3 7 8 with an extra of 3).
pub fn each_advance_in(ctx: &ApiContext, raster: &DeviceFont, units: &[u16]) -> Vec<i32> {
    let mixed = layout_dir(ctx, raster.face, &raster.font, 0, units, None);
    let each: Vec<i32> = mixed.unit_advances().into_iter().map(|a| raster.logical_x(a)).collect();
    raster.snapped_advances(&each)
}

/// The TrueType fonts a bitmap face's line is shaped in: DejaVu Sans
/// (`fallback_logfont`, at the face's device cell) and the fonts linked
/// to it, for `units`.
pub fn fallback_linked(ctx: &ApiContext, hdc: u32, units: &[u16]) -> Option<ttfont::Linked> {
    let (raster, _) = dc_face(ctx, hdc)?;
    let fallback = fallback_logfont(raster.face, &raster.font);
    let base = Font::realize(&ctx.shared.borrow().ttfont, &fallback)?;
    Some(ttfont::link_with(ctx, &fallback, &base, units, true))
}

/// A line with a complex script on a bitmap face's DC shaped as TextOutW
/// draws it (`layout_dir`): the shaped line, the advances and logical
/// widths those of what is drawn (a character the face keeps at the
/// face's advance), in logical units. None when it needs no shaping.
pub fn line_on_dc(ctx: &ApiContext, hdc: u32, units: &[u16], how: &lpk::Shaping) -> Option<lpk::Line> {
    if !lpk::needs_line(units, how) {
        return None;
    }
    let (raster, attrs) = dc_face(ctx, hdc)?;
    let linked = fallback_linked(ctx, hdc, units)?;
    let mut line = lpk::shape_with(&linked, units, how)?;
    let mixed = logical(&raster, shaped(raster.face, &raster.font, device_extra(&raster, attrs.char_extra), units, &linked, line.clone(), false));
    line.advances = mixed.advances;
    if let Some((_, widths)) = mixed.shaped {
        line.widths = widths;
    }
    Some(line)
}

/// Whether a glyph of a line shaped in the TrueType fallback stays the
/// bitmap face's: a cluster of one character the face has, still that
/// character's own glyph (`own`), not moved. The face's byte for it.
pub fn kept_byte(code: u32, alone: bool, own: bool, offset: (i32, i32)) -> Option<u8> {
    if alone && own && offset == (0, 0) { bitmap_byte(code) } else { None }
}

/// Each code unit's advance in the DC's bitmap face and its cell height,
/// in logical units.
pub fn advances_on_dc(ctx: &ApiContext, hdc: u32, units: &[u16]) -> Option<(Vec<i32>, i32)> {
    let (mixed, raster) = layout_on_dc(ctx, hdc, units)?;
    Some((mixed.unit_advances(), raster.cell().0))
}

/// Whether GDI draws `units` on a DC in `raster` without linking them
/// (`gdi_links`), each character the face lacks its default character:
/// a line with one, in a direction (`dir`, `layout_dir`) that does not
/// reorder it.
fn unlinked(raster: &DeviceFont, units: &[u16], options: u32, dir: Option<bool>) -> bool {
    lacks(units) && !gdi_links(&raster.font, units, options) && !(dir == Some(true) && lpk::rtl_paragraph_reorders(units))
}

/// Each code unit's advance and the cell height, in logical units, as
/// GetTextExtentPoint32W and GetTextExtentExPointW measure `units` in the
/// DC's bitmap face: `advances_on_dc`, or each character the face lacks
/// the default character's where GDI does not link the line
/// (`gdi_links`).
pub fn gdi_advances_on_dc(ctx: &ApiContext, hdc: u32, units: &[u16]) -> Option<(Vec<i32>, i32)> {
    let (raster, attrs) = dc_face(ctx, hdc)?;
    if !unlinked(&raster, units, 0, None) {
        return advances_on_dc(ctx, hdc, units);
    }
    let mixed = logical(&raster, layout_unlinked(raster.face, device_extra(&raster, attrs.char_extra), units));
    Some((mixed.unit_advances(), raster.cell().0))
}

/// Draw a laid out line, its cell's top left at device (x, y), each
/// piece `step` after the one before (its advance, or lpDx's).
#[allow(clippy::too_many_arguments)]
pub fn draw(target: &mut Target<'_>, face: &FontFace, mixed: &Mixed, x: i32, y: i32, steps: &[i32], color: gfx::Rgb, antialias: bool) {
    let mut pen = x;
    // ETO_PDY: the pen moved up after a piece (`Mixed::rises`).
    let mut lift = 0;
    let mut as_default = None;
    for (k, (piece, &step)) in mixed.pieces.iter().zip(steps).enumerate() {
        let (y, baseline) = (y - lift, (y - lift + face.ascent) as f32);
        match *piece {
            Piece::Bitmap(byte) => {
                gfx::draw_text(target, face, pen, y, &[byte], color, false);
            }
            Piece::Default => {
                gfx::draw_text(target, as_default.get_or_insert_with(|| face.as_default()), pen, y, &[DEFAULT_BYTE], color, false);
            }
            Piece::Outline { font, glyph } => {
                // A shaped glyph's GOFFSET moves it (dv up).
                let (du, dv) = mixed.shaped.as_ref().and_then(|(offsets, _)| offsets.get(k).copied()).unwrap_or((0, 0));
                let contours = ttfont::glyph_at(&mixed.fonts[font], glyph, (pen + du) as f32, baseline - dv as f32);
                ttfont::each_coverage(&contours, |px, py, alpha| {
                    if alpha == 0 || !target.clip.contains(px, py) {
                        return;
                    }
                    let value = if !antialias || alpha == 255 {
                        if !antialias && alpha < 128 {
                            return;
                        }
                        color
                    } else {
                        let Some(under) = target.surface.get(px, py) else { return };
                        let a = alpha as u32;
                        let mix = |shift: u32| ((((color >> shift) & 0xFF) * a + ((under >> shift) & 0xFF) * (255 - a) + 127) / 255) << shift;
                        mix(16) | mix(8) | mix(0)
                    };
                    target.surface.put(px, py, value);
                });
            }
            Piece::Nothing => {}
        }
        pen += step;
        lift += mixed.rises.get(k).copied().unwrap_or(0);
    }
}

/// ExtTextOutW (and TextOutW) in the DC's bitmap face with text past it:
/// aligned, filled and clipped as the face's own text is (`gdi`'s
/// ExtTextOutA), `dx` per code unit.
#[allow(clippy::too_many_arguments)]
pub fn text_out(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, options: u32, rect: Option<Rect>, units: &[u16], dx: Option<&[i32]>) -> u32 {
    out(ctx, memory, hdc, x, y, options, rect, units, dx, true, false)
}

/// GDI's own ExtTextOutW and TextOutW: `text_out`, a line GDI does not
/// link (`gdi_links`) with each character the face lacks drawn as its
/// default character.
#[allow(clippy::too_many_arguments)]
pub fn gdi_text_out(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, options: u32, rect: Option<Rect>, units: &[u16], dx: Option<&[i32]>) -> u32 {
    out(ctx, memory, hdc, x, y, options, rect, units, dx, true, true)
}

/// A line of USER's text functions (DrawTextW) at a logical point, the
/// top left of its cell, whatever the DC's alignment; clipped to `clip`.
pub fn line(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, units: &[u16], clip: Option<Rect>) {
    line_dir(ctx, memory, hdc, x, y, units, clip, false);
}

/// `line` in a paragraph right to left when `rtl` (DT_RTLREADING).
#[allow(clippy::too_many_arguments)]
pub fn line_dir(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, units: &[u16], clip: Option<Rect>, rtl: bool) {
    let mut options = if clip.is_some() { ttfont::ETO_CLIPPED } else { 0 };
    if rtl {
        options |= lpk::ETO_RTLREADING;
    }
    out(ctx, memory, hdc, x, y, options, clip, units, None, false, false);
}

/// (`gdi`: GDI's own call, which may leave the line unlinked.)
#[allow(clippy::too_many_arguments)]
fn out(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, options: u32, rect: Option<Rect>, units: &[u16], dx: Option<&[i32]>, aligned: bool, gdi: bool) -> u32 {
    // ETO_RTLREADING, or the DC's TA_RTLREADING where it is aligned.
    let Some((raster, attrs)) = dc_face(ctx, hdc) else { return 0 };
    let align = if aligned { attrs.text_align } else { 0 };
    // (Plain text on a mirrored DC is `rtlrun`'s, not ordered here too:
    // #843, #817.)
    let dir = lpk::direction(options, align).map(|rtl| super::rtlrun::reading(attrs.mirrored(), rtl, units));
    let pdy = options & ttfont::ETO_PDY != 0;
    let given = dx.map(|dx| dx.iter().step_by(if pdy { 2 } else { 1 }).sum());
    // Laid out and drawn on the device (`dc_face`), lpDx's logical
    // places there (as a raster font's own text, #1255; ETO_PDY's rises
    // as they are).
    // (Where a logical unit is not a whole pixel along the run, Windows'
    // places: `gdi::raster_places`, #1391.)
    let places = dx.and_then(|dx| super::raster_places(&attrs, raster.across, align, dx, pdy));
    let dx = match &places {
        Some(p) => Some(super::placed_steps(p)),
        None => dx.map(|dx| device_dx(&raster, dx, pdy)),
    };
    // (Without lpDx the extra after each piece is its running sum
    // scaled: `DeviceFont::extra_steps`, #1499.)
    let running = dx.is_none() && raster.across != 1.0;
    let extra = if running { 0 } else { device_extra(&raster, attrs.char_extra) };
    let (mut mixed, mut steps) = if gdi && unlinked(&raster, units, options, dir) {
        with_dx(layout_unlinked(raster.face, extra, units), units, dx.as_deref(), pdy)
    } else {
        laid_with_dx(ctx, raster.face, &raster.font, extra, units, dir, dx.as_deref(), pdy)
    };
    if running {
        for (k, more) in raster.extra_steps(attrs.char_extra, steps.len()).into_iter().enumerate() {
            steps[k] += more;
            if let Some(advance) = mixed.advances.get_mut(k) {
                *advance += more;
            }
        }
    }
    draw_placed(ctx, memory, hdc, (x, y), options, rect, &mixed, raster.face, &steps, aligned, (places.as_ref(), given))
}

/// ExtTextOut's logical lpDx (ETO_PDY's pairs when `pdy`) with each x
/// the character's logical place along the page in device pixels
/// (`DeviceFont::device_advances`).
fn device_dx(raster: &DeviceFont, dx: &[i32], pdy: bool) -> Vec<i32> {
    if !pdy {
        return raster.device_advances(dx);
    }
    let xs: Vec<i32> = dx.iter().step_by(2).copied().collect();
    let mut out = dx.to_vec();
    for (k, x) in raster.device_advances(&xs).into_iter().enumerate() {
        out[2 * k] = x;
    }
    out
}

/// A line laid out for ExtTextOutW with lpDx (`pdy`: ETO_PDY's pairs, x
/// and y up, per code unit): the pieces and each one's step. A shaped
/// line's clusters take the x's (`layout_dir_dx`) and rise by the sum
/// of their characters' y after their last glyph (`Line::set_rises`);
/// an unshaped one's pieces take their characters' sums.
#[allow(clippy::too_many_arguments)]
pub fn laid_with_dx(ctx: &ApiContext, face: &FontFace, lf: &LogFont, char_extra: i32, units: &[u16], dir: Option<bool>, dx: Option<&[i32]>, pdy: bool) -> (Mixed, Vec<i32>) {
    let (xs, ys): (Option<Vec<i32>>, Vec<i32>) = match dx {
        Some(dx) if pdy => (Some(dx.iter().step_by(2).copied().collect()), dx.iter().skip(1).step_by(2).copied().collect()),
        Some(dx) => (Some(dx.to_vec()), Vec::new()),
        None => (None, Vec::new()),
    };
    let mut mixed = layout_dir_dx(ctx, face, lf, char_extra, units, dir, xs.as_deref());
    if mixed.shaped.is_some() {
        if !ys.is_empty() {
            let glyph = ttfont::LinkedGlyph { font: 0, glyph: 0, visible: true };
            let mut line = lpk::Line { glyphs: vec![glyph; mixed.starts.len()], owners: mixed.starts.clone(), ..lpk::Line::default() };
            line.set_rises(&ys);
            mixed.rises = line.rises;
        }
        let steps = mixed.advances.clone();
        return (mixed, steps);
    }
    with_dx(mixed, units, dx, pdy)
}

/// An unshaped line's pieces and each one's step: its advance, or the
/// sum of its characters' lpDx (`laid_with_dx`).
fn with_dx(mut mixed: Mixed, units: &[u16], dx: Option<&[i32]>, pdy: bool) -> (Mixed, Vec<i32>) {
    let Some(dx) = dx else {
        let steps = mixed.advances.clone();
        return (mixed, steps);
    };
    let pairs = ttfont::glyph_dx(dx, &mixed.starts, units.len(), pdy);
    if pdy {
        mixed.rises = pairs.iter().skip(1).step_by(2).copied().collect();
        (mixed, pairs.iter().step_by(2).copied().collect())
    } else {
        (mixed, pairs)
    }
}

/// A line laid out (`Mixed`, in the DC's bitmap face on the device
/// `face`) drawn as ExtTextOutW draws it, each piece `steps` (device
/// pixels) after the one before:
/// aligned by the DC's alignment unless `aligned` is false (USER's text
/// is placed by its cell's top left), filled and clipped as ExtTextOut's
/// options say. Uniscribe's ScriptStringOut draws a raster font's glyphs
/// so. `given`: lpDx's sum (logical), where the steps are lpDx's; where
/// TA_UPDATECP leaves the position (`cp::after_text`).
#[allow(clippy::too_many_arguments)]
pub fn draw_laid(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, options: u32, rect: Option<Rect>, mixed: &Mixed, face: &FontFace, steps: &[i32], aligned: bool, given: Option<i32>) -> u32 {
    draw_placed(ctx, memory, hdc, (x, y), options, rect, mixed, face, steps, aligned, (None, given))
}

/// `draw_laid` where lpDx's `places` (`gdi::dx_places`) start the run
/// and size its cell. (`raster_places` gives none under TA_UPDATECP,
/// whose position is lpDx's `given` sum scaled exactly: `cp::after_text`.)
#[allow(clippy::too_many_arguments)]
fn draw_placed(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, (x, y): (i32, i32), options: u32, rect: Option<Rect>, mixed: &Mixed, face: &FontFace, steps: &[i32], aligned: bool, (places, given): (Option<&super::DxPlaces>, Option<i32>)) -> u32 {
    let width: i32 = steps.iter().sum();
    let mut new_pos = None;
    let reach = |dctx: &gdi::DrawCtx| {
        let at = if aligned && dctx.attrs.text_align & 1 != 0 { dctx.attrs.pos } else { (x, y) };
        // (The steps are device pixels already; a shaped glyph's offset
        // moves it from its place, and a glyph of a linked font may be as
        // large as two cells.)
        let moved = mixed.shaped.iter().flat_map(|(offsets, _)| offsets).fold((0, 0), |(a, b), &(u, v)| (i64::from(u).abs().max(a), i64::from(v).abs().max(b)));
        let (back, along) = dctx.raster_run_along(mixed.advances.iter().copied(), Some(steps), 1.0);
        let (sides, rises) = (moved.0 + 2 * i64::from(face.height), mixed.rises.iter().map(|&r| i64::from(r).abs()).sum::<i64>());
        dctx.raster_text_reach(face, at, (back + sides, along + sides), rises + moved.1 + i64::from(face.height), options, rect)
    };
    gdi::with_dc_in(ctx, memory, hdc, reach, |target, dctx| {
        let align = if aligned { dctx.attrs.text_align } else { 0 };
        let (lx, ly) = if align & 1 != 0 { dctx.attrs.pos } else { (x, y) };
        // (Left to right where a mirrored DC's run lies, #805.)
        let (sx, mut sy) = dctx.text_left(lx, ly, align, width);
        let (sx, cell) = places.map_or((sx, width), |p| (dctx.text_left(lx, ly, 0, 0).0 + p.start, super::placed_cell(p, &mixed.starts.iter().copied().zip(mixed.advances.iter().copied()).collect::<Vec<_>>())));
        match align & 24 {
            8 => sy -= face.height,
            24 => sy -= face.ascent,
            _ => {}
        }
        let opaque = rect.filter(|_| options & ttfont::ETO_OPAQUE != 0);
        if let Some(r) = opaque {
            target.fill_rect(dctx.rect_rounded(r.left, r.top, r.right, r.bottom), &gfx::Fill::Solid(dctx.bk_color()), gfx::R2_COPYPEN, (0, 0), dctx.mono);
        }
        let clip = match rect.filter(|_| options & ttfont::ETO_CLIPPED != 0) {
            Some(r) => target.clip.intersect_rect(&dctx.rect_rounded(r.left, r.top, r.right, r.bottom)),
            None => target.clip.clone(),
        };
        let mut sub = Target { surface: target.surface, clip: &clip };
        // (ExtTextOutA's background and lines, #1503: clipped as its run,
        // tmOverhang and a short lpDx's reach counted; `given`: the steps
        // are lpDx's.)
        let dx = given.map(|_| steps);
        super::raster_background(&mut sub, dctx, face, (sx, sy), width, dx, last_advance(mixed, face), Some(cell));
        draw(&mut sub, face, mixed, sx, sy, steps, dctx.text_color(), dctx.font.quality != 3);
        super::raster_lines(&mut sub, dctx, face, (sx, sy), width);
        if align & 1 != 0 {
            // (The steps are device pixels; lpDx's `given` sum logical.)
            let along = given.map_or(gdi::cp::Along::Device(width), gdi::cp::Along::Logical);
            let at = gdi::cp::after_text(&dctx.attrs, along, mixed.rises.iter().sum()).filter(|_| !steps.is_empty());
            new_pos = Some(at.unwrap_or_else(|| gdi::updated_pos(align, (lx, ly), dctx.raster.logical_x(width))));
        }
    });
    if let Some(pos) = new_pos {
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.pos = pos;
        }
    }
    1
}

/// The advance of a line's last piece as drawn (its own: a bitmap glyph
/// the face's, without SetTextCharacterExtra's extra), where an OPAQUE
/// background with lpDx reaches its end (`gdi::dx_reach`).
fn last_advance(mixed: &Mixed, face: &FontFace) -> i32 {
    match mixed.pieces.last() {
        Some(Piece::Bitmap(byte)) => face.advance(*byte),
        Some(Piece::Default) => face.default_glyph().advance,
        Some(_) => mixed.advances.last().copied().unwrap_or(0),
        None => 0,
    }
}

pub mod links;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod links_tests;
#[cfg(test)]
mod ui_tests;
