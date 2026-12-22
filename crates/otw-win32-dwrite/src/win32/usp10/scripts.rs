//! The scripts: their numbers, SCRIPT_PROPERTIES and each character's script.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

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
pub(super) struct Script {
    pub(super) lang: u16,
    pub(super) props: [u8; 14],
    pub(super) rtl: bool,
    pub(super) level: u8,
}

const fn s(lang: u16, props: [u8; 14], rtl: u8, level: u8) -> Script {
    Script { lang, props, rtl: rtl != 0, level }
}

/// Every script, by its number: the values of Wine's table
/// (`scriptInformation`, which its tests check against Windows).
pub(super) const SCRIPTS: [Script; 85] = [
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

pub(super) fn script_info(script: u16) -> Script {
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
pub(super) fn has_engine(script: u16) -> bool {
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

pub(super) const ZWSP: u16 = 0x200B;
pub(super) const ZWNJ: u16 = 0x200C;
pub(super) const ZWJ: u16 = 0x200D;

pub(super) fn is_joiner(unit: u16) -> bool {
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
    // U+FFFD, the replacement character, is of the Latin script to
    // Windows (script 5, tagged `latn`, #1475; its neighbours of the
    // specials block are not measured).
    if unit == 0xFFFD {
        return (LATIN, 1);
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
