//! Uniscribe (`USP10.dll`, #718): the script processor programs draw
//! text through when GDI's TextOut is not enough — RichEdit, Scintilla's
//! GDI path, Chromium's and Firefox's old GDI back ends, many
//! line-of-business programs. Over OTW's GDI text (`ttfont`):
//!
//! * the string functions: ScriptStringAnalyse (SSA_GLYPHS, SSA_FALLBACK
//!   and SSA_LINK, SSA_BREAK, SSA_CLIP, SSA_TAB, SSA_PASSWORD, ANSI text
//!   by its character set; #795: SSA_FIT, SSA_HOTKEY, SSA_HIDEHOTKEY and
//!   SSA_HOTKEYONLY with DrawText's prefix underline, SSA_DZWG, piDx, the
//!   caller's SCRIPT_CONTROL and SCRIPT_STATE), ScriptStringOut (with a
//!   selection in the highlight colours), ScriptString_pSize, _pcOutChars and _pLogAttr,
//!   ScriptStringCPtoX and XtoCP, ScriptStringGetLogicalWidths,
//!   ScriptStringGetOrder, ScriptStringValidate and ScriptStringFree;
//! * the item chain: ScriptItemize, ScriptShape, ScriptPlace,
//!   ScriptTextOut, with SCRIPT_CACHEs (ScriptFreeCache,
//!   ScriptCacheGetHeight, ScriptGetFontProperties, ScriptGetCMap,
//!   ScriptGetGlyphABCWidth);
//! * the helpers: ScriptBreak, ScriptCPtoX, ScriptXtoCP,
//!   ScriptGetLogicalWidths, ScriptJustify, ScriptLayout, ScriptIsComplex,
//!   ScriptGetProperties, ScriptRecordDigitSubstitution and
//!   ScriptApplyDigitSubstitution.
//!
//! Items follow Wine's itemizer (dlls/gdi32/uniscribe, whose tests run
//! on Windows): its script numbers (SCRIPT_ANALYSIS::eScript indexes the
//! table ScriptGetProperties gives), Latin split from its digits and
//! punctuation, spaces kept with the item before them, a control
//! character an item of its own; with SCRIPT_CONTROL and SCRIPT_STATE,
//! by bidi levels too (`bidi::resolve`, shared with DirectWrite: the paragraph's
//! level, fOverrideDirection, fLegacyBidiClass, fMergeNeutralItems,
//! numbers at level 2, fDigitSubstitute's national digits), its items
//! laid out by ScriptLayout. Shaping starts with a glyph per character
//! from the font's cmap, a combining mark in the cluster before it, a
//! right-to-left item's glyphs reversed with mirrored brackets; then
//! OpenType (#794, `shaping` over `opentype`): the script's GSUB
//! features (Arabic's joining forms from Unicode's joining types,
//! `ccmp`, `rlig`, `liga`...) and its GPOS ones (`kern`, `mark`,
//! `mkmk`), a complex script the font cannot draw
//! USP_E_SCRIPT_NOT_IN_FONT. The OpenType calls: ScriptShapeOpenType and
//! ScriptPlaceOpenType (features per range of characters),
//! ScriptGetFontScriptTags, ScriptGetFontLanguageTags,
//! ScriptGetFontFeatureTags, ScriptGetFontAlternateGlyphs,
//! ScriptSubstituteSingleGlyph and ScriptPositionSingleGlyph.
//!
//! Glyphs come from the DC's font (as GDI realises it for TrueType,
//! `ttfont::dc_font`), a character it lacks the default glyph 0 (drawn as
//! a box); with SSA_FALLBACK or SSA_LINK, from the fonts linked to it,
//! per character, as TextOutW takes them (`ttfont::link_with`, #708). The
//! advances are the fonts' (hdmx, rounded as GDI rounds them), so a
//! string's ScriptStringOut draws exactly what TextOutW draws and its
//! ScriptString_pSize is GetTextExtentPoint32W's width. On a DC with a
//! raster font (System, MS Sans Serif: GDI's bitmap faces) the string
//! functions measure and draw its characters in the bitmap face, as
//! TextOutW does (`gdi::mixed`); so does the item chain (#799), whose
//! ScriptShape marks such an item fNoGlyphIndex and gives its characters.
//! A raster font's string with a complex script (Arabic, Hebrew, marks:
//! `lpk::needs_shaping`) is shaped in the bitmap face's TrueType fallback
//! as TextOutW shapes it on that DC (#810), the face keeping a character
//! of its own that shaping left alone.
//!
//! #799: Unicode's full bidi algorithm (`bidi`: embeddings, overrides,
//! isolates and directional marks) for text that needs it, with
//! SCRIPT_CONTROL's fNeutralOverride, fNumericOverride,
//! fInvertPreBoundDir, fInvertPostBoundDir and fLinkStringBefore/After
//! and ScriptStringAnalyse's pbInClass; SCRIPT_STATE's fInhibitSymSwap,
//! fInhibitLigate and fDisplayZWG in ScriptShape (fCharShape, which
//! Windows does not implement, read and ignored); ScriptBreak by its
//! item's script; SSA_METAFILE (ExtTextOutW of the items' characters),
//! SSA_GCP.
//!
//! #805: SSA_LAYOUTRTL, or a mirrored DC (SetLayout's LAYOUT_RTL), turns
//! SSA_RTL's meaning round: the paragraph is right to left without it,
//! left to right with it; ScriptStringOut's selection and hotkey are
//! drawn where a mirrored DC shows their glyphs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use super::dwrite::analyzer;
use crate::kernel::pe::ImportName;
use shaping::{Logical, Tables};
use crate::win32::{
    gdi::{self, LogFont},
    gfx,
    ttfont::{self, Font, LinkedGlyph},
    unicode, ApiContext, ApiOutcome, GuestMemory,
};

pub const S_OK: u32 = 0;
pub const S_FALSE: u32 = 1;
pub const E_INVALIDARG: u32 = 0x8007_0057;
pub const E_PENDING: u32 = 0x8000_000A;
pub const E_OUTOFMEMORY: u32 = 0x8007_000E;
pub const E_FAIL: u32 = 0x8000_4005;
pub const E_POINTER: u32 = 0x8000_4003;

// ScriptStringAnalyse's flags.
pub const SSA_PASSWORD: u32 = 0x1;
pub const SSA_TAB: u32 = 0x2;
pub const SSA_CLIP: u32 = 0x4;
pub const SSA_FIT: u32 = 0x8;
pub const SSA_DZWG: u32 = 0x10;
pub const SSA_FALLBACK: u32 = 0x20;
pub const SSA_BREAK: u32 = 0x40;
pub const SSA_GLYPHS: u32 = 0x80;
pub const SSA_RTL: u32 = 0x100;
/// GetCharacterPlacement's conventions for missing glyphs and
/// pwLogClust: arrays a string analysis keeps to itself (no ScriptString*
/// call returns them), its glyphs already GDI's default glyph for a
/// missing character; accepted, nothing to change (#799).
pub const SSA_GCP: u32 = 0x200;
/// ScriptStringOut writes each item with ExtTextOutW of its characters,
/// not with glyphs (#799): what a metafile DC records as text.
pub const SSA_METAFILE: u32 = 0x800;
/// usp10.h: internal, for a mirrored DC (SetLayout's LAYOUT_RTL): the
/// string's base level is SSA_RTL's "in combination with the layout of
/// the device context" (#805, `paragraph_level`).
pub const SSA_LAYOUTRTL: u32 = 0x2000_0000;

/// A string analysis' paragraph level: 1 (right to left) for SSA_RTL,
/// the other way round on a mirrored DC (SSA_LAYOUTRTL, or the DC's
/// LAYOUT_RTL), where right to left is the layout's own direction and
/// SSA_RTL, as WS_EX_RTLREADING there, reverses it (#805).
pub fn paragraph_level(flags: u32, dc_mirrored: bool) -> u16 {
    let mirrored = flags & SSA_LAYOUTRTL != 0 || dc_mirrored;
    u16::from((flags & SSA_RTL != 0) != mirrored)
}

/// Where a part of a string drawn from logical `left` (`total` wide)
/// starts: `offset` from its visual left and `width` wide. On a
/// mirrored DC the string's visual left is its logical right (#805).
pub fn part_left(mirrored: bool, left: i32, total: i32, offset: i32, width: i32) -> i32 {
    if mirrored {
        left + total - offset - width
    } else {
        left + offset
    }
}
/// The logical x span of ScriptStringOut's selection rectangle on a
/// mirrored DC, for a selected part `offset` from the string's visual
/// left and `width` wide: from the reference point `x` as on an
/// unmirrored DC with TA_LEFT, whatever the alignment (#828).
pub fn selection_span(x: i32, offset: i32, width: i32) -> (i32, i32) {
    (x + offset, x + offset + width)
}
pub const SSA_HOTKEY: u32 = 0x400;
pub const SSA_LINK: u32 = 0x1000;
pub const SSA_HIDEHOTKEY: u32 = 0x2000;
pub const SSA_HOTKEYONLY: u32 = 0x2400;

/// SCRIPT_VISATTR's uJustification values.
const JUSTIFY_CHARACTER: u16 = 2;
const JUSTIFY_BLANK: u16 = 4;
const JUSTIFY_ARABIC_BLANK: u16 = 1;
const CLUSTER_START: u16 = 0x10;
const DIACRITIC: u16 = 0x20;
const ZERO_WIDTH: u16 = 0x40;

// SCRIPT_LOGATTR's bits.
const LA_SOFT_BREAK: u8 = 1;
const LA_WHITE_SPACE: u8 = 2;
const LA_CHAR_STOP: u8 = 4;
const LA_WORD_STOP: u8 = 8;

const ETO_OPAQUE: u32 = 2;
const ETO_CLIPPED: u32 = 4;

// ── Scripts ──────────────────────────────────────────────────────────────

/// Uniscribe's script numbers (SCRIPT_ANALYSIS::eScript), as Wine numbers
/// them (`enum usp10_script`); the ones the itemizer names.
pub mod script {
    pub const UNDEFINED: u16 = 0;
    pub const LATIN: u16 = 1;
    pub const CR: u16 = 2;
    pub const NUMERIC: u16 = 3;
    pub const CONTROL: u16 = 4;
    pub const PUNCTUATION: u16 = 5;
    pub const ARABIC: u16 = 6;
    pub const ARABIC_NUMERIC: u16 = 7;
    pub const HEBREW: u16 = 8;
    pub const SYRIAC: u16 = 9;
    pub const PERSIAN: u16 = 10;
    pub const THAANA: u16 = 11;
    pub const GREEK: u16 = 12;
    pub const CYRILLIC: u16 = 13;
    pub const ARMENIAN: u16 = 14;
    pub const GEORGIAN: u16 = 15;
    pub const SINHALA: u16 = 16;
    pub const TIBETAN: u16 = 17;
    pub const TIBETAN_NUMERIC: u16 = 18;
    pub const PHAGS_PA: u16 = 19;
    pub const THAI: u16 = 20;
    pub const THAI_NUMERIC: u16 = 21;
    pub const LAO: u16 = 22;
    pub const LAO_NUMERIC: u16 = 23;
    pub const DEVANAGARI: u16 = 24;
    pub const DEVANAGARI_NUMERIC: u16 = 25;
    pub const BENGALI: u16 = 26;
    pub const BENGALI_NUMERIC: u16 = 27;
    pub const BENGALI_CURRENCY: u16 = 28;
    pub const GURMUKHI: u16 = 29;
    pub const GURMUKHI_NUMERIC: u16 = 30;
    pub const GUJARATI: u16 = 31;
    pub const GUJARATI_NUMERIC: u16 = 32;
    pub const GUJARATI_CURRENCY: u16 = 33;
    pub const ORIYA: u16 = 34;
    pub const ORIYA_NUMERIC: u16 = 35;
    pub const TAMIL: u16 = 36;
    pub const TAMIL_NUMERIC: u16 = 37;
    pub const TELUGU: u16 = 38;
    pub const TELUGU_NUMERIC: u16 = 39;
    pub const KANNADA: u16 = 40;
    pub const KANNADA_NUMERIC: u16 = 41;
    pub const MALAYALAM: u16 = 42;
    pub const MALAYALAM_NUMERIC: u16 = 43;
    pub const DIACRITICAL: u16 = 44;
    pub const PUNCTUATION2: u16 = 45;
    pub const NUMERIC2: u16 = 46;
    pub const MYANMAR: u16 = 47;
    pub const MYANMAR_NUMERIC: u16 = 48;
    pub const TAI_LE: u16 = 49;
    pub const NEW_TAI_LUE: u16 = 50;
    pub const NEW_TAI_LUE_NUMERIC: u16 = 51;
    pub const KHMER: u16 = 52;
    pub const KHMER_NUMERIC: u16 = 53;
    pub const CJK_HAN: u16 = 54;
    pub const IDEOGRAPH: u16 = 55;
    pub const BOPOMOFO: u16 = 56;
    pub const KANA: u16 = 57;
    pub const HANGUL: u16 = 58;
    pub const YI: u16 = 59;
    pub const ETHIOPIC: u16 = 60;
    pub const MONGOLIAN: u16 = 62;
    pub const MONGOLIAN_NUMERIC: u16 = 63;
    pub const TIFINAGH: u16 = 64;
    pub const NKO: u16 = 65;
    pub const VAI: u16 = 66;
    pub const VAI_NUMERIC: u16 = 67;
    pub const CHEROKEE: u16 = 68;
    pub const CANADIAN: u16 = 69;
    pub const OGHAM: u16 = 70;
    pub const RUNIC: u16 = 71;
    pub const BRAILLE: u16 = 72;
    pub const SURROGATES: u16 = 73;
    pub const PRIVATE: u16 = 74;
    pub const DESERET: u16 = 75;
    pub const OSMANYA: u16 = 76;
    pub const OSMANYA_NUMERIC: u16 = 77;
    pub const MATHALPHA: u16 = 78;
    pub const HEBREW_CURRENCY: u16 = 79;
    pub const VIETNAMESE_CURRENCY: u16 = 80;
    pub const THAI_CURRENCY: u16 = 81;
    /// A variation selector with nothing before it: Windows' script 93,
    /// OpenType tag `qavs` (#950), which Wine's table has not.
    pub const VARIATION_SELECTOR: u16 = 82;
    /// General punctuation, letterlike symbols, arrows, mathematical
    /// operators, technical symbols, box drawing, shapes and dingbats
    /// (`symbol`): Windows' script 88 (#983), which Wine's table has
    /// not.
    pub const SYMBOL: u16 = 83;
    /// The emoji (U+2139, U+231A, U+2600 and more; `emoji`): Windows'
    /// script 195 (#1002), an item of its own as the symbols are.
    pub const EMOJI: u16 = 84;
}

/// A script's SCRIPT_PROPERTIES and its SCRIPT_ANALYSIS defaults: the
/// language, then fNumeric, fComplex, fNeedsWordBreaking,
/// fNeedsCaretInfo, bCharSet, fControl, fPrivateUseArea,
/// fNeedsCharacterJustify, fInvalidGlyph, fInvalidLogAttr, fCDM,
/// fAmbiguousCharSet, fClusterSizeVaries, fRejectInvalid; whether its
/// items are right to left, and their bidi level.
#[derive(Clone, Copy)]
struct Script {
    lang: u16,
    props: [u8; 14],
    rtl: bool,
    level: u8,
}

const fn s(lang: u16, props: [u8; 14], rtl: u8, level: u8) -> Script {
    Script { lang, props, rtl: rtl != 0, level }
}

/// Every script, by its number: the values of Wine's table
/// (`scriptInformation`, which its tests check against Windows).
const SCRIPTS: [Script; 85] = [
    s(0x00, [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // undefined
    s(0x09, [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0], 0, 0),   // Latin
    s(0x00, [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // CR
    s(0x09, [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // numeric
    s(0x09, [0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 0], 0, 0),   // control
    s(0x00, [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // punctuation
    s(0x01, [0, 1, 0, 0, 178, 0, 0, 0, 0, 0, 0, 1, 1, 0], 1, 1), // Arabic
    s(0x01, [1, 1, 0, 0, 178, 0, 0, 0, 0, 0, 0, 1, 0, 0], 0, 2), // Arabic numeric
    s(0x0d, [0, 1, 0, 1, 177, 0, 0, 0, 0, 0, 0, 0, 0, 0], 1, 1), // Hebrew
    s(0x5a, [0, 1, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 1, 0], 1, 1),   // Syriac
    s(0x29, [1, 1, 0, 0, 178, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 2), // Persian
    s(0x65, [0, 1, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 1, 1),   // Thaana
    s(0x08, [0, 0, 0, 0, 161, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0), // Greek
    s(0x19, [0, 0, 0, 0, 204, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0), // Cyrillic
    s(0x2b, [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0], 0, 0),   // Armenian
    s(0x37, [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0], 0, 0),   // Georgian
    s(0x5b, [0, 1, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Sinhala
    s(0x51, [0, 1, 1, 1, 1, 0, 0, 1, 0, 1, 0, 0, 0, 0], 0, 0),   // Tibetan
    s(0x51, [1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Tibetan numeric
    s(0x50, [0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Phags-pa
    s(0x1e, [0, 1, 1, 1, 222, 0, 0, 1, 0, 1, 0, 0, 0, 1], 0, 0), // Thai
    s(0x1e, [1, 1, 0, 0, 222, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0), // Thai numeric
    s(0x54, [0, 1, 1, 1, 1, 0, 0, 1, 0, 1, 0, 0, 0, 0], 0, 0),   // Lao
    s(0x54, [1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Lao numeric
    s(0x39, [0, 1, 0, 1, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0], 0, 0),   // Devanagari
    s(0x39, [1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Devanagari numeric
    s(0x45, [0, 1, 0, 1, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0], 0, 0),   // Bengali
    s(0x45, [1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Bengali numeric
    s(0x45, [0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Bengali currency
    s(0x46, [0, 1, 0, 1, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0], 0, 0),   // Gurmukhi
    s(0x46, [1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Gurmukhi numeric
    s(0x47, [0, 1, 0, 1, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0], 0, 0),   // Gujarati
    s(0x47, [1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Gujarati numeric
    s(0x47, [0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Gujarati currency
    s(0x48, [0, 1, 0, 1, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0], 0, 0),   // Oriya
    s(0x48, [1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Oriya numeric
    s(0x49, [0, 1, 0, 1, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0], 0, 0),   // Tamil
    s(0x49, [1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Tamil numeric
    s(0x4a, [0, 1, 0, 1, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0], 0, 0),   // Telugu
    s(0x4a, [1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Telugu numeric
    s(0x4b, [0, 1, 0, 1, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0], 0, 0),   // Kannada
    s(0x4b, [1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Kannada numeric
    s(0x4c, [0, 1, 0, 1, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0], 0, 0),   // Malayalam
    s(0x4c, [1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Malayalam numeric
    s(0x09, [0, 1, 0, 1, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0], 0, 0),   // diacritical
    s(0x09, [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // punctuation 2
    s(0x09, [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0], 0, 0),   // numeric 2
    s(0x55, [0, 1, 1, 1, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0], 0, 0),   // Myanmar
    s(0x55, [1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Myanmar numeric
    s(0x00, [0, 1, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Tai Le
    s(0x00, [0, 1, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // New Tai Lue
    s(0x00, [0, 1, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // New Tai Lue numeric
    s(0x53, [0, 1, 1, 1, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0], 0, 0),   // Khmer
    s(0x53, [1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Khmer numeric
    s(0x09, [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0], 0, 0),   // CJK Han
    s(0x09, [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0], 0, 0),   // ideograph
    s(0x09, [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0], 0, 0),   // Bopomofo
    s(0x09, [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0], 0, 0),   // Kana
    s(0x12, [0, 1, 0, 1, 1, 0, 0, 0, 0, 0, 0, 1, 0, 0], 0, 0),   // Hangul
    s(0x09, [0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 1, 0, 0], 0, 0),   // Yi
    s(0x5e, [0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Ethiopic
    s(0x5e, [1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Ethiopic numeric
    s(0x50, [0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Mongolian
    s(0x50, [1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Mongolian numeric
    s(0x00, [0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Tifinagh
    s(0x00, [0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 1, 1),   // N'Ko
    s(0x00, [0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Vai
    s(0x00, [1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Vai numeric
    s(0x5c, [0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Cherokee
    s(0x5d, [0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Canadian syllabics
    s(0x00, [0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Ogham
    s(0x00, [0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Runic
    s(0x09, [0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Braille
    s(0x09, [0, 1, 0, 1, 1, 0, 0, 0, 0, 0, 0, 1, 0, 0], 0, 0),   // surrogates
    s(0x00, [0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 1, 0, 0], 0, 0),   // private use
    s(0x00, [0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Deseret
    s(0x00, [0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Osmanya
    s(0x00, [1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // Osmanya numeric
    s(0x00, [0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0),   // mathematical alphanumerics
    s(0x0d, [0, 1, 0, 0, 177, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0), // Hebrew currency
    s(0x2a, [0, 0, 0, 0, 163, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0), // Vietnamese currency
    s(0x1e, [0, 1, 0, 0, 222, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0), // Thai currency
    // (Windows' script 93: complex, fNeedsCaretInfo, DEFAULT_CHARSET;
    // #950, run 50498365137, `props945` lines.)
    s(0x00, [0, 1, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0), // variation selector
    // (Windows' script 88: the same, 001a0000 00000000; #983, run
    // 50498365137, `props945` lines.)
    s(0x00, [0, 1, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0), // symbol
    // (Windows' script 195: the same, 001a0000 00000000; #1002, run
    // 50510770440, items979.c's `e1002` lines.)
    s(0x00, [0, 1, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, 0), // emoji
];

fn script_info(script: u16) -> Script {
    SCRIPTS.get(usize::from(script)).copied().unwrap_or(SCRIPTS[0])
}

/// Whether a script is complex (SCRIPT_PROPERTIES::fComplex).
pub fn is_complex_script(script: u16) -> bool {
    script_info(script).props[1] != 0
}

/// Whether a script's items are shaped by an engine of their own. The
/// script of letters with combining marks (`script::DIACRITICAL`) is
/// complex to a program (its SCRIPT_PROPERTIES) but shapes as its
/// letters do: a letter and its mark as the precomposed glyph, on a
/// raster font too (Windows, #829 and #868: "1" and U+0301 on the System
/// font shape as 49 and the default glyph, hr 0).
fn has_engine(script: u16) -> bool {
    !matches!(script, script::DIACRITICAL | script::SYMBOL | script::EMOJI) && is_complex_script(script)
}

/// A script's SCRIPT_PROPERTIES (two DWORDs of bit fields).
pub fn properties(script: u16) -> [u8; 8] {
    let info = script_info(script);
    let p = |i: usize| u32::from(info.props[i]);
    let low = u32::from(info.lang) | p(0) << 16 | p(1) << 17 | p(2) << 18 | p(3) << 19 | p(4) << 20 | p(5) << 28 | p(6) << 29 | p(7) << 30 | p(8) << 31;
    let high = p(9) | p(10) << 1 | p(11) << 2 | p(12) << 3 | p(13) << 4;
    let mut out = [0; 8];
    out[..4].copy_from_slice(&low.to_le_bytes());
    out[4..].copy_from_slice(&high.to_le_bytes());
    out
}

/// The Unicode blocks of the scripts (Wine's `script_ranges`): first,
/// last, the script, its digits' script and its punctuation's (0: the
/// script's own).
const RANGES: &[(u32, u32, u16, u16, u16)] = {
    use script::*;
    &[
        (0x0, 0x7A, LATIN, NUMERIC, PUNCTUATION),
        (0x80, 0x2FF, LATIN, NUMERIC2, PUNCTUATION),
        (0x300, 0x36F, DIACRITICAL, 0, 0),
        (0x370, 0x3FF, GREEK, 0, 0),
        (0x400, 0x52F, CYRILLIC, 0, 0),
        (0x530, 0x58F, ARMENIAN, 0, 0),
        (0x590, 0x5FF, HEBREW, 0, 0),
        (0x600, 0x6EF, ARABIC, ARABIC_NUMERIC, 0),
        (0x6F0, 0x6F9, PERSIAN, 0, 0),
        (0x6FA, 0x6FF, ARABIC, 0, 0),
        (0x700, 0x74F, SYRIAC, 0, 0),
        (0x750, 0x77F, ARABIC, 0, 0),
        (0x8A0, 0x8FF, ARABIC, 0, 0),
        (0x780, 0x7BF, THAANA, 0, 0),
        (0x7C0, 0x7FF, NKO, 0, 0),
        (0x900, 0x97F, DEVANAGARI, DEVANAGARI_NUMERIC, 0),
        (0x980, 0x9FF, BENGALI, BENGALI_NUMERIC, 0),
        (0xA00, 0xA7F, GURMUKHI, GURMUKHI_NUMERIC, 0),
        (0xA80, 0xAFF, GUJARATI, GUJARATI_NUMERIC, 0),
        (0xB00, 0xB7F, ORIYA, ORIYA_NUMERIC, 0),
        (0xB80, 0xBFF, TAMIL, TAMIL_NUMERIC, 0),
        (0xC00, 0xC7F, TELUGU, TELUGU_NUMERIC, 0),
        (0xC80, 0xCFF, KANNADA, KANNADA_NUMERIC, 0),
        (0xD00, 0xD7F, MALAYALAM, MALAYALAM_NUMERIC, 0),
        (0xD80, 0xDFF, SINHALA, 0, 0),
        (0xE00, 0xE7F, THAI, THAI_NUMERIC, 0),
        (0xE80, 0xEFF, LAO, LAO_NUMERIC, 0),
        (0xF00, 0xFFF, TIBETAN, 0, 0),
        (0x1000, 0x109F, MYANMAR, MYANMAR_NUMERIC, 0),
        (0x10A0, 0x10FF, GEORGIAN, 0, 0),
        (0x1100, 0x11FF, HANGUL, 0, 0),
        (0x1200, 0x139F, ETHIOPIC, 0, 0),
        (0x13A0, 0x13FF, CHEROKEE, 0, 0),
        (0x1400, 0x167F, CANADIAN, 0, 0),
        (0x1680, 0x169F, OGHAM, 0, 0),
        (0x16A0, 0x16F0, RUNIC, 0, 0),
        (0x1780, 0x17FF, KHMER, KHMER_NUMERIC, 0),
        (0x1800, 0x18AF, MONGOLIAN, MONGOLIAN_NUMERIC, 0),
        (0x18B0, 0x18FF, CANADIAN, 0, 0),
        (0x1950, 0x197F, TAI_LE, 0, 0),
        (0x1980, 0x19DF, NEW_TAI_LUE, NEW_TAI_LUE_NUMERIC, 0),
        (0x19E0, 0x19FF, KHMER, KHMER_NUMERIC, 0),
        (0x1CD0, 0x1CFF, DEVANAGARI, DEVANAGARI_NUMERIC, 0),
        (0x1D00, 0x1DBF, LATIN, 0, 0),
        (0x1DC0, 0x1DFF, DIACRITICAL, 0, 0),
        (0x1E00, 0x1EFF, LATIN, 0, 0),
        (0x1F00, 0x1FFF, GREEK, 0, 0),
        (0x2000, 0x206F, LATIN, 0, 0),
        (0x2070, 0x2070, NUMERIC2, 0, 0),
        (0x2071, 0x2073, LATIN, 0, 0),
        (0x2074, 0x2079, NUMERIC2, 0, 0),
        (0x207A, 0x207F, LATIN, 0, 0),
        (0x2080, 0x2089, NUMERIC2, 0, 0),
        (0x208A, 0x20CF, LATIN, 0, 0),
        (0x2100, 0x27FF, LATIN, 0, 0),
        (0x2800, 0x28FF, BRAILLE, 0, 0),
        (0x2900, 0x2BFF, LATIN, 0, 0),
        (0x2C60, 0x2C7F, LATIN, 0, 0),
        (0x2D00, 0x2D2F, GEORGIAN, 0, 0),
        (0x2D30, 0x2D7F, TIFINAGH, 0, 0),
        (0x2D80, 0x2DDF, ETHIOPIC, 0, 0),
        (0x2DE0, 0x2DFF, CYRILLIC, 0, 0),
        (0x2E80, 0x2FDF, CJK_HAN, 0, 0),
        (0x2FF0, 0x3004, IDEOGRAPH, 0, 0),
        (0x3005, 0x3005, CJK_HAN, 0, 0),
        (0x3006, 0x3006, IDEOGRAPH, 0, 0),
        (0x3007, 0x3007, CJK_HAN, 0, 0),
        (0x3008, 0x3020, IDEOGRAPH, 0, 0),
        (0x3021, 0x3029, CJK_HAN, 0, 0),
        (0x302A, 0x3030, IDEOGRAPH, 0, 0),
        (0x3031, 0x3035, KANA, 0, 0),
        (0x3036, 0x3037, IDEOGRAPH, 0, 0),
        (0x3038, 0x303B, CJK_HAN, 0, 0),
        (0x303C, 0x303F, IDEOGRAPH, 0, 0),
        (0x3040, 0x30FF, KANA, 0, 0),
        (0x3100, 0x312F, BOPOMOFO, 0, 0),
        (0x3130, 0x318F, HANGUL, 0, 0),
        (0x3190, 0x319F, IDEOGRAPH, 0, 0),
        (0x31A0, 0x31BF, BOPOMOFO, 0, 0),
        (0x31C0, 0x31EF, IDEOGRAPH, 0, 0),
        (0x31F0, 0x31FF, KANA, 0, 0),
        (0x3200, 0x321F, HANGUL, 0, 0),
        (0x3220, 0x325F, IDEOGRAPH, 0, 0),
        (0x3260, 0x327F, HANGUL, 0, 0),
        (0x3280, 0x32EF, IDEOGRAPH, 0, 0),
        (0x3300, 0x3357, KANA, 0, 0),
        (0x3358, 0x33FF, IDEOGRAPH, 0, 0),
        (0x3400, 0x4DBF, CJK_HAN, 0, 0),
        (0x4E00, 0x9FFF, CJK_HAN, 0, 0),
        (0xA000, 0xA4CF, YI, 0, 0),
        (0xA500, 0xA63F, VAI, VAI_NUMERIC, 0),
        (0xA640, 0xA69F, CYRILLIC, 0, 0),
        (0xA700, 0xA7FF, LATIN, 0, 0),
        (0xA840, 0xA87F, PHAGS_PA, 0, 0),
        (0xA8E0, 0xA8FF, DEVANAGARI, DEVANAGARI_NUMERIC, 0),
        (0xA960, 0xA97F, HANGUL, 0, 0),
        (0xAA60, 0xAA7F, MYANMAR, MYANMAR_NUMERIC, 0),
        (0xAC00, 0xD7A3, HANGUL, 0, 0),
        (0xD7B0, 0xD7FF, HANGUL, 0, 0),
        (0xE000, 0xF8FF, PRIVATE, 0, 0),
        (0xF900, 0xFAFF, CJK_HAN, 0, 0),
        (0xFB00, 0xFB06, LATIN, 0, 0),
        (0xFB13, 0xFB17, ARMENIAN, 0, 0),
        (0xFB1D, 0xFB4F, HEBREW, 0, 0),
        (0xFB50, 0xFDFF, ARABIC, 0, 0),
        (0xFE10, 0xFE6F, IDEOGRAPH, 0, 0),
        (0xFE70, 0xFEFF, ARABIC, 0, 0),
        (0xFF00, 0xFF64, IDEOGRAPH, NUMERIC2, 0),
        (0xFF65, 0xFF9F, KANA, 0, 0),
        (0xFFA0, 0xFFDF, HANGUL, 0, 0),
        (0xFFE0, 0xFFEF, IDEOGRAPH, 0, 0),
        (0x10400, 0x1044F, DESERET, 0, 0),
        (0x10480, 0x104AF, OSMANYA, OSMANYA_NUMERIC, 0),
        (0x1D400, 0x1D7FF, MATHALPHA, 0, 0),
        (0x20000, 0x2FA1F, CJK_HAN, 0, 0),
    ]
};

/// Whether a character is of Windows' script 88 (`script::SYMBOL`):
/// every BMP character whose item between two Latin letters Windows
/// Server 2025 gives that script (#983, run 50504287109,
/// scripts/windows-oracle/items979.c's `q979` lines; Server 2022 has
/// U+2B1B too).
fn symbol(unit: u16) -> bool {
    matches!(
        unit,
        0x2010 | 0x2012..=0x2027 | 0x2030..=0x205E | 0x2071 | 0x207A..=0x207F | 0x208A..=0x208E | 0x2100..=0x2138 | 0x213A..=0x214F
            | 0x2190..=0x2319 | 0x231C..=0x2327 | 0x2329..=0x23CE | 0x23D0..=0x23E8 | 0x23F4..=0x23F7 | 0x23FB..=0x2426 | 0x2440..=0x244A
            | 0x2460..=0x25FF | 0x2605..=0x260D | 0x260F..=0x2610 | 0x2612..=0x2613 | 0x2616..=0x2617 | 0x2619..=0x261C | 0x261E..=0x261F
            | 0x2621 | 0x2624..=0x2625 | 0x2627..=0x2629 | 0x262B..=0x262D | 0x2630..=0x2637 | 0x263B..=0x263F | 0x2641 | 0x2643..=0x2647
            | 0x2654..=0x265E | 0x2661..=0x2662 | 0x2664 | 0x2667 | 0x2669..=0x267A | 0x267C..=0x267D | 0x2680..=0x2691 | 0x2698 | 0x269A
            | 0x269D | 0x26A2..=0x26A6 | 0x26A8..=0x26A9 | 0x26AC..=0x26AF | 0x26B2..=0x26BC | 0x26BF..=0x26C3 | 0x26C6..=0x26C7
            | 0x26C9..=0x26CD | 0x26D0 | 0x26D2 | 0x26D5..=0x26E8 | 0x26EB..=0x26EF | 0x26F6 | 0x26FB..=0x26FC | 0x26FE..=0x26FF | 0x2701
            | 0x2703..=0x2704 | 0x2706..=0x2707 | 0x270E | 0x2710..=0x2711 | 0x2713 | 0x2715 | 0x2717..=0x271C | 0x271E..=0x2720
            | 0x2722..=0x2727 | 0x2729..=0x2732 | 0x2735..=0x2743 | 0x2745..=0x2746 | 0x2748..=0x274B | 0x274D | 0x274F..=0x2752 | 0x2756
            | 0x2758..=0x2762 | 0x2765..=0x2794 | 0x2798..=0x27A0 | 0x27A2..=0x27AF | 0x27B1..=0x27BE | 0x27C0..=0x27CA | 0x27CC
            | 0x27CE..=0x27FF | 0x2900..=0x2B1A | 0x2B1C..=0x2B4C | 0x2B50..=0x2B59
    )
}

/// Whether a character is of Windows' script 195, the emoji (#1002, run
/// 50509428693, items979.c's `q979` lines: "a" U+2139 "b" is three
/// items, the middle one of script 195, with fMergeNeutralItems too).
fn emoji(unit: u16) -> bool {
    matches!(
        unit,
        0x2139 | 0x231A..=0x231B | 0x2328 | 0x23CF | 0x23E9..=0x23F3 | 0x23F8..=0x23FA | 0x2600..=0x2604 | 0x260E | 0x2611 | 0x2614..=0x2615
            | 0x2618 | 0x261D | 0x2620 | 0x2622..=0x2623 | 0x2626 | 0x262A | 0x262E..=0x262F | 0x2638..=0x263A | 0x2640 | 0x2642
            | 0x2648..=0x2653 | 0x265F..=0x2660 | 0x2663 | 0x2665..=0x2666 | 0x2668 | 0x267B | 0x267E..=0x267F | 0x2692..=0x2697 | 0x2699
            | 0x269B..=0x269C | 0x26A0..=0x26A1 | 0x26A7 | 0x26AA..=0x26AB | 0x26B0..=0x26B1 | 0x26BD..=0x26BE | 0x26C4..=0x26C5 | 0x26C8
            | 0x26CE..=0x26CF | 0x26D1 | 0x26D3..=0x26D4 | 0x26E9..=0x26EA | 0x26F0..=0x26F5 | 0x26F7..=0x26FA | 0x26FD | 0x2702 | 0x2705
            | 0x2708..=0x270D | 0x270F | 0x2712 | 0x2714 | 0x2716 | 0x271D | 0x2721 | 0x2728 | 0x2733..=0x2734 | 0x2744 | 0x2747 | 0x274C
            | 0x274E | 0x2753..=0x2755 | 0x2757 | 0x2763..=0x2764 | 0x2795..=0x2797 | 0x27A1 | 0x27B0 | 0x27BF | 0x2B1B
    )
}

/// The BMP code points Windows has no script for (script 0, the
/// undefined one): "a", one of them, "b" is three items, the middle one
/// of script 0 (#1002, Windows Server 2025, run 50509428693, items979.c's
/// `q979` lines). Sorted ranges, first and last.
const UNASSIGNED: [(u16, u16); 336] = [
    (0x0378, 0x0379), (0x0380, 0x0383), (0x038B, 0x038B), (0x038D, 0x038D), (0x03A2, 0x03A2), (0x0530, 0x0530), (0x0557, 0x0558), (0x058B, 0x058C),
    (0x0590, 0x0590), (0x05C8, 0x05CF), (0x05EB, 0x05EE), (0x05F5, 0x05FF), (0x070E, 0x070E), (0x074B, 0x074C), (0x07B2, 0x07BF), (0x07FB, 0x07FC),
    (0x082E, 0x082F), (0x083F, 0x083F), (0x085C, 0x085D), (0x085F, 0x085F), (0x086B, 0x086F), (0x088F, 0x088F), (0x0892, 0x0896), (0x0984, 0x0984),
    (0x098D, 0x098E), (0x0991, 0x0992), (0x09A9, 0x09A9), (0x09B1, 0x09B1), (0x09B3, 0x09B5), (0x09BA, 0x09BB), (0x09C5, 0x09C6), (0x09C9, 0x09CA),
    (0x09CF, 0x09D6), (0x09D8, 0x09DB), (0x09DE, 0x09DE), (0x09E4, 0x09E5), (0x09FF, 0x0A00), (0x0A04, 0x0A04), (0x0A0B, 0x0A0E), (0x0A11, 0x0A12),
    (0x0A29, 0x0A29), (0x0A31, 0x0A31), (0x0A34, 0x0A34), (0x0A37, 0x0A37), (0x0A3A, 0x0A3B), (0x0A3D, 0x0A3D), (0x0A43, 0x0A46), (0x0A49, 0x0A4A),
    (0x0A4E, 0x0A50), (0x0A52, 0x0A58), (0x0A5D, 0x0A5D), (0x0A5F, 0x0A65), (0x0A77, 0x0A80), (0x0A84, 0x0A84), (0x0A8E, 0x0A8E), (0x0A92, 0x0A92),
    (0x0AA9, 0x0AA9), (0x0AB1, 0x0AB1), (0x0AB4, 0x0AB4), (0x0ABA, 0x0ABB), (0x0AC6, 0x0AC6), (0x0ACA, 0x0ACA), (0x0ACE, 0x0ACF), (0x0AD1, 0x0ADF),
    (0x0AE4, 0x0AE5), (0x0AF2, 0x0AF8), (0x0B00, 0x0B00), (0x0B04, 0x0B04), (0x0B0D, 0x0B0E), (0x0B11, 0x0B12), (0x0B29, 0x0B29), (0x0B31, 0x0B31),
    (0x0B34, 0x0B34), (0x0B3A, 0x0B3B), (0x0B45, 0x0B46), (0x0B49, 0x0B4A), (0x0B4E, 0x0B54), (0x0B58, 0x0B5B), (0x0B5E, 0x0B5E), (0x0B64, 0x0B65),
    (0x0B78, 0x0B81), (0x0B84, 0x0B84), (0x0B8B, 0x0B8D), (0x0B91, 0x0B91), (0x0B96, 0x0B98), (0x0B9B, 0x0B9B), (0x0B9D, 0x0B9D), (0x0BA0, 0x0BA2),
    (0x0BA5, 0x0BA7), (0x0BAB, 0x0BAD), (0x0BBA, 0x0BBD), (0x0BC3, 0x0BC5), (0x0BC9, 0x0BC9), (0x0BCE, 0x0BCF), (0x0BD1, 0x0BD6), (0x0BD8, 0x0BE5),
    (0x0BFB, 0x0BFF), (0x0C0D, 0x0C0D), (0x0C11, 0x0C11), (0x0C29, 0x0C29), (0x0C3A, 0x0C3B), (0x0C45, 0x0C45), (0x0C49, 0x0C49), (0x0C4E, 0x0C54),
    (0x0C57, 0x0C57), (0x0C5B, 0x0C5C), (0x0C5E, 0x0C5F), (0x0C64, 0x0C65), (0x0C70, 0x0C76), (0x0C8D, 0x0C8D), (0x0C91, 0x0C91), (0x0CA9, 0x0CA9),
    (0x0CB4, 0x0CB4), (0x0CBA, 0x0CBB), (0x0CC5, 0x0CC5), (0x0CC9, 0x0CC9), (0x0CCE, 0x0CD4), (0x0CD7, 0x0CDC), (0x0CDF, 0x0CDF), (0x0CE4, 0x0CE5),
    (0x0CF0, 0x0CF0), (0x0CF4, 0x0CFF), (0x0D0D, 0x0D0D), (0x0D11, 0x0D11), (0x0D45, 0x0D45), (0x0D49, 0x0D49), (0x0D50, 0x0D53), (0x0D64, 0x0D65),
    (0x0D80, 0x0D80), (0x0D84, 0x0D84), (0x0D97, 0x0D99), (0x0DB2, 0x0DB2), (0x0DBC, 0x0DBC), (0x0DBE, 0x0DBF), (0x0DC7, 0x0DC9), (0x0DCB, 0x0DCE),
    (0x0DD5, 0x0DD5), (0x0DD7, 0x0DD7), (0x0DE0, 0x0DE5), (0x0DF0, 0x0DF1), (0x0DF5, 0x0E00), (0x0E3B, 0x0E3E), (0x0E5C, 0x0E80), (0x0E83, 0x0E83),
    (0x0E85, 0x0E85), (0x0E8B, 0x0E8B), (0x0EA4, 0x0EA4), (0x0EA6, 0x0EA6), (0x0EBE, 0x0EBF), (0x0EC5, 0x0EC5), (0x0EC7, 0x0EC7), (0x0ECF, 0x0ECF),
    (0x0EDA, 0x0EDB), (0x0EE0, 0x0EFF), (0x0F48, 0x0F48), (0x0F6D, 0x0F70), (0x0F98, 0x0F98), (0x0FBD, 0x0FBD), (0x0FCD, 0x0FCD), (0x0FDB, 0x0FFF),
    (0x10C6, 0x10C6), (0x10C8, 0x10CC), (0x10CE, 0x10CF), (0x1249, 0x1249), (0x124E, 0x124F), (0x1257, 0x1257), (0x1259, 0x1259), (0x125E, 0x125F),
    (0x1289, 0x1289), (0x128E, 0x128F), (0x12B1, 0x12B1), (0x12B6, 0x12B7), (0x12BF, 0x12BF), (0x12C1, 0x12C1), (0x12C6, 0x12C7), (0x12D7, 0x12D7),
    (0x1311, 0x1311), (0x1316, 0x1317), (0x135B, 0x135C), (0x137D, 0x137F), (0x139A, 0x139F), (0x13F6, 0x13F7), (0x13FE, 0x13FF), (0x169D, 0x169F),
    (0x16F9, 0x16FF), (0x1716, 0x171E), (0x1737, 0x173F), (0x1754, 0x175F), (0x176D, 0x176D), (0x1771, 0x1771), (0x1774, 0x177F), (0x17DE, 0x17DF),
    (0x17EA, 0x17EF), (0x17FA, 0x17FF), (0x181A, 0x181F), (0x1879, 0x187F), (0x18AB, 0x18AF), (0x18F6, 0x18FF), (0x191F, 0x191F), (0x192C, 0x192F),
    (0x193C, 0x193F), (0x1941, 0x1943), (0x196E, 0x196F), (0x1975, 0x197F), (0x19AC, 0x19AF), (0x19CA, 0x19CF), (0x19DB, 0x19DD), (0x1A1C, 0x1A1D),
    (0x1A5F, 0x1A5F), (0x1A7D, 0x1A7E), (0x1A8A, 0x1A8F), (0x1A9A, 0x1A9F), (0x1AAE, 0x1AAF), (0x1ACF, 0x1AFF), (0x1B4D, 0x1B4D), (0x1BF4, 0x1BFB),
    (0x1C38, 0x1C3A), (0x1C4A, 0x1C4C), (0x1C8B, 0x1C8F), (0x1CBB, 0x1CBC), (0x1CC8, 0x1CCF), (0x1CFB, 0x1CFF), (0x1F16, 0x1F17), (0x1F1E, 0x1F1F),
    (0x1F46, 0x1F47), (0x1F4E, 0x1F4F), (0x1F58, 0x1F58), (0x1F5A, 0x1F5A), (0x1F5C, 0x1F5C), (0x1F5E, 0x1F5E), (0x1F7E, 0x1F7F), (0x1FB5, 0x1FB5),
    (0x1FC5, 0x1FC5), (0x1FD4, 0x1FD5), (0x1FDC, 0x1FDC), (0x1FF0, 0x1FF1), (0x1FF5, 0x1FF5), (0x1FFF, 0x1FFF), (0x2065, 0x2065), (0x2072, 0x2073),
    (0x208F, 0x208F), (0x209D, 0x209F), (0x20F1, 0x20FF), (0x218C, 0x218F), (0x242A, 0x243F), (0x244B, 0x245F), (0x2B74, 0x2B75), (0x2B96, 0x2B96),
    (0x2CF4, 0x2CF8), (0x2D26, 0x2D26), (0x2D28, 0x2D2C), (0x2D2E, 0x2D2F), (0x2D68, 0x2D6E), (0x2D71, 0x2D7E), (0x2D97, 0x2D9F), (0x2DA7, 0x2DA7),
    (0x2DAF, 0x2DAF), (0x2DB7, 0x2DB7), (0x2DBF, 0x2DBF), (0x2DC7, 0x2DC7), (0x2DCF, 0x2DCF), (0x2DD7, 0x2DD7), (0x2DDF, 0x2DDF), (0x2E5E, 0x2E7F),
    (0x2E9A, 0x2E9A), (0x2EF4, 0x2EFF), (0x2FD6, 0x2FEF), (0x3040, 0x3040), (0x3097, 0x3098), (0x3100, 0x3104), (0x3130, 0x3130), (0x318F, 0x318F),
    (0x31E6, 0x31EE), (0x321F, 0x321F), (0xA48D, 0xA48F), (0xA4C7, 0xA4CF), (0xA62C, 0xA63F), (0xA6F8, 0xA6FF), (0xA7CE, 0xA7CF), (0xA7D2, 0xA7D2),
    (0xA7D4, 0xA7D4), (0xA7DD, 0xA7F1), (0xA82D, 0xA82F), (0xA83A, 0xA83F), (0xA878, 0xA87F), (0xA8C6, 0xA8CD), (0xA8DA, 0xA8DF), (0xA954, 0xA95E),
    (0xA97D, 0xA97F), (0xA9CE, 0xA9CE), (0xA9DA, 0xA9DD), (0xA9FF, 0xA9FF), (0xAA37, 0xAA3F), (0xAA4E, 0xAA4F), (0xAA5A, 0xAA5B), (0xAAC3, 0xAADA),
    (0xAAF7, 0xAB00), (0xAB07, 0xAB08), (0xAB0F, 0xAB10), (0xAB17, 0xAB1F), (0xAB27, 0xAB27), (0xAB2F, 0xAB2F), (0xAB6C, 0xAB6F), (0xABEE, 0xABEF),
    (0xABFA, 0xABFF), (0xD7A4, 0xD7AF), (0xD7C7, 0xD7CA), (0xD7FC, 0xD7FF), (0xFA6E, 0xFA6F), (0xFADA, 0xFAFF), (0xFB07, 0xFB12), (0xFB18, 0xFB1C),
    (0xFB37, 0xFB37), (0xFB3D, 0xFB3D), (0xFB3F, 0xFB3F), (0xFB42, 0xFB42), (0xFB45, 0xFB45), (0xFBC3, 0xFBD2), (0xFD90, 0xFD91), (0xFDC8, 0xFDCE),
    (0xFDD0, 0xFDEF), (0xFE1A, 0xFE1F), (0xFE53, 0xFE53), (0xFE67, 0xFE67), (0xFE6C, 0xFE6F), (0xFE75, 0xFE75), (0xFEFD, 0xFEFE), (0xFF00, 0xFF00),
    (0xFFBF, 0xFFC1), (0xFFC8, 0xFFC9), (0xFFD0, 0xFFD1), (0xFFD8, 0xFFD9), (0xFFDD, 0xFFDF), (0xFFE7, 0xFFE7), (0xFFEF, 0xFFF8), (0xFFFE, 0xFFFF),
];

fn unassigned(unit: u16) -> bool {
    let k = UNASSIGNED.partition_point(|r| r.1 < unit);
    UNASSIGNED.get(k).is_some_and(|r| r.0 <= unit)
}

/// The Latin-1 and spacing-modifier symbols Windows puts in the Latin
/// letters' item ("a" U+00A9 "b" is one Latin item; #1002, run
/// 50509428693), and the narrow no-break space.
fn latin_symbol(unit: u16) -> bool {
    matches!(
        unit,
        0x00A1..=0x00A9 | 0x00AB..=0x00B1 | 0x00B4 | 0x00B6..=0x00B8 | 0x00BB..=0x00BF | 0x00D7 | 0x00F7 | 0x02C2..=0x02C5 | 0x02D2..=0x02DF
            | 0x02E5..=0x02E9 | 0x02ED | 0x02EF..=0x02FF | 0x202F
    )
}

const ZWSP: u16 = 0x200B;
const ZWNJ: u16 = 0x200C;
const ZWJ: u16 = 0x200D;

fn is_joiner(unit: u16) -> bool {
    matches!(unit, ZWSP | ZWNJ | ZWJ)
}

/// The script of the character at `index` (Wine's `get_char_script`),
/// and how many code units it is.
pub fn char_script(text: &[u16], index: usize) -> (u16, usize) {
    use script::*;
    let unit = text[index];
    if matches!(unit, 0x0C | 0x20) {
        return (CR, 1);
    }
    if latin_symbol(unit) {
        return (LATIN, 1);
    }
    // The two Bopomofo tone marks among the spacing modifiers are
    // Bopomofo to Windows (script 20, as U+3105's; #1002).
    if matches!(unit, 0x02EA | 0x02EB) {
        return (BOPOMOFO, 1);
    }
    // Latin punctuation of its own, and two Windows itemizes as
    // punctuation.
    if "#$&',;<>?@\\^_`{|}~\u{a0}".encode_utf16().any(|c| c == unit) {
        return (PUNCTUATION2, 1);
    }
    // The symbols are a script of their own on Windows, no Latin
    // letters: "a" U+2019 "b" or "a" U+2329 "b" is three items, with
    // fMergeNeutralItems too (#973, run 50484299033; #983).
    if symbol(unit) {
        return (SYMBOL, 1);
    }
    if emoji(unit) {
        return (EMOJI, 1);
    }
    // The code points Windows has no script for, and the invisible
    // operators and deprecated format characters, which are of the
    // control script to it (and two Vedic signs; #1002).
    if unassigned(unit) {
        return (UNDEFINED, 1);
    }
    if matches!(unit, 0x1CE1 | 0x1CF7 | 0x2061..=0x2064 | 0x206A..=0x206F) {
        return (CONTROL, 1);
    }
    // The titlo and the Cyrillic marks like it are characters of the
    // Latin script to Windows (`latin_mark`).
    if latin_mark(unit) {
        return (LATIN, 1);
    }
    if unit == 0xFE2E {
        return (CYRILLIC, 1);
    }
    // A variation selector is of the character before it (`itemize`);
    // with nothing before it, of a script of its own (#950).
    if (0xFE00..=0xFE0F).contains(&unit) {
        return (VARIATION_SELECTOR, 1);
    }
    // The end of ayah and the disputed end of ayah are Arabic numbers
    // to Windows, and it has no script for U+1ACF to U+1AFF (#912).
    if matches!(unit, 0x06DD | 0x08E2) {
        return (ARABIC_NUMERIC, 1);
    }
    if (0x1ACF..=0x1AFF).contains(&unit) {
        return (UNDEFINED, 1);
    }
    match unit {
        0x09F2 | 0x09F3 => return (BENGALI_CURRENCY, 1),
        0x0AF1 => return (GUJARATI_CURRENCY, 1),
        0x0E3F => return (THAI_CURRENCY, 1),
        0x20AA | 0xFB29 => return (HEBREW_CURRENCY, 1),
        0x20AB => return (VIETNAMESE_CURRENCY, 1),
        _ => {}
    }
    let (code, units) = match text.get(index + 1) {
        Some(&low) if (0xD800..0xDC00).contains(&unit) && (0xDC00..0xE000).contains(&low) => (0x10000 + ((u32::from(unit) - 0xD800) << 10) + (u32::from(low) - 0xDC00), 2),
        _ => (u32::from(unit), 1),
    };
    let ch = char::from_u32(code);
    // The control characters, and the bidi marks, embeddings and overrides
    // (LRM, RLM, LRE to RLO): each an item of its own on Windows, with or
    // without a SCRIPT_CONTROL (measured, #829). The isolates (U+2066 to
    // U+2069) are not among them: Uniscribe knows none, they are letters
    // of the Latin run. The paragraph separator is one too, the line
    // separator not (#945, run 50481723269, `zero60` lines: "a" U+2029
    // "b" is three items, the separator's of the control script and at
    // the paragraph's level; "a" U+2028 "b" one Latin item).
    if ch.is_some_and(char::is_control) || matches!(code, 0x200E | 0x200F | 0x2029 | 0x202A..=0x202E) {
        return (CONTROL, units);
    }
    let Some(&(_, _, script, numeric, punct)) = RANGES.iter().find(|r| (r.0..=r.1).contains(&code)) else {
        return (if units == 2 { SURROGATES } else { UNDEFINED }, units);
    };
    let digit = ch.is_some_and(|c| c.is_numeric());
    if numeric != 0 && digit {
        return (numeric, units);
    }
    // C1_PUNCT: the symbols and punctuation of the block.
    let punctuation = ch.is_some_and(|c| !c.is_alphanumeric() && !c.is_whitespace() && !c.is_control() && !analyzer::is_mark(code));
    if punct != 0 && punctuation {
        return (punct, units);
    }
    (script, units)
}

// ── SCRIPT_ANALYSIS ──────────────────────────────────────────────────────

/// A SCRIPT_ANALYSIS (with its SCRIPT_STATE) as the DWORD it is: eScript
/// in bits 0-9, fRTL 10, fLayoutRTL 11, fLinkBefore 12, fLinkAfter 13,
/// fLogicalOrder 14, fNoGlyphIndex 15; the state's uBidiLevel in bits
/// 16-20, fOverrideDirection 21, and its other flags above
/// (fDigitSubstitute 24, fDisplayZWG 26).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Analysis(pub u32);

impl Analysis {
    pub fn new(script: u16, rtl: bool, level: u8) -> Self {
        Self(u32::from(script & 0x3FF) | u32::from(rtl) << 10 | u32::from(rtl) << 11 | u32::from(level & 0x1F) << 16)
    }
    pub fn script(self) -> u16 {
        (self.0 & 0x3FF) as u16
    }
    pub fn rtl(self) -> bool {
        self.0 & 1 << 10 != 0
    }
    pub fn layout_rtl(self) -> bool {
        self.0 & 1 << 11 != 0
    }
    pub fn logical_order(self) -> bool {
        self.0 & 1 << 14 != 0
    }
    pub fn no_glyph_index(self) -> bool {
        self.0 & 1 << 15 != 0
    }
    pub fn level(self) -> u8 {
        (self.0 >> 16 & 0x1F) as u8
    }
    pub fn override_direction(self) -> bool {
        self.0 & 1 << 21 != 0
    }
    /// The state's fDigitSubstitute.
    pub fn digit_substitute(self) -> bool {
        self.0 & 1 << 24 != 0
    }
    /// The state's fDisplayZWG.
    pub fn display_zwg(self) -> bool {
        self.0 & 1 << 26 != 0
    }
    /// The state's fInhibitSymSwap: mirrored characters (brackets) are
    /// not mirrored in a right-to-left run.
    pub fn inhibit_sym_swap(self) -> bool {
        self.0 & 1 << 22 != 0
    }
    /// The state's fCharShape, which Windows does not implement
    /// (SCRIPT_STATE: "Not implemented"): read, and no different.
    pub fn char_shape(self) -> bool {
        self.0 & 1 << 23 != 0
    }
    /// The state's fInhibitLigate: no ligatures in Arabic or Hebrew.
    pub fn inhibit_ligate(self) -> bool {
        self.0 & 1 << 25 != 0
    }
    /// fLinkBefore and fLinkAfter: the item joins the text before or
    /// after it.
    pub fn link_before(self) -> bool {
        self.0 & 1 << 12 != 0
    }
    pub fn link_after(self) -> bool {
        self.0 & 1 << 13 != 0
    }
    /// The run's characters mirrored: right to left, and fInhibitSymSwap
    /// off or the item one of a complex script, whose engine mirrors
    /// whatever the flag. Measured on Windows (#829): the "(" item of
    /// "alef ( bet" at level 1 shapes as ")"'s glyph and with
    /// fInhibitSymSwap as "("'s (run 50315332375, DejaVu Sans), but the
    /// whole string shaped as one Hebrew item has ")"'s glyph with the
    /// flag too (runs 50305170450 and 50315332375, the USP guest).
    pub fn mirrors(self) -> bool {
        self.rtl() && !(self.inhibit_sym_swap() && !has_engine(self.script()))
    }
    /// Its glyphs run right to left (fRTL, not fLogicalOrder).
    pub fn reversed(self) -> bool {
        self.rtl() && !self.logical_order()
    }
    fn with(self, bit: u32, on: bool) -> Self {
        Self(if on { self.0 | 1 << bit } else { self.0 & !(1 << bit) })
    }
}

/// An item of ScriptItemize: where it starts, and its analysis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item {
    pub pos: usize,
    pub analysis: Analysis,
}

/// What ScriptItemize is given besides the text: SCRIPT_CONTROL (its
/// DWORD) and SCRIPT_STATE (its WORD), each None when the caller passes
/// none. Uniscribe runs the bidi algorithm only with both (Wine's
/// `_ItemizeInternal`; its tests, run on Windows, itemize Hebrew and
/// Arabic without them at their scripts' own levels).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Controls {
    pub control: Option<u32>,
    pub state: Option<u16>,
}

impl Controls {
    /// Both given, the paragraph at `level`.
    pub fn at_level(level: u8) -> Self {
        Self { control: Some(0), state: Some(u16::from(level & 0x1F)) }
    }
    fn control(&self) -> u32 {
        self.control.unwrap_or(0)
    }
    fn state(&self) -> u16 {
        self.state.unwrap_or(0)
    }
    /// SCRIPT_STATE's uBidiLevel: the paragraph's level.
    pub fn level(&self) -> u8 {
        (self.state() & 0x1F) as u8
    }
    /// fOverrideDirection: every character at the paragraph's direction.
    pub fn override_direction(&self) -> bool {
        self.state() & 1 << 5 != 0
    }
    /// fDigitSubstitute: digits in the language's own (ScriptShape).
    pub fn digit_substitute(&self) -> bool {
        self.state() & 1 << 8 != 0
    }
    /// SCRIPT_CONTROL's uDefaultLanguage.
    pub fn language(&self) -> u16 {
        (self.control() & 0xFFFF) as u16
    }
    /// fContextDigits: digits in the language of the text before them.
    pub fn context_digits(&self) -> bool {
        self.control() & 1 << 16 != 0
    }
    /// fInvertPreBoundDir and fInvertPostBoundDir: the context before
    /// (after) the string is the paragraph's opposite direction.
    pub fn invert_pre_bound(&self) -> bool {
        self.control() & 1 << 17 != 0
    }
    pub fn invert_post_bound(&self) -> bool {
        self.control() & 1 << 18 != 0
    }
    /// fLinkStringBefore and fLinkStringAfter: the first item joins what
    /// is before the string, the last what is after it.
    pub fn link_string_before(&self) -> bool {
        self.control() & 1 << 19 != 0
    }
    pub fn link_string_after(&self) -> bool {
        self.control() & 1 << 20 != 0
    }
    /// fNeutralOverride and fNumericOverride: neutrals (numbers) strong in
    /// their embedding's direction.
    pub fn neutral_override(&self) -> bool {
        self.control() & 1 << 21 != 0
    }
    pub fn numeric_override(&self) -> bool {
        self.control() & 1 << 22 != 0
    }
    /// The options only Unicode's full algorithm (`bidi`) applies.
    fn needs_full_bidi(&self) -> bool {
        self.invert_pre_bound() || self.invert_post_bound() || self.neutral_override() || self.numeric_override() || self.arabic_num_context()
    }
    /// fLegacyBidiClass: '+' and '-' are neutral.
    pub fn legacy_bidi_class(&self) -> bool {
        self.control() & 1 << 23 != 0
    }
    /// fMergeNeutralItems: neutrals join the strong text beside them.
    pub fn merge_neutral_items(&self) -> bool {
        self.control() & 1 << 24 != 0
    }
    /// fUseStandardBidi: the "matching pair algorithm" (the paired
    /// brackets, by a rule of Uniscribe's own: #806, #920) skipped.
    pub fn use_standard_bidi(&self) -> bool {
        self.control() & 1 << 25 != 0
    }
    /// SCRIPT_STATE's fArabicNumContext: the strong text before the
    /// paragraph was Arabic ("for EN->AN Unicode rule", W2): European
    /// digits before any strong letter are Arabic numbers, and with
    /// fContextDigits fDigitSubstitute's digits are Arabic until other
    /// text (#807).
    pub fn arabic_num_context(&self) -> bool {
        self.state() & 1 << 11 != 0
    }
    /// The state's flags each item's SCRIPT_STATE carries over
    /// (fInhibitSymSwap to fGcpClusters), in a SCRIPT_ANALYSIS.
    fn item_flags(&self) -> u32 {
        u32::from(self.state() & 0x1FC0) << 16
    }
}

const NUMERIC_SPACE: u16 = 0x20;


/// Whether a script is numeric (SCRIPT_PROPERTIES::fNumeric).
fn is_numeric(script: u16) -> bool {
    script_info(script).props[0] != 0
}

/// A script's default analysis (Wine's `scriptInformation[].a`): its
/// direction and level; a numeric script at level 2 (Arabic and Persian
/// digits) lays out right to left.
fn default_analysis(script: u16) -> Analysis {
    let info = script_info(script);
    Analysis::new(script, info.rtl, info.level).with(11, info.rtl || (info.level == 2 && info.props[0] != 0))
}

/// The numeric script of a language's own digits (LANGID's primary
/// language), for SCRIPT_STATE's fDigitSubstitute; None: European digits.
pub fn language_digits(language: u16) -> Option<u16> {
    use script::*;
    Some(match language & 0x3FF {
        0x01 => ARABIC_NUMERIC,
        0x29 => PERSIAN,
        0x39 | 0x4E | 0x57 | 0x4F | 0x61 => DEVANAGARI_NUMERIC,
        0x45 => BENGALI_NUMERIC,
        0x46 => GURMUKHI_NUMERIC,
        0x47 => GUJARATI_NUMERIC,
        0x48 => ORIYA_NUMERIC,
        0x49 => TAMIL_NUMERIC,
        0x4A => TELUGU_NUMERIC,
        0x4B => KANNADA_NUMERIC,
        0x4C => MALAYALAM_NUMERIC,
        0x1E => THAI_NUMERIC,
        0x54 => LAO_NUMERIC,
        0x51 => TIBETAN_NUMERIC,
        0x55 => MYANMAR_NUMERIC,
        0x53 => KHMER_NUMERIC,
        0x50 => MONGOLIAN_NUMERIC,
        _ => return None,
    })
}

/// The digit zero of a numeric script with digits of its own: ASCII
/// digits in an item of it, its state's fDigitSubstitute set, are shaped
/// as these.
pub fn native_zero(script: u16) -> Option<u32> {
    use script::*;
    Some(match script {
        ARABIC_NUMERIC => 0x660,
        PERSIAN => 0x6F0,
        DEVANAGARI_NUMERIC => 0x966,
        BENGALI_NUMERIC => 0x9E6,
        GURMUKHI_NUMERIC => 0xA66,
        GUJARATI_NUMERIC => 0xAE6,
        ORIYA_NUMERIC => 0xB66,
        TAMIL_NUMERIC => 0xBE6,
        TELUGU_NUMERIC => 0xC66,
        KANNADA_NUMERIC => 0xCE6,
        MALAYALAM_NUMERIC => 0xD66,
        THAI_NUMERIC => 0xE50,
        LAO_NUMERIC => 0xED0,
        TIBETAN_NUMERIC => 0xF20,
        MYANMAR_NUMERIC => 0x1040,
        KHMER_NUMERIC => 0x17E0,
        MONGOLIAN_NUMERIC => 0x1810,
        _ => return None,
    })
}

/// The code an item's character is shaped as: an ASCII digit in a
/// numeric item with fDigitSubstitute, the script's own digit.
pub fn substituted(code: u32, analysis: Analysis) -> u32 {
    match native_zero(analysis.script()) {
        Some(zero) if analysis.digit_substitute() && (0x30..=0x39).contains(&code) => zero + code - 0x30,
        _ => code,
    }
}

/// ScriptItemize without SCRIPT_CONTROL's options: the items of `text`
/// in a paragraph that is right to left (`base_rtl`) or not.
pub fn itemize(text: &[u16], base_rtl: bool) -> Vec<Item> {
    itemize_with(text, &Controls::at_level(u8::from(base_rtl)))
}

// The marks of ScriptItemize, as Windows 10.0.26100 has them (#889, runs
// 50468559694 and 50469329291, uspprobe's `marks5`, `markclass` and
// `marks6` lines: each mark after "a", after zhe, after "1", after a
// space and alone, at paragraph level 0 and 1).

/// A mark that joins the character before it whatever its script: after
/// a Latin, Greek, Cyrillic, Armenian or Georgian letter, a digit or
/// punctuation the two are an item of the script `DIACRITICAL`
/// (`marked_runs`); after a Hebrew, Arabic, Thai, Devanagari, Han, kana
/// or Hangul character it is one of that character's item. After a
/// space it is a letter of the Latin script, the space with it.
fn joining_mark(unit: u16) -> bool {
    matches!(unit, 0x0300..=0x036F | 0x0485..=0x0486 | 0x1AB0..=0x1ACE | 0x1DC0..=0x1DFF | 0x20D0..=0x20F0 | 0xFE20..=0xFE2D)
}

/// The joining marks that, alone at the start of the text, take the
/// paragraph's direction (level 1 in a right-to-left one), where the
/// others read left to right there (level 2): the grapheme joiner, the
/// double diacritics and the left half marks.
fn neutral_alone(unit: u16) -> bool {
    matches!(unit, 0x034F | 0x035C..=0x0362 | 0x1DCD | 0x1DFC | 0xFE20 | 0xFE22 | 0xFE24 | 0xFE26 | 0xFE27 | 0xFE29 | 0xFE2B | 0xFE2D)
}

/// An Arabic mark: after a letter of another script, a digit or
/// punctuation it joins as `joining_mark` does ("a" and a fatha are an
/// item of `DIACRITICAL`); alone or after a space it is an Arabic item,
/// right to left, the space with it.
fn arabic_mark(unit: u16) -> bool {
    matches!(unit, 0x0610..=0x061A | 0x064B..=0x065F | 0x0670 | 0x06D6..=0x06DC | 0x06DF..=0x06E4 | 0x06E7..=0x06E8 | 0x06EA..=0x06ED | 0x08D3..=0x08E1 | 0x08E3..=0x08FF)
}

/// A Hebrew point or accent: a Hebrew item wherever it stands, right to
/// left after a Latin letter too, and a space before it with it.
fn hebrew_mark(unit: u16) -> bool {
    matches!(unit, 0x0591..=0x05BD | 0x05BF | 0x05C1..=0x05C2 | 0x05C4..=0x05C5 | 0x05C7)
}

/// The Cyrillic marks Windows has as characters of the Latin script,
/// which read left to right and join no letter: the titlo, the
/// palatalization, the pokrytie, the hundred thousands and millions
/// signs, the combining Cyrillic letters and the right half of the
/// titlo. "a titlo b" is one Latin item, zhe and a titlo two, a space
/// and a titlo one. (U+0485 and U+0486 are `joining_mark`s.)
fn latin_mark(unit: u16) -> bool {
    matches!(unit, 0x0483..=0x0484 | 0x0487..=0x0489 | 0x2DE0..=0x2DFF | 0xA66F..=0xA672 | 0xA674..=0xA67D | 0xA69E..=0xA69F | 0xFE2F)
}

/// The Arabic signs that are neutral to Windows and read left to right
/// where nothing says otherwise: the rub el hizb and the place of
/// sajdah (#912: alone they are an Arabic item at level 0 in a
/// left-to-right paragraph and with no SCRIPT_CONTROL, at level 1 in a
/// right-to-left one; between Latin letters there at level 2).
fn arabic_sign(unit: u16) -> bool {
    matches!(unit, 0x06DE | 0x06E9)
}

/// A combining mark of a script that reads left to right and has its
/// marks in its own block (Devanagari's nukta, Thai's mai han-akat,
/// the ideographic tone marks, kana's voiced sound mark): a letter of
/// that script to the bidi algorithm, at level 2 alone in a
/// right-to-left paragraph (#912; measured for U+093C, U+0E31, U+0E47,
/// U+302A and U+3099, taken for the other such marks).
fn script_mark(unit: u16, script: u16) -> bool {
    analyzer::is_mark(u32::from(unit))
        && !(joining_mark(unit) || latin_mark(unit) || arabic_mark(unit) || hebrew_mark(unit) || (0xFE00..=0xFE0F).contains(&unit) || (0xD800..0xE000).contains(&unit))
        && !matches!(script, script::UNDEFINED | script::DIACRITICAL | script::LATIN | script::CYRILLIC | script::GREEK)
        && !default_analysis(script).rtl()
}

/// The character a mark stands on: the one before it, joiners skipped.
fn stands_on(text: &[u16], i: usize) -> Option<usize> {
    (0..i).rev().find(|&j| !is_joiner(text[j]))
}

/// The scripts whose letters make an item with their marks.
fn marked_letters(script: u16) -> bool {
    use script::*;
    matches!(script, LATIN | GREEK | CYRILLIC | ARMENIAN | GEORGIAN)
}

/// The scripts a `joining_mark` makes an item of `DIACRITICAL` with:
/// those letters, the European digits and punctuation.
fn marked_base(script: u16) -> bool {
    use script::*;
    marked_letters(script) || matches!(script, NUMERIC | NUMERIC2 | PUNCTUATION | PUNCTUATION2)
}

/// The text the bidi algorithm resolves for ScriptItemize: `text` with
/// the characters Windows gives another class than Unicode's replaced
/// by a letter of that class (#889):
/// - a `latin_mark`, and a `joining_mark` after a space, are left to
///   right, and so is the one space before them (" " and U+0301 in a
///   right-to-left paragraph are one item at level 2, where " a" is the
///   space at level 1 and the letter at 2);
/// - a Hebrew point not after a Hebrew character, and an Arabic mark
///   alone or after a space, are right to left, the space before them
///   too ("a", sheva, "b" at level 1: the sheva at level 1);
/// - a marked run of letters reads left to right; one of digits or
///   punctuation, or of marks alone, has the direction of the strong
///   character before it, left to right when there is none: "1" and
///   U+0301, "." and U+0301 and U+0301 alone are at level 2 in a
///   right-to-left paragraph, and at level 1 after an alef in either.
fn bidi_text(text: &[u16], scripts: &[u16], joins: &[bool], marked: &[bool], base: &[u16], legacy: bool) -> Vec<u16> {
    const LEFT: u16 = 0x61;
    const RIGHT: u16 = 0x5D0;
    const ARABIC: u16 = 0x627;
    const ARABIC_NUMBER: u16 = 0x661;
    const NEUTRAL: u16 = 0x21;
    let n = text.len();
    let mut out = text.to_vec();
    let blank = |i: usize| i > 0 && matches!(text[i - 1], 0x20 | 0xA0);
    let selector = |u: u16| (0xFE00..=0xFE0F).contains(&u);
    for i in 0..n {
        let u = text[i];
        // (#912: the Arabic signs that are no marks, the Slavonic
        // asterisk and the code points Windows has no script for are
        // neutral, the ends of ayah Arabic numbers; U+FE2E, a mark of a
        // left-to-right script and a variation selector with nothing
        // before it are left to right, the space before them not.)
        let alone = match u {
            0x06DD | 0x08E2 => Some(ARABIC_NUMBER),
            0x06DE | 0x06E9 | 0xA673 | 0x1ACF..=0x1AFF => Some(NEUTRAL),
            0xFE2E => Some(LEFT),
            _ if script_mark(u, scripts[i]) && (i == 0 || !default_analysis(scripts[i - 1]).rtl()) => Some(LEFT),
            _ if selector(u) && (i == 0 || scripts[i - 1] == script::CONTROL || second_selector(text, i)) => Some(LEFT),
            _ => None,
        };
        if let Some(letter) = alone {
            out[i] = letter;
            continue;
        }
        let joiner_before = i > 0 && is_joiner(text[i - 1]);
        let letter = if latin_mark(u) || (joining_mark(u) && !joins[i]) {
            LEFT
        } else if hebrew_mark(u) && (i == 0 || scripts[i - 1] != script::HEBREW || (joiner_before && stands_on(text, i).is_none_or(|j| scripts[j] != script::HEBREW))) {
            RIGHT
        } else if arabic_mark(u) && !joins[i] && (i == 0 || blank(i) || joiner_before) {
            ARABIC
        } else {
            continue;
        };
        out[i] = letter;
        if blank(i) {
            out[i - 1] = letter;
        }
    }
    // A mark in the item of another script's character (an Arabic-Indic
    // digit, a Hebrew letter) reads as that character, joiners between
    // them skipped.
    // (and so does a variation selector.)
    for i in 1..n {
        if (joins[i] && !marked[i] && !is_joiner(text[i])) || (selector(text[i]) && !matches!(text[i - 1], 0x20 | 0xA0) && scripts[i - 1] != script::CONTROL && !second_selector(text, i)) {
            out[i] = out[stands_on(text, i).unwrap_or(i - 1)];
        }
    }
    let mut start = 0;
    while start < n {
        if !marked[start] {
            start += 1;
            continue;
        }
        let end = (start..n).find(|&i| !marked[i] || base[i] != base[start]).unwrap_or(n);
        // (A sign of the Latin script is no letter: alef, U+00A9, U+0301
        // in a left-to-right paragraph is [alef] [U+00A9 U+0301] both at
        // level 1, #1012.)
        let letter = char::from_u32(u32::from(text[start])).is_none_or(|c| c.is_alphanumeric() || !(text[start] < 0x300 || (0x2000..=0x2BFF).contains(&text[start])));
        if marked_letters(base[start]) && letter {
            for i in start..end {
                if joins[i] {
                    out[i] = LEFT;
                }
            }
        } else if !(joins[start] && neutral_alone(text[start])) {
            let before = analyzer::code_points(&out[..start]).into_iter().rev().find_map(|(_, code, _)| match analyzer::bidi_class_as(code, legacy) {
                analyzer::Bidi::L => Some(LEFT),
                analyzer::Bidi::R => Some(RIGHT),
                analyzer::Bidi::AL => Some(ARABIC),
                _ => None,
            });
            out[start..end].fill(before.unwrap_or(LEFT));
        }
        start = end;
    }
    // A joiner reads as the character after it, as it is of that
    // character's item; the last one as the character before it, and
    // one alone left to right (#912: a zero-width joiner alone, before
    // "a" and after it is a Latin item at level 2 in a right-to-left
    // paragraph, before a sheva or a fatha of their items).
    // (And so does a variation selector after a tab or a line end,
    // `after_blank_control`.)
    for i in (0..n).rev() {
        if after_blank_control(text, i) {
            out[i] = text.get(i + 1).filter(|&&next| !selector(next)).map_or(LEFT, |_| out[i + 1]);
        }
        if is_joiner(text[i]) {
            out[i] = match (i + 1..n).find(|&j| !is_joiner(text[j])) {
                Some(j) => out[j],
                None => stands_on(text, i).map_or(LEFT, |j| out[j]),
            };
        }
    }
    out
}

/// ScriptItemize: the items of `text`, the last one followed by none
/// (the caller's sentinel is not among them), as Wine's itemizer makes
/// them (`_ItemizeInternal`, whose tests run on Windows): by script,
/// and with SCRIPT_CONTROL and SCRIPT_STATE by bidi level too — the
/// paragraph's level, fOverrideDirection, fLegacyBidiClass,
/// fMergeNeutralItems; numbers the algorithm leaves at level 0 raised to
/// 2, the punctuation between digits joined to them; fDigitSubstitute's
/// digits of uDefaultLanguage's (or with fContextDigits the text
/// before's) numeric script.
pub fn itemize_with(text: &[u16], controls: &Controls) -> Vec<Item> {
    itemize_classes(text, controls, None)
}

/// `itemize_with`, the characters' bidi classes given as
/// GetCharacterPlacement's (ScriptStringAnalyse's pbInClass, a GCPCLASS
/// byte per character). Text with explicit embeddings, overrides,
/// isolates or directional marks, the classes given, or SCRIPT_CONTROL's
/// fNeutralOverride, fNumericOverride, fInvertPreBoundDir or
/// fInvertPostBoundDir, is resolved by Unicode's full algorithm (`bidi`,
/// #799); fLinkStringBefore and fLinkStringAfter set the first item's
/// fLinkBefore and the last one's fLinkAfter.
pub fn itemize_classes(text: &[u16], controls: &Controls, classes: Option<&[u8]>) -> Vec<Item> {
    itemize_how(text, controls, classes, false)
}

/// ScriptItemizeOpenType's items. They are ScriptItemize's but for the
/// combining marks (#911; Windows Server 2025 10.0.26100.34034, run
/// 50482272516, uspprobe's `tags9` lines, kept as
/// `usp10/testdata/tags911-windows.txt`): a letter, digit or
/// punctuation and its mark are no item apart of the marked item's
/// script. The mark is of the item of the character before it, whatever
/// that is ("x" U+0301 "y" is one Latin item, "1" U+0301 "a" [1 U+0301]
/// [a], "." U+0301 a punctuation item, zhe and a fatha one Cyrillic
/// item), and after a space it is a space ("a", space, U+0301 in a
/// right-to-left paragraph: the letter at level 2, the other two at
/// level 1). Only marks with nothing before them keep the marked item's
/// script (U+0301 alone; U+0301 "a" is [U+0301] [a]). Hebrew points,
/// the titlo and its like are as in ScriptItemize.
pub fn itemize_open_type(text: &[u16], controls: &Controls) -> Vec<Item> {
    itemize_how(text, controls, None, true)
}

/// The OpenType script tag ScriptItemizeOpenType gives an item (#911,
/// the same run): the script's, and none for digits, for the
/// punctuation Windows numbers 2 ("." "-" "("), for spaces and control
/// characters and for the marked item's script; `latn` for the Latin
/// letters and the punctuation Windows numbers 3 ("," "$"), and for the
/// symbols and the emoji (#1002, run 50510770440, items979.c's `e1002`
/// lines: "a" U+2019 "b" and "a" U+2139 "b" are three items, each
/// `latn`; an unassigned code point's and U+2061's items none).
pub fn item_tag(s: u16) -> opentype::Tag {
    use script::*;
    match s {
        NUMERIC | NUMERIC2 | PUNCTUATION | DIACRITICAL | CR | CONTROL | UNDEFINED => [0; 4],
        VARIATION_SELECTOR => *b"qavs",
        _ => shaping::script_tag(s),
    }
}

fn itemize_how(text: &[u16], controls: &Controls, classes: Option<&[u8]>, open_type: bool) -> Vec<Item> {
    let mut items = itemize_inner(text, controls, classes, open_type);
    if controls.control.is_some() && controls.state.is_some() {
        embedding_directions(text, controls.level(), &mut items);
        number_items(text, controls, &mut items);
    }
    if controls.link_string_before() {
        if let Some(first) = items.first_mut() {
            first.analysis = first.analysis.with(12, true);
        }
    }
    if controls.link_string_after() {
        if let Some(last) = items.last_mut() {
            last.analysis = last.analysis.with(13, true);
        }
    }
    items
}

/// The items of the embedding and override codes as Windows makes them
/// with a SCRIPT_CONTROL and SCRIPT_STATE. The level is the one of the
/// character before the code (the bidi algorithm's, kept). (#829, run
/// 50312675457; #973, runs 50481309882, 50482740003 and 50484299033,
/// the 8632 `bidi60` lines, every code's item as Windows has it:)
/// - fRTL and fLayoutRTL: an RLE's or RLO's 1, an LRE's or LRO's 0,
///   whether it opens a level or is past the deepest one; a PDF's the
///   direction of the embedding innermost before it (the one it closes,
///   the paragraph's when it closes none: "a PDF H" in a right-to-left
///   paragraph is fRTL 1, "H PDF a" in a left-to-right one 0);
/// - fOverrideDirection: the character's before it, whatever the code
///   is ("RLO abc PDF": `[0 level 0 rtl 1] [1 level 1 rtl 1 override 1]
///   [4 level 1 rtl 1 override 1]`; an RLO with nothing in it is closed
///   by a PDF with no fOverrideDirection, an LRE inside an override has
///   it);
/// - a run of one code is one item, as the bidi algorithm takes it as one
///   code (`bidi::resolve`): "a RLE b PDF PDF c" is `[0] [1] [2] [3] [5]`.
fn embedding_directions(text: &[u16], base_level: u8, items: &mut Vec<Item>) {
    let odd = |l: u8| l & 1 != 0;
    // The open embeddings' levels, and the codes past the deepest one.
    let mut stack: Vec<u8> = vec![base_level];
    let mut overflow = 0usize;
    let mut at = 0;
    for (i, &unit) in text.iter().enumerate() {
        if !matches!(unit, 0x202A..=0x202E) || (i > 0 && text[i - 1] == unit) {
            continue;
        }
        let top = *stack.last().unwrap();
        let rtl = match unit {
            0x202C => {
                if overflow > 0 {
                    overflow -= 1;
                } else if stack.len() > 1 {
                    stack.pop();
                }
                odd(top)
            }
            _ => {
                let rtl = matches!(unit, 0x202B | 0x202E);
                let level = if rtl { (top + 1) | 1 } else { (top + 2) & !1 };
                if level <= bidi::UNISCRIBE_MAX_DEPTH && overflow == 0 {
                    stack.push(level);
                } else {
                    overflow += 1;
                }
                rtl
            }
        };
        while at + 1 < items.len() && items[at + 1].pos <= i {
            at += 1;
        }
        if items[at].pos == i {
            let over = if at > 0 { items[at - 1].analysis.override_direction() } else { items[at].analysis.override_direction() };
            items[at].analysis = items[at].analysis.with(10, rtl).with(11, rtl).with(21, over);
        }
    }
    // The run's other codes are of its first one's item.
    let mut k = 1;
    while k < items.len() {
        let pos = items[k].pos;
        // (A code's selector between two of them keeps them one: PDF,
        // U+FE00, PDF is one item, #988.)
        let before = if pos >= 2 && on_control(text, pos - 1) { pos - 2 } else { pos - 1 };
        if matches!(text[pos], 0x202A..=0x202E) && text[before] == text[pos] && text[items[k - 1].pos] == text[pos] {
            items.remove(k);
        } else {
            k += 1;
        }
    }
}

/// fMergeNeutralItems with no SCRIPT_STATE (#1002): Uniscribe runs no
/// bidi algorithm then, and merges by script alone. Punctuation (Windows'
/// scripts 2 and 3) and European digits (4) take the script of what is
/// before them unless that is right to left (Hebrew, Arabic and their
/// like, or an Arabic-Indic number), else of the first character after
/// them that is neither; with neither, punctuation takes the digits'
/// script, or the second punctuation's. Spaces are in whatever item they
/// are in. Measured on Windows Server 2025 (run 50509428693, items979.c's
/// `m1002` lines, every three of 16 characters, all of them so): "a.b",
/// "a1b", "a(b" one Latin item; "a" U+2019 "1" [a] [U+2019 1] (a symbol
/// takes them too, and stays an item of its own); alef "." "a" [alef]
/// [.a]; alef "." alef three items; alef "." "1" [alef] [.1 of the
/// digits]; "." "," one item of 3.
///
/// With a SCRIPT_STATE it is the same within each run of one level
/// (`merge_neutrals` without the barrier), and so in a line with nothing
/// right to left, whose font's kerning then reaches across (#964:
/// "Ty." one Latin item, where without the flag the full stop is an
/// item of its own; DrawText and an edit control shape their lines so,
/// `gdi::LineFont::line`, `controls::EditFont`; run 50497184524,
/// scripts/windows-oracle/text964.c's `items` lines: "Ty. Ty.", "(Ty)",
/// "y.1", "1.y", " .T" one item each).
fn merge_without_state(text: &[u16], scripts: &mut [u16]) {
    merge_neutrals(text, scripts, true);
}

/// `merge_without_state`; `barrier_rtl`: whether right-to-left letters
/// give nothing to the neutrals after them (no state), or are as any
/// other script (within one level). Arabic-Indic numbers give nothing
/// either way: "1" U+0661 at level 2 is two items.
fn merge_neutrals(text: &[u16], scripts: &mut [u16], barrier_rtl: bool) {
    use script::*;
    let rank = |s: u16| match s {
        PUNCTUATION => Some(0),
        PUNCTUATION2 => Some(1),
        NUMERIC => Some(2),
        _ => None,
    };
    let barrier = |s: u16| {
        let info = script_info(s);
        (barrier_rtl && info.rtl) || info.level == 2
    };
    let original = scripts.to_vec();
    let at: Vec<usize> = (0..text.len().min(scripts.len())).filter(|&i| text[i] != NUMERIC_SPACE).collect();
    for (k, &i) in at.iter().enumerate() {
        let Some(own) = rank(original[i]) else { continue };
        if k > 0 && !barrier(scripts[at[k - 1]]) {
            scripts[i] = scripts[at[k - 1]];
            continue;
        }
        let mut best = (own, original[i]);
        let mut taken = None;
        for &j in &at[k + 1..] {
            match rank(original[j]) {
                Some(r) => {
                    if r > best.0 {
                        best = (r, original[j]);
                    }
                }
                None => {
                    if !barrier(original[j]) {
                        taken = Some(original[j]);
                    }
                    break;
                }
            }
        }
        scripts[i] = taken.unwrap_or(best.1);
    }
}

/// Each code unit: whether it is a European digit the bidi algorithm
/// makes an Arabic number, one whose last strong character before it is
/// an Arabic letter (rule W2).
fn arabic_numbers(text: &[u16]) -> Vec<bool> {
    use analyzer::Bidi;
    let mut out = vec![false; text.len()];
    let mut after_arabic = false;
    for (at, code, units) in analyzer::code_points(text) {
        match analyzer::bidi_class_as(code, false) {
            Bidi::L | Bidi::R => after_arabic = false,
            Bidi::AL => after_arabic = true,
            _ => {}
        }
        if after_arabic && (0x30..=0x39).contains(&code) {
            out[at..at + units].fill(true);
        }
    }
    out
}

/// The items of numbers as Windows makes them with a SCRIPT_CONTROL and
/// SCRIPT_STATE (#851, measured: run 50334625634, scripts/windows-oracle/
/// uspprobe.c's `items3` lines):
/// - a currency or percent sign beside a number at level 2, and a
///   separator between two such numbers, are in the number's item: in a
///   right-to-left paragraph "12$", "$12" and "12%" are one item at
///   level 2 and "a 12$" is `[0 level 2] [2 level 2]`; with
///   fDigitSubstitute in a left-to-right one "12$", "12.5" and "12%" are
///   one item at level 2 (a number at level 0 keeps them apart: "12.5"
///   is three items; and a full stop after a number is none of it);
/// - with fDigitSubstitute, in a paragraph with nothing right to left,
///   the digits (at level 2) have fLayoutRTL 0 and a space is no part of
///   their item: "123 abc" is `[0 level 2] [3 level 0]`, "abc 123 def"
///   `[0] [4 level 2] [7 level 0]`, "12 34" `[0 level 2] [2 level 0]
///   [3 level 2]`.
fn number_items(text: &[u16], controls: &Controls, items: &mut Vec<Item>) {
    let n = text.len();
    let end = |items: &[Item], k: usize| items.get(k + 1).map_or(n, |it| it.pos);
    // Under fOverrideDirection the number and its sign are both at the
    // paragraph's level, and one item (#914, run 50481309882: "12$" and
    // "$12" with state 0x21, and with 0x120).
    let over = |it: &Item| controls.override_direction() && it.analysis.override_direction() && it.analysis.level() == controls.level();
    let number = |it: &Item| is_numeric(it.analysis.script()) && (it.analysis.level() == 2 || over(it));
    // (A sign at an odd level is not the number's: with fArabicNumContext
    // the '$' of "12$" is neutral, right to left.)
    let even = |it: &Item| it.analysis.level() & 1 == 0 || over(it);
    let all = |items: &[Item], k: usize, test: &dyn Fn(u16) -> bool| text[items[k].pos..end(items, k)].iter().all(|&u| test(u));
    // European terminators (the bidi class ET) and separators (ES, CS).
    let terminator = |u: u16| matches!(u, 0x23..=0x25 | 0xA2..=0xA5 | 0xB0 | 0xB1 | 0x2030..=0x2034 | 0x20A0..=0x20CF);
    let separator = |u: u16| matches!(u, 0x2B..=0x2F | 0x3A | 0xA0 | 0x2044 | 0x2212);
    // (An Arabic number takes no sign, and only a common separator
    // between it and another: U+0661 "$" "$" is [U+0661] [$$ level 0],
    // U+0661 "-" U+0661 three items; beh "1" "$" [beh] [1] [$], the "1"
    // after an Arabic letter an Arabic number; #1012.)
    let after_arabic = arabic_numbers(text);
    // (Arabic-Indic digits of European ones' item, U+0661 "1", are none.)
    let arabic = |it: &Item| (it.analysis.script() == script::ARABIC_NUMERIC && text.get(it.pos).is_some_and(|u| (0x660..=0x669).contains(u))) || after_arabic.get(it.pos).copied().unwrap_or(false);
    let european = |it: &Item| number(it) && !arabic(it);
    let common = |u: u16| matches!(u, 0x2C | 0x2E | 0x2F | 0x3A | 0xA0 | 0x2044);
    let mut k = 0;
    while k < items.len() {
        if !number(&items[k]) && even(&items[k]) && all(items, k, &terminator) {
            // The number after it, or before it.
            if k + 1 < items.len() && european(&items[k + 1]) {
                let pos = items[k].pos;
                items.remove(k);
                items[k].pos = pos;
                continue;
            }
            if k > 0 && european(&items[k - 1]) {
                items.remove(k);
                continue;
            }
        }
        if k > 0 && k + 1 < items.len() && end(items, k) - items[k].pos == 1 && separator(text[items[k].pos]) && !is_numeric(items[k].analysis.script()) && even(&items[k]) && number(&items[k - 1]) && number(&items[k + 1]) && ((european(&items[k - 1]) && european(&items[k + 1])) || (arabic(&items[k - 1]) && arabic(&items[k + 1]) && common(text[items[k].pos]))) {
            items.drain(k..k + 2);
            continue;
        }
        k += 1;
    }
    // (Under fOverrideDirection the spaces stay where they are: "12 34"
    // with state 0x120 is one item, "12 a" two, the space the number's.)
    if !controls.digit_substitute() || controls.override_direction() || controls.level() != 0 || items.iter().any(|it| it.analysis.rtl() || it.analysis.level() & 1 != 0) {
        return;
    }
    let substituted = |items: &[Item], k: usize| number(&items[k]) && text[items[k].pos..end(items, k)].iter().any(|u| (0x30..=0x39).contains(u));
    let mut k = 0;
    while k < items.len() {
        if !substituted(items, k) {
            k += 1;
            continue;
        }
        items[k].analysis = items[k].analysis.with(11, false);
        let stop = end(items, k);
        let Some(space) = (items[k].pos..stop).find(|&i| text[i] == NUMERIC_SPACE) else {
            k += 1;
            continue;
        };
        let after = (space..stop).find(|&i| text[i] != NUMERIC_SPACE);
        match after {
            // More of the number after the spaces: they are an item.
            Some(next) => {
                let digits = Item { pos: next, analysis: items[k].analysis };
                let blank = Item { pos: space, analysis: Analysis(default_analysis(script::CR).0 | controls.item_flags()) };
                items.insert(k + 1, blank);
                items.insert(k + 2, digits);
                k += 2;
            }
            // The spaces go with what follows the number.
            None if k + 1 < items.len() => {
                items[k + 1].pos = space;
                k += 1;
            }
            None => {
                items.insert(k + 1, Item { pos: space, analysis: Analysis(default_analysis(script::CR).0 | controls.item_flags()) });
                k += 2;
            }
        }
    }
}

fn itemize_inner(text: &[u16], controls: &Controls, classes: Option<&[u8]>, open_type: bool) -> Vec<Item> {
    use script::*;
    let n = text.len();
    if n == 0 {
        return Vec::new();
    }
    let mut scripts = vec![UNDEFINED; n];
    // fDigitSubstitute: the text has levels whatever is in it, so its
    // European digits are a number at level 2 with any uDefaultLanguage
    // (none, English, Hebrew, ones with digits of their own) and every
    // item keeps the state's flags. (Windows, #914, run 50481309882,
    // `state60` lines: "12" with state 0x100 is an item of state 0x102,
    // "a 12" [0x100] [0x102]; with fOverrideDirection too, 0x120, "a"
    // alone is an item of state 0x120, where 0x020 alone gives 0.)
    let mut force_levels = controls.digit_substitute();
    let mut i = 0;
    while i < n {
        let (script, units) = char_script(text, i);
        for s in scripts.iter_mut().skip(i).take(units) {
            *s = script;
        }
        for &u in &text[i..i + units] {
            force_levels |= matches!(u, 0x200B..=0x200F | 0x202A..=0x202E);
        }
        i += units;
    }
    // A combining mark goes with the character before it (`joins`), and
    // the two are an item apart from the letters after them, of the
    // script `DIACRITICAL` (`marked`); `base`: the scripts they had.
    let mut joins = vec![false; n];
    // The marks that make the letters before them an item apart
    // (`marked_runs`): ScriptItemize's marks that follow their letter
    // directly, ScriptItemizeOpenType's that follow it after a joiner.
    // Measured (#912, run 50482272516, `marks9` and `tags9` lines): "a",
    // a zero-width joiner, U+0301, "b" is one Latin item to ScriptItemize
    // and [a ZWJ U+0301] [b] to ScriptItemizeOpenType, the reverse of "a"
    // U+0301 "b"; "a" U+0301 ZWJ U+0301 "b" is four characters and "b" to
    // both.
    let mut marking = vec![false; n];
    // Joiners and the marks after them that have no character to stand
    // on (the text's start, a space or a control character before the
    // joiners): an item of the marks' script, the joiners with them.
    let mut lone = vec![false; n];
    // The marks after a space that are letters of the Latin script, and
    // the marks after them: a space and two U+0301 are one Latin item,
    // no marked one (#1012, run 50509428693, `m1002` lines).
    let mut letter_mark = vec![false; n];
    for i in 0..n {
        let u = text[i];
        let blank = i > 0 && matches!(text[i - 1], 0x20 | 0xA0);
        if i > 0 && is_joiner(text[i - 1]) && (joining_mark(u) || arabic_mark(u)) {
            let on = stands_on(text, i).filter(|&j| text[j] != NUMERIC_SPACE && scripts[j] != CONTROL && !lone[j]);
            let first = stands_on(text, i).map_or(0, |j| j + 1);
            match on {
                Some(j) => {
                    joins[i] = joining_mark(u) || joins[j] || marked_base(scripts[j]) || scripts[j] == HEBREW;
                    if joins[i] {
                        let on = scripts[j];
                        scripts[first..=i].fill(on);
                        marking[i] = open_type || marking[j];
                    }
                }
                None if joining_mark(u) => {
                    scripts[first..=i].fill(DIACRITICAL);
                    joins[first..=i].fill(true);
                    lone[first..=i].fill(true);
                }
                None => {}
            }
            continue;
        }
        if on_control(text, i) {
            // In the control character's item (`on_control`).
            scripts[i] = scripts[i - 1];
            continue;
        }
        if second_selector(text, i) {
            // A second selector is one with nothing before it.
            scripts[i] = VARIATION_SELECTOR;
            continue;
        }
        if after_blank_control(text, i) {
            // Of the script of what follows it, as a joiner is (Latin
            // with nothing, or a selector, after it).
            scripts[i] = text.get(i + 1).filter(|&&next| !selector(next)).map_or(LATIN, |_| scripts[i + 1]);
            continue;
        }
        if joining_mark(u) {
            if (blank || (i > 0 && letter_mark[i - 1])) && !open_type {
                // A letter of the Latin script, a no-break space before
                // it too.
                scripts[i] = LATIN;
                letter_mark[i] = true;
                if text[i - 1] == 0xA0 {
                    scripts[i - 1] = LATIN;
                }
            } else {
                scripts[i] = DIACRITICAL;
                joins[i] = true;
            }
        } else if arabic_mark(u) && i > 0 && (!blank || open_type) {
            joins[i] = joins[i - 1] || marked_base(scripts[i - 1]) || scripts[i - 1] == HEBREW || blank;
            // (ScriptItemizeOpenType's digits before an Arabic mark are
            // at level 2 in a left-to-right paragraph too: "1" and a
            // fatha, where "1" and U+0301 are at level 0.)
            force_levels |= open_type && joins[i];
        } else if (0xFE00..=0xFE0F).contains(&u) && i > 0 && !blank && scripts[i - 1] != CONTROL {
            // A variation selector is of the character before it, and of
            // a mark's item after a mark: "a", U+FE00, "b" is one item,
            // "x", U+0301, U+FE00, "y" [x U+0301 U+FE00] [y].
            joins[i] = joins[i - 1];
            scripts[i] = scripts[i - 1];
        }
        if i > 0 && joins[i] && scripts[i - 1] != CONTROL {
            scripts[i] = scripts[i - 1];
        }
        if joins[i] {
            lone[i] = i > 0 && lone[i - 1];
            marking[i] = if i > 0 && joins[i - 1] { marking[i - 1] } else { !open_type };
        }
    }
    // (An Arabic-Indic digit right before a European one is of the
    // European digits' run for the marks too: U+0661 "1" U+0301 is one
    // marked item, #1012.)
    let mut run_scripts = scripts.clone();
    for i in (0..n.saturating_sub(1)).rev() {
        if run_scripts[i] == ARABIC_NUMERIC && (0x660..=0x669).contains(&text[i]) && run_scripts[i + 1] == NUMERIC {
            run_scripts[i] = NUMERIC;
        }
    }
    let mut marked = marked_runs(text, &run_scripts, &joins, &marking);
    for i in 0..n {
        marked[i] |= lone[i];
    }
    let mut base = run_scripts;
    for i in 0..n {
        if marked[i] {
            scripts[i] = DIACRITICAL;
        }
    }
    // Joiners go with what follows them.
    // (The text's first character too: a joiner and a sheva are one
    // Hebrew item, a joiner and a fatha an Arabic one, #912.)
    for i in 0..n {
        if is_joiner(text[i]) {
            scripts[i] = (i + 1..n).find(|&j| !is_joiner(text[j]) && text[j] != NUMERIC_SPACE).map_or(scripts[i.saturating_sub(1)], |j| scripts[j]);
        }
    }
    // fDigitSubstitute: European digits in the language's own script.
    if controls.digit_substitute() {
        // The context before the string (fContextDigits): in a
        // right-to-left paragraph uDefaultLanguage's, in a left-to-right
        // one none (European digits). fArabicNumContext is no part of
        // it: measured on Windows (#829, run 50312675457), "12 ab 34"
        // with fContextDigits shapes its first digits the same with the
        // flag as without, Arabic-Indic only for LANG_ARABIC at an odd
        // uBidiLevel; digits after an Arabic letter are Arabic-Indic
        // whatever the language.
        // (That is the language's digits where the language reads the
        // paragraph's way: Thai digits in a left-to-right paragraph,
        // European ones in a right-to-left one, the reverse of Arabic's;
        // #974, run 50481309882, `state60` lines with uDefaultLanguage
        // LANG_THAI.)
        let language_rtl = matches!(language_digits(controls.language()), Some(ARABIC_NUMERIC | PERSIAN));
        let mut context: Option<u16> = if (controls.level() & 1 != 0) == language_rtl { None } else { Some(0) };
        for i in 0..n {
            let s = scripts[i];
            if (0x30..=0x39).contains(&text[i]) && !marked[i] {
                let language = if controls.context_digits() { context.unwrap_or(controls.language()) } else { controls.language() };
                if let Some(digits) = language_digits(language) {
                    scripts[i] = digits;
                }
            } else if !is_numeric(s) && !matches!(s, UNDEFINED | CR | CONTROL | PUNCTUATION | PUNCTUATION2 | SYMBOL | EMOJI | DIACRITICAL | VARIATION_SELECTOR) {
                context = Some(script_info(s).lang);
            }
        }
    }
    let flags = controls.item_flags();
    let bidi = controls.control.is_some() && controls.state.is_some();
    let base_level = controls.level();
    let legacy = controls.legacy_bidi_class();
    // The levels (with fOverrideDirection all the paragraph's, overridden)
    // and the levels the text would have without the override, which lay
    // numbers out.
    let mut levels: Option<Vec<u8>> = None;
    let mut layout_levels: Vec<u8> = Vec::new();
    // Each character under an override (fOverrideDirection, LRO, RLO).
    let mut overridden = vec![false; n];
    let mut strength: Vec<u8> = Vec::new();
    // Paired brackets need their rule (unless fUseStandardBidi), which only
    // the full algorithm has.
    let brackets = !controls.use_standard_bidi();
    // The text as the bidi algorithm reads it (`bidi_text`).
    let resolved_text = if bidi { bidi_text(text, &scripts, &joins, &marked, &base, legacy) } else { Vec::new() };
    let full = bidi && (bidi::has_explicit(text) || classes.is_some() || controls.needs_full_bidi() || (brackets && bidi::has_bracket(text)));
    if full {
        // Unicode's full algorithm (#799).
        let options = |over: bool| bidi::Options {
            base: base_level,
            legacy,
            override_direction: over,
            neutral_override: controls.neutral_override(),
            numeric_override: controls.numeric_override(),
            invert_pre: controls.invert_pre_bound(),
            invert_post: controls.invert_post_bound(),
            classes: classes.map(|c| c.iter().copied().chain(core::iter::repeat(0)).take(n).collect()),
            brackets,
            arabic_context: controls.arabic_num_context(),
            direct_write: false,
        };
        let resolved = bidi::resolve(&resolved_text, &options(controls.override_direction()));
        let natural = if controls.override_direction() { bidi::resolve(&resolved_text, &options(false)).levels } else { resolved.levels.clone() };
        let computed = resolved.levels;
        overridden = resolved.overridden;
        let uniform = computed.iter().all(|&l| l == computed[0]);
        if !(uniform && computed[0] & 1 == 0 && base_level & 1 == 0 && !force_levels) {
            layout_levels = natural;
            strength = resolved.strengths;
            levels = Some(computed);
        }
    } else if bidi {
        let natural = {
            // No explicit codes, and no brackets rule N0 would pair.
            let options = bidi::Options { base: base_level & 1, legacy, ..Default::default() };
            let mut l = bidi::resolve(&resolved_text, &options).levels;
            let raise = base_level & !1;
            l.iter_mut().for_each(|v| *v += raise);
            l
        };
        let computed = if controls.override_direction() {
            if !force_levels {
                force_levels = natural[0] & 1 != 0 || natural.iter().any(|&l| l != natural[0]);
            }
            overridden = vec![true; n];
            vec![base_level; n]
        } else {
            natural.clone()
        };
        let uniform = computed.iter().all(|&l| l == computed[0]);
        if !(uniform && computed[0] & 1 == 0 && base_level & 1 == 0 && !force_levels) {
            layout_levels = natural;
            strength = analyzer::bidi_strengths(&resolved_text, legacy);
            levels = Some(computed);
        }
    }
    // (The Slavonic asterisk, neutral, parts no Cyrillic item: zhe,
    // U+A673, zhe is one item; #912.)
    for (s, &u) in strength.iter_mut().zip(text) {
        if u == 0xA673 {
            *s = 2;
        }
    }
    if let Some(mut levels_v) = levels.take() {
        if controls.numeric_override() {
            // fNumericOverride: European digits are letters of their
            // embedding's direction, not numbers: at an even level with
            // the Latin letters' items, at an odd one right to left with
            // the Arabic ones' (a space beside them theirs, a sign between
            // them an item of its own). Arabic-Indic digits stay numbers.
            // A left-to-right line with nothing right to left in it has
            // no levels and keeps its number items.
            // (Windows, #867, run 50334625634, `items3` lines: "abc 123"
            // at paragraph level 1 is [abc, level 2] [" 123", level 1,
            // fRTL]; "alef 12" at level 0 [alef] [" 12", level 0]; "12.5"
            // at level 1 three items; "seen 12" at level 1 one item; run
            // 50362900312, `numeric` lines: ScriptStringOut draws "123"
            // at level 1 as TextOutW draws "321".)
            for i in 0..n {
                if (0x30..=0x39).contains(&text[i]) && scripts[i] == NUMERIC {
                    scripts[i] = if levels_v[i] & 1 != 0 { ARABIC } else { LATIN };
                    if let Some(s) = strength.get_mut(i) {
                        *s = 2;
                    }
                }
            }
        }
        {
            // An Arabic-Indic number with European digits right after it
            // is of their item: U+0661 "1" is one item of the European
            // digits' script, "1" U+0661 two (Windows, #973, run
            // 50484299033).
            for i in (0..n.saturating_sub(1)).rev() {
                if scripts[i] == ARABIC_NUMERIC && ((0x660..=0x669).contains(&text[i]) || joins[i]) && scripts[i + 1] == NUMERIC {
                    scripts[i] = NUMERIC;
                }
            }
            // Punctuation between numbers joins them.
            // (An Arabic number, of Arabic-Indic digits or of European
            // ones after an Arabic letter, only with a common separator
            // and another Arabic number; no terminator joins it: U+0661
            // "-" U+0661 and U+0661 "." "1" are three items, U+0661 "."
            // U+0661 one, U+0661 "$" "1" [U+0661] [$1], #1012.)
            let after_arabic = arabic_numbers(text);
            let arabic_at: Vec<bool> = (0..n).map(|i| ((0x660..=0x669).contains(&text[i]) && scripts[i] == ARABIC_NUMERIC) || after_arabic[i]).collect();
            let arabic = |i: usize| arabic_at[i];
            let common = |u: u16| matches!(u, 0x2C | 0x2E | 0x2F | 0x3A | 0xA0 | 0x2044);
            let mut i = 1;
            while i + 1 < n {
                if is_numeric(scripts[i - 1]) && "#$%+,-./:\u{2212}\u{2044}\u{a0}".encode_utf16().any(|c| c == text[i]) {
                    let either = arabic(i - 1) || arabic(i + 1);
                    if is_numeric(scripts[i + 1]) && (!either || (arabic(i - 1) && arabic(i + 1) && common(text[i]))) {
                        scripts[i] = scripts[i + 1];
                        levels_v[i] = levels_v[i - 1];
                        strength[i] = strength[i - 1];
                        i += 1;
                    } else if !arabic(i - 1) && "#$%+-/\u{2212}\u{2044}".encode_utf16().any(|c| c == text[i]) {
                        let mut j = i + 1;
                        while j < n {
                            if is_numeric(scripts[j]) {
                                // (Before an Arabic number a terminator
                                // is of the European one before it, and
                                // a separator of neither: "1" "$" U+0661
                                // is [1$] [U+0661], "1" "-" U+0661 three
                                // items.)
                                if arabic(j) {
                                    let of = scripts[i - 1];
                                    while i < j && matches!(text[i], 0x23..=0x25) {
                                        scripts[i] = of;
                                        levels_v[i] = levels_v[i - 1];
                                        strength[i] = strength[i - 1];
                                        i += 1;
                                    }
                                    break;
                                }
                                while i < j {
                                    scripts[i] = scripts[j];
                                    levels_v[i] = levels_v[i - 1];
                                    strength[i] = strength[i - 1];
                                    i += 1;
                                }
                            } else if text[i] != text[j] {
                                break;
                            }
                            j += 1;
                        }
                    }
                }
                i += 1;
            }
            // A selector or mark of a control character's item is at the
            // character's level (`on_control`), and so are the codes
            // after it.
            let mut on = false;
            for i in 1..n {
                if on_control(text, i) {
                    // (A C0 or C1 control character with one is at the
                    // paragraph's level: alef, U+0001, U+FE00, bet is
                    // `[0 level 1] [1 script 23 level 0] [3 level 1]`.)
                    if matches!(text[i - 1], 0..=0x1F | 0x7F..=0x9F) {
                        levels_v[i - 1] = base_level;
                    }
                    levels_v[i] = levels_v[i - 1];
                    strength[i] = strength[i - 1];
                    overridden[i] = overridden[i - 1];
                    on = true;
                } else if on && matches!(text[i], 0x202A..=0x202E) {
                    levels_v[i] = levels_v[i - 1];
                } else {
                    on = false;
                }
            }
            // (The embedding codes after such a number are at its level,
            // as after any character: "a 1 RLE b PDF 1 c" is 0 2 2 2 2
            // 2 0. Windows, #920, run 50481309882.)
            let mut raised = false;
            for i in 0..n {
                raised &= matches!(text[i], 0x202A..=0x202E);
                if raised {
                    levels_v[i] = 2;
                }
                // Numbers the algorithm left at level 0 (or at the level
                // above a right-to-left paragraph's) are at level 2.
                if !overridden[i] && !controls.numeric_override() && (levels_v[i] == 0 || (base_level & 1 != 0 && levels_v[i] == base_level + 1)) && is_numeric(scripts[i]) {
                    levels_v[i] = 2;
                    raised = true;
                }
                // A joiner is as strong as what follows it.
                if i > 0 && is_joiner(text[i]) {
                    if i + 1 == n && levels_v[i - 1] == levels_v[i] {
                        strength[i] = strength[i - 1];
                    } else if let Some(j) = (i + 1..n).take_while(|&j| levels_v[i] == levels_v[j]).find(|&j| !is_joiner(text[j]) && text[j] != NUMERIC_SPACE) {
                        strength[i] = strength[j];
                    }
                }
            }
            if controls.merge_neutral_items() {
                // Within each run of one level as with no state
                // (`merge_without_state`), but right-to-left letters are
                // no barrier there: alef "." alef at level 1 is one item
                // (#1012, run 50509428693, `m1002` lines).
                let mut start = 0;
                while start < n {
                    let end = (start + 1..n).find(|&j| levels_v[j] != levels_v[start]).unwrap_or(n);
                    merge_neutrals(&text[start..end], &mut scripts[start..end], false);
                    start = end;
                }
            }
            levels = Some(levels_v);
        }
    }
    if bidi && levels.is_none() && controls.merge_neutral_items() {
        merge_without_state(text, &mut scripts);
    }
    if levels.is_none() {
        // An Arabic-Indic number with European digits right after it is
        // of their item with no levels too: "a" U+0661 "1" is [a] [U+0661
        // 1] with no SCRIPT_CONTROL (Windows, #1002, run 50509428693,
        // `m1002` lines).
        for i in (0..n.saturating_sub(1)).rev() {
            // (Its marks too: U+0661 U+0301 "1" is one item of the
            // European digits, #1012.)
            if scripts[i] == ARABIC_NUMERIC && ((0x660..=0x669).contains(&text[i]) || joins[i]) && scripts[i + 1] == NUMERIC {
                scripts[i] = NUMERIC;
            }
        }
    }
    if controls.control.is_some() && controls.state.is_none() && controls.merge_neutral_items() {
        merge_without_state(text, &mut scripts);
    }
    if controls.merge_neutral_items() {
        // Punctuation and digits merged into a marked item are of it
        // ("a" U+0301 "1" and "1" "a" U+0301 are one item of the marks'
        // script, #1012).
        for i in 0..n {
            if scripts[i] == DIACRITICAL && !marked[i] && text[i] != NUMERIC_SPACE {
                if let Some(j) = (0..i).rev().find(|&j| marked[j]).or_else(|| (i + 1..n).find(|&j| marked[j])) {
                    marked[i] = true;
                    base[i] = base[j];
                }
            }
        }
    }
    let odd = |l: u8| l & 1 != 0;
    // The one space before a mark that joins nothing is of the mark's
    // item (`bidi_text`), like a letter before it: no space to the items.
    let mut unspaced = text.to_vec();
    for i in 0..n.saturating_sub(1) {
        let next = text[i + 1];
        if text[i] == NUMERIC_SPACE && !joins[i + 1] && (latin_mark(next) || joining_mark(next) || hebrew_mark(next) || arabic_mark(next)) {
            unspaced[i] = 0x61;
            scripts[i] = scripts[i + 1];
        }
    }
    for i in 1..n {
        // ScriptItemizeOpenType's mark after a space is a space, and so
        // is either function's variation selector (#912: a space and
        // U+FE00 are one item of the space's script).
        let mark = open_type && joins[i] && !marked[i] && (joining_mark(text[i]) || arabic_mark(text[i]));
        if unspaced[i - 1] == NUMERIC_SPACE && (mark || (0xFE00..=0xFE0F).contains(&text[i])) {
            unspaced[i] = NUMERIC_SPACE;
            scripts[i] = scripts[i - 1];
        }
    }
    let text = &unspaced[..];
    // Leading spaces take the script of what follows them.
    let mut cnt = 0;
    while cnt < n && text[cnt] == NUMERIC_SPACE && levels.as_ref().is_none_or(|l| cnt + 1 < n && l[cnt + 1] == l[0]) {
        cnt += 1;
    }
    if cnt == n {
        cnt = 0;
    }
    let mut str_ = if strength.is_empty() {
        0
    } else if strength[cnt] == 2 {
        2
    } else {
        strength[0]
    };
    let mut layout_rtl = false;
    // An item's analysis at character `at` of `script`.
    // (The state's flags are the items' only when the text has levels:
    // text all left to right in a left-to-right paragraph keeps
    // fDigitSubstitute alone. Windows, #812, run 50469329291,
    // `stateitems` lines: "abc", "a 12" and "a.b" at level 0 with
    // fInhibitSymSwap, fCharShape, fInhibitLigate, fDisplayZWG,
    // fArabicNumContext or fGcpClusters have items of state 0, with
    // fDigitSubstitute of 0x100; at level 1, and beside Hebrew or
    // Arabic at level 0, every item has the flag.)
    let flags = if levels.is_some() { flags } else { flags & 1 << 24 };
    let make = |script: u16, at: usize, layout_rtl: bool| -> Analysis {
        let mut a = Analysis(default_analysis(script).0 | flags);
        // (An item of the Arabic signs that are neutral reads left to
        // right where there are no levels: #912.)
        if levels.is_none() && (at..n).find(|&j| text[j] != NUMERIC_SPACE).is_some_and(|j| arabic_sign(text[j])) {
            a = Analysis(a.0 & !(0x1F << 16 | 3 << 10));
        }
        if let Some(levels) = &levels {
            let level = levels[at];
            a = Analysis((a.0 & !(0x1F << 16 | 3 << 10)) | u32::from(level & 0x1F) << 16).with(10, odd(level)).with(21, overridden[at]);
            a = a.with(11, if is_numeric(script) { layout_rtl } else { odd(level) });
        }
        a
    };
    if levels.is_some() {
        layout_rtl = if strength[0] == 2 { odd(layout_levels[0]) } else { base_level != 0 || odd(layout_levels[0]) };
    }
    let mut items = vec![Item { pos: 0, analysis: make(scripts[cnt], 0, layout_rtl) }];
    // Whether the item's characters so far are of a marked run (None:
    // only spaces so far, which go with either).
    let mut in_marked = (text[0] != NUMERIC_SPACE).then_some((marked[0], base[0]));
    for cnt in 1..n {
        let mut space_apart = false;
        let new_script = if text[cnt] != NUMERIC_SPACE {
            scripts[cnt]
        } else if let Some(levels) = &levels {
            let mut j = 1;
            while cnt + j < n - 1 && text[cnt + j] == NUMERIC_SPACE && levels[cnt] == levels[cnt + j] {
                j += 1;
            }
            let current = items.last().map_or(UNDEFINED, |it| it.analysis.script());
            if cnt + j < n && levels[cnt] == levels[cnt + j] {
                match scripts[cnt + j] {
                    // (#973, Windows, run 50484299033: a space before an
                    // embedding code is of the item before it, "a RLE a
                    // PDF a" with spaces between is [a ] [RLE] [ a ]
                    // [PDF] [ a]; one between an Arabic-Indic number
                    // and a European one an item of its own, U+0661, a
                    // space, "1" in a right-to-left paragraph three
                    // items at level 2.)
                    CONTROL if matches!(text[cnt + j], 0x202A..=0x202E) => current,
                    NUMERIC if current == ARABIC_NUMERIC && !overridden[cnt] => {
                        space_apart = true;
                        CR
                    }
                    s => s,
                }
            } else {
                scripts[cnt]
            }
        } else {
            // Without levels a space keeps the item it is in.
            items.last().map_or(scripts[cnt], |it| it.analysis.script())
        };
        let current = items.last().map_or(UNDEFINED, |it| it.analysis.script());
        if !strength.is_empty() {
            // A space between strong characters keeps the run strong.
            if strength[cnt] == 2 && str_ != 2 && new_script == current {
                str_ = 2;
            }
            if strength[cnt] == 0 && str_ == 2 && text[cnt] != NUMERIC_SPACE && new_script == current {
                str_ = 0;
            }
        }
        let level_break = levels.as_ref().is_some_and(|l| l[cnt] != items.last().map_or(0, |it| it.analysis.level()));
        // (With fMergeNeutralItems the items are of one script and level
        // whatever the strength.)
        let strength_break = !level_break && !strength.is_empty() && !controls.merge_neutral_items() && text[cnt] != NUMERIC_SPACE && str_ != strength[cnt];
        // An embedding code or PDF is an item alone: the space after it
        // starts one too ("a LRE a PDF a" with spaces between, in a
        // right-to-left paragraph, is five items at level 2; Windows,
        // #920, run 50484299033).
        let after_code = levels.is_some() && cnt > 0 && matches!(text[cnt - 1], 0x202A..=0x202E) && !on_control(text, cnt);
        let script_break = (text[cnt] != NUMERIC_SPACE && new_script != current) || (new_script == CONTROL && !on_control(text, cnt) && !after_blank_control(text, cnt - 1)) || after_code || space_apart;
        // Letters with a mark are an item of their own (`marked_runs`).
        // (and two marked runs of different scripts two items).
        // (Marks with nothing before them and a marked run after them
        // are one item: U+0301 "a" U+0301, #1012.)
        let marked_break = text[cnt] != NUMERIC_SPACE && in_marked.is_some_and(|(m, b)| m != marked[cnt] || (m && b != base[cnt] && b != DIACRITICAL));
        let new_run = level_break || strength_break || script_break || marked_break;
        if text[cnt] != NUMERIC_SPACE {
            in_marked = Some((marked[cnt], base[cnt]));
        } else if new_run {
            in_marked = None;
        }
        if levels.is_some() && !new_run && str_ == 2 {
            layout_rtl = odd(layout_levels[cnt]);
            if let Some(last) = items.last_mut() {
                if is_numeric(last.analysis.script()) {
                    last.analysis = last.analysis.with(11, layout_rtl);
                }
            }
        }
        if new_run {
            if !strength.is_empty() {
                str_ = strength[cnt];
            }
            if levels.is_some() {
                layout_rtl = layout_levels[cnt] != 0 && (layout_rtl || odd(layout_levels[cnt]));
            }
            items.push(Item { pos: cnt, analysis: make(new_script, cnt, layout_rtl) });
        }
    }
    if levels.is_some() {
        // A number under fOverrideDirection in a right-to-left paragraph
        // lays out right to left, wherever it stands; and Arabic-Indic
        // digits no override holds lay out right to left in any
        // paragraph. (Windows, #914, run 50481309882, `state60` lines:
        // "a 12" with state 0x21 is [rtl 1 layoutrtl 1] twice, where
        // state 1 has the digits' fLayoutRTL 0; "a" U+0661 U+0662 with
        // state 0 is [0] [2 layoutrtl 1 level 2], with 0x20 fLayoutRTL
        // 0.)
        for k in 0..items.len() {
            let a = items[k].analysis;
            if !is_numeric(a.script()) {
                continue;
            }
            let end = items.get(k + 1).map_or(n, |it| it.pos);
            // (Not when they are of European digits' item: U+0661 "1"
            // lays out as "1" does.)
            let arabic_indic = a.script() != NUMERIC && text[items[k].pos..end].iter().any(|u| (0x660..=0x669).contains(u));
            if (controls.override_direction() && odd(base_level) && a.override_direction()) || (arabic_indic && !a.override_direction()) {
                items[k].analysis = a.with(11, true);
            }
        }
    }
    if levels.is_some() && controls.numeric_override() {
        // Arabic-Indic digits stay a number at level 2 under
        // fNumericOverride, and their layout is right to left wherever
        // they stand (Windows, #867, run 50334625634: "a" and U+0661
        // U+0662 at paragraph level 0 is fLayoutRTL 1, as after alef and
        // at level 1).
        for item in &mut items {
            if item.analysis.script() == ARABIC_NUMERIC {
                item.analysis = item.analysis.with(11, true);
            }
        }
    }
    items
}

fn selector(unit: u16) -> bool {
    (0xFE00..=0xFE0F).contains(&unit)
}

/// Whether the character at `i` is a variation selector or a combining
/// mark right after a control character that takes it: one of the
/// control script but a tab, a line feed, a carriage return or the
/// paragraph separator (a C0 or C1 control, LRM, RLM, an embedding or
/// override code, a PDF), or the Arabic letter mark. Windows puts it in
/// the character's item, at the character's level, and the selector
/// after it is one with nothing before it (#988, Windows Server 2025
/// and 2022, run 50504287109, scripts/windows-oracle/items979.c's
/// `vs979` lines, `usp10/testdata/vs988-windows.txt`): RLE, U+FE00, PDF
/// is `[0 script 23 level 0 rtl 1] [2 script 23 level 0 rtl 1]` at
/// paragraph level 0; U+0001, U+FE00, U+FE01, "a" `[0 script 23] [2
/// script 93] [3 script 5]`; LRM, U+0301, "a" `[0 script 23] [2 script
/// 5]`; ALM, U+FE00 one Arabic item at level 1.
fn on_control(text: &[u16], i: usize) -> bool {
    if i == 0 || !(selector(text[i]) || joining_mark(text[i])) {
        return false;
    }
    let before = text[i - 1];
    before == 0x061C || (!matches!(before, 0x09 | 0x0A | 0x0D | 0x2029) && char_script(text, i - 1).0 == script::CONTROL)
}

/// Whether the character at `i` is a variation selector after one that
/// `on_control` or `after_blank_control` takes: one with nothing before
/// it to Windows (script 93), left to right.
fn second_selector(text: &[u16], i: usize) -> bool {
    i > 0 && selector(text[i]) && (on_control(text, i - 1) || after_blank_control(text, i - 1))
}

/// Whether the character at `i` is a variation selector after a tab, a
/// line feed, a carriage return or the paragraph separator, which
/// Windows itemizes as a joiner, of what follows it (`on_control`'s
/// run): tab, U+FE00, "a" is `[0 script 23] [1 script 5]`, alef, tab,
/// U+FE00, bet `[0 Hebrew] [1 script 23 level 0] [2 Hebrew level 1]`,
/// tab, U+FE00 alone `[0] [1 script 5]` (level 2 in a right-to-left
/// paragraph).
fn after_blank_control(text: &[u16], i: usize) -> bool {
    i > 0 && selector(text[i]) && matches!(text[i - 1], 0x09 | 0x0A | 0x0D | 0x2029)
}

/// The characters Windows itemizes apart because of a combining mark
/// (`joins`: each mark that joins the character before it; `scripts`:
/// the characters' scripts, a mark's the one of what it joins): a run of
/// letters, digits or punctuation of one script (`marked_base`) up to
/// the last mark in it, and marks with nothing before them that start
/// the text or follow a control character. Windows gives such an item a
/// script of its own (73 on Windows 10.0.26100; here `DIACRITICAL`,
/// Wine's `Script_Diacritical`: complex, fNeedsCaretInfo, fCDM,
/// fAmbiguousCharSet), whose properties keep its clusters whole.
///
/// Measured (#868, run 50362900312, uspprobe's `items3` lines of the mark
/// texts, with a SCRIPT_CONTROL and without, at paragraph level 0 and 1;
/// #889, runs 50468559694 and 50469329291), x' an x with U+0301:
/// "abx'cd" is [abx'] [cd]; "ab x' cd" is [ab ] [x' ] [cd]; "x'y" [x']
/// [y]; "a'b'c" [a'b'] [c]; "a' b'" one item; "a b'" [a ] [b']; "12a'"
/// [12] [a']; "a.'" [a] [.']; "a" zhe' [a] [zhe']; U+0301 "a" [U+0301]
/// [a]; "1'", "12'", ".'", ",'" and "$'" one item; a mark after a space
/// is none (`joining_mark`); a Hebrew, Arabic, Thai, Devanagari, Han,
/// kana or Hangul character with U+0301 keeps its script and is no item
/// apart (alef' bet is one Hebrew item), nor are Arabic-Indic digits.
///
/// A mark after a character that is no letter or digit (punctuation, a
/// symbol: "U+2019" and "U+00A9", which Windows itemizes as Latin) marks
/// the run of that same character only: "a" U+00A9 U+0301 is [a]
/// [U+00A9 U+0301], "(" "." U+0301 [(] [. U+0301], "." "." U+0301 one
/// item, as "a" "b" U+0301 and "1" "1" U+0301 are (#1012, run
/// 50509428693, items979.c's `m1002` lines).
fn marked_runs(text: &[u16], scripts: &[u16], joins: &[bool], marking: &[bool]) -> Vec<bool> {
    use script::*;
    let n = scripts.len();
    let mut marked = vec![false; n];
    // Each character's run: its script, and the character itself when it
    // is punctuation or a symbol (of Latin-1 or of U+2000 to U+2BFF, the
    // ones measured), a bracket alone; a mark, selector or joiner that of
    // the one before it.
    let mut class: Vec<(u16, u32)> = Vec::with_capacity(n);
    for i in 0..n {
        let u = text[i];
        let sign = (u < 0x300 || (0x2000..=0x2BFF).contains(&u)) && char::from_u32(u32::from(u)).is_some_and(|c| !c.is_alphanumeric());
        // (A bracket is a run alone: "(" "(" U+0301 is [(] [( U+0301].)
        let own = if matches!(u, 0x28 | 0x29 | 0x5B | 0x5D | 0x7B | 0x7D) { 0x1_0000 + i as u32 } else if sign { u32::from(u) + 1 } else { 0 };
        let c = if i > 0 && (joins[i] || is_joiner(u) || selector(u)) { class[i - 1] } else { (scripts[i], own) };
        class.push(c);
    }
    let mut start = 0;
    while start < n {
        if joins[start] {
            // Marks with nothing before them.
            let end = (start..n).find(|&i| !joins[i]).unwrap_or(n);
            if start == 0 || scripts[start - 1] == CONTROL {
                marked[start..end].fill(true);
            }
            start = end;
            continue;
        }
        let base = scripts[start];
        let end = (start + 1..n).find(|&i| scripts[i] != base || class[i] != class[start]).unwrap_or(n);
        if marked_base(base) || base == SYMBOL {
            if let Some(last) = (start..end).rev().find(|&i| joins[i] && marking[i]) {
                marked[start..=last].fill(true);
            }
        }
        start = end;
    }
    marked
}

/// ScriptLayout: the visual order of runs at these bidi levels (each
/// entry the logical run shown there), and the logical runs' visual
/// positions.
pub fn layout(levels: &[u8]) -> (Vec<usize>, Vec<usize>) {
    let mut order: Vec<usize> = (0..levels.len()).collect();
    let highest = levels.iter().copied().max().unwrap_or(0);
    let lowest_odd = levels.iter().copied().filter(|l| l & 1 == 1).min().unwrap_or(highest + 1);
    let mut level = highest;
    while level >= lowest_odd && level > 0 {
        let mut i = 0;
        while i < order.len() {
            if levels[order[i]] >= level {
                let start = i;
                while i < order.len() && levels[order[i]] >= level {
                    i += 1;
                }
                order[start..i].reverse();
            } else {
                i += 1;
            }
        }
        level -= 1;
    }
    let mut position = vec![0; order.len()];
    for (visual, &logical) in order.iter().enumerate() {
        position[logical] = visual;
    }
    (order, position)
}

// ── Shaping and placing ──────────────────────────────────────────────────

/// What ScriptShape makes of a run: its glyphs (in visual order: a right
/// to left run's reversed), each character's cluster (`pwLogClust`) and
/// each glyph's SCRIPT_VISATTR.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shaped {
    pub glyphs: Vec<LinkedGlyph>,
    pub clusters: Vec<u16>,
    pub visattrs: Vec<u16>,
}

/// Simple shaping: a glyph per character (`glyph_of` its glyph, given
/// the character's first code unit and its code point, mirrored in a
/// right-to-left run); a combining mark a glyph of the cluster of the
/// character before it; a control character, tab or joiner the blank
/// glyph, of no width. With fNoGlyphIndex the glyphs are the code units.
pub fn shape(text: &[u16], analysis: Analysis, blank: u16, glyph_of: impl FnMut(usize, u32) -> LinkedGlyph) -> Shaped {
    finish(shape_logical(text, analysis, blank, glyph_of), analysis)
}

/// Simple shaping in logical order (`shape` before a right-to-left run
/// is turned round).
pub fn shape_logical(text: &[u16], analysis: Analysis, blank: u16, glyph_of: impl FnMut(usize, u32) -> LinkedGlyph) -> Logical {
    shape_logical_with(text, analysis, blank, None, glyph_of)
}

/// `shape_logical`; `compose`: a letter and its one combining mark are
/// the precomposed character's glyph when the letter's font (of
/// `fonts`, by its index) has one: `compose(font, character)` its glyph
/// there, 0 for none. Uniscribe's ScriptShape and string analysis do
/// (measured); DirectWrite's shaping, not measured, keeps the two.
pub fn shape_logical_with(text: &[u16], analysis: Analysis, blank: u16, compose: Option<&dyn Fn(usize, u32) -> u16>, glyph_of: impl FnMut(usize, u32) -> LinkedGlyph) -> Logical {
    shape_logical_how(text, analysis, blank, compose, false, glyph_of)
}

/// The dotted circle a mark with no letter is shaped on.
const DOTTED_CIRCLE: u32 = 0x25CC;

/// Whether a character of a Hebrew item is one a point stands on: the
/// Hebrew letters, the Yiddish digraphs, the nun hafukha and the
/// presentation forms (measured: alef, U+05F0, U+05C6 and U+FB2A carry
/// a sheva; a space, a no-break space, a dotted circle, the maqaf, the
/// paseq, the sof pasuq and the geresh do not).
fn hebrew_letter(code: u32) -> bool {
    matches!(code, 0x05C6 | 0x05D0..=0x05EA | 0x05F0..=0x05F2 | 0xFB1D | 0xFB1F..=0xFB4F)
}

/// Whether a Hebrew point cannot stand on `base` (a letter) with the
/// points `before` it there, so that ScriptShape gives it a dotted
/// circle of its own (#948; Windows Server 2025 10.0.26100, run
/// 50498365137, uspprobe's `marks945` lines of bet with every two of 23
/// points and accents, kept as `usp10/testdata/hebrew948-windows.txt`,
/// DejaVu Sans and Liberation Sans): a shin or sin dot on any letter but
/// shin, and every point after one there; a hataf vowel with another
/// vowel (sheva, hiriq to qamats, qubuts, qamats qatan) and a vowel with
/// a hataf, either way round (sheva with hiriq is a pair); holam with
/// holam haser. The rest of the pairs are kept.
fn hebrew_point_is_invalid(base: u32, before: &[u32], code: u32) -> bool {
    let dot = |c: u32| matches!(c, 0x05C1 | 0x05C2);
    let vowel = |c: u32| matches!(c, 0x05B0..=0x05B8 | 0x05BB | 0x05C7);
    let hataf = |c: u32| matches!(c, 0x05B1..=0x05B3);
    let holam = |c: u32| matches!(c, 0x05B9 | 0x05BA);
    ((dot(code) || before.iter().any(|&c| dot(c))) && base != 0x05E9)
        || (vowel(code) && before.iter().any(|&c| vowel(c) && (hataf(c) || hataf(code))))
        || (holam(code) && before.iter().any(|&c| holam(c)))
}

/// Whether ScriptShape puts Hebrew point `later`, written after `earlier`
/// on the same letter, before it (#948, the `marks945` lines as for
/// `hebrew_point_is_invalid`; on a shin, `shin ...` lines): the shin and
/// sin dots go first, then dagesh and rafe, then holam and holam haser;
/// ole and the upper dot go after the vowels, meteg, dagesh, rafe and
/// holam, and after the accents below (etnahta, merkha, lower dot). The
/// other pairs keep their order (an accent below and a vowel either way
/// round, ole and the upper dot; the other accents were not measured).
fn hebrew_point_goes_before(earlier: u32, later: u32) -> bool {
    let rank = |c: u32| match c {
        0x05C1 | 0x05C2 => 0,
        0x05BC | 0x05BF => 1,
        0x05B9 | 0x05BA => 2,
        _ => 3,
    };
    let point = |c: u32| matches!(c, 0x0591 | 0x05A5 | 0x05B0..=0x05BD | 0x05BF | 0x05C5 | 0x05C7);
    rank(later) < 3 && rank(later) < rank(earlier) || (matches!(earlier, 0x05AB | 0x05C4) && point(later))
}

/// Whether ScriptShape puts dotted circles into a run of this script in
/// a font with these GSUB and GPOS tables (`shape_logical_how`). A
/// Hebrew run has them only in a font whose GSUB and GPOS both list the
/// `hebr` script; with either table or the script missing from it
/// Windows shapes a point with no letter on no circle (#949, Windows
/// Server 2025, run 50509428693, `r1002` lines: DejaVu Sans and
/// Liberation Sans with GSUB, GPOS, or the `hebr` script of either taken
/// out, a sheva alone one glyph). Tahoma, Arial and Segoe UI show none
/// for another reason: Uniscribe puts the circle in, and their own
/// GSUB's `ccmp` lookups take it out again (run 50510770440: Tahoma with
/// its ligatures that start with U+25CC taken out shapes a sheva on the
/// circle; DejaVu Sans with a ligature of the circle and each point into
/// the point alone added to its `hebr` `ccmp`, without) — which OTW's
/// GSUB does as it applies the font's lookups to the circle's glyph.
fn shapes_circles(s: u16, gsub: Option<&[u8]>, gpos: Option<&[u8]>) -> bool {
    match s {
        script::HEBREW => [opentype::Layout::gsub(gsub), opentype::Layout::gpos(gpos)].iter().all(|t| t.scripts().contains(&shaping::script_tag(s))),
        _ => matches!(s, script::ARABIC | script::THAI),
    }
}

/// `shape_logical_with`; `circles`: a mark of an Arabic or Hebrew item
/// that has no letter to stand on is shaped on a dotted circle (U+25CC,
/// `glyph_of` its glyph, none when the font has none), which starts the
/// mark's cluster and has no justification class. Measured on Windows
/// (#913; Windows Server 2025 10.0.26100.34034, run 50482272516,
/// uspprobe's `circle9` lines, kept as
/// `usp10/testdata/circle913-windows.txt`; DejaVu Sans, Tahoma and
/// Liberation Sans):
/// - an Arabic mark with nothing but such marks before it in its item:
///   a fatha alone is [circle, fatha], shadda and fatha two circles and
///   two clusters, fatha and beh [circle, fatha] [beh]. After anything
///   else it is of that character's cluster and has no circle: a space,
///   a no-break space, a tatweel, a joiner, the Arabic comma;
/// - a Hebrew point not after a Hebrew letter (`hebrew_letter`; or a
///   point that stands on one, or a joiner after either): alone, after
///   other such points, after a space, after Hebrew punctuation, after
///   U+0301 and after a dotted circle of the text itself. That is
///   DejaVu Sans and Liberation Sans; in Tahoma the font's own GSUB
///   takes the circle out again, and a font without the `hebr` script in
///   its GSUB and GPOS has none (`shapes_circles`, #949);
/// - a mark of another script in such an item (U+0301 after a beh, a
///   fatha after an alef) has none.
pub fn shape_logical_how(text: &[u16], analysis: Analysis, blank: u16, compose: Option<&dyn Fn(usize, u32) -> u16>, circles: bool, mut glyph_of: impl FnMut(usize, u32) -> LinkedGlyph) -> Logical {
    let control = analysis.script() == script::CONTROL;
    // The glyphs in logical order, and the logical glyph each code unit's
    // cluster starts at.
    let mut glyphs: Vec<LinkedGlyph> = Vec::with_capacity(text.len());
    let mut attrs: Vec<u16> = Vec::with_capacity(text.len());
    let mut unit_of: Vec<usize> = Vec::with_capacity(text.len());
    let mut cluster_of = vec![0usize; text.len()];
    let blank_glyph = |glyph: u16| LinkedGlyph { font: 0, glyph, visible: false };
    if analysis.no_glyph_index() {
        for (i, &unit) in text.iter().enumerate() {
            cluster_of[i] = i;
            unit_of.push(i);
            let justify = if unit == 0x20 { JUSTIFY_BLANK } else { JUSTIFY_CHARACTER };
            if is_joiner(unit) {
                // (No class, as with glyph indices below.)
                glyphs.push(blank_glyph(0x20));
                attrs.push(CLUSTER_START | ZERO_WIDTH);
            } else {
                glyphs.push(LinkedGlyph { font: 0, glyph: unit, visible: true });
                attrs.push(justify | CLUSTER_START);
            }
        }
    } else {
        // A letter with one combining mark whose precomposed character the
        // letter's font has is that one glyph (Windows, #829, run
        // 50312675457: "a" and U+0301 in DejaVu Sans, Tahoma, Verdana,
        // Carlito shape as a-acute's glyph, both characters its cluster;
        // "x" with one, and "e" with two, keep their mark glyphs). Arabic,
        // Hebrew and the other complex scripts compose in their fonts'
        // own tables instead.
        let compose = compose.filter(|_| !has_engine(analysis.script()));
        let points = analyzer::code_points(text);
        // An Arabic item's letters have the classes of their forms.
        let forms = (analysis.script() == script::ARABIC).then(|| {
            let options = shaping::Options::of(analysis);
            arabic::forms_linked(text, options.link_before, options.link_after)
        });
        // Whether the character before can carry a mark.
        let mut based = false;
        // The Hebrew letter the points are on, and its points so far.
        let (mut letter, mut on_letter) = (0u32, Vec::new());
        for (k, &(at, code, units)) in points.iter().enumerate() {
            let unit = text[at];
            let bare = circles
                && match analysis.script() {
                    script::ARABIC => !based && u16::try_from(code).is_ok_and(arabic_mark),
                    script::HEBREW => u16::try_from(code).is_ok_and(hebrew_mark) && (!based || hebrew_point_is_invalid(letter, &on_letter, code)),
                    // A Thai mark where the Thai engine finds it invalid
                    // (#950: mai han-akat alone, or before ko kai).
                    script::THAI => is_thai(code) && analyzer::is_mark(code) && thai_mark_is_invalid(&points[..k], code),
                    _ => false,
                };
            let circle = if bare { Some(glyph_of(at, DOTTED_CIRCLE)).filter(|g| g.glyph != 0) } else { None };
            based = match analysis.script() {
                script::HEBREW => hebrew_letter(code) || (based && circle.is_none() && (u16::try_from(code).is_ok_and(|u| hebrew_mark(u) || is_joiner(u)))),
                _ => circle.is_none(),
            };
            if hebrew_letter(code) {
                (letter, on_letter) = (code, Vec::new());
            } else if based && u16::try_from(code).is_ok_and(hebrew_mark) {
                on_letter.push(code);
            }
            if let Some(circle) = circle {
                // The circle starts the mark's cluster.
                for c in cluster_of.iter_mut().skip(at).take(units) {
                    *c = glyphs.len();
                }
                unit_of.extend([at, at]);
                glyphs.extend([circle, glyph_of(at, code)]);
                attrs.extend([CLUSTER_START, DIACRITIC]);
                continue;
            }
            // (A space inside a Hebrew item is a character like its
            // letters to Windows' justification: uJustification 2, where
            // a Latin item's is 4; run 50315332375.)
            // A zero-width joiner, non-joiner or space has no class
            // (SCRIPT_JUSTIFY_NONE) in a Latin, Cyrillic, Greek, digit,
            // punctuation or ideograph item as in an Arabic one, and
            // every glyph of a control item — a bidi mark or control, a
            // tab, a line or paragraph end, a control character with a
            // glyph or without — is a blank (SCRIPT_JUSTIFY_BLANK).
            // Windows, #929, run 50481723269, uspprobe's `zero60` lines
            // (DejaVu Sans, Tahoma and Segoe UI alike): "a" ZWJ "b" is
            // classes 2 0 2, the joiner fZeroWidth and a cluster of its
            // own; LRM alone 4 with fZeroWidth; U+0001 4 with the
            // missing glyph's width. (A Hebrew item's zero-width space
            // is a character; what its joiners are depends on the font.)
            let justify = match &forms {
                Some(forms) if arabic::classed(code) => u16::from(arabic::justification(code, forms[at])),
                _ if control => JUSTIFY_BLANK,
                _ if is_joiner(unit) && !(unit == ZWSP && analysis.script() == script::HEBREW) => 0,
                // (and so are the other spaces and the line separator:
                // U+2003, U+2009 and U+2028 between Latin letters are
                // class 4, #944's `zero60` lines.)
                _ if matches!(code, 0x20 | 0x2000..=0x200A | 0x2028) && analysis.script() != script::HEBREW => JUSTIFY_BLANK,
                _ => JUSTIFY_CHARACTER,
            };
            if let Some(compose) = compose.filter(|_| k > 0 && analyzer::is_mark(code) && !points.get(k + 1).is_some_and(|p| analyzer::is_mark(p.1))) {
                let (before_at, before, _) = points[k - 1];
                let composed = u16::try_from(before).ok().zip(u16::try_from(code).ok()).and_then(|(b, m)| crate::win32::unicode::compose(b, m));
                let base = cluster_of[before_at];
                if let (Some(composed), true) = (composed, !analyzer::is_mark(before) && base + 1 == glyphs.len() && attrs[base] & (CLUSTER_START | ZERO_WIDTH) == CLUSTER_START) {
                    let glyph = compose(glyphs[base].font, u32::from(composed));
                    if glyph != 0 && glyphs[base].visible {
                        glyphs[base].glyph = glyph;
                        for c in cluster_of.iter_mut().skip(at).take(units) {
                            *c = base;
                        }
                        continue;
                    }
                }
            }
            // (U+061C, the Arabic letter mark, is in the Arabic item it
            // stands in, and like the other bidi marks the blank glyph
            // of no width there: #816, measured on Windows.)
            // (U+007F in a control item is the font's missing glyph at
            // its width, as U+0001 is: #929, `zero60`.)
            let hebrew = analysis.script() == script::HEBREW;
            // (#944: a Hebrew item's zero-width space is a character of
            // the font, its own glyph, class 2 and no fZeroWidth, as the
            // word joiner is; DejaVu Sans: 2798.)
            let font_zwsp = hebrew && unit == ZWSP && glyph_of(at, code).glyph != 0;
            let zero = (is_joiner(unit) && !font_zwsp) || code == 0x061C || (control && (matches!(code, 0x09 | 0x0A | 0x0D) || (code >= 0x1C && code != 0x7F))) || unit == 0x09;
            // A mark of another script in an Arabic or Hebrew item is a
            // cluster of its own, a character (#947: beh, U+0301 and a
            // Hebrew item's alef, fatha are two clusters; the mark's
            // glyph is fDiacritic and fZeroWidth by its GDEF class, as in
            // DejaVu Sans, or neither, as in Liberation Sans).
            let own_marks = matches!(analysis.script(), script::ARABIC | script::HEBREW);
            let foreign = own_marks
                && analyzer::is_mark(code)
                && !matches!(code, 0x034F | 0x180B..=0x180D | 0xFE00..=0xFE0F | 0xE0100..=0xE01EF)
                && u16::try_from(code).map_or(true, |u| !(if hebrew { hebrew_mark(u) } else { arabic_mark(u) }));
            // (An item of variation selectors alone is a cluster each,
            // a character: two in DejaVu Sans are glyphs 5207 5208,
            // classes 2 2, #950's `vs945` lines.)
            let selectors = analysis.script() == script::VARIATION_SELECTOR;
            // (So is the grapheme joiner in an Arabic item: beh, U+034F,
            // beh in DejaVu Sans is glyphs 5258 1366 from the right,
            // clusters 1 1 0; #979, run 50481723269, `zero60` lines.)
            let arabic_cgj = unit == 0x034F && analysis.script() == script::ARABIC;
            // (A control item's selector, after an embedding code, is a
            // blank of its own as the code is: RLE, U+FE00 is glyphs 3 3,
            // each a cluster, fZeroWidth; #988, `vs945`.)
            if ((0xFE00..=0xFE0F).contains(&unit) || arabic_cgj) && !glyphs.is_empty() && !selectors && !control {
                // A variation selector the font has no sequence for is
                // no glyph, of the cluster before it ("a" U+FE0F "b" in
                // DejaVu Sans: glyphs 68 69, clusters 0 0 1; `zero60`;
                // after an alef, a beh, ko kai alike: #950, `vs945`).
                cluster_of[at] = cluster_of[at.saturating_sub(1)];
                continue;
            }
            unit_of.push(at);
            let thai = analysis.script() == script::THAI;
            if !glyphs.is_empty() && ((hebrew && matches!(unit, ZWJ | ZWNJ)) || (thai && unit == ZWJ) || (unit == 0x034F && !own_marks)) {
                // A Hebrew item's joiner, and U+034F (the grapheme
                // joiner) in an item of a script that composes no
                // marks of its own, is of the cluster of the character
                // before it: the blank glyph, no class, fZeroWidth (#944:
                // alef, ZWJ, bet in DejaVu Sans is classes 2 0zn 0,
                // clusters 2 2 0; "a", U+034F `2 0zn`; a Thai item's
                // zero-width joiner the same, #950).
                let owner = cluster_of[at.saturating_sub(1)];
                for c in cluster_of.iter_mut().skip(at).take(units) {
                    *c = owner;
                }
                glyphs.push(blank_glyph(blank));
                attrs.push(ZERO_WIDTH);
                continue;
            }
            if zero {
                cluster_of[at] = glyphs.len();
                glyphs.push(blank_glyph(blank));
                attrs.push(justify | CLUSTER_START | ZERO_WIDTH);
            } else if analyzer::is_mark(code) && !glyphs.is_empty() && !foreign && !selectors {
                // In the cluster of the character before it.
                let owner = cluster_of[at.saturating_sub(1)];
                for c in cluster_of.iter_mut().skip(at).take(units) {
                    *c = owner;
                }
                glyphs.push(glyph_of(at, code));
                attrs.push(DIACRITIC);
                continue;
            } else {
                let code = if analysis.mirrors() { analyzer::mirrored(code) } else { code };
                cluster_of[at] = glyphs.len();
                glyphs.push(glyph_of(at, code));
                attrs.push(justify | CLUSTER_START);
            }
            for c in cluster_of.iter_mut().skip(at + 1).take(units - 1) {
                *c = glyphs.len() - 1;
            }
        }
    }
    // A letter's Hebrew points in the order ScriptShape puts them, which
    // the font's tables then see (#948: bet, sheva, dagesh in Liberation
    // Sans is the bet-dagesh ligature and the sheva).
    if circles && analysis.script() == script::HEBREW {
        for g in 1..glyphs.len() {
            let mut at = g;
            let movable = |unit_of: &[usize], g: usize| attrs[g] == DIACRITIC && hebrew_mark(text[unit_of[g]]);
            while at > 0
                && movable(&unit_of, at)
                && movable(&unit_of, at - 1)
                && cluster_of[unit_of[at]] == cluster_of[unit_of[at - 1]]
                && hebrew_point_goes_before(u32::from(text[unit_of[at - 1]]), u32::from(text[unit_of[at]]))
            {
                glyphs.swap(at - 1, at);
                unit_of.swap(at - 1, at);
                at -= 1;
            }
        }
    }
    Logical { glyphs, attrs, unit_of, cluster_of }
}

/// A run's glyphs in the order Uniscribe gives them: a right-to-left
/// run's from its right, a cluster naming its rightmost glyph (its first
/// character's).
pub fn finish(run: Logical, analysis: Analysis) -> Shaped {
    let Logical { mut glyphs, mut attrs, cluster_of, .. } = run;
    let m = glyphs.len();
    // (After GSUB, which keeps a cluster start's class.)
    // A Hebrew letter whose cluster has more glyphs (a point, a joiner)
    // has no class: alef, qamats, bet is classes 0 0dzn 2 in logical
    // order (#944, run 50481723269, `zero60` lines).
    if analysis.script() == script::HEBREW && !analysis.no_glyph_index() {
        for g in 0..attrs.len().saturating_sub(1) {
            if attrs[g] & CLUSTER_START != 0 && attrs[g] & 0xF == JUSTIFY_CHARACTER && attrs[g + 1] & CLUSTER_START == 0 {
                attrs[g] &= !0xF;
            }
        }
    }
    // A Thai cluster's last glyph is a character (class 2) when another
    // cluster follows it, every other glyph has no class: ko kai, ZWSP,
    // kho khai is classes 2 2 0, ko kai, ZWJ, kho khai 0 2 0, mai
    // han-akat alone on its circle and then ko kai 0 2 0 (#950, runs
    // 50481723269 and 50482272516, DejaVu Sans).
    if analysis.script() == script::THAI && !analysis.no_glyph_index() {
        for g in 0..attrs.len() {
            let last = attrs.get(g + 1).is_none_or(|&a| a & CLUSTER_START != 0);
            attrs[g] = (attrs[g] & !0xF) | if last && g + 1 < attrs.len() { JUSTIFY_CHARACTER } else { 0 };
        }
    }
    if analysis.script() == script::ARABIC && !analysis.rtl() {
        // An Arabic item that reads left to right has its glyphs from
        // the right all the same, with fLogicalOrder too, its clusters
        // counted from the left (#947: the Arabic comma and a fatha at
        // paragraph level 0 are glyphs fatha, comma, clusters 0 0).
        glyphs.reverse();
        attrs.reverse();
        return Shaped { glyphs, clusters: cluster_of.iter().map(|&c| c as u16).collect(), visattrs: attrs };
    }
    if !analysis.reversed() {
        return Shaped { glyphs, clusters: cluster_of.iter().map(|&c| c as u16).collect(), visattrs: attrs };
    }
    glyphs.reverse();
    attrs.reverse();
    let clusters = cluster_of.iter().map(|&c| (m - 1 - c.min(m.saturating_sub(1))) as u16).collect();
    Shaped { glyphs, clusters, visattrs: attrs }
}

/// The glyphs of each cluster, by the characters' clusters
/// (`pwLogClust`): for each character, the range of glyphs of its
/// cluster, and the clusters as (first character, characters, glyphs).
fn clusters(clusters: &[u16], glyph_count: usize, reversed: bool) -> Vec<(usize, usize, core::ops::Range<usize>)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < clusters.len() {
        let c = clusters[i];
        let start = i;
        while i < clusters.len() && clusters[i] == c {
            i += 1;
        }
        let c = usize::from(c).min(glyph_count.saturating_sub(1));
        let glyphs = if !reversed {
            let end = clusters.get(i).map_or(glyph_count, |&n| usize::from(n)).max(c + 1).min(glyph_count);
            c..end
        } else {
            let low = clusters.get(i).map_or(0, |&n| usize::from(n) + 1).min(c);
            low..c + 1
        };
        out.push((start, i - start, glyphs));
    }
    out
}

/// ScriptGetLogicalWidths: each character's width, its cluster's
/// advances shared among its characters: character k of n in a cluster
/// W wide ends at floor((k + 1) W / n) from the cluster's first
/// character, in logical order whatever the direction. Measured on
/// Windows (#850, run 50334625634, DejaVu Sans): lam fatha alef (one
/// ligature and its mark, 14) is 4 5 5, shin dagesh qamats (16) 5 5 6,
/// beh fatha (7) 3 4, the ffi of "office" (23) 7 8 8.
pub fn logical_widths(cluster_of: &[u16], advances: &[i32], reversed: bool) -> Vec<i32> {
    let mut widths = vec![0; cluster_of.len()];
    for (start, count, glyphs) in clusters(cluster_of, advances.len(), reversed) {
        let total: i32 = advances.get(glyphs).map_or(0, |a| a.iter().sum());
        let n = count as i32;
        for (k, w) in widths[start..start + count].iter_mut().enumerate() {
            let k = k as i32;
            *w = (k + 1) * total / n - k * total / n;
        }
    }
    widths
}

/// Characters a caret stops around: `count` characters from `start`,
/// `at` from the run's first character's leading edge (a right-to-left
/// run's right end), `width` wide. A cluster shared among its characters
/// is a unit for each: `index` of the `of` characters of the cluster at
/// `span_at`, `span` wide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaretUnit {
    pub start: usize,
    pub count: usize,
    pub at: i32,
    pub width: i32,
    pub index: i32,
    pub of: i32,
    pub span_at: i32,
    pub span: i32,
}

impl CaretUnit {
    /// A unit that is no part of a shared cluster.
    pub fn alone(start: usize, count: usize, at: i32, width: i32) -> CaretUnit {
        CaretUnit { start, count, at, width, index: 0, of: 1, span_at: at, span: width }
    }
}

/// Where ScriptCPtoX and ScriptXtoCP have a run's characters, as
/// measured on Windows (#850, run 50334625634, DejaVu Sans and Tahoma;
/// ScriptStringCPtoX and ScriptStringXtoCP answer the same):
/// - a cluster of several characters whose `whole` is false is shared
///   among them, the edges at floor(k W / n) from the cluster's *left*:
///   beh fatha (7 wide, right to left) is beh 4 and fatha 3, beh fatha
///   shadda 3 2 2, lam fatha alef (14) 5 5 4, the ffi of "office" (23,
///   left to right) 7 8 8. (The logical widths of the same clusters are
///   counted from the first character instead: `logical_widths`.)
/// - a cluster that is `whole` is one unit: each of its characters has
///   the cluster's edges (shin dagesh lamed: shin 28..12 and dagesh
///   28..12; "x acute": 0..15 both), and ScriptXtoCP's trailing edge of
///   it is its character count (`whole_cluster`).
pub fn caret_units(cluster_of: &[u16], advances: &[i32], reversed: bool, whole: impl Fn(usize, usize, core::ops::Range<usize>) -> bool) -> Vec<CaretUnit> {
    let mut units = Vec::with_capacity(cluster_of.len());
    let mut at = 0;
    for (start, count, glyphs) in clusters(cluster_of, advances.len(), reversed) {
        let total: i32 = advances.get(glyphs.clone()).map_or(0, |a| a.iter().sum());
        if count == 1 || whole(start, count, glyphs) {
            units.push(CaretUnit::alone(start, count, at, total));
        } else {
            let n = count as i32;
            for k in 0..n {
                // From the cluster's left: a right-to-left cluster's
                // first character is its rightmost.
                let (from, to) = if reversed { (total - (n - k) * total / n, total - (n - k - 1) * total / n) } else { (k * total / n, (k + 1) * total / n) };
                units.push(CaretUnit { start: start + k as usize, count: 1, at: at + from, width: to - from, index: k, of: n, span_at: at, span: total });
            }
        }
        at += total;
    }
    units
}

/// Whether ScriptXtoCP has a right-to-left run's leftmost pixel (x 0)
/// in its last character (`x_to_cp`): the scripts with fNeedsCaretInfo
/// (Hebrew; Arabic has it past the end).
pub fn far_edge_inside(script: u16) -> bool {
    script_info(script).props[3] != 0
}

/// Whether a caret cannot go inside a cluster of `script` (`mark`:
/// one of its characters after the first is a combining mark, or one
/// of its glyphs a diacritic): the scripts whose SCRIPT_PROPERTIES have
/// fNeedsCaretInfo (Hebrew, Thai, the Indic ones), and a letter with
/// its combining marks in a script that is not complex (Latin "x
/// acute"). Arabic's clusters are shared among their characters, marks
/// and all (measured, `caret_units`).
pub fn whole_cluster(script: u16, mark: bool) -> bool {
    let info = script_info(script);
    info.props[3] != 0 || (mark && info.props[1] == 0)
}

/// ScriptCPtoX: the leading (or with `trailing` the trailing) edge of
/// character `cp`, from the run's left.
pub fn cp_to_x(cp: i32, trailing: bool, units: &[CaretUnit], reversed: bool) -> i32 {
    let total: i32 = units.iter().map(|u| u.width).sum();
    let chars: usize = units.iter().map(|u| u.count).sum();
    let from_start = if cp < 0 {
        0
    } else if cp as usize >= chars {
        total
    } else {
        units.iter().find(|u| (u.start..u.start + u.count).contains(&(cp as usize))).map_or(total, |u| if trailing { u.at + u.width } else { u.at })
    };
    if reversed {
        total - from_start
    } else {
        from_start
    }
}

/// ScriptXtoCP: the character at `x` and whether `x` is nearer its
/// trailing edge (then how many characters the caret passes: 1, or a
/// whole cluster's count) than its leading one (0); before the run's
/// start -1 and trailing, at or past its end the character count and
/// leading. Measured on Windows (#850, run 50334625634): a left-to-right
/// character has the pixels from its left edge to before its right one
/// ("office": o, 14 wide, is 0/0 at 0..6 and 0/1 at 7..13); a
/// right-to-left one those after its right edge's pixel down to its left
/// edge's (salam, 49 wide: x 0 is past the end, 4/0; meem is 3/1 at
/// 1..7 and 3/0 at 8..15; seen 0/1 at 30..39, 0/0 at 40..49). Inside a
/// shared cluster the character is not the one whose (whole-pixel) edges
/// ScriptCPtoX gives but the exact n-th part of the cluster `x` is in,
/// trailing from that part's middle on: in "office" the ffi ligature
/// (23 wide at 14, f f i at 14, 21 and 29) answers the first f up to
/// x 21 (1/0 at 14..17, 1/1 at 18..21), and lam fatha alef (14) from its
/// right lam 0/0 at 0..2 and 0/1 at 3..4, the fatha 1/0 at 5..6 and 1/1
/// at 7..9, alef 2/0 at 10..11 and 2/1 at 12..13.
///
/// `inclusive` (`far_edge_inside`): a right-to-left run of a script whose
/// carets go by clusters has x 0 in its last character, not past its end
/// (Hebrew "shin dagesh lamed", 28 wide: lamed, 12 wide, is 2/1 at 0..6
/// and 2/0 at 7..12, and only x -1 is 3/0).
pub fn x_to_cp(x: i32, units: &[CaretUnit], reversed: bool, inclusive: bool) -> (i32, i32) {
    let total: i32 = units.iter().map(|u| u.width).sum();
    let chars: i32 = units.iter().map(|u| u.count as i32).sum();
    let from_start = if reversed { total - x } else { x };
    if from_start < 0 {
        return (-1, 1);
    }
    for (i, u) in units.iter().enumerate().filter(|(_, u)| u.index == 0) {
        if from_start < u.span_at + u.span || (reversed && inclusive && from_start == total && u.span_at + u.span == total && u.span > 0) {
            let (inside, n) = ((from_start - u.span_at).max(0), u.of.max(1));
            let k = (inside * n / u.span.max(1)).min(n - 1);
            let trailing = 2 * n * inside >= (2 * k + 1) * u.span;
            let unit = units.get(i + k as usize).unwrap_or(u);
            return (unit.start as i32, if trailing { unit.count as i32 } else { 0 });
        }
    }
    (chars, 0)
}

/// ScriptBreak: each code unit's SCRIPT_LOGATTR (Unicode's line breaking,
/// `analyzer::line_breakpoints`): fSoftBreak and fWordStop where a line
/// may break before it, fWhiteSpace, fCharStop where a cursor may stop
/// (not inside a surrogate pair, not before a combining mark).
pub fn script_break(text: &[u16]) -> Vec<u8> {
    let points = analyzer::line_breakpoints(text, true, true);
    let mut out = vec![0u8; text.len()];
    for (at, code, units) in analyzer::code_points(text) {
        let before = points[at] & 3;
        let mut attr = 0;
        if at > 0 && matches!(before, analyzer::CAN_BREAK | analyzer::MUST_BREAK) {
            attr |= LA_SOFT_BREAK | LA_WORD_STOP;
        }
        if points[at] & 0x10 != 0 || code == u32::from(ZWSP) {
            attr |= LA_WHITE_SPACE;
        }
        if !analyzer::is_mark(code) || at == 0 {
            attr |= LA_CHAR_STOP;
        }
        out[at] = attr;
        if units == 2 {
            out[at + 1] = attr & LA_WHITE_SPACE;
        }
    }
    out
}

const LA_INVALID: u8 = 16;

/// Viramas (and Khmer's coeng, Myanmar's asat-virama, Sinhala's al-lakuna):
/// the consonant after one is in its cluster.
fn is_virama(code: u32) -> bool {
    matches!(code, 0x094D | 0x09CD | 0x0A4D | 0x0ACD | 0x0B4D | 0x0BCD | 0x0C4D | 0x0CCD | 0x0D4D | 0x0DCA | 0x0E3A | 0x0F84 | 0x1039 | 0x17D2 | 0xA8C4)
}

fn is_thai(code: u32) -> bool {
    (0x0E00..=0x0EFF).contains(&code)
}

/// Thai's and Lao's marks that sit right above the consonant: the vowel
/// signs above (mai han akat, sara i to sara uee), maitaikhu and
/// nikhahit. A consonant takes one of them.
fn is_thai_above(code: u32) -> bool {
    matches!(code, 0x0E31 | 0x0E34..=0x0E37 | 0x0E47 | 0x0E4D | 0x0EB1 | 0x0EB4..=0x0EB7 | 0x0EBB | 0x0ECD)
}

/// Whether Windows' Thai engine marks the mark `code`, after the
/// characters `before`, fInvalid. Measured on Windows 10.0.26100 (#829,
/// runs 50312675457 and 50315332375, ScriptBreak by a Thai item's
/// analysis):
/// - at the start of the text it is (sara i alone: 1);
/// - after a leading vowel it is (sara e, sara i: 0 1);
/// - a second mark right above the consonant is (ko kai, sara i, sara i;
///   mai han akat, sara i; sara i, nikhahit; maitaikhu, sara i; sara i,
///   mai ek, sara i: the last one each time), while a vowel below with
///   one above, two tone marks, thanthakhat and a tone, or a tone and
///   then the vowel are not;
/// - after a space, a digit, a full stop or a Latin letter it is not.
fn thai_mark_is_invalid(before: &[(usize, u32, usize)], code: u32) -> bool {
    let marks = before.iter().rev().take_while(|p| analyzer::is_mark(p.1)).count();
    let Some(base) = before.len().checked_sub(marks + 1).map(|b| before[b].1) else { return true };
    if matches!(base, 0x0E40..=0x0E44 | 0x0EC0..=0x0EC4) {
        return true;
    }
    is_thai_above(code) && before[before.len() - marks..].iter().any(|p| is_thai_above(p.1))
}

/// ScriptBreak with its SCRIPT_ANALYSIS (#799): `script_break`, then
/// the item's script's own rules. A script that needs caret information
/// (SCRIPT_PROPERTIES::fNeedsCaretInfo: Thai, the Indic scripts...)
/// stops the caret at its clusters alone, a consonant joined by a virama
/// to the one before not a stop; one whose engine finds invalid
/// sequences (fInvalidLogAttr) marks fInvalid on a combining mark with
/// no letter to sit on (at the item's start, after a space or a
/// non-letter).
pub fn script_break_for(text: &[u16], analysis: Analysis) -> Vec<u8> {
    let mut out = script_break(text);
    let info = script_info(analysis.script());
    let (caret, invalid) = (info.props[3] != 0, info.props[9] != 0);
    if !caret && !invalid {
        return out;
    }
    let points = analyzer::code_points(text);
    for (k, &(at, code, _)) in points.iter().enumerate() {
        let before = k.checked_sub(1).map(|p| points[p].1);
        if caret && before.is_some_and(is_virama) && char::from_u32(code).is_some_and(char::is_alphabetic) {
            out[at] &= !LA_CHAR_STOP;
        }
        if invalid && analyzer::is_mark(code) {
            let bad = if is_thai(code) {
                thai_mark_is_invalid(&points[..k], code)
            } else {
                !before.is_some_and(|b| analyzer::is_mark(b) || (char::from_u32(b).is_some_and(char::is_alphabetic) && !analyzer::is_whitespace(b)))
            };
            if bad {
                out[at] |= LA_INVALID;
                if is_thai(code) {
                    out[at] |= LA_CHAR_STOP;
                }
            }
        }
    }
    out
}

/// ScriptJustify, and SSA_FIT over a whole string: glyphs from left to
/// right with their SCRIPT_VISATTRs and advances, `dx` more or less
/// width, a kashida at least `min_kashida` wide, shared as Windows
/// shares it (`lpk::justified_kashida`, measured: more to the kashida
/// points of Arabic words, else to the blanks but one that ends the
/// glyphs, else to every glyph but the last; less from every glyph;
/// what is left over to the last takers).
pub fn justify(visattrs: &[u16], advances: &[i32], dx: i32, min_kashida: i32) -> Vec<i32> {
    let kinds: Vec<u8> = visattrs.iter().map(|&a| (a & 0xF) as u8).collect();
    let zero: Vec<bool> = visattrs.iter().map(|&a| a & ZERO_WIDTH != 0).collect();
    let diacritics: Vec<bool> = visattrs.iter().map(|&a| a & DIACRITIC != 0).collect();
    crate::win32::lpk::justified_kashida(&kinds, &zero, &diacritics, advances, dx, min_kashida)
}

/// Whether ScriptJustify answers S_FALSE and leaves the advances as they
/// were (`lpk::justify_does_nothing`: nothing takes the width; a
/// zero-width character does, #929).
/// (Windows, #865: run 50362900312, uspprobe's `sj` lines; run
/// 50375119556, the USP guest's made-up lines: "0 4" 147 wider and
/// "0 2 2 4 ..." 24 narrower are S_FALSE, one glyph alone S_OK.)
pub fn justify_does_nothing(visattrs: &[u16], dx: i32) -> bool {
    let kinds: Vec<u8> = visattrs.iter().map(|&a| (a & 0xF) as u8).collect();
    let diacritics: Vec<bool> = visattrs.iter().map(|&a| a & DIACRITIC != 0).collect();
    crate::win32::lpk::justify_does_nothing(&kinds, &diacritics, dx)
}

/// The width a tab takes at `x` (SSA_TAB, SCRIPT_TABDEF): to the next of
/// the tab stops (`stops`, in average character widths, or quarters of
/// `scale` when it is not 0) after the origin, or every 8 average
/// characters (one stop alone: every that many).
pub fn tab_width(stops: &[i32], scale: i32, origin: i32, average: i32, x: i32) -> i32 {
    let unit = |v: i32| if scale != 0 { v * scale / 4 } else { v * average };
    let origin = if origin != 0 { unit(origin) } else { 0 };
    let (every, stops) = match stops {
        [one] => (unit(*one), &[][..]),
        _ => (if scale != 0 { 32 * scale / 4 } else { 8 * average }, stops),
    };
    for &stop in stops {
        let at = origin + unit(stop.abs());
        if at > x {
            return at - x;
        }
    }
    if every <= 0 {
        return 0;
    }
    ((x - origin).div_euclid(every) + 1) * every - (x - origin)
}

// ── The process's state ──────────────────────────────────────────────────

/// A SCRIPT_CACHE: the font it was made for, and when that is a raster
/// font (GDI's bitmap faces) the DC it was made on, whose face measures
/// its characters.
#[derive(Clone)]
struct Cache {
    font: Font,
    raster_dc: Option<u32>,
}

/// A run of a string analysis: an item's glyphs, clusters, visual
/// attributes and advances.
#[derive(Clone, Default)]
struct RunGlyphs {
    shaped: Shaped,
    advances: Vec<i32>,
    /// Each glyph's GOFFSET (GPOS: marks on their bases).
    offsets: Vec<(i32, i32)>,
    /// On a DC with a raster font: each glyph's character (0: none), drawn
    /// as TextOutW draws it in the bitmap face.
    codes: Vec<u32>,
    /// After SSA_FIT: the advances before it (empty: not fitted).
    natural: Vec<i32>,
}

/// A SCRIPT_STRING_ANALYSIS.
struct StringAnalysis {
    hdc: u32,
    flags: u32,
    /// The text analysed (clipped with SSA_CLIP).
    text: Vec<u16>,
    items: Vec<Item>,
    /// Each item's glyphs (SSA_GLYPHS).
    runs: Vec<RunGlyphs>,
    /// The fonts the glyphs are of: the DC's, then those linked to it.
    fonts: Vec<Font>,
    /// The items in visual order.
    visual: Vec<usize>,
    size: (i32, i32),
    /// A CPtoX out of range: ScriptStringFree and Validate say so.
    invalid: bool,
    /// SSA_HOTKEY: the character whose underline marks it.
    hotkey: Option<usize>,
    /// The hidden prefixes (SSA_HOTKEY's '&'s): not shaped, each in the
    /// cluster of the character after it.
    hidden: Vec<bool>,
    /// The DC's font is a raster font: the glyphs are the bitmap face's
    /// characters (`RunGlyphs::codes`), its ascent this.
    raster: Option<i32>,
    /// On a raster font's DC, a string with a complex script (#810):
    /// shaped in the bitmap face's TrueType fallback (`fonts`), a glyph
    /// with no character (`RunGlyphs::codes`) one of those fonts'.
    outline: bool,
}

impl StringAnalysis {
    fn width(&self) -> i32 {
        self.runs.iter().flat_map(|r| r.advances.iter()).sum()
    }

    fn item_end(&self, item: usize) -> usize {
        self.items.get(item + 1).map_or(self.text.len(), |it| it.pos)
    }

    /// The item's characters' widths as they are drawn: its clusters'
    /// shared among their characters, a hidden prefix none.
    fn drawn_widths(&self, item: usize) -> Vec<i32> {
        let run = &self.runs[item];
        let (start, end) = (self.items[item].pos, self.item_end(item));
        let kept: Vec<usize> = (start..end).filter(|&i| !self.hidden.get(i).copied().unwrap_or(false)).collect();
        let clusters: Vec<u16> = kept.iter().map(|&i| run.shaped.clusters[i - start]).collect();
        let shared = logical_widths(&clusters, &run.advances, self.items[item].analysis.reversed());
        let mut widths = vec![0; end - start];
        for (&i, w) in kept.iter().zip(shared) {
            widths[i - start] = w;
        }
        widths
    }

    /// The item's logical widths: a hidden prefix is a character of the
    /// cluster after it (Windows, #829 and #853, runs 50325078160 and
    /// 50334625634: "&File" with SSA_HOTKEY has the logical widths
    /// 5 5 5 5 10 where "File" has 10 5 5 10; "o&ffice" in DejaVu Sans
    /// 14 5 6 6 6 13 14, the ffi ligature's 23 among four).
    fn item_widths(&self, item: usize) -> Vec<i32> {
        let run = &self.runs[item];
        logical_widths(&run.shaped.clusters, &run.advances, self.items[item].analysis.reversed())
    }

    fn item_width(&self, item: usize) -> i32 {
        self.runs[item].advances.iter().sum()
    }

    /// The item's characters as a caret has them (`caret_units`).
    fn item_units(&self, item: usize) -> Vec<CaretUnit> {
        let run = &self.runs[item];
        let analysis = self.items[item].analysis;
        let pos = self.items[item].pos;
        caret_units(&run.shaped.clusters, &run.advances, analysis.reversed(), |start, count, _| {
            let mark = (start + 1..start + count).any(|i| self.text.get(pos + i).is_some_and(|&u| analyzer::is_mark(u32::from(u))));
            whole_cluster(analysis.script(), mark)
        })
    }

    /// ScriptStringCPtoX.
    fn cp_to_x(&self, cp: i32, trailing: bool) -> Option<i32> {
        let mut x = 0;
        for &item in &self.visual {
            let (start, end) = (self.items[item].pos as i32, self.item_end(item) as i32);
            if (start..end).contains(&cp) {
                return Some(x + cp_to_x(cp - start, trailing, &self.item_units(item), self.items[item].analysis.reversed()));
            }
            x += self.item_width(item);
        }
        None
    }

    /// Every character's leading and trailing edge (ScriptStringCPtoX's
    /// of each), from the string's left.
    fn edges(&self) -> Vec<(i32, i32)> {
        let mut edges = vec![(0, 0); self.text.len()];
        let mut x = 0;
        for &item in &self.visual {
            let (start, reversed) = (self.items[item].pos, self.items[item].analysis.reversed());
            let width = self.item_width(item);
            for unit in self.item_units(item) {
                let (lead, trail) = if reversed { (width - unit.at, width - unit.at - unit.width) } else { (unit.at, unit.at + unit.width) };
                for e in edges.iter_mut().skip(start + unit.start).take(unit.count) {
                    *e = (x + lead, x + trail);
                }
            }
            x += width;
        }
        edges
    }

    /// ScriptStringXtoCP.
    fn x_to_cp(&self, x: i32) -> (i32, i32) {
        let mut left = 0;
        let last = self.visual.len().saturating_sub(1);
        for (v, &item) in self.visual.iter().enumerate() {
            let width = self.item_width(item);
            if (x < left && v == 0) || x < left + width || v == last {
                let analysis = self.items[item].analysis;
                let (cp, trailing) = x_to_cp(x - left, &self.item_units(item), analysis.reversed(), far_edge_inside(analysis.script()));
                return (cp + self.items[item].pos as i32, trailing);
            }
            left += width;
        }
        (self.text.len() as i32, 0)
    }

    /// Where the hotkey's underline goes, from the string's left (its
    /// left and width): from the hidden prefix's leading edge to the
    /// prefixed character's trailing one, their shares of the cluster
    /// they are in. Measured on Windows (#853, #850, run 50334625634,
    /// DejaVu Sans; DrawTextW underlines the same pixels): "&File" 12
    /// (F kerned to i), "F&ile" 7 from 12, "o&ffice" 11 from 14 and
    /// "off&ice" 12 from 25 (the '&' and one letter of the ffi
    /// ligature, 23 among four); "s&alam" 10 of lam-alef's 14 (the '&'
    /// and lam of three), "lam &alef" 9; "&beh fatha beh" 5 of 7;
    /// "&shin dagesh lamed" and "shin &dagesh lamed" the whole 16.
    fn hotkey_span(&self, hotkey: usize) -> Option<(i32, i32)> {
        let prefix = hotkey.checked_sub(1)?;
        let a = self.cp_to_x(prefix as i32, false)?;
        let b = self.cp_to_x(hotkey as i32, true)?;
        Some((a.min(b), (a - b).abs()))
    }
}

#[derive(Default)]
pub struct State {
    caches: HashMap<u32, Cache>,
    strings: HashMap<u32, StringAnalysis>,
    /// ScriptGetProperties' table, made once.
    properties: u32,
}

// ── Guest memory ─────────────────────────────────────────────────────────

fn read(memory: &mut dyn GuestMemory, at: u64, len: usize) -> Vec<u8> {
    if at == 0 || len == 0 {
        return Vec::new();
    }
    memory.read_bytes_at(at, len).unwrap_or_else(|| vec![0; len])
}

fn write(memory: &mut dyn GuestMemory, at: u64, bytes: &[u8]) {
    if at != 0 && !bytes.is_empty() {
        let _ = memory.write_bytes_at(at, bytes);
    }
}

fn read_u16s(memory: &mut dyn GuestMemory, at: u64, count: usize) -> Vec<u16> {
    read(memory, at, count * 2).chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

fn read_i32s(memory: &mut dyn GuestMemory, at: u64, count: usize) -> Vec<i32> {
    read(memory, at, count * 4).chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

fn read_u32(memory: &mut dyn GuestMemory, at: u64) -> u32 {
    let b = read(memory, at, 4);
    if b.len() < 4 {
        return 0;
    }
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

fn write_u16s(memory: &mut dyn GuestMemory, at: u64, values: &[u16]) {
    write(memory, at, &values.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
}

fn write_i32s(memory: &mut dyn GuestMemory, at: u64, values: &[i32]) {
    write(memory, at, &values.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
}

fn write_u32(memory: &mut dyn GuestMemory, at: u64, value: u32) {
    write(memory, at, &value.to_le_bytes());
}

fn read_ptr(memory: &mut dyn GuestMemory, at: u64) -> u64 {
    let size = memory.ptr_size() as usize;
    let b = read(memory, at, size);
    b.iter().rev().fold(0u64, |v, &byte| v << 8 | u64::from(byte))
}

fn write_ptr(memory: &mut dyn GuestMemory, at: u64, value: u64) {
    let size = memory.ptr_size() as usize;
    write(memory, at, &value.to_le_bytes()[..size]);
}

fn alloc(ctx: &ApiContext, size: u32) -> u32 {
    ctx.shared.borrow_mut().heap.alloc(size.max(16)).unwrap_or(0)
}

fn free(ctx: &ApiContext, block: u32) {
    if block != 0 {
        ctx.shared.borrow_mut().heap.free(block);
    }
}

// ── Fonts ────────────────────────────────────────────────────────────────

/// The DC's font and LOGFONT.
fn dc_font(ctx: &ApiContext, hdc: u32) -> Option<(Font, LogFont)> {
    let (font, attrs) = ttfont::dc_font(ctx, hdc)?;
    let lf = ctx.shared.borrow().gdi.font(attrs.font);
    Some((font, lf))
}

/// The font of a SCRIPT_CACHE (`psc`), made from the DC's when it has
/// none yet (E_PENDING without a DC).
fn cache_font(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, psc: u64) -> Result<Font, u32> {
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
    let raster_dc = (!ttfont::is_truetype(ctx, hdc)).then_some(hdc);
    let token = alloc(ctx, 16);
    ctx.shared.borrow_mut().ext.get_mut::<State>().caches.insert(token, Cache { font: font.clone(), raster_dc });
    write_ptr(memory, psc, u64::from(token));
    Ok(font)
}

/// The DC whose raster font (System, MS Sans Serif: a bitmap face) the
/// item chain's calls measure and draw with (#799): `hdc` when its font
/// is one, else (no DC given) the one the cache was made on, while it
/// lives; None for a TrueType font.
fn raster_dc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, psc: u64) -> Option<u32> {
    if hdc != 0 {
        return (!ttfont::is_truetype(ctx, hdc)).then_some(hdc);
    }
    let token = if psc != 0 { read_ptr(memory, psc) as u32 } else { 0 };
    let shared = ctx.shared.borrow();
    let dc = shared.ext.get::<State>().caches.get(&token)?.raster_dc?;
    shared.gdi.dcs.contains_key(&dc).then_some(dc)
}

/// An item's SCRIPT_ANALYSIS at `psa` (0: none) as the chain's calls use
/// it: with fNoGlyphIndex when the DC's (or the cache's) font is a raster
/// one, whatever the caller's says (Windows does not set it there, #829).
fn item_analysis(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, psc: u64, psa: u64) -> Analysis {
    let analysis = Analysis(if psa != 0 { read_u32(memory, psa) } else { 0 });
    if !analysis.no_glyph_index() && raster_dc(ctx, memory, hdc, psc).is_some() {
        return analysis.with(15, true);
    }
    analysis
}

/// A raster font's SCRIPT_FONTPROPERTIES, as Windows gives the System
/// font's (#829, run 50312675457): wgBlank and wgInvalid the space,
/// wgDefault its default character, no kashida.
pub const RASTER_FONT_PROPERTIES: [u16; 4] = [0x20, RASTER_DEFAULT, 0x20, 0xFFFF];
/// The bitmap faces' default character (tmDefaultChar; the System
/// font's on Windows: 128).
const RASTER_DEFAULT: u16 = 128;

/// Whether ScriptShape refuses an item of this script on a raster font
/// (USP_E_SCRIPT_NOT_IN_FONT): Windows does Hebrew's and Arabic's on the
/// System font (#829, run 50312675457; an item of ALM alone too), so
/// that the program takes another font. The control characters' items
/// are shaped (blank).
fn raster_lacks_script(s: u16) -> bool {
    s != script::CONTROL && has_engine(s)
}

/// The glyph ScriptShape gives a raster font's character (#829, the
/// System font on Windows): its code, the blank (32) for one of no width
/// (LRM, an embedding code), the default character for one the face has
/// not (an isolate, U+2067: 128).
fn raster_glyph(code: u16, zero_width: bool) -> u16 {
    if zero_width {
        0x20
    } else if gdi::mixed::bitmap_byte(u32::from(code)).is_none() {
        RASTER_DEFAULT
    } else {
        code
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

/// A glyph's ABC widths, its advance the one GDI draws (a + b + c).
fn glyph_abc(font: &Font, glyph: u16) -> (i32, i32, i32) {
    let (a, b, _) = font.abc(glyph);
    let advance = font.advance(glyph);
    (a, b as i32, advance - a - b as i32)
}

// ── ScriptStringAnalyse ──────────────────────────────────────────────────

/// SCRIPT_TABDEF: (tab stops, iScale, iTabOrigin).
fn read_tabdef(memory: &mut dyn GuestMemory, at: u64) -> (Vec<i32>, i32, i32) {
    if at == 0 {
        return (Vec::new(), 0, 0);
    }
    let ptr = u64::from(memory.ptr_size());
    let count = read_u32(memory, at) as i32;
    let scale = read_u32(memory, at + 4) as i32;
    let stops_at = read_ptr(memory, at + 8);
    let origin = read_u32(memory, at + 8 + ptr) as i32;
    let stops = if stops_at != 0 && count > 0 { read_i32s(memory, stops_at, count.min(256) as usize) } else { Vec::new() };
    (stops, scale, origin)
}

/// The items of a string whose `hidden` characters (SSA_HOTKEY's
/// prefixes) are not there: the items of the text without them, each
/// prefix in the item of the character after it. Windows draws
/// "s&alam" (seen, '&', lam, alef, meem) with SSA_HOTKEY, and DrawTextW
/// draws it, as salam with one more row of underline (run 50315332375,
/// DejaVu Sans): the letters join across the prefix.
pub fn itemize_hidden(text: &[u16], hidden: &[bool], controls: &Controls, classes: Option<&[u8]>) -> Vec<Item> {
    if !hidden.iter().any(|&h| h) {
        return itemize_classes(text, controls, classes);
    }
    let kept: Vec<usize> = (0..text.len()).filter(|&i| !hidden[i]).collect();
    let stripped: Vec<u16> = kept.iter().map(|&i| text[i]).collect();
    let stripped_classes: Option<Vec<u8>> = classes.map(|c| kept.iter().map(|&i| c.get(i).copied().unwrap_or(0)).collect());
    let mut items = itemize_classes(&stripped, controls, stripped_classes.as_deref());
    for item in &mut items {
        // The item's first character in the text, and the prefixes
        // right before it.
        let mut pos = kept.get(item.pos).copied().unwrap_or(text.len());
        while pos > 0 && hidden[pos - 1] {
            pos -= 1;
        }
        item.pos = pos;
    }
    items
}

/// SSA_HOTKEY's prefixes in `text`: which characters are a hidden '&'
/// (each '&' before another character; of "&&" the first), and the
/// character the first single '&' marks, as DrawText takes them.
pub fn hotkey_prefixes(text: &[u16]) -> (Vec<bool>, Option<usize>) {
    const AMP: u16 = b'&' as u16;
    let mut hidden = vec![false; text.len()];
    let mut hotkey = None;
    let mut i = 0;
    while i < text.len() {
        if text[i] == AMP && i + 1 < text.len() {
            hidden[i] = true;
            if text[i + 1] != AMP && hotkey.is_none() {
                hotkey = Some(i + 1);
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    (hidden, hotkey)
}

/// The caller's logical widths (ScriptStringAnalyse's piDx) on a run's
/// glyphs: each cluster as wide as its characters' widths together, the
/// difference on its first glyph.
pub fn apply_logical_widths(clusters_of: &[u16], advances: &mut [i32], reversed: bool, widths: &[i32]) {
    for (start, count, glyphs) in clusters(clusters_of, advances.len(), reversed) {
        if glyphs.is_empty() {
            continue;
        }
        let wanted: i32 = widths.iter().skip(start).take(count).sum();
        let now: i32 = advances[glyphs.clone()].iter().sum();
        let first = if reversed { glyphs.end - 1 } else { glyphs.start };
        advances[first] += wanted - now;
    }
}

/// The string analysis of `text` (shaped with SSA_GLYPHS on `hdc`), its
/// items by `controls`; `dx` the caller's logical widths (piDx), and
/// with SSA_FIT the width it is justified to.
#[allow(clippy::too_many_arguments)]
fn analyse(ctx: &ApiContext, hdc: u32, text: Vec<u16>, flags: u32, controls: &Controls, tabs: &(Vec<i32>, i32, i32), dx: Option<&[i32]>, req_width: i32, classes: Option<&[u8]>) -> Result<StringAnalysis, u32> {
    let (hidden, hotkey) = if flags & SSA_HOTKEYONLY != 0 { hotkey_prefixes(&text) } else { (vec![false; text.len()], None) };
    let items = itemize_hidden(&text, &hidden, controls, classes);
    let mut analysis = StringAnalysis { hdc, flags, text, items, runs: Vec::new(), fonts: Vec::new(), visual: Vec::new(), size: (0, 0), invalid: false, hotkey: None, hidden: hidden.clone(), raster: None, outline: false };
    let levels: Vec<u8> = analysis.items.iter().map(|it| it.analysis.level()).collect();
    analysis.visual = layout(&levels).0;
    if flags & SSA_HOTKEY != 0 {
        analysis.hotkey = hotkey;
    }
    if flags & SSA_GLYPHS == 0 {
        return Ok(analysis);
    }
    let (base, lf) = dc_font(ctx, hdc).ok_or(E_INVALIDARG)?;
    let raster = !ttfont::is_truetype(ctx, hdc);
    // The text as it is shaped: fDigitSubstitute's digits the script's.
    // (A hidden prefix is not shaped at all, `shape_items`.)
    let shaping = substituted_text(&analysis.text, &analysis.items);
    // Each character's glyph: the DC's font's, or with fallback the
    // linked fonts', as TextOutW takes them.
    let mut glyph_at: HashMap<usize, LinkedGlyph> = HashMap::new();
    // A raster font's string with a complex script: shaped in TrueType
    // as TextOutW shapes it on that DC (`gdi::mixed`, #810).
    let fallback = if raster && crate::win32::lpk::needs_shaping(&shaping) { gdi::mixed::fallback_linked(ctx, hdc, &shaping) } else { None };
    if let Some(linked) = fallback {
        for (g, &start) in linked.glyphs.iter().zip(&linked.starts) {
            glyph_at.insert(start, *g);
        }
        analysis.fonts = linked.fonts;
        analysis.outline = true;
    } else if flags & (SSA_FALLBACK | SSA_LINK) != 0 && !raster {
        let linked = ttfont::link_with(ctx, &lf, &base, &shaping, false);
        for (g, &start) in linked.glyphs.iter().zip(&linked.starts) {
            glyph_at.insert(start, *g);
        }
        analysis.fonts = linked.fonts;
    } else {
        analysis.fonts = vec![base.clone()];
    }
    let measure = |codes: &[u32]| raster_advances(ctx, hdc, codes);
    let shaper = if analysis.outline {
        Shaper { fonts: &analysis.fonts, glyph_at, raster: None, face_kept: Some(&measure as &dyn Fn(&[u32]) -> Vec<i32>) }
    } else {
        Shaper { fonts: &analysis.fonts, glyph_at, raster: if raster { Some(&measure as &dyn Fn(&[u32]) -> Vec<i32>) } else { None }, face_kept: None }
    };
    let runs = shape_items(&shaper, &shaping, &analysis.items, flags, &hidden, tabs, dx);
    analysis.runs = runs;
    // ScriptString_pSize stays the string's own width under SSA_FIT
    // (measured, #829: "Fit this line" fitted to 40 more and to 10 less
    // has its size as without the flag; the logical widths, CPtoX and
    // the drawing are the fitted ones).
    let natural = analysis.width();
    // SSA_FIT: the string justified to the width asked for.
    if flags & SSA_FIT != 0 && req_width > 0 {
        // Over the whole string's glyphs from left to right (Windows,
        // run 50315332375: "shalom olam " 13 wider gives 1 to each
        // glyph but the space that ends the line, and one more to the
        // four rightmost of them, the first four letters).
        let order = analysis.visual.clone();
        let visattrs: Vec<u16> = order.iter().flat_map(|&k| analysis.runs[k].shaped.visattrs.iter().copied()).collect();
        let advances: Vec<i32> = order.iter().flat_map(|&k| analysis.runs[k].advances.iter().copied()).collect();
        // Arabic by kashidas as wide as the font's (Windows, #849, run
        // 50470916569, `sweep5`: 720 lines of DejaVu Sans and Tahoma
        // from 1 to 120 wider are ScriptJustify's with iMinKashida the
        // kashida glyph's advance, every one). A font with no kashida
        // glyph: none (not measured).
        let min_kashida = if raster { 0 } else { analysis.fonts.first().and_then(font_kashida).map_or(0, |k| k.1) };
        let fitted = justify(&visattrs, &advances, req_width - natural, min_kashida);
        let mut at = 0;
        for &k in &order {
            let n = analysis.runs[k].advances.len();
            analysis.runs[k].natural = analysis.runs[k].advances.clone();
            analysis.runs[k].advances.copy_from_slice(&fitted[at..at + n]);
            at += n;
        }
    }
    analysis.size = (natural, base.text_metrics().height);
    if raster {
        if let Some((_, face)) = gdi::mixed::layout_on_dc(ctx, hdc, &[]) {
            analysis.size.1 = face.height;
            analysis.raster = Some(face.ascent);
        }
    }
    Ok(analysis)
}

/// The text of items as it is shaped: an item's ASCII digits its
/// script's own with fDigitSubstitute (`substituted`).
fn substituted_text(text: &[u16], items: &[Item]) -> Vec<u16> {
    let mut shaping = text.to_vec();
    for (k, item) in items.iter().enumerate() {
        let end = items.get(k + 1).map_or(shaping.len(), |it| it.pos);
        for unit in &mut shaping[item.pos..end] {
            *unit = substituted(u32::from(*unit), item.analysis) as u16;
        }
    }
    shaping
}

/// What shapes a string's items: its fonts (the DC's first, then those
/// linked to it), each character's glyph by its first code unit (none:
/// the DC's font's own), and on a DC with a raster font the advances of
/// glyphs that are its characters.
struct Shaper<'a> {
    fonts: &'a [Font],
    glyph_at: HashMap<usize, LinkedGlyph>,
    raster: Option<&'a dyn Fn(&[u32]) -> Vec<i32>>,
    /// A raster font's string shaped in TrueType (#810): the advances of
    /// characters in the bitmap face, which keeps a glyph that is a
    /// character of its own (`gdi::mixed::kept_byte`).
    face_kept: Option<&'a dyn Fn(&[u32]) -> Vec<i32>>,
}

/// Each item of a string shaped and placed, as ScriptStringAnalyse(SSA_GLYPHS)
/// does it (and GDI's text of complex scripts, `lpk`): a glyph per
/// character, the script's OpenType features in the run's font, GPOS;
/// `hidden` code units (SSA_HOTKEYONLY's prefixes) not shaped at all
/// and each in the cluster of the character after it, SSA_TAB's tabs to
/// their stops, the caller's widths (piDx).
///
/// Measured on Windows (#853, run 50334625634, DejaVu Sans): "F&ile"
/// with SSA_HOTKEY is as wide as "File" (39: F kerned to i across the
/// prefix, 12 for 14), "T&o" 25 as "To"; "o&ffice" and "of&fice" keep
/// the ffi ligature, "lam &alef" lam-alef.
fn shape_items(shaper: &Shaper, text: &[u16], items: &[Item], flags: u32, hidden: &[bool], tabs: &(Vec<i32>, i32, i32), dx: Option<&[i32]>) -> Vec<RunGlyphs> {
    let mut runs: Vec<RunGlyphs> = Vec::with_capacity(items.len());
    let base = &shaper.fonts[0];
    let blank = base.glyph(0x20);
    let average = base.text_metrics().average_width;
    for (k, item) in items.iter().enumerate() {
        let end = items.get(k + 1).map_or(text.len(), |it| it.pos);
        // The characters shaped: the item's but its hidden prefixes.
        let kept: Vec<usize> = (item.pos..end).filter(|&i| !hidden.get(i).copied().unwrap_or(false)).collect();
        let piece: Vec<u16> = kept.iter().map(|&i| text[i]).collect();
        let piece = &piece[..];
        let mut codes: Vec<u32> = Vec::new();
        let composed = |font: usize, code: u32| shaper.fonts.get(font).map_or(0, |f| f.glyph(code));
        let compose: Option<&dyn Fn(usize, u32) -> u16> = if shaper.raster.is_some() { None } else { Some(&composed) };
        let circles = shaper.raster.is_none() && !item.analysis.no_glyph_index() && shapes_circles(item.analysis.script(), tables(base).gsub, tables(base).gpos);
        let logical = shape_logical_how(piece, item.analysis, blank, compose, circles, |at, code| {
            if shaper.raster.is_some() {
                codes.push(code);
                return LinkedGlyph { font: 0, glyph: (codes.len() - 1) as u16, visible: true };
            }
            if code == DOTTED_CIRCLE && piece[at] != 0x25CC {
                // The circle under a mark that has no letter.
                return LinkedGlyph { font: 0, glyph: base.glyph(code), visible: true };
            }
            match shaper.glyph_at.get(&kept[at]) {
                // A mirrored bracket of a right-to-left run: the font's.
                Some(g) if g.font == 0 && item.analysis.rtl() => LinkedGlyph { font: 0, glyph: base.glyph(code), visible: true },
                Some(g) => *g,
                None => LinkedGlyph { font: 0, glyph: base.glyph(code), visible: true },
            }
        });
        // OpenType in the run's font (not on a raster font's DC, whose
        // glyphs are its characters).
        let opentype = if shaper.raster.is_some() { None } else { shape_linked(shaper.fonts, piece, item.analysis, &logical) };
        let (mut shaped, glyphs, font_k) = match opentype {
            Some((run, glyphs, k)) => (finish(run, item.analysis), glyphs, k),
            None => (finish(logical.unclassed(), item.analysis), Vec::new(), 0),
        };
        // The raster glyphs' characters, in the glyphs' order (a blank
        // glyph: none).
        let codes: Vec<u32> = if shaper.raster.is_some() { shaped.glyphs.iter().zip(&shaped.visattrs).map(|(g, &attr)| if attr & ZERO_WIDTH != 0 || !g.visible { 0 } else { codes[usize::from(g.glyph)] }).collect() } else { Vec::new() };
        let mut codes = codes;
        // Characters as shaped: SSA_DZWG (or the state's fDisplayZWG)
        // shows the zero-width ones.
        let show_zero = flags & SSA_DZWG != 0 || item.analysis.display_zwg();
        for (i, &unit) in piece.iter().enumerate() {
            let glyph = usize::from(shaped.clusters[i]);
            if glyph >= shaped.glyphs.len() {
                continue;
            }
            if show_zero && shaped.visattrs[glyph] & ZERO_WIDTH != 0 && !shaped.glyphs[glyph].visible && unit != 0x09 {
                shaped.visattrs[glyph] &= !ZERO_WIDTH;
                if shaper.raster.is_some() {
                    codes[glyph] = u32::from(unit);
                    shaped.glyphs[glyph].visible = true;
                } else {
                    shaped.glyphs[glyph] = LinkedGlyph { font: 0, glyph: base.glyph(u32::from(unit)), visible: true };
                }
            }
        }
        let mut advances: Vec<i32> = match shaper.raster {
            Some(measure) => measure(&codes),
            None => shaped.glyphs.iter().zip(&shaped.visattrs).map(|(g, &attr)| if attr & ZERO_WIDTH != 0 || !g.visible { 0 } else { shaper.fonts[g.font].advance(g.glyph) }).collect(),
        };
        // GPOS: kerning and marks on their bases.
        let offsets = if !glyphs.is_empty() && glyphs.len() == advances.len() {
            let font = &shaper.fonts[font_k];
            let positions = shaping::position(tables(font), shaping::script_tag(item.analysis.script()), [0; 4], shaping::default_gpos(item.analysis.script()), &glyphs);
            shaping::placements(&positions, &glyphs, item.analysis.reversed(), &mut advances, font_scale(font))
        } else {
            vec![(0, 0); advances.len()]
        };
        // On a raster font's DC the bitmap face keeps what TextOutW keeps
        // of a shaped line: a cluster of one character it has, still that
        // character's glyph and not moved, at the face's advance.
        if let Some(measure) = shaper.face_kept {
            codes = vec![0; shaped.glyphs.len()];
            for (start, count, range) in clusters(&shaped.clusters, shaped.glyphs.len(), item.analysis.reversed()) {
                let g = range.start;
                let (Some(&glyph), Some(&unit)) = (shaped.glyphs.get(g), piece.get(start)) else { continue };
                let own = shaper.glyph_at.get(&kept[start]).is_some_and(|l| l.font == glyph.font && l.glyph == glyph.glyph);
                let code = u32::from(unit);
                if glyph.visible && shaped.visattrs[g] & ZERO_WIDTH == 0 && gdi::mixed::kept_byte(code, count == 1 && range.len() == 1, own, offsets[g]).is_some() {
                    codes[g] = code;
                }
            }
            let kept = measure(&codes);
            for (g, &code) in codes.iter().enumerate() {
                if code != 0 {
                    advances[g] = kept[g];
                }
            }
        }
        // SSA_TAB: a tab to the next tab stop.
        if flags & SSA_TAB != 0 {
            let x: i32 = runs.iter().flat_map(|r: &RunGlyphs| r.advances.iter()).sum();
            for (i, &unit) in piece.iter().enumerate() {
                if unit == 0x09 {
                    let glyph = usize::from(shaped.clusters[i]);
                    let before: i32 = x + advances[..glyph].iter().sum::<i32>();
                    advances[glyph] = tab_width(&tabs.0, tabs.1, tabs.2, average, before);
                }
            }
        }
        // Every character of the item in a cluster: a hidden prefix in
        // the one of the character after it.
        if kept.len() != end - item.pos {
            let mut all = vec![0u16; end - item.pos];
            let mut next = shaped.clusters.last().copied().unwrap_or(0);
            let mut at = kept.len();
            for i in (item.pos..end).rev() {
                if at > 0 && kept[at - 1] == i {
                    at -= 1;
                    next = shaped.clusters[at];
                }
                all[i - item.pos] = next;
            }
            shaped.clusters = all;
        }
        // piDx: the caller's widths.
        if let Some(dx) = dx {
            apply_logical_widths(&shaped.clusters, &mut advances, item.analysis.reversed(), &dx[item.pos.min(dx.len())..end.min(dx.len())]);
        }
        runs.push(RunGlyphs { shaped, advances, offsets, codes, natural: Vec::new() });
    }
    runs
}

/// A line of GDI's text with a complex script (`lpk`: ExtTextOutW,
/// TextOutW, DrawTextW and the text extents), linked to its fonts, shaped
/// as Windows' language pack shapes it: ScriptStringAnalyse(SSA_GLYPHS |
/// SSA_FALLBACK) with the bidi algorithm run at the paragraph's level
/// (`rtl`: right to left), its items in visual order. `dx`: ExtTextOut's
/// lpDx, each character's width (piDx).
pub fn shape_gdi_line(linked: &ttfont::Linked, units: &[u16], rtl: bool, dx: Option<&[i32]>) -> Option<crate::win32::lpk::Line> {
    shape_gdi_line_with(linked, units, &crate::win32::lpk::Shaping { rtl, dx, ..Default::default() })
}

/// `shape_gdi_line` as `how` says (#819): GetCharacterPlacement's preset
/// classes as pbInClass, its flags as SCRIPT_CONTROL and SCRIPT_STATE
/// bits (fNeutralOverride, fNumericOverride, fInhibitSymSwap,
/// fDigitSubstitute, fDisplayZWG).
pub fn shape_gdi_line_with(linked: &ttfont::Linked, units: &[u16], how: &crate::win32::lpk::Shaping) -> Option<crate::win32::lpk::Line> {
    let (rtl, dx) = (how.rtl, how.dx);
    if linked.fonts.is_empty() || units.is_empty() {
        return None;
    }
    let controls = Controls { control: Some(how.control), state: Some((how.state & !0x1F) | u16::from(rtl)) };
    // DrawText's prefixes: hidden, as SSA_HOTKEY's.
    let hidden: Vec<bool> = match how.hidden {
        Some(hidden) => hidden.iter().copied().chain(core::iter::repeat(false)).take(units.len()).collect(),
        None => vec![false; units.len()],
    };
    let items = itemize_hidden(units, &hidden, &controls, how.classes);
    let text = substituted_text(units, &items);
    let glyph_at: HashMap<usize, LinkedGlyph> = linked.starts.iter().zip(&linked.glyphs).map(|(&start, &g)| (start, g)).collect();
    let shaper = Shaper { fonts: &linked.fonts, glyph_at, raster: None, face_kept: None };
    let flags = SSA_GLYPHS | SSA_FALLBACK;
    let runs = shape_items(&shaper, &text, &items, flags, &hidden, &(Vec::new(), 0, 0), dx);
    let levels: Vec<u8> = items.iter().map(|it| it.analysis.level()).collect();
    let visual = layout(&levels).0;
    let analysis = StringAnalysis { hdc: 0, flags, text: units.to_vec(), items, runs, fonts: Vec::new(), visual, size: (0, 0), invalid: false, hotkey: None, hidden, raster: None, outline: false };
    let (glyphs, advances, offsets, owners, _) = visual_glyphs(&analysis);
    let widths = (0..analysis.items.len()).flat_map(|k| analysis.item_widths(k)).collect();
    let edges = analysis.edges();
    let mut levels = vec![u8::from(rtl); units.len()];
    for (k, item) in analysis.items.iter().enumerate() {
        let end = analysis.item_end(k);
        levels[item.pos..end].fill(item.analysis.level());
    }
    let classes = units.iter().map(|&u| gcp_class_of(u32::from(u))).collect();
    // Each glyph's uJustification as ScriptShape gives it (Arabic's a
    // space SCRIPT_JUSTIFY_ARABIC_BLANK and its letters' kashida
    // classes), and which are diacritics.
    let attrs = || analysis.visual.iter().flat_map(|&k| analysis.runs[k].shaped.visattrs.iter().copied());
    let kinds = attrs().map(|a| (a & 0xF) as u8).collect();
    let diacritics = attrs().map(|a| a & DIACRITIC != 0).collect();
    Some(crate::win32::lpk::Line { fonts: linked.fonts.clone(), glyphs, advances, offsets, owners, widths, edges, levels, classes, rises: Vec::new(), kinds, diacritics })
}

/// GetCharacterPlacement's class of a character (lpClass, GCPCLASS_*) by
/// its bidi class: left to right letters GCPCLASS_LATIN, Hebrew and
/// Arabic letters GCPCLASS_HEBREW (GCPCLASS_ARABIC is the same value),
/// European digits GCPCLASS_LATINNUMBER, Arabic ones
/// GCPCLASS_LOCALNUMBER, the rest GCPCLASS_NEUTRAL; the inverse of the
/// classes pbInClass reads (`bidi::gcp_class`).
pub fn gcp_class_of(code: u32) -> u8 {
    use crate::win32::lpk::{GCPCLASS_HEBREW, GCPCLASS_LATIN, GCPCLASS_LATINNUMBER, GCPCLASS_LOCALNUMBER, GCPCLASS_NEUTRAL};
    match bidi::class(code, false) {
        bidi::Class::L => GCPCLASS_LATIN,
        bidi::Class::R | bidi::Class::AL => GCPCLASS_HEBREW,
        bidi::Class::EN => GCPCLASS_LATINNUMBER,
        bidi::Class::AN => GCPCLASS_LOCALNUMBER,
        _ => GCPCLASS_NEUTRAL,
    }
}

/// Each raster glyph's advance, its character's in the DC's bitmap face
/// as TextOutW measures it (0: no character, none).
fn raster_advances(ctx: &ApiContext, hdc: u32, codes: &[u32]) -> Vec<i32> {
    let shown: Vec<u32> = codes.iter().copied().filter(|&c| c != 0).collect();
    let units: Vec<u16> = shown.iter().flat_map(|&c| char::from_u32(c).unwrap_or('\u{FFFD}').encode_utf16(&mut [0; 2]).to_vec()).collect();
    // The glyphs as they are: Uniscribe's order, unshaped.
    let mixed = gdi::mixed::layout_on_dc_as(ctx, hdc, &units, false).map(|(m, _)| m.advances).unwrap_or_default();
    let mut next = mixed.into_iter();
    codes.iter().map(|&c| if c == 0 { 0 } else { next.next().unwrap_or(0) }).collect()
}

/// The character count of `text` that fits in `width` (SSA_CLIP).
fn fitting(analysis: &StringAnalysis, width: i32) -> usize {
    let mut used = 0;
    let mut count = 0;
    for k in 0..analysis.items.len() {
        for w in analysis.item_widths(k) {
            if used + w > width {
                return count;
            }
            used += w;
            count += 1;
        }
    }
    count
}

#[allow(clippy::too_many_arguments)]
fn string_analyse(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    let (hdc, string, length, charset, flags, req_width) = (a[0] as u32, a[1], a[2] as u32 as i32, a[4] as u32 as i32, a[5] as u32, a[6] as u32 as i32);
    let (state, tabdef, out) = (a[8], a[10], a[12]);
    if length < 1 || string == 0 || out == 0 {
        return E_INVALIDARG;
    }
    if flags & SSA_GLYPHS != 0 && hdc == 0 {
        return E_PENDING;
    }
    let mut text = if charset == -1 {
        read_u16s(memory, string, length as usize)
    } else {
        unicode::ansi_to_wide(&read(memory, string, length as usize))
    };
    if flags & SSA_PASSWORD != 0 {
        let first = text[0];
        text.iter_mut().for_each(|u| *u = first);
    }
    // The items by the caller's SCRIPT_CONTROL and SCRIPT_STATE (none:
    // all 0); the state's uBidiLevel is not the paragraph's, SSA_RTL is.
    let given = read_controls(memory, a[7], state);
    let dc_mirrored = hdc != 0 && ctx.shared.borrow().gdi.dcs.get(&hdc).is_some_and(|dc| dc.attrs.mirrored());
    let level = paragraph_level(flags, dc_mirrored);
    let controls = Controls { control: Some(given.control.unwrap_or(0)), state: Some((given.state.unwrap_or(0) & !0x1F) | level) };
    let tabs = read_tabdef(memory, tabdef);
    let dx = (a[9] != 0).then(|| read_i32s(memory, a[9], text.len()));
    // pbInClass: GetCharacterPlacement's class of each character, the
    // bidi classes the items are made by (#799).
    // (Its bounds, GCPCLASS_PREBOUNDRTL and the like in the first
    // class's high bits, are GetCharacterPlacement's alone: Windows'
    // edges of "! shin lamed" with GCPCLASS_PREBOUNDRTL are those with no
    // classes, #829, run 50315332375.)
    let classes = (a[11] != 0).then(|| read(memory, a[11], text.len()).iter().map(|&c| c & 0x0F).collect::<Vec<u8>>());
    let mut analysis = match analyse(ctx, hdc, text.clone(), flags, &controls, &tabs, dx.as_deref(), req_width, classes.as_deref()) {
        Ok(analysis) => analysis,
        Err(hr) => return hr,
    };
    if flags & SSA_CLIP != 0 && flags & SSA_GLYPHS != 0 && req_width > 0 {
        let fits = fitting(&analysis, req_width);
        if fits < text.len() {
            text.truncate(fits.max(1));
            analysis = match analyse(ctx, hdc, text, flags, &controls, &tabs, dx.as_deref(), req_width, classes.as_deref()) {
                Ok(analysis) => analysis,
                Err(hr) => return hr,
            };
        }
    }
    // Its block: SIZE, the character count out, the SCRIPT_LOGATTRs.
    let n = analysis.text.len();
    let block = alloc(ctx, 16 + n as u32);
    if block == 0 {
        return E_OUTOFMEMORY;
    }
    write_i32s(memory, u64::from(block), &[analysis.size.0, analysis.size.1, n as i32, 0]);
    if flags & SSA_BREAK != 0 {
        let mut attrs = vec![0u8; n];
        for k in 0..analysis.items.len() {
            let (start, end) = (analysis.items[k].pos, analysis.item_end(k));
            attrs[start..end].copy_from_slice(&script_break_for(&analysis.text[start..end], analysis.items[k].analysis));
        }
        write(memory, u64::from(block) + 16, &attrs);
    }
    ctx.shared.borrow_mut().ext.get_mut::<State>().strings.insert(block, analysis);
    write_ptr(memory, out, u64::from(block));
    S_OK
}

/// Something done with the string analysis `ssa`, if it is one.
fn with_string<R>(ctx: &ApiContext, ssa: u64, f: impl FnOnce(&mut StringAnalysis) -> R) -> Option<R> {
    let mut shared = ctx.shared.borrow_mut();
    shared.ext.get_mut::<State>().strings.get_mut(&(ssa as u32)).map(f)
}

/// For a string fitted with SSA_FIT whose font has a kashida glyph: the
/// glyph, its advance, and over the glyphs in visual order their
/// advances before the fit and which may have kashidas before them (the
/// glyphs of Arabic items that are no blanks).
fn kashida_plan(analysis: &StringAnalysis) -> Option<(LinkedGlyph, i32, Vec<i32>, Vec<bool>)> {
    let (glyph, width) = font_kashida(analysis.fonts.first()?)?;
    let (mut natural, mut takes) = (Vec::new(), Vec::new());
    let mut fitted = false;
    for &item in &analysis.visual {
        let run = &analysis.runs[item];
        let arabic = analysis.items[item].analysis.script() == script::ARABIC;
        fitted |= !run.natural.is_empty();
        natural.extend(if run.natural.is_empty() { run.advances.iter().copied() } else { run.natural.iter().copied() });
        takes.extend(run.shaped.visattrs.iter().zip(&run.shaped.glyphs).map(|(&a, g)| arabic && g.font == 0 && a & 0xF != JUSTIFY_ARABIC_BLANK && a & 0xF != JUSTIFY_BLANK));
    }
    fitted.then_some((LinkedGlyph { font: 0, glyph, visible: true }, width, natural, takes))
}

/// A string analysis' glyphs in visual order: glyphs, advances,
/// GOFFSETs, owning characters and raster characters.
type VisualGlyphs = (Vec<LinkedGlyph>, Vec<i32>, Vec<(i32, i32)>, Vec<usize>, Vec<u32>);

/// The glyphs of a string analysis in visual order, with their advances,
/// GOFFSETs, the character each is of, and (on a raster font's DC) each
/// one's character.
fn visual_glyphs(analysis: &StringAnalysis) -> VisualGlyphs {
    let (mut glyphs, mut advances, mut offsets, mut owners, mut codes) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for &item in &analysis.visual {
        let run = &analysis.runs[item];
        let reversed = analysis.items[item].analysis.reversed();
        let mut owner = vec![analysis.items[item].pos; run.shaped.glyphs.len()];
        for (start, _, range) in clusters(&run.shaped.clusters, run.shaped.glyphs.len(), reversed) {
            for g in range {
                owner[g] = analysis.items[item].pos + start;
            }
        }
        // (A blank is a glyph that is not `visible`; a mark's fZeroWidth
        // leaves it drawn.)
        glyphs.extend(run.shaped.glyphs.iter().copied());
        advances.extend_from_slice(&run.advances);
        offsets.extend_from_slice(&run.offsets);
        owners.extend(owner);
        codes.extend(run.codes.iter().copied().chain(core::iter::repeat(0)).take(run.shaped.glyphs.len()));
    }
    (glyphs, advances, offsets, owners, codes)
}

/// Glyphs of `fonts` drawn on the DC at (x, y) with these advances, as
/// ExtTextOutW(ETO_GLYPH_INDEX | ETO_PDY) draws them.
#[allow(clippy::too_many_arguments)]
fn draw(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, options: u32, rect: Option<gfx::Rect>, fonts: &[Font], glyphs: &[LinkedGlyph], dx: &[i32]) -> bool {
    let Some((_, attrs)) = ttfont::dc_font(ctx, hdc) else { return false };
    let run = ttfont::layout_linked(fonts, &attrs, x, y, glyphs, Some(dx), true);
    ttfont::draw_run(ctx, memory, hdc, options & (ETO_OPAQUE | ETO_CLIPPED), rect, &run) != 0
}

/// ExtTextOutW's ETO_PDY pairs for glyphs with advances and GOFFSETs:
/// GDI's (`lpk`), which draws shaped lines as ScriptStringOut does.
pub use crate::win32::lpk::offset_dx;

/// Placed glyphs drawn from (x, y): their advances and GOFFSETs.
#[allow(clippy::too_many_arguments)]
fn draw_placed(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, options: u32, rect: Option<gfx::Rect>, fonts: &[Font], glyphs: &[LinkedGlyph], advances: &[i32], offsets: &[(i32, i32)]) -> bool {
    let ((sx, sy), dx) = offset_dx(advances, offsets, 1);
    draw(ctx, memory, hdc, x + sx, y + sy, options, rect, fonts, glyphs, &dx)
}

/// A raster font's glyphs drawn as ExtTextOutW draws the characters in
/// the DC's bitmap face, each at its advance: what TextOutW draws. A
/// glyph's character (`codes`, 0 none) is the face's (or, when it lacks
/// it, TrueType's as TextOutW takes it); with `outline` (#810) a glyph
/// with none is one of `fonts` (the face's TrueType fallback), moved by
/// its GOFFSET.
#[allow(clippy::too_many_arguments)]
fn draw_raster(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, options: u32, rect: Option<gfx::Rect>, laid: &RasterLine<'_>) -> bool {
    let Some((mixed, face)) = raster_mixed(ctx, hdc, laid) else { return false };
    gdi::mixed::draw_laid(ctx, memory, hdc, x, y, options & (ETO_OPAQUE | ETO_CLIPPED), rect, &mixed, face, laid.advances, true) != 0
}

/// A raster font's glyphs as `draw_raster` draws them.
pub struct RasterLine<'a> {
    pub fonts: &'a [Font],
    pub outline: bool,
    pub glyphs: &'a [LinkedGlyph],
    pub codes: &'a [u32],
    pub advances: &'a [i32],
    pub offsets: &'a [(i32, i32)],
}

/// A raster font's glyphs as pieces of a line in the DC's bitmap face
/// (`gdi::mixed`): each character as ExtTextOutW(ETO_IGNORELANGUAGE)
/// lays it out, each TrueType glyph (`outline`) of the fonts after
/// those, a blank glyph nothing.
pub fn raster_mixed(ctx: &ApiContext, hdc: u32, laid: &RasterLine<'_>) -> Option<(gdi::mixed::Mixed, &'static gfx::FontFace)> {
    use gdi::mixed::Piece;
    let shown: Vec<u32> = laid.codes.iter().copied().filter(|&c| c != 0).collect();
    let units: Vec<u16> = shown.iter().flat_map(|&c| char::from_u32(c).unwrap_or('\u{FFFD}').encode_utf16(&mut [0; 2]).to_vec()).collect();
    let (chars, face) = gdi::mixed::layout_on_dc_as(ctx, hdc, &units, false)?;
    let mut fonts = chars.fonts.clone();
    let first = fonts.len();
    if laid.outline {
        fonts.extend(laid.fonts.iter().cloned());
    }
    let mut next = chars.pieces.into_iter();
    let pieces: Vec<Piece> = laid
        .glyphs
        .iter()
        .zip(laid.codes)
        .map(|(g, &code)| match code {
            0 if laid.outline && g.visible => Piece::Outline { font: first + g.font, glyph: g.glyph },
            0 => Piece::Nothing,
            _ => next.next().unwrap_or(Piece::Nothing),
        })
        .collect();
    let n = pieces.len();
    let offsets = if laid.outline { laid.offsets.to_vec() } else { vec![(0, 0); n] };
    Some((gdi::mixed::Mixed { fonts, pieces, starts: (0..n).collect(), advances: laid.advances.to_vec(), units: n, shaped: Some((offsets, Vec::new())), rises: Vec::new() }, face))
}

/// The code units and lpDx a raster run is drawn with: each glyph's
/// character (a blank one a space) at its advance.
pub fn raster_units(codes: &[u32], advances: &[i32]) -> (Vec<u16>, Vec<i32>) {
    let (mut units, mut dx) = (Vec::new(), Vec::new());
    for (&code, &advance) in codes.iter().zip(advances) {
        let c = if code == 0 { ' ' } else { char::from_u32(code).unwrap_or('\u{FFFD}') };
        let mut buf = [0u16; 2];
        let encoded = c.encode_utf16(&mut buf);
        for (k, &u) in encoded.iter().enumerate() {
            units.push(u);
            dx.push(if k == 0 { advance } else { 0 });
        }
    }
    (units, dx)
}

fn read_rect(memory: &mut dyn GuestMemory, at: u64) -> Option<gfx::Rect> {
    if at == 0 {
        return None;
    }
    let v = read_i32s(memory, at, 4);
    Some(gfx::Rect::new(v[0], v[1], v[2], v[3]))
}

/// A string analysis' items as SSA_METAFILE writes them: from the left,
/// each item's characters in visual order (a right-to-left item's
/// reversed; a hidden hotkey prefix left out), each at its logical width.
pub type TextRuns = Vec<(Vec<u16>, Vec<i32>)>;

fn metafile_runs(s: &mut StringAnalysis) -> TextRuns {
    let hidden = s.hidden.clone();
    s.visual
        .iter()
        .map(|&item| {
            let start = s.items[item].pos;
            let widths = s.drawn_widths(item);
            let mut chars: Vec<(u16, i32)> = (0..widths.len()).filter(|&i| !hidden[start + i]).map(|i| (s.text[start + i], widths[i])).collect();
            if s.items[item].analysis.reversed() {
                chars.reverse();
            }
            chars.into_iter().unzip()
        })
        .collect()
}

/// ScriptCPtoX's and ScriptXtoCP's caret units: a cluster with a
/// diacritic glyph is the one with a combining mark (the calls have no
/// text).
fn api_caret_units(clusters: &[u16], visattrs: &[u16], advances: &[i32], analysis: Analysis) -> Vec<CaretUnit> {
    caret_units(clusters, advances, analysis.reversed(), |_, _, glyphs| whole_cluster(analysis.script(), visattrs.get(glyphs).is_some_and(|v| v.iter().any(|&a| a & DIACRITIC != 0))))
}

/// ExtTextOutW(ETO_IGNORELANGUAGE) of each run from `x`, one call per
/// run as SSA_METAFILE writes the items (#799), the DC's horizontal
/// alignment already applied.
#[allow(clippy::too_many_arguments)]
fn write_runs(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, options: u32, rect_at: u64, attrs: &gdi::DcAttrs, runs: &TextRuns) -> bool {
    const ETO_IGNORELANGUAGE: u32 = 0x1000;
    let align = attrs.text_align;
    if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
        dc.attrs.text_align = align & 24;
    }
    let total: i32 = runs.iter().map(|(_, widths)| widths.iter().sum::<i32>()).sum();
    let mut offset = 0;
    let mut ok = true;
    for (chars, widths) in runs {
        if chars.is_empty() {
            continue;
        }
        let size = (chars.len() * 2 + widths.len() * 4) as u32;
        let block = alloc(ctx, size);
        if block == 0 {
            ok = false;
            break;
        }
        write_u16s(memory, u64::from(block), chars);
        let dx_at = block + chars.len() as u32 * 2;
        write_i32s(memory, u64::from(dx_at), widths);
        let width: i32 = widths.iter().sum();
        let left = part_left(attrs.mirrored(), x, total, offset, width);
        let args = [hdc, left as u32, y as u32, (options & (ETO_OPAQUE | ETO_CLIPPED)) | ETO_IGNORELANGUAGE, rect_at as u32, block, chars.len() as u32, dx_at];
        let drawn = crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName("ExtTextOutW".into()), &args, 0).is_some_and(|o| o.value != 0);
        free(ctx, block);
        ok &= drawn;
        offset += width;
    }
    if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
        dc.attrs.text_align = align;
    }
    ok
}

#[allow(clippy::too_many_arguments)]
fn string_out(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    let (ssa, x, y, options, rect_at, min_sel, max_sel, disabled) = (a[0], a[1] as u32 as i32, a[2] as u32 as i32, a[3] as u32, a[4], a[5] as u32 as i32, a[6] as u32 as i32, a[7] != 0);
    let Some(Some((hdc, flags, fonts, (glyphs, advances, offsets, owners, codes), hotkey, raster, outline))) = with_string(ctx, ssa, |s| {
        (s.flags & SSA_GLYPHS != 0).then(|| (s.hdc, s.flags, s.fonts.clone(), visual_glyphs(s), s.hotkey.and_then(|h| Some((h, s.hotkey_span(h)?))), s.raster, s.outline))
    }) else {
        return E_INVALIDARG;
    };
    // SSA_FIT's kashidas: glyphs of their own before the Arabic glyphs
    // made wider (`with_kashidas`; a blank is only wider: `sweep5`, the
    // lines widened at their spaces are drawn as GDI draws them).
    let (glyphs, advances, offsets, owners, codes) = match with_string(ctx, ssa, |s| kashida_plan(s)).flatten().filter(|_| raster.is_none()) {
        Some((kashida, width, natural, takes)) => {
            let list = with_kashidas(&advances, &natural, &takes, width);
            let pick = |g: Option<usize>| g.unwrap_or(0);
            (
                list.iter().map(|&(g, _)| g.map_or(kashida, |g| glyphs[g])).collect::<Vec<_>>(),
                list.iter().map(|&(_, a)| a).collect::<Vec<_>>(),
                list.iter().map(|&(g, _)| g.map_or((0, 0), |g| offsets[g])).collect::<Vec<_>>(),
                // (A kashida is its glyph's character's: the next entry
                // that is a glyph.)
                (0..list.len()).map(|k| owners[pick(list[k..].iter().find_map(|e| e.0))]).collect::<Vec<_>>(),
                list.iter().map(|&(g, _)| g.map_or(0, |g| codes[g])).collect::<Vec<_>>(),
            )
        }
        None => (glyphs, advances, offsets, owners, codes),
    };
    let rect = read_rect(memory, rect_at);
    let Some((font, attrs)) = ttfont::dc_font(ctx, hdc) else { return E_INVALIDARG };
    let total: i32 = advances.iter().sum();
    let start_x = if attrs.text_align & 1 != 0 { attrs.pos.0 } else { x };
    let shift = match attrs.text_align & 6 {
        2 => -total,
        6 => -total / 2,
        _ => 0,
    };
    let draw_in = |memory: &mut dyn GuestMemory, left: i32, from: usize, to: usize, options: u32, rect: Option<gfx::Rect>| match raster {
        Some(_) => {
            let laid = RasterLine { fonts: &fonts, outline, glyphs: &glyphs[from..to], codes: &codes[from..to], advances: &advances[from..to], offsets: &offsets[from..to] };
            draw_raster(ctx, memory, hdc, left, y, options, rect, &laid)
        }
        None => draw_placed(ctx, memory, hdc, left, y, options, rect, &fonts, &glyphs[from..to], &advances[from..to], &offsets[from..to]),
    };
    let draw_part = |memory: &mut dyn GuestMemory, left: i32, from: usize, to: usize| draw_in(memory, left, from, to, options, rect);
    // SSA_HOTKEYONLY: the underline alone; SSA_METAFILE: the items'
    // characters through ExtTextOutW.
    if flags & SSA_HOTKEYONLY != SSA_HOTKEYONLY {
        if flags & SSA_METAFILE != 0 {
            let Some(runs) = with_string(ctx, ssa, metafile_runs) else { return E_INVALIDARG };
            if !write_runs(ctx, memory, hdc, start_x + shift, y, options, rect_at, &attrs, &runs) {
                return E_INVALIDARG;
            }
        } else if !draw_part(memory, x, 0, glyphs.len()) {
            return E_INVALIDARG;
        }
    }
    // The hotkey's underline, as DrawText draws a prefixed character's:
    // a line of the text colour under its cell, a pixel below the
    // baseline.
    let hotkey_code = hotkey.and_then(|(h, _)| with_string(ctx, ssa, |s| analyzer::code_points(&s.text[h.min(s.text.len())..]).first().map_or(0, |p| p.1))).unwrap_or(0);
    if let Some((left, width)) = hotkey.map(|(_, span)| crate::win32::lpk::underline_span(span, hotkey_code)) {
        let (ascent, height) = match raster {
            Some(ascent) => (ascent, with_string(ctx, ssa, |s| s.size.1).unwrap_or(0)),
            None => (font.text_metrics().ascent, font.text_metrics().height),
        };
        let top = match attrs.text_align & 24 {
            24 => y - ascent,
            8 => y - height,
            _ => y,
        };
        let clip = rect.filter(|_| options & ETO_CLIPPED != 0);
        // (On a mirrored DC under its glyphs there, #805.)
        let left = part_left(attrs.mirrored(), start_x + shift, total, left, width);
        let line = top + ascent + 1;
        gdi::with_dc(ctx, memory, hdc, |target, dctx| {
            let device_clip = match clip {
                Some(r) => target.clip.intersect_rect(&dctx.rect(r.left, r.top, r.right, r.bottom)),
                None => target.clip.clone(),
            };
            let mut sub = gfx::Target { surface: target.surface, clip: &device_clip };
            let under = dctx.rect(left, line, left + width, line + 1);
            for px in under.left..under.right {
                sub.plot(px, under.top, dctx.text_color(), gfx::R2_COPYPEN);
            }
        });
    }
    // The selection over it, in the highlight colours.
    if !(min_sel < max_sel && (min_sel > 0 || max_sel > 0)) {
        return S_OK;
    }
    let min_sel = min_sel.max(0) as usize;
    let selected: Vec<bool> = owners.iter().map(|&c| (min_sel..max_sel as usize).contains(&c)).collect();
    {
        let mut shared = ctx.shared.borrow_mut();
        if let Some(dc) = shared.gdi.dcs.get_mut(&hdc) {
            dc.attrs.bk_mode = 2;
            dc.attrs.bk_color = gfx::rgb_to_colorref(gdi::sys_color(13));
            if !disabled {
                dc.attrs.text_color = gfx::rgb_to_colorref(gdi::sys_color(14));
            }
            // (A mirrored DC's string is drawn again whole, below.)
            dc.attrs.text_align = if attrs.mirrored() { attrs.text_align } else { attrs.text_align & 24 };
        }
    }
    // The selection's rows: the string's cell.
    let (cell_top, cell_bottom) = {
        let (ascent, height) = match raster {
            Some(ascent) => (ascent, with_string(ctx, ssa, |s| s.size.1).unwrap_or(0)),
            None => (font.text_metrics().ascent, font.text_metrics().height),
        };
        let top = match attrs.text_align & 24 {
            24 => y - ascent,
            8 => y - height,
            _ => y,
        };
        (top, top + height)
    };
    let mut g = 0;
    let mut offset = 0;
    while g < glyphs.len() {
        if !selected[g] {
            offset += advances[g];
            g += 1;
            continue;
        }
        let from = g;
        while g < glyphs.len() && selected[g] {
            g += 1;
        }
        let width = advances[from..g].iter().sum::<i32>();
        if attrs.mirrored() {
            // As Windows draws it (#828, run 50311576625: [2, 7) of a
            // string at 0 is highlighted at 19..52 unmirrored and at
            // 147..180 of 200 mirrored, while the mirrored string is at
            // 120..197; from TA_RIGHT's point at 200 nothing is
            // highlighted): the selection's rectangle is where an
            // unmirrored DC has it from the reference point, whatever
            // the alignment, mirrored as a rectangle; the string, drawn
            // where a mirrored DC draws it, shows through it in the
            // highlight's colours. Not over the selected characters.
            let (left, right) = selection_span(start_x, offset, width);
            let mut cell = gfx::Rect::new(left, cell_top, right, cell_bottom);
            if let Some(r) = rect.filter(|_| options & ETO_CLIPPED != 0) {
                cell = gfx::Rect::new(cell.left.max(r.left), cell.top.max(r.top), cell.right.min(r.right), cell.bottom.min(r.bottom));
            }
            if cell.left < cell.right && cell.top < cell.bottom {
                draw_in(memory, x, 0, glyphs.len(), ETO_OPAQUE | ETO_CLIPPED, Some(cell));
            }
        } else {
            draw_part(memory, part_left(false, start_x + shift, total, offset, width), from, g);
        }
        offset += width;
    }
    if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
        dc.attrs.bk_mode = attrs.bk_mode;
        dc.attrs.bk_color = attrs.bk_color;
        dc.attrs.text_color = attrs.text_color;
        dc.attrs.text_align = attrs.text_align;
    }
    S_OK
}

// ── The item chain ───────────────────────────────────────────────────────

/// SCRIPT_CONTROL and SCRIPT_STATE at these addresses (0: none).
fn read_controls(memory: &mut dyn GuestMemory, control: u64, state: u64) -> Controls {
    Controls {
        control: (control != 0).then(|| read_u32(memory, control)),
        state: (state != 0).then(|| {
            let b = read(memory, state, 2);
            u16::from_le_bytes([b[0], b[1]])
        }),
    }
}

/// ScriptItemize(pwcInChars, cInChars, cMaxItems, psControl, psState,
/// pItems, pcItems), and ScriptItemizeOpenType, which has pScriptTags
/// before pcItems: each item's OpenType script tag (`latn` for Latin
/// text, measured on Windows, #829), the items the same.
fn script_itemize(memory: &mut dyn GuestMemory, a: &[u64], open_type: bool) -> u32 {
    let (chars, count, max_items, state, items_at) = (a[0], a[1] as u32 as i32, a[2] as u32 as i32, a[4], a[5]);
    let (tags_at, count_at) = if open_type { (a[6], a[7]) } else { (0, a[6]) };
    if chars == 0 || count <= 0 || items_at == 0 || max_items < 2 || (open_type && tags_at == 0) {
        return E_INVALIDARG;
    }
    let text = read_u16s(memory, chars, count as usize);
    let controls = read_controls(memory, a[3], state);
    let items = if open_type { itemize_open_type(&text, &controls) } else { itemize_with(&text, &controls) };
    if items.len() + 1 > max_items as usize {
        return E_OUTOFMEMORY;
    }
    let mut bytes = Vec::with_capacity((items.len() + 1) * 8);
    for item in &items {
        bytes.extend_from_slice(&(item.pos as i32).to_le_bytes());
        bytes.extend_from_slice(&item.analysis.0.to_le_bytes());
    }
    bytes.extend_from_slice(&count.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    write(memory, items_at, &bytes);
    if tags_at != 0 {
        write_i32s(memory, tags_at, &items.iter().map(|item| tag_value(item_tag(item.analysis.script())) as i32).collect::<Vec<i32>>());
    }
    if count_at != 0 {
        write_u32(memory, count_at, items.len() as u32);
    }
    S_OK
}

/// ScriptShape. SCRIPT_STATE's fGcpClusters ("generate the LogClust array
/// the same way as GetCharacterPlacement does in Arabic and Hebrew
/// Windows95") is read and changes nothing, as on Windows (#812,
/// measured on Windows Server 2025 10.0.26100.34034, run 50468559694:
/// Hebrew with points and Arabic with lam-alef and harakat in four
/// fonts shape, place and answer ScriptCPtoX the same with the flag and
/// without, by ScriptShape and ScriptShapeOpenType, in visual and
/// logical order; the clusters are Uniscribe's, not
/// GetCharacterPlacementW's lpOrder). ScriptItemize copies the flag into
/// its items like the state's others (`itemize_inner`).
fn script_shape(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    let (hdc, psc, chars, count, max_glyphs, psa, glyphs_at, clusters_at, visattrs_at, count_at) =
        (a[0] as u32, a[1], a[2], a[3] as u32 as i32, a[4] as u32 as i32, a[5], a[6], a[7], a[8], a[9]);
    if visattrs_at == 0 || count_at == 0 || count < 0 {
        return E_INVALIDARG;
    }
    if count > max_glyphs {
        return E_OUTOFMEMORY;
    }
    let font = match cache_font(ctx, memory, hdc, psc) {
        Ok(font) => font,
        Err(hr) => return hr,
    };
    if clusters_at == 0 {
        return E_FAIL;
    }
    // A raster font has no glyph indices: its glyphs are the characters'
    // codes. Windows leaves the item's fNoGlyphIndex as it was (measured,
    // #829: 0 after ScriptShape on the System font), so the other calls
    // of the chain look at the DC's font themselves (`item_analysis`).
    let analysis = item_analysis(ctx, memory, hdc, psc, psa);
    let text = read_u16s(memory, chars, count as usize);
    let raster = raster_dc(ctx, memory, hdc, psc).is_some();
    if raster && raster_lacks_script(analysis.script()) {
        return shaping::USP_E_SCRIPT_NOT_IN_FONT;
    }
    let mut shaped = match shape_run(&font, &text, analysis, [0; 4], [0; 4], &[]) {
        Ok((shaped, _)) => shaped,
        Err(hr) => return hr,
    };
    if shaped.glyphs.len() > max_glyphs as usize {
        return E_OUTOFMEMORY;
    }
    if raster {
        for (glyph, &attr) in shaped.glyphs.iter_mut().zip(&shaped.visattrs) {
            glyph.glyph = raster_glyph(glyph.glyph, attr & ZERO_WIDTH != 0);
        }
    }
    write_u16s(memory, glyphs_at, &shaped.glyphs.iter().map(|g| g.glyph).collect::<Vec<u16>>());
    write_u16s(memory, clusters_at, &shaped.clusters);
    write_u16s(memory, visattrs_at, &shaped.visattrs);
    write_u32(memory, count_at, shaped.glyphs.len() as u32);
    S_OK
}

/// A character's advance in a font or, when it has none of it, in the
/// font linked to it that has (fNoGlyphIndex glyphs: characters).
fn char_advance(ctx: &ApiContext, hdc: u32, font: &Font, unit: u16) -> i32 {
    if font.glyph(u32::from(unit)) != 0 || hdc == 0 {
        return font.char_advance(u32::from(unit));
    }
    ttfont::linked_advances(ctx, hdc, &[unit]).map_or_else(|| font.char_advance(u32::from(unit)), |(a, _)| a[0])
}

fn script_place(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    let (hdc, psc, glyphs_at, count, visattrs_at, psa, advances_at, offsets_at, abc_at) =
        (a[0] as u32, a[1], a[2], a[3] as u32 as i32, a[4], a[5], a[6], a[7], a[8]);
    if visattrs_at == 0 {
        return E_INVALIDARG;
    }
    if offsets_at == 0 {
        return E_FAIL;
    }
    let font = match cache_font(ctx, memory, hdc, psc) {
        Ok(font) => font,
        Err(hr) => return hr,
    };
    let count = count.max(0) as usize;
    let analysis = item_analysis(ctx, memory, hdc, psc, psa);
    let glyphs = read_u16s(memory, glyphs_at, count);
    let visattrs = read_u16s(memory, visattrs_at, count);
    let (mut sum_a, mut sum_b, mut sum_c) = (0, 0, 0);
    let mut advances = Vec::with_capacity(count);
    // fNoGlyphIndex on a raster font: the characters' advances in its
    // bitmap face, as GetTextExtentExPointW gives them, unshaped (they
    // are Uniscribe's glyphs already, #798).
    let raster = if analysis.no_glyph_index() { raster_dc(ctx, memory, hdc, psc).and_then(|dc| gdi::mixed::layout_on_dc_as(ctx, dc, &glyphs, false)).map(|(m, _)| m.unit_advances()) } else { None };
    for (k, (&glyph, &attr)) in glyphs.iter().zip(&visattrs).enumerate() {
        if attr & ZERO_WIDTH != 0 {
            advances.push(0);
            continue;
        }
        let (aw, bw, cw) = match &raster {
            Some(widths) => (0, widths.get(k).copied().unwrap_or(0), 0),
            None if analysis.no_glyph_index() => (0, char_advance(ctx, hdc, &font, glyph), 0),
            None => glyph_abc(&font, glyph),
        };
        sum_a += aw;
        sum_b += bw;
        sum_c += cw;
        advances.push(aw + bw + cw);
    }
    let before: i32 = advances.iter().sum();
    let offsets = place_run(&font, &glyphs, &visattrs, analysis, [0; 4], [0; 4], shaping::default_gpos(analysis.script()), &mut advances);
    sum_b += advances.iter().sum::<i32>() - before;
    write_i32s(memory, advances_at, &advances);
    write_i32s(memory, offsets_at, &offsets.iter().flat_map(|&(du, dv)| [du, dv]).collect::<Vec<i32>>());
    if abc_at != 0 {
        write_i32s(memory, abc_at, &[sum_a, sum_b, sum_c]);
    }
    S_OK
}

// ── OpenType shaping ─────────────────────────────────────────────────────

/// A font's OpenType tables.
fn tables(font: &Font) -> Tables<'_> {
    Tables { gsub: font.data.table(b"GSUB"), gpos: font.data.table(b"GPOS"), gdef: font.data.table(b"GDEF") }
}

/// Logical units per font unit, across and up.
fn font_scale(font: &Font) -> (f32, f32) {
    let s = font.ppem / font.upem();
    (s * font.x_scale, s)
}

/// The code point at a code unit.
fn code_at(text: &[u16], at: usize) -> u32 {
    analyzer::code_points(&text[at.min(text.len())..]).first().map_or(0, |p| p.1)
}

/// ScriptShapeOpenType's shaping of a run in a font: a glyph per
/// character, then the script's (and the ranges') GSUB features; the
/// glyphs in Uniscribe's order, and in logical order for GPOS.
/// USP_E_SCRIPT_NOT_IN_FONT for a complex script the font cannot draw.
fn shape_run(font: &Font, text: &[u16], analysis: Analysis, tag: opentype::Tag, lang: opentype::Tag, ranges: &shaping::Ranges) -> Result<(Shaped, Vec<opentype::Glyph>), u32> {
    let composed = |_: usize, code: u32| font.glyph(code);
    let compose: Option<&dyn Fn(usize, u32) -> u16> = if analysis.no_glyph_index() { None } else { Some(&composed) };
    let circles = !analysis.no_glyph_index() && shapes_circles(analysis.script(), tables(font).gsub, tables(font).gpos);
    let logical = shape_logical_how(text, analysis, font.glyph(0x20), compose, circles, |_, code| LinkedGlyph { font: 0, glyph: font.glyph(substituted(code, analysis)), visible: true });
    if analysis.no_glyph_index() {
        return Ok((display_zero_width(finish(logical.unclassed(), analysis), text, analysis, |c| c as u16), Vec::new()));
    }
    let t = tables(font);
    if !shaping::script_in_font(analysis.script(), text, |c| font.glyph(c), t.gsub, t.gpos) {
        return Err(shaping::USP_E_SCRIPT_NOT_IN_FONT);
    }
    let ids: Vec<u16> = logical.glyphs.iter().map(|g| g.glyph).collect();
    let (run, glyphs) = shaping::substitute_with(t, shaping::tag_for(analysis, tag), lang, analysis.script(), text, ranges, &logical, &ids, 0, shaping::Options::of(analysis));
    Ok((display_zero_width(finish(run, analysis), text, analysis, |c| font.glyph(c)), glyphs))
}

/// SCRIPT_STATE's fDisplayZWG on a shaped run (#799): each zero-width
/// character (a joiner, a control character; not a tab) shaped as its
/// own glyph (`glyph_of` the character), visible and of its width.
pub fn display_zero_width(mut shaped: Shaped, text: &[u16], analysis: Analysis, glyph_of: impl Fn(u32) -> u16) -> Shaped {
    if !analysis.display_zwg() {
        return shaped;
    }
    for (i, &unit) in text.iter().enumerate() {
        let Some(&g) = shaped.clusters.get(i) else { continue };
        let g = usize::from(g);
        if g < shaped.glyphs.len() && shaped.visattrs[g] & ZERO_WIDTH != 0 && !shaped.glyphs[g].visible && unit != 0x09 {
            shaped.visattrs[g] &= !ZERO_WIDTH;
            shaped.glyphs[g] = LinkedGlyph { font: 0, glyph: glyph_of(u32::from(unit)), visible: true };
        }
    }
    shaped
}

/// A string analysis' run (glyphs of the DC's font and those linked to
/// it) shaped in the one font its letters are of, if that font has them
/// all: the run, its glyphs for GPOS and the font. Glyphs GSUB leaves
/// alone stay in their own fonts (a space of the DC's font stays its).
fn shape_linked(fonts: &[Font], text: &[u16], analysis: Analysis, run: &Logical) -> Option<(Logical, Vec<opentype::Glyph>, usize)> {
    if analysis.no_glyph_index() || run.glyphs.is_empty() {
        return None;
    }
    let letter = (0..run.glyphs.len()).find(|&g| run.glyphs[g].visible && text[run.unit_of[g]] != 0x20);
    let k = letter.map_or(0, |g| run.glyphs[g].font);
    let font = fonts.get(k)?;
    let rtl = analysis.mirrors();
    let mut ids = Vec::with_capacity(run.glyphs.len());
    for (g, linked) in run.glyphs.iter().enumerate() {
        if linked.font == k {
            ids.push(linked.glyph);
            continue;
        }
        let code = if linked.visible { code_at(text, run.unit_of[g]) } else { 0x20 };
        let code = if rtl { analyzer::mirrored(code) } else { code };
        match font.glyph(code) {
            0 if linked.visible => return None,
            id => ids.push(id),
        }
    }
    let t = tables(font);
    if t.gsub.is_none() && t.gpos.is_none() {
        return None;
    }
    if !shaping::script_in_font(analysis.script(), text, |c| font.glyph(c), t.gsub, t.gpos) {
        return None;
    }
    let (out, glyphs) = shaping::substitute_with(t, shaping::script_tag(analysis.script()), [0; 4], analysis.script(), text, &[], run, &ids, k, shaping::Options::of(analysis));
    Some((out, glyphs, k))
}

/// ScriptPlaceOpenType's GPOS: glyphs and attributes in Uniscribe's
/// order, their advances grown by it; their GOFFSETs.
#[allow(clippy::too_many_arguments)]
fn place_run(font: &Font, glyphs: &[u16], visattrs: &[u16], analysis: Analysis, tag: opentype::Tag, lang: opentype::Tag, features: &[opentype::Tag], advances: &mut [i32]) -> Vec<(i32, i32)> {
    let n = glyphs.len().min(advances.len());
    if analysis.no_glyph_index() || n == 0 {
        return vec![(0, 0); advances.len()];
    }
    let t = tables(font);
    let gdef = opentype::Gdef(t.gdef.unwrap_or(&[]));
    let reversed = analysis.reversed();
    let buf: Vec<opentype::Glyph> = (0..n)
        .map(|l| {
            let v = if reversed { n - 1 - l } else { l };
            let id = glyphs[v];
            let mark = visattrs.get(v).is_some_and(|&a| a & DIACRITIC != 0);
            let class = match gdef.class(id) {
                0 if mark => opentype::MARK,
                0 => opentype::BASE,
                c => c,
            };
            opentype::Glyph { id, cluster: l, class, ..Default::default() }
        })
        .collect();
    let positions = shaping::position(t, shaping::tag_for(analysis, tag), lang, features, &buf);
    let mut offsets = shaping::placements(&positions, &buf, reversed, &mut advances[..n], font_scale(font));
    offsets.resize(advances.len(), (0, 0));
    offsets
}

/// TEXTRANGE_PROPERTIES of ScriptShapeOpenType and ScriptPlaceOpenType:
/// each range's length and its OPENTYPE_FEATURE_RECORDs.
fn read_ranges(memory: &mut dyn GuestMemory, lengths: u64, properties: u64, count: i32) -> Vec<(usize, Vec<(opentype::Tag, u32)>)> {
    if lengths == 0 || properties == 0 || count <= 0 {
        return Vec::new();
    }
    let ptr = u64::from(memory.ptr_size());
    (0..count.min(256) as u64)
        .map(|i| {
            let length = read_u32(memory, lengths + 4 * i) as i32;
            let props = read_ptr(memory, properties + ptr * i);
            let records = if props != 0 {
                let at = read_ptr(memory, props);
                let n = (read_u32(memory, props + ptr) as i32).clamp(0, 64) as u64;
                (0..n).map(|k| (read_u32(memory, at + 8 * k).to_le_bytes(), read_u32(memory, at + 8 * k + 4))).collect()
            } else {
                Vec::new()
            };
            (length.max(0) as usize, records)
        })
        .collect()
}

/// An OPENTYPE_TAG (its first letter in the low byte).
fn tag(value: u64) -> opentype::Tag {
    (value as u32).to_le_bytes()
}

fn tag_value(tag: opentype::Tag) -> u32 {
    u32::from_le_bytes(tag)
}

/// ScriptShapeOpenType(hdc, psc, psa, tagScript, tagLangSys,
/// rcRangeChars, rpRangeProperties, cRanges, pwcChars, cChars,
/// cMaxGlyphs, pwLogClust, pCharProps, pwOutGlyphs, pOutGlyphProps,
/// pcGlyphs).
fn script_shape_open_type(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    let (hdc, psc, psa, script, lang) = (a[0] as u32, a[1], a[2], tag(a[3]), tag(a[4]));
    let (chars, count, max_glyphs, clusters_at, props_at, glyphs_at, glyph_props_at, count_at) = (a[8], a[9] as u32 as i32, a[10] as u32 as i32, a[11], a[12], a[13], a[14], a[15]);
    // Windows refuses a script tag of 0 (measured, #829: E_INVALIDARG
    // from ScriptShapeOpenType and ScriptPlaceOpenType alike, whatever the
    // ranges; `latn`, or the tag ScriptItemizeOpenType gave, is taken).
    if glyph_props_at == 0 || count_at == 0 || count < 0 || chars == 0 || script == [0; 4] {
        return E_INVALIDARG;
    }
    if count > max_glyphs {
        return E_OUTOFMEMORY;
    }
    let font = match cache_font(ctx, memory, hdc, psc) {
        Ok(font) => font,
        Err(hr) => return hr,
    };
    if clusters_at == 0 {
        return E_FAIL;
    }
    let analysis = item_analysis(ctx, memory, hdc, psc, psa);
    let text = read_u16s(memory, chars, count as usize);
    let ranges = read_ranges(memory, a[5], a[6], a[7] as u32 as i32);
    let shaped = match shape_run(&font, &text, analysis, script, lang, &ranges) {
        Ok((shaped, _)) => shaped,
        Err(hr) => return hr,
    };
    if shaped.glyphs.len() > max_glyphs as usize {
        return E_OUTOFMEMORY;
    }
    write_u16s(memory, glyphs_at, &shaped.glyphs.iter().map(|g| g.glyph).collect::<Vec<u16>>());
    write_u16s(memory, clusters_at, &shaped.clusters);
    // SCRIPT_GLYPHPROP: the SCRIPT_VISATTR and a reserved WORD.
    write_u16s(memory, glyph_props_at, &shaped.visattrs.iter().flat_map(|&v| [v, 0]).collect::<Vec<u16>>());
    // SCRIPT_CHARPROP: fCanGlyphAlone, set for none.
    write_u16s(memory, props_at, &vec![0u16; text.len()]);
    write_u32(memory, count_at, shaped.glyphs.len() as u32);
    S_OK
}

/// ScriptPlaceOpenType(hdc, psc, psa, tagScript, tagLangSys,
/// rcRangeChars, rpRangeProperties, cRanges, pwcChars, pwLogClust,
/// pCharProps, cChars, pwGlyphs, pGlyphProps, cGlyphs, piAdvance,
/// pGoffset, pABC): a feature a range turns on everywhere, one every
/// range turns off nowhere.
fn script_place_open_type(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    let (hdc, psc, psa, script, lang) = (a[0] as u32, a[1], a[2], tag(a[3]), tag(a[4]));
    let (glyphs_at, props_at, count, advances_at, offsets_at, abc_at) = (a[12], a[13], a[14] as u32 as i32, a[15], a[16], a[17]);
    if props_at == 0 || advances_at == 0 || script == [0; 4] {
        return E_INVALIDARG;
    }
    if offsets_at == 0 {
        return E_FAIL;
    }
    let font = match cache_font(ctx, memory, hdc, psc) {
        Ok(font) => font,
        Err(hr) => return hr,
    };
    let count = count.max(0) as usize;
    let analysis = item_analysis(ctx, memory, hdc, psc, psa);
    let glyphs = read_u16s(memory, glyphs_at, count);
    let visattrs: Vec<u16> = read_u16s(memory, props_at, count * 2).chunks(2).map(|c| c[0]).collect();
    let ranges = read_ranges(memory, a[5], a[6], a[7] as u32 as i32);
    let mut features: Vec<opentype::Tag> = if shaping::ranges_replace_defaults(analysis.script(), ranges.len()) { Vec::new() } else { shaping::default_gpos(analysis.script()).to_vec() };
    for (_, records) in &ranges {
        for &(t, param) in records {
            if param != 0 && !features.contains(&t) {
                features.push(t);
            }
        }
    }
    if !ranges.is_empty() {
        features.retain(|&t| !ranges.iter().all(|(_, records)| records.iter().any(|&(r, p)| r == t && p == 0)));
    }
    let mut advances = Vec::with_capacity(count);
    let (mut sum_a, mut sum_b, mut sum_c) = (0, 0, 0);
    for (&glyph, &attr) in glyphs.iter().zip(&visattrs) {
        if attr & ZERO_WIDTH != 0 {
            advances.push(0);
            continue;
        }
        let (aw, bw, cw) = if analysis.no_glyph_index() { (0, char_advance(ctx, hdc, &font, glyph), 0) } else { glyph_abc(&font, glyph) };
        sum_a += aw;
        sum_b += bw;
        sum_c += cw;
        advances.push(aw + bw + cw);
    }
    let before: i32 = advances.iter().sum();
    let offsets = place_run(&font, &glyphs, &visattrs, analysis, script, lang, &features, &mut advances);
    sum_b += advances.iter().sum::<i32>() - before;
    write_i32s(memory, advances_at, &advances);
    write_i32s(memory, offsets_at, &offsets.iter().flat_map(|&(du, dv)| [du, dv]).collect::<Vec<i32>>());
    if abc_at != 0 {
        write_i32s(memory, abc_at, &[sum_a, sum_b, sum_c]);
    }
    S_OK
}

/// A font's script tag for `psa` and `asked`: the asked one, else the
/// analysis' script's, else none (all of them).
fn asked_script(memory: &mut dyn GuestMemory, psa: u64, asked: opentype::Tag) -> opentype::Tag {
    if asked != [0; 4] {
        return asked;
    }
    if psa == 0 {
        return [0; 4];
    }
    shaping::script_tag(Analysis(read_u32(memory, psa)).script())
}

/// Tags out to (max, &tags, &count): E_OUTOFMEMORY when they do not fit.
fn write_tags(memory: &mut dyn GuestMemory, tags: &[opentype::Tag], max: i32, tags_at: u64, count_at: u64) -> u32 {
    let fits = tags.len().min(max.max(0) as usize);
    write_i32s(memory, tags_at, &tags[..fits].iter().map(|&t| tag_value(t) as i32).collect::<Vec<i32>>());
    write_u32(memory, count_at, tags.len() as u32);
    if tags.len() > max.max(0) as usize {
        E_OUTOFMEMORY
    } else {
        S_OK
    }
}

/// The OpenType calls but shaping and placing: their result, or None
/// for another name.
fn open_type_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u32> {
    let int = |v: u64| v as u32 as i32;
    let hdc = a[0] as u32;
    let font = |memory: &mut dyn GuestMemory| cache_font(ctx, memory, hdc, a[1]);
    let both = |font: &Font, f: &dyn Fn(opentype::Layout) -> Vec<opentype::Tag>| {
        let t = tables(font);
        let mut tags = f(opentype::Layout::gsub(t.gsub));
        for extra in f(opentype::Layout::gpos(t.gpos)) {
            if !tags.contains(&extra) {
                tags.push(extra);
            }
        }
        tags
    };
    // The script a font uses for a tag (falling back as shaping does).
    let resolve = |layout: opentype::Layout, script: opentype::Tag| layout.find_script(&[script]);
    Some(match name {
        // (hdc, psc, psa, cMaxTags, pScriptTags, pcTags)
        "ScriptGetFontScriptTags" => {
            if a[4] == 0 || a[5] == 0 || int(a[3]) <= 0 {
                return Some(E_INVALIDARG);
            }
            let font = match font(memory) {
                Ok(font) => font,
                Err(hr) => return Some(hr),
            };
            let tags = both(&font, &|l| l.scripts());
            let wanted = asked_script(memory, a[2], [0; 4]);
            if wanted != [0; 4] {
                if !tags.contains(&wanted) {
                    return Some(shaping::USP_E_SCRIPT_NOT_IN_FONT);
                }
                write_tags(memory, &[wanted], int(a[3]), a[4], a[5])
            } else {
                write_tags(memory, &tags, int(a[3]), a[4], a[5])
            }
        }
        // (hdc, psc, psa, tagScript, cMaxTags, pLangsysTags, pcTags)
        "ScriptGetFontLanguageTags" => {
            if a[5] == 0 || a[6] == 0 || int(a[4]) <= 0 {
                return Some(E_INVALIDARG);
            }
            let font = match font(memory) {
                Ok(font) => font,
                Err(hr) => return Some(hr),
            };
            let script = asked_script(memory, a[2], tag(a[3]));
            let tags = both(&font, &|l| resolve(l, script).map(|s| l.languages(s)).unwrap_or_default());
            write_tags(memory, &tags, int(a[4]), a[5], a[6])
        }
        // (hdc, psc, psa, tagScript, tagLangSys, cMaxTags, pFeatureTags,
        // pcTags)
        "ScriptGetFontFeatureTags" => {
            if a[6] == 0 || a[7] == 0 || int(a[5]) <= 0 {
                return Some(E_INVALIDARG);
            }
            let font = match font(memory) {
                Ok(font) => font,
                Err(hr) => return Some(hr),
            };
            let (script, lang) = (asked_script(memory, a[2], tag(a[3])), tag(a[4]));
            let tags = both(&font, &|l| resolve(l, script).map(|s| l.features(s, lang)).unwrap_or_default());
            write_tags(memory, &tags, int(a[5]), a[6], a[7])
        }
        // (hdc, psc, psa, tagScript, tagLangSys, tagFeature, wGlyphId,
        // cMaxAlternates, pAlternateGlyphs, pcAlternates): the glyph,
        // then its alternates.
        "ScriptGetFontAlternateGlyphs" => {
            if a[8] == 0 || a[9] == 0 || int(a[7]) <= 0 {
                return Some(E_INVALIDARG);
            }
            let font = match font(memory) {
                Ok(font) => font,
                Err(hr) => return Some(hr),
            };
            let (script, lang, feature, glyph) = (asked_script(memory, a[2], tag(a[3])), tag(a[4]), tag(a[5]), a[6] as u16);
            let gsub = opentype::Layout::gsub(tables(&font).gsub);
            let mut out = vec![glyph];
            if let Some(s) = resolve(gsub, script) {
                out.extend(opentype::alternates(gsub, &gsub.lookups(s, lang, feature), glyph));
            }
            let fits = out.len().min(int(a[7]) as usize);
            write_u16s(memory, a[8], &out[..fits]);
            write_u32(memory, a[9], out.len() as u32);
            if out.len() > fits {
                E_OUTOFMEMORY
            } else {
                S_OK
            }
        }
        // (hdc, psc, psa, tagScript, tagLangSys, tagFeature, lParameter,
        // wGlyphId, pwOutGlyphId)
        "ScriptSubstituteSingleGlyph" => {
            if a[8] == 0 {
                return Some(E_INVALIDARG);
            }
            let font = match font(memory) {
                Ok(font) => font,
                Err(hr) => return Some(hr),
            };
            let (script, lang, feature, param, glyph) = (asked_script(memory, a[2], tag(a[3])), tag(a[4]), tag(a[5]), a[6] as u32, a[7] as u16);
            let t = tables(&font);
            let gsub = opentype::Layout::gsub(t.gsub);
            let mut out = glyph;
            if let (Some(s), true) = (resolve(gsub, script), param != 0) {
                let lookups: Vec<(u16, u64, u32)> = gsub.lookups(s, lang, feature).into_iter().map(|l| (l, 1, param)).collect();
                let mut engine = opentype::Engine::new(gsub, opentype::Gdef(t.gdef.unwrap_or(&[])));
                let mut buf = vec![opentype::Glyph { id: glyph, mask: 1, class: engine.class(glyph, opentype::BASE), ..Default::default() }];
                engine.substitute(&mut buf, &lookups);
                out = buf.first().map_or(glyph, |g| g.id);
            }
            write_u16s(memory, a[8], &[out]);
            S_OK
        }
        // (hdc, psc, psa, tagScript, tagLangSys, tagFeature, lParameter,
        // wGlyphId, iAdvance, GOFFSET (two slots), piOutAdvance,
        // pOutGoffset)
        "ScriptPositionSingleGlyph" => {
            if a[11] == 0 || a[12] == 0 {
                return Some(E_INVALIDARG);
            }
            let font = match font(memory) {
                Ok(font) => font,
                Err(hr) => return Some(hr),
            };
            let (script, lang, feature, param, glyph) = (asked_script(memory, a[2], tag(a[3])), tag(a[4]), tag(a[5]), a[6] as u32, a[7] as u16);
            let (mut advance, mut du, mut dv) = (int(a[8]), int(a[9]), int(a[10]));
            if param != 0 {
                let t = tables(&font);
                let gdef = opentype::Gdef(t.gdef.unwrap_or(&[]));
                let buf = [opentype::Glyph { id: glyph, mask: 1, class: match gdef.class(glyph) {
                    0 => opentype::BASE,
                    c => c,
                }, ..Default::default() }];
                let p = shaping::position(t, script, lang, &[feature], &buf)[0];
                let (sx, sy) = font_scale(&font);
                advance += (p.x_advance as f32 * sx).round() as i32;
                du += (p.x_offset as f32 * sx).round() as i32;
                dv += (p.y_offset as f32 * sy).round() as i32;
            }
            write_u32(memory, a[11], advance as u32);
            write_i32s(memory, a[12], &[du, dv]);
            S_OK
        }
        _ => return None,
    })
}

#[allow(clippy::too_many_arguments)]
fn script_text_out(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    let (hdc, psc, mut x, mut y, options, rect_at, psa) = (a[0] as u32, a[1], a[2] as u32 as i32, a[3] as u32 as i32, a[4] as u32, a[5], a[6]);
    let (glyphs_at, count, advances_at, justify_at, offsets_at) = (a[9], a[10] as u32 as i32, a[11], a[12], a[13]);
    if hdc == 0 || psc == 0 || advances_at == 0 || psa == 0 || glyphs_at == 0 {
        return E_INVALIDARG;
    }
    if let Err(hr) = cache_font(ctx, memory, hdc, psc) {
        return hr;
    }
    let count = count.max(0) as usize;
    let analysis = item_analysis(ctx, memory, hdc, psc, psa);
    let mut glyphs = read_u16s(memory, glyphs_at, count);
    let mut advances = read_i32s(memory, if justify_at != 0 { justify_at } else { advances_at }, count);
    let mut natural = read_i32s(memory, advances_at, count);
    let mut offsets: Vec<(i32, i32)> = if offsets_at != 0 { read_i32s(memory, offsets_at, count * 2).chunks_exact(2).map(|c| (c[0], c[1])).collect() } else { vec![(0, 0); count] };
    let mut dir = 1;
    if analysis.rtl() && analysis.logical_order() {
        glyphs.reverse();
        advances.reverse();
        natural.reverse();
        offsets.reverse();
        dir = -1;
    }
    // piJustify on an Arabic item: kashidas before the glyphs made
    // wider by a kashida's width or more (`with_kashidas`).
    if justify_at != 0 && analysis.script() == script::ARABIC && !analysis.no_glyph_index() {
        if let Some((kashida, width)) = dc_font(ctx, hdc).and_then(|(font, _)| font_kashida(&font).map(|k| (k, font.glyph(0x20)))).map(|((glyph, width), blank)| ((glyph, blank), width)) {
            let takes: Vec<bool> = glyphs.iter().map(|&g| g != kashida.1).collect();
            let list = with_kashidas(&advances, &natural, &takes, width);
            glyphs = list.iter().map(|&(g, _)| g.map_or(kashida.0, |g| glyphs[g])).collect();
            offsets = list.iter().map(|&(g, _)| g.map_or((0, 0), |g| offsets[g])).collect();
            advances = list.iter().map(|&(_, a)| a).collect();
        }
    }
    // ExtTextOut's ETO_PDY pairs, the glyph offsets moved into them.
    let ((sx, sy), dx) = offset_dx(&advances, &offsets, dir);
    x += sx;
    y += sy;
    let rect = read_rect(memory, rect_at);
    let drawn = if analysis.no_glyph_index() && raster_dc(ctx, memory, hdc, psc).is_some() {
        // Characters in the DC's bitmap face, as ExtTextOutW draws them
        // (#799): each at its advance, in Uniscribe's order and unshaped
        // (ETO_IGNORELANGUAGE: GDI does not shape them again, #798).
        let steps: Vec<i32> = dx.iter().step_by(2).copied().collect();
        let options = options & (ETO_OPAQUE | ETO_CLIPPED) | crate::win32::lpk::ETO_IGNORELANGUAGE;
        gdi::mixed::text_out(ctx, memory, hdc, x, y, options, rect, &glyphs, Some(&steps)) != 0
    } else if analysis.no_glyph_index() {
        // Characters, with the fonts linked to the DC's.
        let Some((base, attrs)) = ttfont::dc_font(ctx, hdc) else { return E_INVALIDARG };
        let linked = ttfont::link_on_dc(ctx, &attrs, &base, &glyphs);
        let dx = ttfont::glyph_dx(&dx, &linked.starts, glyphs.len(), true);
        draw(ctx, memory, hdc, x, y, options, rect, &linked.fonts, &linked.glyphs, &dx)
    } else {
        let Some((font, _)) = dc_font(ctx, hdc) else { return E_INVALIDARG };
        let glyphs: Vec<LinkedGlyph> = glyphs.iter().map(|&glyph| LinkedGlyph { font: 0, glyph, visible: true }).collect();
        draw(ctx, memory, hdc, x, y, options, rect, core::slice::from_ref(&font), &glyphs, &dx)
    };
    if drawn {
        S_OK
    } else {
        S_FALSE
    }
}

// ── The calls ────────────────────────────────────────────────────────────

/// The arguments of each function (stack slots of a 32-bit caller, all
/// four bytes).
pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "ScriptFreeCache" | "ScriptString_pSize" | "ScriptString_pcOutChars" | "ScriptString_pLogAttr" | "ScriptStringFree" | "ScriptStringValidate" => 1,
        "ScriptGetProperties" | "ScriptRecordDigitSubstitution" | "ScriptStringGetLogicalWidths" | "ScriptStringGetOrder" => 2,
        "ScriptGetFontProperties" | "ScriptIsComplex" | "ScriptApplyDigitSubstitution" | "ScriptCacheGetHeight" => 3,
        "ScriptBreak" | "ScriptLayout" | "ScriptStringCPtoX" | "ScriptStringXtoCP" | "ScriptGetGlyphABCWidth" => 4,
        "ScriptGetCMap" | "ScriptJustify" => 6,
        "ScriptItemize" | "ScriptGetLogicalWidths" => 7,
        "ScriptStringOut" => 8,
        "ScriptPlace" | "ScriptCPtoX" | "ScriptXtoCP" => 9,
        "ScriptShape" => 10,
        "ScriptStringAnalyse" | "ScriptPositionSingleGlyph" => 13,
        "ScriptTextOut" => 14,
        "ScriptGetFontScriptTags" => 6,
        "ScriptGetFontLanguageTags" => 7,
        "ScriptGetFontFeatureTags" | "ScriptItemizeOpenType" => 8,
        "ScriptSubstituteSingleGlyph" => 9,
        "ScriptGetFontAlternateGlyphs" => 10,
        "ScriptShapeOpenType" => 16,
        "ScriptPlaceOpenType" => 18,
        _ => return None,
    })
}

/// The arguments of each function for a 64-bit caller: a GOFFSET by
/// value is one.
pub fn arg_count64(name: &str) -> Option<usize> {
    match name {
        "ScriptPositionSingleGlyph" => Some(12),
        _ => arg_count(name),
    }
}

/// A call, its arguments whole (a 32-bit caller's widened): its result.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let mut a = args.to_vec();
    // A 64-bit caller passes ScriptPositionSingleGlyph's GOFFSET whole,
    // in one argument: as two, as a 32-bit caller's.
    if name == "ScriptPositionSingleGlyph" && memory.ptr_size() == 8 && a.len() >= 10 {
        let goffset = a[9];
        a.splice(9..10, [goffset & 0xFFFF_FFFF, goffset >> 32]);
    }
    a.resize(count.max(18), 0);
    let int = |v: u64| v as u32 as i32;
    let value: u64 = match name {
        "ScriptStringAnalyse" => u64::from(string_analyse(ctx, memory, &a)),
        "ScriptStringOut" => u64::from(string_out(ctx, memory, &a)),
        "ScriptString_pSize" => with_string(ctx, a[0], |s| s.flags & SSA_GLYPHS != 0).unwrap_or(false).then_some(a[0]).unwrap_or(0),
        "ScriptString_pcOutChars" => with_string(ctx, a[0], |_| a[0] + 8).unwrap_or(0),
        "ScriptString_pLogAttr" => with_string(ctx, a[0], |s| s.flags & SSA_BREAK != 0).unwrap_or(false).then_some(a[0] + 16).unwrap_or(0),
        // (ssa, icp, fTrailing, &x)
        "ScriptStringCPtoX" => {
            let answer = with_string(ctx, a[0], |s| {
                if s.flags & SSA_GLYPHS == 0 {
                    return Err(S_FALSE);
                }
                match s.cp_to_x(int(a[1]), a[2] != 0) {
                    Some(x) => Ok(x),
                    None => {
                        s.invalid = true;
                        Err(E_INVALIDARG)
                    }
                }
            });
            match answer {
                Some(Ok(x)) if a[3] != 0 => {
                    write_u32(memory, a[3], x as u32);
                    u64::from(S_OK)
                }
                Some(Err(hr)) => u64::from(hr),
                _ => u64::from(S_FALSE),
            }
        }
        // (ssa, iX, &cp, &trailing)
        "ScriptStringXtoCP" => match with_string(ctx, a[0], |s| (s.flags & SSA_GLYPHS != 0).then(|| s.x_to_cp(int(a[1])))) {
            Some(Some((cp, trailing))) if a[2] != 0 && a[3] != 0 => {
                write_u32(memory, a[2], cp as u32);
                write_u32(memory, a[3], trailing as u32);
                u64::from(S_OK)
            }
            _ => u64::from(S_FALSE),
        },
        // (ssa, piDx)
        "ScriptStringGetLogicalWidths" => match with_string(ctx, a[0], |s| (s.flags & SSA_GLYPHS != 0).then(|| (0..s.items.len()).flat_map(|k| s.item_widths(k)).collect::<Vec<i32>>())) {
            Some(Some(widths)) => {
                write_i32s(memory, a[1], &widths);
                u64::from(S_OK)
            }
            _ => u64::from(S_FALSE),
        },
        // (ssa, puOrder): each glyph's visual position, by logical glyph.
        "ScriptStringGetOrder" => match with_string(ctx, a[0], |s| {
            (s.flags & SSA_GLYPHS != 0).then(|| {
                let mut starts = vec![0usize; s.items.len()];
                let mut at = 0;
                for &item in &s.visual {
                    starts[item] = at;
                    at += s.runs[item].shaped.glyphs.len();
                }
                (0..s.items.len()).flat_map(|k| (0..s.runs[k].shaped.glyphs.len()).map(|g| (starts[k] + g) as i32).collect::<Vec<i32>>()).collect::<Vec<i32>>()
            })
        }) {
            Some(Some(order)) => {
                write_i32s(memory, a[1], &order);
                u64::from(S_OK)
            }
            _ => u64::from(S_FALSE),
        },
        "ScriptStringValidate" => match with_string(ctx, a[0], |s| s.invalid) {
            Some(true) => u64::from(S_FALSE),
            Some(false) => u64::from(S_OK),
            None => u64::from(E_INVALIDARG),
        },
        // (&ssa)
        "ScriptStringFree" => {
            let ssa = if a[0] != 0 { read_ptr(memory, a[0]) } else { 0 };
            let removed = ctx.shared.borrow_mut().ext.get_mut::<State>().strings.remove(&(ssa as u32));
            match removed {
                Some(analysis) => {
                    free(ctx, ssa as u32);
                    write_ptr(memory, a[0], 0);
                    u64::from(if analysis.invalid { E_INVALIDARG } else { S_OK })
                }
                None => u64::from(E_INVALIDARG),
            }
        }
        "ScriptItemize" => u64::from(script_itemize(memory, &a, false)),
        "ScriptItemizeOpenType" => u64::from(script_itemize(memory, &a, true)),
        "ScriptShape" => u64::from(script_shape(ctx, memory, &a)),
        "ScriptPlace" => u64::from(script_place(ctx, memory, &a)),
        "ScriptTextOut" => u64::from(script_text_out(ctx, memory, &a)),
        "ScriptShapeOpenType" => u64::from(script_shape_open_type(ctx, memory, &a)),
        "ScriptPlaceOpenType" => u64::from(script_place_open_type(ctx, memory, &a)),
        "ScriptGetFontScriptTags" | "ScriptGetFontLanguageTags" | "ScriptGetFontFeatureTags" | "ScriptGetFontAlternateGlyphs" | "ScriptSubstituteSingleGlyph" | "ScriptPositionSingleGlyph" => {
            u64::from(open_type_call(ctx, memory, name, &a).unwrap_or(E_INVALIDARG))
        }
        // (&cache)
        "ScriptFreeCache" => {
            if a[0] != 0 {
                let token = read_ptr(memory, a[0]) as u32;
                if token != 0 && ctx.shared.borrow_mut().ext.get_mut::<State>().caches.remove(&token).is_some() {
                    free(ctx, token);
                }
                write_ptr(memory, a[0], 0);
            }
            u64::from(S_OK)
        }
        // (hdc, &cache, &height)
        "ScriptCacheGetHeight" => {
            if a[2] == 0 {
                return Some(ApiOutcome::wide(u64::from(E_INVALIDARG), count));
            }
            match cache_font(ctx, memory, a[0] as u32, a[1]) {
                Ok(font) => {
                    // A raster font's: its bitmap face's cell.
                    let raster = raster_dc(ctx, memory, a[0] as u32, a[1]).and_then(|dc| gdi::mixed::layout_on_dc(ctx, dc, &[])).map(|(_, face)| face.height);
                    write_u32(memory, a[2], raster.unwrap_or(font.text_metrics().height) as u32);
                    u64::from(S_OK)
                }
                Err(hr) => u64::from(hr),
            }
        }
        // (hdc, &cache, SCRIPT_FONTPROPERTIES*)
        "ScriptGetFontProperties" => {
            if a[2] == 0 {
                return Some(ApiOutcome::wide(u64::from(E_INVALIDARG), count));
            }
            match cache_font(ctx, memory, a[0] as u32, a[1]) {
                Ok(_) if read_u32(memory, a[2]) != 16 => u64::from(E_INVALIDARG),
                Ok(font) => {
                    let raster = raster_dc(ctx, memory, a[0] as u32, a[1]).is_some();
                    write_u16s(memory, a[2] + 4, &if raster { RASTER_FONT_PROPERTIES } else { font_properties(&font) });
                    write_u32(memory, a[2] + 12, 0);
                    u64::from(S_OK)
                }
                Err(hr) => u64::from(hr),
            }
        }
        // (hdc, &cache, chars, count, flags, glyphs): S_FALSE when a
        // character has no glyph (0 given for it).
        "ScriptGetCMap" => match cache_font(ctx, memory, a[0] as u32, a[1]) {
            Ok(font) => {
                let text = read_u16s(memory, a[2], int(a[3]).max(0) as usize);
                let rtl = a[4] as u32 & 1 != 0;
                let mut glyphs = vec![0u16; text.len()];
                let mut missing = false;
                for (at, code, units) in analyzer::code_points(&text) {
                    let code = if rtl { analyzer::mirrored(code) } else { code };
                    let glyph = font.glyph(code);
                    missing |= glyph == 0;
                    glyphs[at..at + units].fill(glyph);
                }
                write_u16s(memory, a[5], &glyphs);
                u64::from(if missing { S_FALSE } else { S_OK })
            }
            Err(hr) => u64::from(hr),
        },
        // (hdc, &cache, glyph, ABC*)
        "ScriptGetGlyphABCWidth" => {
            if a[3] == 0 {
                return Some(ApiOutcome::wide(u64::from(E_INVALIDARG), count));
            }
            match cache_font(ctx, memory, a[0] as u32, a[1]) {
                Ok(font) => {
                    let (aw, bw, cw) = glyph_abc(&font, a[2] as u16);
                    write_i32s(memory, a[3], &[aw, bw, cw]);
                    u64::from(S_OK)
                }
                Err(hr) => u64::from(hr),
            }
        }
        // (&SCRIPT_PROPERTIES**, &count)
        "ScriptGetProperties" => {
            if a[0] == 0 && a[1] == 0 {
                return Some(ApiOutcome::wide(u64::from(E_INVALIDARG), count));
            }
            if a[0] != 0 {
                let table = properties_table(ctx, memory);
                write_ptr(memory, a[0], u64::from(table));
            }
            if a[1] != 0 {
                write_u32(memory, a[1], SCRIPTS.len() as u32);
            }
            u64::from(S_OK)
        }
        // (chars, count, flags): SIC_COMPLEX 1, SIC_ASCIIDIGIT 2,
        // SIC_NEUTRAL 4.
        "ScriptIsComplex" => {
            let (len, flags) = (int(a[1]), a[2] as u32);
            if a[0] == 0 || len < 0 {
                return Some(ApiOutcome::wide(u64::from(E_INVALIDARG), count));
            }
            let text = read_u16s(memory, a[0], len as usize);
            u64::from(if is_complex(&text, flags) { S_OK } else { S_FALSE })
        }
        // (chars, count, SCRIPT_ANALYSIS*, SCRIPT_LOGATTR*)
        "ScriptBreak" => {
            let len = int(a[1]);
            if len < 0 || a[3] == 0 {
                u64::from(E_INVALIDARG)
            } else if len == 0 {
                u64::from(E_FAIL)
            } else {
                let text = read_u16s(memory, a[0], len as usize);
                let analysis = Analysis(if a[2] != 0 { read_u32(memory, a[2]) } else { 0 });
                write(memory, a[3], &script_break_for(&text, analysis));
                u64::from(S_OK)
            }
        }
        // (runs, levels, visual to logical, logical to visual)
        "ScriptLayout" => {
            let runs = int(a[0]).max(0) as usize;
            if a[1] == 0 || (a[2] == 0 && a[3] == 0) {
                return Some(ApiOutcome::wide(u64::from(E_INVALIDARG), count));
            }
            let levels = read(memory, a[1], runs);
            let (order, position) = layout(&levels);
            write_i32s(memory, a[2], &order.iter().map(|&v| v as i32).collect::<Vec<i32>>());
            write_i32s(memory, a[3], &position.iter().map(|&v| v as i32).collect::<Vec<i32>>());
            u64::from(S_OK)
        }
        // (iCP, fTrailing, cChars, cGlyphs, clusters, visattrs, advances,
        // psa, &x)
        "ScriptCPtoX" => {
            let (chars, glyphs) = (int(a[2]).max(0) as usize, int(a[3]).max(0) as usize);
            let clusters = read_u16s(memory, a[4], chars);
            let visattrs = read_u16s(memory, a[5], glyphs);
            let advances = read_i32s(memory, a[6], glyphs);
            let analysis = Analysis(if a[7] != 0 { read_u32(memory, a[7]) } else { 0 });
            let units = api_caret_units(&clusters, &visattrs, &advances, analysis);
            write_u32(memory, a[8], cp_to_x(int(a[0]), a[1] != 0, &units, analysis.reversed()) as u32);
            u64::from(S_OK)
        }
        // (iX, cChars, cGlyphs, clusters, visattrs, advances, psa, &cp,
        // &trailing)
        "ScriptXtoCP" => {
            let (chars, glyphs) = (int(a[1]).max(0) as usize, int(a[2]).max(0) as usize);
            let clusters = read_u16s(memory, a[3], chars);
            let visattrs = read_u16s(memory, a[4], glyphs);
            let advances = read_i32s(memory, a[5], glyphs);
            let analysis = Analysis(if a[6] != 0 { read_u32(memory, a[6]) } else { 0 });
            let units = api_caret_units(&clusters, &visattrs, &advances, analysis);
            let (cp, trailing) = x_to_cp(int(a[0]), &units, analysis.reversed(), far_edge_inside(analysis.script()));
            write_u32(memory, a[7], cp as u32);
            write_u32(memory, a[8], trailing as u32);
            u64::from(S_OK)
        }
        // (psa, cChars, cGlyphs, advances, clusters, visattrs, widths)
        "ScriptGetLogicalWidths" => {
            let (chars, glyphs) = (int(a[1]).max(0) as usize, int(a[2]).max(0) as usize);
            let analysis = Analysis(if a[0] != 0 { read_u32(memory, a[0]) } else { 0 });
            let advances = read_i32s(memory, a[3], glyphs);
            let clusters = read_u16s(memory, a[4], chars);
            write_i32s(memory, a[6], &logical_widths(&clusters, &advances, analysis.reversed()));
            u64::from(S_OK)
        }
        // (visattrs, advances, cGlyphs, iDx, iMinKashida, justified)
        "ScriptJustify" => {
            let glyphs = int(a[2]).max(0) as usize;
            if a[0] == 0 || a[1] == 0 || a[5] == 0 {
                return Some(ApiOutcome::wide(u64::from(E_INVALIDARG), count));
            }
            let visattrs = read_u16s(memory, a[0], glyphs);
            let advances = read_i32s(memory, a[1], glyphs);
            write_i32s(memory, a[5], &justify(&visattrs, &advances, int(a[3]), int(a[4])));
            u64::from(if justify_does_nothing(&visattrs, int(a[3])) { S_FALSE } else { S_OK })
        }
        // (locale, SCRIPT_DIGITSUBSTITUTE*)
        "ScriptRecordDigitSubstitution" => {
            if a[1] == 0 {
                return Some(ApiOutcome::wide(u64::from(E_POINTER), count));
            }
            write(memory, a[1], &digit_substitution(a[0] as u32));
            u64::from(S_OK)
        }
        // (SCRIPT_DIGITSUBSTITUTE*, SCRIPT_CONTROL*, SCRIPT_STATE*)
        "ScriptApplyDigitSubstitution" => {
            let (sds, control, state) = (a[0], a[1], a[2]);
            if control == 0 || state == 0 {
                return Some(ApiOutcome::wide(u64::from(E_POINTER), count));
            }
            let record = if sds != 0 { read(memory, sds, 8) } else { digit_substitution(0x400)[..8].to_vec() };
            let Some((language, context, substitute)) = applied_digit_substitution(&record) else {
                return Some(ApiOutcome::wide(u64::from(E_INVALIDARG), count));
            };
            let c = read_u32(memory, control);
            write_u32(memory, control, (c & !0x1_FFFF) | u32::from(language) | (u32::from(context) << 16));
            let s = read(memory, state, 2);
            let s = (u16::from_le_bytes([s[0], s[1]]) & !0x100) | (u16::from(substitute) << 8);
            write(memory, state, &s.to_le_bytes());
            u64::from(S_OK)
        }
        _ => return None,
    };
    Some(ApiOutcome::wide(value, count))
}

/// What ScriptApplyDigitSubstitution makes of a SCRIPT_DIGITSUBSTITUTE
/// (its national and traditional digit languages, a WORD each, and
/// DigitSubstitute): SCRIPT_CONTROL's uDefaultLanguage and
/// fContextDigits and SCRIPT_STATE's fDigitSubstitute; None for a
/// DigitSubstitute it does not know. Windows (#829, run 50325078160)
/// makes of ar-EG's record (national and traditional LANG_ARABIC,
/// SCRIPT_DIGITSUBSTITUTE_CONTEXT) language 1, fContextDigits 1 and
/// fDigitSubstitute 1; SCRIPT_DIGITSUBSTITUTE_NONE gives English and
/// both flags off, NATIONAL and TRADITIONAL their language with
/// fDigitSubstitute alone (the header's meaning of them).
pub fn applied_digit_substitution(record: &[u8]) -> Option<(u16, bool, bool)> {
    let word = |at: usize| u16::from(record.get(at).copied().unwrap_or(0)) | (u16::from(record.get(at + 1).copied().unwrap_or(0)) << 8);
    let (national, traditional) = (word(0), word(2));
    match record.get(4).copied().unwrap_or(1) {
        0 => Some((national, true, true)),
        1 => Some((0x09, false, false)),
        2 => Some((national, false, true)),
        3 => Some((traditional, false, true)),
        _ => None,
    }
}

/// ScriptIsComplex's answer: whether `text` has a character of a complex
/// script (SIC_COMPLEX), an ASCII digit (SIC_ASCIIDIGIT) or one of a
/// script that is not complex (SIC_NEUTRAL).
pub fn is_complex(text: &[u16], flags: u32) -> bool {
    let mut i = 0;
    while i < text.len() {
        if flags & 2 != 0 && (0x30..=0x39).contains(&text[i]) {
            return true;
        }
        let (script, units) = char_script(text, i);
        // (A symbol is complex to its SCRIPT_PROPERTIES, Windows' script
        // 88's; whether ScriptIsComplex counts it is not measured, and it
        // is taken as the Latin text it was before #983.)
        let complex = is_complex_script(script) && !matches!(script, script::SYMBOL | script::EMOJI);
        if (complex && flags & 1 != 0) || (!complex && flags & 4 != 0) {
            return true;
        }
        i += units;
    }
    false
}

/// SCRIPT_DIGITSUBSTITUTE for a locale (12 bytes): the national digits'
/// language (Arabic's and Persian's own, else English), the traditional
/// digits' (the locale's), and DigitSubstitute: CONTEXT (0) for Arabic and
/// Persian, else NONE (1), as their locales' LOCALE_IDIGITSUBSTITUTION
/// (0: context, 1: none) give it.
pub fn digit_substitution(locale: u32) -> [u8; 12] {
    let locale = match locale {
        0 | 0x400 | 0x800 => 0x409,
        other => other,
    };
    let primary = (locale & 0x3FF) as u16;
    let arabic = matches!(primary, 0x01 | 0x29);
    let national = if arabic { primary } else { 0x09 };
    let mut out = [0u8; 12];
    out[..2].copy_from_slice(&national.to_le_bytes());
    out[2..4].copy_from_slice(&primary.to_le_bytes());
    out[4] = if arabic { 0 } else { 1 };
    out
}

/// ScriptGetProperties' table in the process: a pointer to each script's
/// SCRIPT_PROPERTIES, then the properties.
fn properties_table(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let made = ctx.shared.borrow().ext.get::<State>().properties;
    if made != 0 {
        return made;
    }
    let ptr = memory.ptr_size();
    let n = SCRIPTS.len() as u32;
    let table = alloc(ctx, n * ptr + n * 8);
    if table == 0 {
        return 0;
    }
    for i in 0..n {
        let props = table + n * ptr + i * 8;
        write_ptr(memory, u64::from(table + i * ptr), u64::from(props));
        write(memory, u64::from(props), &properties(i as u16));
    }
    ctx.shared.borrow_mut().ext.get_mut::<State>().properties = table;
    table
}

/// Uniscribe in the DLL registry: a program's calls of USP10.dll, 32-bit
/// and 64-bit alike.
pub struct Uniscribe;

/// What `leaves` registers.
pub static DLL: Uniscribe = Uniscribe;

fn is_usp10(dll: &str) -> bool {
    dll.eq_ignore_ascii_case("usp10.dll") || dll.eq_ignore_ascii_case("usp10")
}

impl crate::win32::dlls::Dll for Uniscribe {
    fn name(&self) -> &'static str {
        "usp10"
    }

    fn order(&self) -> u8 {
        12
    }

    fn arg_count32(&self, dll: &str, name: &str) -> crate::win32::dlls::Answer<usize> {
        is_usp10(dll).then(|| arg_count(name))
    }

    fn call32(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32], _caller: u32) -> crate::win32::dlls::Answer<ApiOutcome> {
        is_usp10(dll).then(|| call(ctx, memory, name, &args.iter().map(|&a| u64::from(a)).collect::<Vec<u64>>()))
    }

    fn arg_count64(&self, dll: &str, name: &ImportName) -> crate::win32::dlls::Answer<usize> {
        is_usp10(dll).then(|| name.as_str().and_then(arg_count64))
    }

    fn call64(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &[u64]) -> crate::win32::dlls::Answer<ApiOutcome> {
        is_usp10(dll).then(|| call(ctx, memory, name.as_str()?, args))
    }
    /// GDI's text of complex scripts, shaped as the language pack shapes
    /// it (`lpk`).
    fn shape_line(&self, linked: &ttfont::Linked, units: &[u16], how: &crate::win32::lpk::Shaping) -> Option<crate::win32::lpk::Line> {
        shape_gdi_line_with(linked, units, how)
    }
}

mod arabic;
/// The bidi algorithm, shared with DirectWrite's analyzer (`dwrite::bidi`).
pub use super::dwrite::bidi;
pub mod opentype;
pub mod shaping;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod opentype_tests;
#[cfg(test)]
mod state_tests;
#[cfg(test)]
mod bidi60_tests;
#[cfg(test)]
mod state60_tests;
#[cfg(test)]
mod gdi_tests;
