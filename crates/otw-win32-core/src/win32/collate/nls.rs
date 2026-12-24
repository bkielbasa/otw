//! Windows' linguistic order, as CompareStringEx, lstrcmp, the sort keys
//! of LCMapStringEx(LCMAP_SORTKEY) and FindNLSStringEx give it for an
//! English Windows (en-US, and the invariant locale, which sort alike)
//! (#700), with their flags.
//!
//! A text becomes a sort key in levels, as Windows builds them (Wine's
//! dlls/kernelbase/locale.c reads the same layout out of Windows'
//! sortdefault.nls); a later level counts only where all the earlier ones
//! are equal, and two texts compare as their keys' bytes do:
//! 1. the base letters, digits and symbols (script, then weight):
//!    punctuation and spaces before digits before letters, Latin before
//!    Greek, Cyrillic, kana, Hebrew, Arabic ... and the ideographs; "Æ"
//!    is "AE", "ß" "ss"; with SORT_DIGITSASNUMBERS a run of digits is its
//!    number; hyphens, apostrophes and the control characters are left out
//!    here ("co-op" beside "coop", Windows' word sort) unless
//!    SORT_STRINGSORT;
//! 2. accents, one weight per letter, a combining mark's added to the
//!    letter before it ("Á" is "A\u{301}"), so a letter without one comes
//!    first (NORM_IGNORENONSPACE drops the level, LINGUISTIC_IGNOREDIACRITIC
//!    the letters' accents);
//! 3. case: small letters first ("a" before "A"), then a full-width form
//!    after the normal one (NORM_IGNORECASE, NORM_IGNOREWIDTH,
//!    LINGUISTIC_IGNORECASE);
//! 4. for kana only: small before full size, katakana before hiragana,
//!    half-width before full width (NORM_IGNORENONSPACE,
//!    NORM_IGNOREKANATYPE, NORM_IGNOREWIDTH);
//! 5. the hyphens and apostrophes word sort left out, with where they
//!    were.
//! NUL, the soft hyphen and the other invisible characters count nowhere.
//! NORM_IGNORESYMBOLS leaves out symbols and punctuation altogether.
//!
//! The weights are OTW's, not sortdefault.nls's: the order of the letters,
//! digits and ASCII symbols is Windows', the other symbols and scripts
//! follow Unicode's order. NORM_LINGUISTIC_CASING changes nothing in the
//! neutral order (it is for Turkish and the like).
//!
//! Other locales change that order (`super::tailor`, #1650): their keys
//! weigh the letters a to z eight apart, so that a letter of the locale's
//! own fits after its base, and accents twice as far apart; the invariant
//! locale's keys are as they were.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::cmp::Ordering;

use super::tailor::{Place, Tailoring};

pub const NORM_IGNORECASE: u32 = 0x1;
pub const NORM_IGNORENONSPACE: u32 = 0x2;
pub const NORM_IGNORESYMBOLS: u32 = 0x4;
pub const SORT_DIGITSASNUMBERS: u32 = 0x8;
pub const LINGUISTIC_IGNORECASE: u32 = 0x10;
pub const LINGUISTIC_IGNOREDIACRITIC: u32 = 0x20;
pub const SORT_STRINGSORT: u32 = 0x1000;
pub const NORM_IGNOREKANATYPE: u32 = 0x1_0000;
pub const NORM_IGNOREWIDTH: u32 = 0x2_0000;
pub const NORM_LINGUISTIC_CASING: u32 = 0x800_0000;
pub const LOCALE_USE_CP_ACP: u32 = 0x4000_0000;
pub const FIND_STARTSWITH: u32 = 0x10_0000;
pub const FIND_ENDSWITH: u32 = 0x20_0000;
pub const FIND_FROMSTART: u32 = 0x40_0000;
pub const FIND_FROMEND: u32 = 0x80_0000;

/// The flags CompareStringEx takes (0x10000000 is for Arabic, Japanese and
/// Hebrew diacritics; Wine takes it too); any other is ERROR_INVALID_FLAGS.
pub const COMPARE_FLAGS: u32 = NORM_IGNORECASE
    | NORM_IGNORENONSPACE
    | NORM_IGNORESYMBOLS
    | SORT_DIGITSASNUMBERS
    | LINGUISTIC_IGNORECASE
    | LINGUISTIC_IGNOREDIACRITIC
    | SORT_STRINGSORT
    | NORM_IGNOREKANATYPE
    | NORM_IGNOREWIDTH
    | NORM_LINGUISTIC_CASING
    | LOCALE_USE_CP_ACP
    | 0x1000_0000;

// Scripts: the first byte of a weight of the first level.
const PUNCTUATION: u8 = 6;
const SYMBOL: u8 = 7;
const SYMBOL_OTHER: u8 = 8;
const DIGIT: u8 = 13;
const LATIN: u8 = 14;
const GREEK: u8 = 15;
const CYRILLIC: u8 = 16;
const KANA: u8 = 34;

// Case bits (level 3), as Windows' (Wine's CASE_*).
const CASE_FULLWIDTH: u8 = 0x01;
const CASE_SUBSCRIPT: u8 = 0x08;
const CASE_UPPER: u8 = 0x10;
/// A contraction written all in capitals ("CH" after "Ch"); tailored
/// locales only.
const CASE_ALL_UPPER: u8 = 0x20;

/// The order of the ASCII symbols and white space (Windows': Wine's
/// test_sorting and comparestringa_data pin it; "+<=>" come last).
const ASCII_SYMBOLS: &[u8] = b"\t\n\x0b\x0c\r !\"#$%&()*,./:;?@[\\]^_`{|}~+<=>";

/// The lower case letters (and kana) Unicode decomposes into a letter and
/// marks: the letter, then the marks (generated from Python's
/// `unicodedata`, NFD of Latin-1, Latin Extended A and B, Greek,
/// Cyrillic, Latin Extended Additional, Greek Extended and the kana;
/// sorted, for a binary search).
const DECOMPOSED: &[(u16, u16, [u16; 3])] = &[
    (0x00E0, 0x0061, [0x0300, 0x0000, 0x0000]), (0x00E1, 0x0061, [0x0301, 0x0000, 0x0000]), (0x00E2, 0x0061, [0x0302, 0x0000, 0x0000]),
    (0x00E3, 0x0061, [0x0303, 0x0000, 0x0000]), (0x00E4, 0x0061, [0x0308, 0x0000, 0x0000]), (0x00E5, 0x0061, [0x030A, 0x0000, 0x0000]),
    (0x00E7, 0x0063, [0x0327, 0x0000, 0x0000]), (0x00E8, 0x0065, [0x0300, 0x0000, 0x0000]), (0x00E9, 0x0065, [0x0301, 0x0000, 0x0000]),
    (0x00EA, 0x0065, [0x0302, 0x0000, 0x0000]), (0x00EB, 0x0065, [0x0308, 0x0000, 0x0000]), (0x00EC, 0x0069, [0x0300, 0x0000, 0x0000]),
    (0x00ED, 0x0069, [0x0301, 0x0000, 0x0000]), (0x00EE, 0x0069, [0x0302, 0x0000, 0x0000]), (0x00EF, 0x0069, [0x0308, 0x0000, 0x0000]),
    (0x00F1, 0x006E, [0x0303, 0x0000, 0x0000]), (0x00F2, 0x006F, [0x0300, 0x0000, 0x0000]), (0x00F3, 0x006F, [0x0301, 0x0000, 0x0000]),
    (0x00F4, 0x006F, [0x0302, 0x0000, 0x0000]), (0x00F5, 0x006F, [0x0303, 0x0000, 0x0000]), (0x00F6, 0x006F, [0x0308, 0x0000, 0x0000]),
    (0x00F9, 0x0075, [0x0300, 0x0000, 0x0000]), (0x00FA, 0x0075, [0x0301, 0x0000, 0x0000]), (0x00FB, 0x0075, [0x0302, 0x0000, 0x0000]),
    (0x00FC, 0x0075, [0x0308, 0x0000, 0x0000]), (0x00FD, 0x0079, [0x0301, 0x0000, 0x0000]), (0x00FF, 0x0079, [0x0308, 0x0000, 0x0000]),
    (0x0101, 0x0061, [0x0304, 0x0000, 0x0000]), (0x0103, 0x0061, [0x0306, 0x0000, 0x0000]), (0x0105, 0x0061, [0x0328, 0x0000, 0x0000]),
    (0x0107, 0x0063, [0x0301, 0x0000, 0x0000]), (0x0109, 0x0063, [0x0302, 0x0000, 0x0000]), (0x010B, 0x0063, [0x0307, 0x0000, 0x0000]),
    (0x010D, 0x0063, [0x030C, 0x0000, 0x0000]), (0x010F, 0x0064, [0x030C, 0x0000, 0x0000]), (0x0113, 0x0065, [0x0304, 0x0000, 0x0000]),
    (0x0115, 0x0065, [0x0306, 0x0000, 0x0000]), (0x0117, 0x0065, [0x0307, 0x0000, 0x0000]), (0x0119, 0x0065, [0x0328, 0x0000, 0x0000]),
    (0x011B, 0x0065, [0x030C, 0x0000, 0x0000]), (0x011D, 0x0067, [0x0302, 0x0000, 0x0000]), (0x011F, 0x0067, [0x0306, 0x0000, 0x0000]),
    (0x0121, 0x0067, [0x0307, 0x0000, 0x0000]), (0x0123, 0x0067, [0x0327, 0x0000, 0x0000]), (0x0125, 0x0068, [0x0302, 0x0000, 0x0000]),
    (0x0129, 0x0069, [0x0303, 0x0000, 0x0000]), (0x012B, 0x0069, [0x0304, 0x0000, 0x0000]), (0x012D, 0x0069, [0x0306, 0x0000, 0x0000]),
    (0x012F, 0x0069, [0x0328, 0x0000, 0x0000]), (0x0135, 0x006A, [0x0302, 0x0000, 0x0000]), (0x0137, 0x006B, [0x0327, 0x0000, 0x0000]),
    (0x013A, 0x006C, [0x0301, 0x0000, 0x0000]), (0x013C, 0x006C, [0x0327, 0x0000, 0x0000]), (0x013E, 0x006C, [0x030C, 0x0000, 0x0000]),
    (0x0144, 0x006E, [0x0301, 0x0000, 0x0000]), (0x0146, 0x006E, [0x0327, 0x0000, 0x0000]), (0x0148, 0x006E, [0x030C, 0x0000, 0x0000]),
    (0x014D, 0x006F, [0x0304, 0x0000, 0x0000]), (0x014F, 0x006F, [0x0306, 0x0000, 0x0000]), (0x0151, 0x006F, [0x030B, 0x0000, 0x0000]),
    (0x0155, 0x0072, [0x0301, 0x0000, 0x0000]), (0x0157, 0x0072, [0x0327, 0x0000, 0x0000]), (0x0159, 0x0072, [0x030C, 0x0000, 0x0000]),
    (0x015B, 0x0073, [0x0301, 0x0000, 0x0000]), (0x015D, 0x0073, [0x0302, 0x0000, 0x0000]), (0x015F, 0x0073, [0x0327, 0x0000, 0x0000]),
    (0x0161, 0x0073, [0x030C, 0x0000, 0x0000]), (0x0163, 0x0074, [0x0327, 0x0000, 0x0000]), (0x0165, 0x0074, [0x030C, 0x0000, 0x0000]),
    (0x0169, 0x0075, [0x0303, 0x0000, 0x0000]), (0x016B, 0x0075, [0x0304, 0x0000, 0x0000]), (0x016D, 0x0075, [0x0306, 0x0000, 0x0000]),
    (0x016F, 0x0075, [0x030A, 0x0000, 0x0000]), (0x0171, 0x0075, [0x030B, 0x0000, 0x0000]), (0x0173, 0x0075, [0x0328, 0x0000, 0x0000]),
    (0x0175, 0x0077, [0x0302, 0x0000, 0x0000]), (0x0177, 0x0079, [0x0302, 0x0000, 0x0000]), (0x017A, 0x007A, [0x0301, 0x0000, 0x0000]),
    (0x017C, 0x007A, [0x0307, 0x0000, 0x0000]), (0x017E, 0x007A, [0x030C, 0x0000, 0x0000]), (0x01A1, 0x006F, [0x031B, 0x0000, 0x0000]),
    (0x01B0, 0x0075, [0x031B, 0x0000, 0x0000]), (0x01CE, 0x0061, [0x030C, 0x0000, 0x0000]), (0x01D0, 0x0069, [0x030C, 0x0000, 0x0000]),
    (0x01D2, 0x006F, [0x030C, 0x0000, 0x0000]), (0x01D4, 0x0075, [0x030C, 0x0000, 0x0000]), (0x01D6, 0x0075, [0x0308, 0x0304, 0x0000]),
    (0x01D8, 0x0075, [0x0308, 0x0301, 0x0000]), (0x01DA, 0x0075, [0x0308, 0x030C, 0x0000]), (0x01DC, 0x0075, [0x0308, 0x0300, 0x0000]),
    (0x01DF, 0x0061, [0x0308, 0x0304, 0x0000]), (0x01E1, 0x0061, [0x0307, 0x0304, 0x0000]), (0x01E3, 0x00E6, [0x0304, 0x0000, 0x0000]),
    (0x01E7, 0x0067, [0x030C, 0x0000, 0x0000]), (0x01E9, 0x006B, [0x030C, 0x0000, 0x0000]), (0x01EB, 0x006F, [0x0328, 0x0000, 0x0000]),
    (0x01ED, 0x006F, [0x0328, 0x0304, 0x0000]), (0x01EF, 0x0292, [0x030C, 0x0000, 0x0000]), (0x01F0, 0x006A, [0x030C, 0x0000, 0x0000]),
    (0x01F5, 0x0067, [0x0301, 0x0000, 0x0000]), (0x01F9, 0x006E, [0x0300, 0x0000, 0x0000]), (0x01FB, 0x0061, [0x030A, 0x0301, 0x0000]),
    (0x01FD, 0x00E6, [0x0301, 0x0000, 0x0000]), (0x01FF, 0x00F8, [0x0301, 0x0000, 0x0000]), (0x0201, 0x0061, [0x030F, 0x0000, 0x0000]),
    (0x0203, 0x0061, [0x0311, 0x0000, 0x0000]), (0x0205, 0x0065, [0x030F, 0x0000, 0x0000]), (0x0207, 0x0065, [0x0311, 0x0000, 0x0000]),
    (0x0209, 0x0069, [0x030F, 0x0000, 0x0000]), (0x020B, 0x0069, [0x0311, 0x0000, 0x0000]), (0x020D, 0x006F, [0x030F, 0x0000, 0x0000]),
    (0x020F, 0x006F, [0x0311, 0x0000, 0x0000]), (0x0211, 0x0072, [0x030F, 0x0000, 0x0000]), (0x0213, 0x0072, [0x0311, 0x0000, 0x0000]),
    (0x0215, 0x0075, [0x030F, 0x0000, 0x0000]), (0x0217, 0x0075, [0x0311, 0x0000, 0x0000]), (0x0219, 0x0073, [0x0326, 0x0000, 0x0000]),
    (0x021B, 0x0074, [0x0326, 0x0000, 0x0000]), (0x021F, 0x0068, [0x030C, 0x0000, 0x0000]), (0x0227, 0x0061, [0x0307, 0x0000, 0x0000]),
    (0x0229, 0x0065, [0x0327, 0x0000, 0x0000]), (0x022B, 0x006F, [0x0308, 0x0304, 0x0000]), (0x022D, 0x006F, [0x0303, 0x0304, 0x0000]),
    (0x022F, 0x006F, [0x0307, 0x0000, 0x0000]), (0x0231, 0x006F, [0x0307, 0x0304, 0x0000]), (0x0233, 0x0079, [0x0304, 0x0000, 0x0000]),
    (0x0385, 0x00A8, [0x0301, 0x0000, 0x0000]), (0x0390, 0x03B9, [0x0308, 0x0301, 0x0000]), (0x03AC, 0x03B1, [0x0301, 0x0000, 0x0000]),
    (0x03AD, 0x03B5, [0x0301, 0x0000, 0x0000]), (0x03AE, 0x03B7, [0x0301, 0x0000, 0x0000]), (0x03AF, 0x03B9, [0x0301, 0x0000, 0x0000]),
    (0x03B0, 0x03C5, [0x0308, 0x0301, 0x0000]), (0x03CA, 0x03B9, [0x0308, 0x0000, 0x0000]), (0x03CB, 0x03C5, [0x0308, 0x0000, 0x0000]),
    (0x03CC, 0x03BF, [0x0301, 0x0000, 0x0000]), (0x03CD, 0x03C5, [0x0301, 0x0000, 0x0000]), (0x03CE, 0x03C9, [0x0301, 0x0000, 0x0000]),
    (0x03D3, 0x03D2, [0x0301, 0x0000, 0x0000]), (0x03D4, 0x03D2, [0x0308, 0x0000, 0x0000]), (0x0439, 0x0438, [0x0306, 0x0000, 0x0000]),
    (0x0450, 0x0435, [0x0300, 0x0000, 0x0000]), (0x0451, 0x0435, [0x0308, 0x0000, 0x0000]), (0x0453, 0x0433, [0x0301, 0x0000, 0x0000]),
    (0x0457, 0x0456, [0x0308, 0x0000, 0x0000]), (0x045C, 0x043A, [0x0301, 0x0000, 0x0000]), (0x045D, 0x0438, [0x0300, 0x0000, 0x0000]),
    (0x045E, 0x0443, [0x0306, 0x0000, 0x0000]), (0x0477, 0x0475, [0x030F, 0x0000, 0x0000]), (0x04C2, 0x0436, [0x0306, 0x0000, 0x0000]),
    (0x04D1, 0x0430, [0x0306, 0x0000, 0x0000]), (0x04D3, 0x0430, [0x0308, 0x0000, 0x0000]), (0x04D7, 0x0435, [0x0306, 0x0000, 0x0000]),
    (0x04DB, 0x04D9, [0x0308, 0x0000, 0x0000]), (0x04DD, 0x0436, [0x0308, 0x0000, 0x0000]), (0x04DF, 0x0437, [0x0308, 0x0000, 0x0000]),
    (0x04E3, 0x0438, [0x0304, 0x0000, 0x0000]), (0x04E5, 0x0438, [0x0308, 0x0000, 0x0000]), (0x04E7, 0x043E, [0x0308, 0x0000, 0x0000]),
    (0x04EB, 0x04E9, [0x0308, 0x0000, 0x0000]), (0x04ED, 0x044D, [0x0308, 0x0000, 0x0000]), (0x04EF, 0x0443, [0x0304, 0x0000, 0x0000]),
    (0x04F1, 0x0443, [0x0308, 0x0000, 0x0000]), (0x04F3, 0x0443, [0x030B, 0x0000, 0x0000]), (0x04F5, 0x0447, [0x0308, 0x0000, 0x0000]),
    (0x04F9, 0x044B, [0x0308, 0x0000, 0x0000]), (0x1E01, 0x0061, [0x0325, 0x0000, 0x0000]), (0x1E03, 0x0062, [0x0307, 0x0000, 0x0000]),
    (0x1E05, 0x0062, [0x0323, 0x0000, 0x0000]), (0x1E07, 0x0062, [0x0331, 0x0000, 0x0000]), (0x1E09, 0x0063, [0x0327, 0x0301, 0x0000]),
    (0x1E0B, 0x0064, [0x0307, 0x0000, 0x0000]), (0x1E0D, 0x0064, [0x0323, 0x0000, 0x0000]), (0x1E0F, 0x0064, [0x0331, 0x0000, 0x0000]),
    (0x1E11, 0x0064, [0x0327, 0x0000, 0x0000]), (0x1E13, 0x0064, [0x032D, 0x0000, 0x0000]), (0x1E15, 0x0065, [0x0304, 0x0300, 0x0000]),
    (0x1E17, 0x0065, [0x0304, 0x0301, 0x0000]), (0x1E19, 0x0065, [0x032D, 0x0000, 0x0000]), (0x1E1B, 0x0065, [0x0330, 0x0000, 0x0000]),
    (0x1E1D, 0x0065, [0x0327, 0x0306, 0x0000]), (0x1E1F, 0x0066, [0x0307, 0x0000, 0x0000]), (0x1E21, 0x0067, [0x0304, 0x0000, 0x0000]),
    (0x1E23, 0x0068, [0x0307, 0x0000, 0x0000]), (0x1E25, 0x0068, [0x0323, 0x0000, 0x0000]), (0x1E27, 0x0068, [0x0308, 0x0000, 0x0000]),
    (0x1E29, 0x0068, [0x0327, 0x0000, 0x0000]), (0x1E2B, 0x0068, [0x032E, 0x0000, 0x0000]), (0x1E2D, 0x0069, [0x0330, 0x0000, 0x0000]),
    (0x1E2F, 0x0069, [0x0308, 0x0301, 0x0000]), (0x1E31, 0x006B, [0x0301, 0x0000, 0x0000]), (0x1E33, 0x006B, [0x0323, 0x0000, 0x0000]),
    (0x1E35, 0x006B, [0x0331, 0x0000, 0x0000]), (0x1E37, 0x006C, [0x0323, 0x0000, 0x0000]), (0x1E39, 0x006C, [0x0323, 0x0304, 0x0000]),
    (0x1E3B, 0x006C, [0x0331, 0x0000, 0x0000]), (0x1E3D, 0x006C, [0x032D, 0x0000, 0x0000]), (0x1E3F, 0x006D, [0x0301, 0x0000, 0x0000]),
    (0x1E41, 0x006D, [0x0307, 0x0000, 0x0000]), (0x1E43, 0x006D, [0x0323, 0x0000, 0x0000]), (0x1E45, 0x006E, [0x0307, 0x0000, 0x0000]),
    (0x1E47, 0x006E, [0x0323, 0x0000, 0x0000]), (0x1E49, 0x006E, [0x0331, 0x0000, 0x0000]), (0x1E4B, 0x006E, [0x032D, 0x0000, 0x0000]),
    (0x1E4D, 0x006F, [0x0303, 0x0301, 0x0000]), (0x1E4F, 0x006F, [0x0303, 0x0308, 0x0000]), (0x1E51, 0x006F, [0x0304, 0x0300, 0x0000]),
    (0x1E53, 0x006F, [0x0304, 0x0301, 0x0000]), (0x1E55, 0x0070, [0x0301, 0x0000, 0x0000]), (0x1E57, 0x0070, [0x0307, 0x0000, 0x0000]),
    (0x1E59, 0x0072, [0x0307, 0x0000, 0x0000]), (0x1E5B, 0x0072, [0x0323, 0x0000, 0x0000]), (0x1E5D, 0x0072, [0x0323, 0x0304, 0x0000]),
    (0x1E5F, 0x0072, [0x0331, 0x0000, 0x0000]), (0x1E61, 0x0073, [0x0307, 0x0000, 0x0000]), (0x1E63, 0x0073, [0x0323, 0x0000, 0x0000]),
    (0x1E65, 0x0073, [0x0301, 0x0307, 0x0000]), (0x1E67, 0x0073, [0x030C, 0x0307, 0x0000]), (0x1E69, 0x0073, [0x0323, 0x0307, 0x0000]),
    (0x1E6B, 0x0074, [0x0307, 0x0000, 0x0000]), (0x1E6D, 0x0074, [0x0323, 0x0000, 0x0000]), (0x1E6F, 0x0074, [0x0331, 0x0000, 0x0000]),
    (0x1E71, 0x0074, [0x032D, 0x0000, 0x0000]), (0x1E73, 0x0075, [0x0324, 0x0000, 0x0000]), (0x1E75, 0x0075, [0x0330, 0x0000, 0x0000]),
    (0x1E77, 0x0075, [0x032D, 0x0000, 0x0000]), (0x1E79, 0x0075, [0x0303, 0x0301, 0x0000]), (0x1E7B, 0x0075, [0x0304, 0x0308, 0x0000]),
    (0x1E7D, 0x0076, [0x0303, 0x0000, 0x0000]), (0x1E7F, 0x0076, [0x0323, 0x0000, 0x0000]), (0x1E81, 0x0077, [0x0300, 0x0000, 0x0000]),
    (0x1E83, 0x0077, [0x0301, 0x0000, 0x0000]), (0x1E85, 0x0077, [0x0308, 0x0000, 0x0000]), (0x1E87, 0x0077, [0x0307, 0x0000, 0x0000]),
    (0x1E89, 0x0077, [0x0323, 0x0000, 0x0000]), (0x1E8B, 0x0078, [0x0307, 0x0000, 0x0000]), (0x1E8D, 0x0078, [0x0308, 0x0000, 0x0000]),
    (0x1E8F, 0x0079, [0x0307, 0x0000, 0x0000]), (0x1E91, 0x007A, [0x0302, 0x0000, 0x0000]), (0x1E93, 0x007A, [0x0323, 0x0000, 0x0000]),
    (0x1E95, 0x007A, [0x0331, 0x0000, 0x0000]), (0x1E96, 0x0068, [0x0331, 0x0000, 0x0000]), (0x1E97, 0x0074, [0x0308, 0x0000, 0x0000]),
    (0x1E98, 0x0077, [0x030A, 0x0000, 0x0000]), (0x1E99, 0x0079, [0x030A, 0x0000, 0x0000]), (0x1E9B, 0x017F, [0x0307, 0x0000, 0x0000]),
    (0x1EA1, 0x0061, [0x0323, 0x0000, 0x0000]), (0x1EA3, 0x0061, [0x0309, 0x0000, 0x0000]), (0x1EA5, 0x0061, [0x0302, 0x0301, 0x0000]),
    (0x1EA7, 0x0061, [0x0302, 0x0300, 0x0000]), (0x1EA9, 0x0061, [0x0302, 0x0309, 0x0000]), (0x1EAB, 0x0061, [0x0302, 0x0303, 0x0000]),
    (0x1EAD, 0x0061, [0x0323, 0x0302, 0x0000]), (0x1EAF, 0x0061, [0x0306, 0x0301, 0x0000]), (0x1EB1, 0x0061, [0x0306, 0x0300, 0x0000]),
    (0x1EB3, 0x0061, [0x0306, 0x0309, 0x0000]), (0x1EB5, 0x0061, [0x0306, 0x0303, 0x0000]), (0x1EB7, 0x0061, [0x0323, 0x0306, 0x0000]),
    (0x1EB9, 0x0065, [0x0323, 0x0000, 0x0000]), (0x1EBB, 0x0065, [0x0309, 0x0000, 0x0000]), (0x1EBD, 0x0065, [0x0303, 0x0000, 0x0000]),
    (0x1EBF, 0x0065, [0x0302, 0x0301, 0x0000]), (0x1EC1, 0x0065, [0x0302, 0x0300, 0x0000]), (0x1EC3, 0x0065, [0x0302, 0x0309, 0x0000]),
    (0x1EC5, 0x0065, [0x0302, 0x0303, 0x0000]), (0x1EC7, 0x0065, [0x0323, 0x0302, 0x0000]), (0x1EC9, 0x0069, [0x0309, 0x0000, 0x0000]),
    (0x1ECB, 0x0069, [0x0323, 0x0000, 0x0000]), (0x1ECD, 0x006F, [0x0323, 0x0000, 0x0000]), (0x1ECF, 0x006F, [0x0309, 0x0000, 0x0000]),
    (0x1ED1, 0x006F, [0x0302, 0x0301, 0x0000]), (0x1ED3, 0x006F, [0x0302, 0x0300, 0x0000]), (0x1ED5, 0x006F, [0x0302, 0x0309, 0x0000]),
    (0x1ED7, 0x006F, [0x0302, 0x0303, 0x0000]), (0x1ED9, 0x006F, [0x0323, 0x0302, 0x0000]), (0x1EDB, 0x006F, [0x031B, 0x0301, 0x0000]),
    (0x1EDD, 0x006F, [0x031B, 0x0300, 0x0000]), (0x1EDF, 0x006F, [0x031B, 0x0309, 0x0000]), (0x1EE1, 0x006F, [0x031B, 0x0303, 0x0000]),
    (0x1EE3, 0x006F, [0x031B, 0x0323, 0x0000]), (0x1EE5, 0x0075, [0x0323, 0x0000, 0x0000]), (0x1EE7, 0x0075, [0x0309, 0x0000, 0x0000]),
    (0x1EE9, 0x0075, [0x031B, 0x0301, 0x0000]), (0x1EEB, 0x0075, [0x031B, 0x0300, 0x0000]), (0x1EED, 0x0075, [0x031B, 0x0309, 0x0000]),
    (0x1EEF, 0x0075, [0x031B, 0x0303, 0x0000]), (0x1EF1, 0x0075, [0x031B, 0x0323, 0x0000]), (0x1EF3, 0x0079, [0x0300, 0x0000, 0x0000]),
    (0x1EF5, 0x0079, [0x0323, 0x0000, 0x0000]), (0x1EF7, 0x0079, [0x0309, 0x0000, 0x0000]), (0x1EF9, 0x0079, [0x0303, 0x0000, 0x0000]),
    (0x1F00, 0x03B1, [0x0313, 0x0000, 0x0000]), (0x1F01, 0x03B1, [0x0314, 0x0000, 0x0000]), (0x1F02, 0x03B1, [0x0313, 0x0300, 0x0000]),
    (0x1F03, 0x03B1, [0x0314, 0x0300, 0x0000]), (0x1F04, 0x03B1, [0x0313, 0x0301, 0x0000]), (0x1F05, 0x03B1, [0x0314, 0x0301, 0x0000]),
    (0x1F06, 0x03B1, [0x0313, 0x0342, 0x0000]), (0x1F07, 0x03B1, [0x0314, 0x0342, 0x0000]), (0x1F10, 0x03B5, [0x0313, 0x0000, 0x0000]),
    (0x1F11, 0x03B5, [0x0314, 0x0000, 0x0000]), (0x1F12, 0x03B5, [0x0313, 0x0300, 0x0000]), (0x1F13, 0x03B5, [0x0314, 0x0300, 0x0000]),
    (0x1F14, 0x03B5, [0x0313, 0x0301, 0x0000]), (0x1F15, 0x03B5, [0x0314, 0x0301, 0x0000]), (0x1F20, 0x03B7, [0x0313, 0x0000, 0x0000]),
    (0x1F21, 0x03B7, [0x0314, 0x0000, 0x0000]), (0x1F22, 0x03B7, [0x0313, 0x0300, 0x0000]), (0x1F23, 0x03B7, [0x0314, 0x0300, 0x0000]),
    (0x1F24, 0x03B7, [0x0313, 0x0301, 0x0000]), (0x1F25, 0x03B7, [0x0314, 0x0301, 0x0000]), (0x1F26, 0x03B7, [0x0313, 0x0342, 0x0000]),
    (0x1F27, 0x03B7, [0x0314, 0x0342, 0x0000]), (0x1F30, 0x03B9, [0x0313, 0x0000, 0x0000]), (0x1F31, 0x03B9, [0x0314, 0x0000, 0x0000]),
    (0x1F32, 0x03B9, [0x0313, 0x0300, 0x0000]), (0x1F33, 0x03B9, [0x0314, 0x0300, 0x0000]), (0x1F34, 0x03B9, [0x0313, 0x0301, 0x0000]),
    (0x1F35, 0x03B9, [0x0314, 0x0301, 0x0000]), (0x1F36, 0x03B9, [0x0313, 0x0342, 0x0000]), (0x1F37, 0x03B9, [0x0314, 0x0342, 0x0000]),
    (0x1F40, 0x03BF, [0x0313, 0x0000, 0x0000]), (0x1F41, 0x03BF, [0x0314, 0x0000, 0x0000]), (0x1F42, 0x03BF, [0x0313, 0x0300, 0x0000]),
    (0x1F43, 0x03BF, [0x0314, 0x0300, 0x0000]), (0x1F44, 0x03BF, [0x0313, 0x0301, 0x0000]), (0x1F45, 0x03BF, [0x0314, 0x0301, 0x0000]),
    (0x1F50, 0x03C5, [0x0313, 0x0000, 0x0000]), (0x1F51, 0x03C5, [0x0314, 0x0000, 0x0000]), (0x1F52, 0x03C5, [0x0313, 0x0300, 0x0000]),
    (0x1F53, 0x03C5, [0x0314, 0x0300, 0x0000]), (0x1F54, 0x03C5, [0x0313, 0x0301, 0x0000]), (0x1F55, 0x03C5, [0x0314, 0x0301, 0x0000]),
    (0x1F56, 0x03C5, [0x0313, 0x0342, 0x0000]), (0x1F57, 0x03C5, [0x0314, 0x0342, 0x0000]), (0x1F60, 0x03C9, [0x0313, 0x0000, 0x0000]),
    (0x1F61, 0x03C9, [0x0314, 0x0000, 0x0000]), (0x1F62, 0x03C9, [0x0313, 0x0300, 0x0000]), (0x1F63, 0x03C9, [0x0314, 0x0300, 0x0000]),
    (0x1F64, 0x03C9, [0x0313, 0x0301, 0x0000]), (0x1F65, 0x03C9, [0x0314, 0x0301, 0x0000]), (0x1F66, 0x03C9, [0x0313, 0x0342, 0x0000]),
    (0x1F67, 0x03C9, [0x0314, 0x0342, 0x0000]), (0x1F70, 0x03B1, [0x0300, 0x0000, 0x0000]), (0x1F71, 0x03B1, [0x0301, 0x0000, 0x0000]),
    (0x1F72, 0x03B5, [0x0300, 0x0000, 0x0000]), (0x1F73, 0x03B5, [0x0301, 0x0000, 0x0000]), (0x1F74, 0x03B7, [0x0300, 0x0000, 0x0000]),
    (0x1F75, 0x03B7, [0x0301, 0x0000, 0x0000]), (0x1F76, 0x03B9, [0x0300, 0x0000, 0x0000]), (0x1F77, 0x03B9, [0x0301, 0x0000, 0x0000]),
    (0x1F78, 0x03BF, [0x0300, 0x0000, 0x0000]), (0x1F79, 0x03BF, [0x0301, 0x0000, 0x0000]), (0x1F7A, 0x03C5, [0x0300, 0x0000, 0x0000]),
    (0x1F7B, 0x03C5, [0x0301, 0x0000, 0x0000]), (0x1F7C, 0x03C9, [0x0300, 0x0000, 0x0000]), (0x1F7D, 0x03C9, [0x0301, 0x0000, 0x0000]),
    (0x1F80, 0x03B1, [0x0313, 0x0345, 0x0000]), (0x1F81, 0x03B1, [0x0314, 0x0345, 0x0000]), (0x1F82, 0x03B1, [0x0313, 0x0300, 0x0345]),
    (0x1F83, 0x03B1, [0x0314, 0x0300, 0x0345]), (0x1F84, 0x03B1, [0x0313, 0x0301, 0x0345]), (0x1F85, 0x03B1, [0x0314, 0x0301, 0x0345]),
    (0x1F86, 0x03B1, [0x0313, 0x0342, 0x0345]), (0x1F87, 0x03B1, [0x0314, 0x0342, 0x0345]), (0x1F90, 0x03B7, [0x0313, 0x0345, 0x0000]),
    (0x1F91, 0x03B7, [0x0314, 0x0345, 0x0000]), (0x1F92, 0x03B7, [0x0313, 0x0300, 0x0345]), (0x1F93, 0x03B7, [0x0314, 0x0300, 0x0345]),
    (0x1F94, 0x03B7, [0x0313, 0x0301, 0x0345]), (0x1F95, 0x03B7, [0x0314, 0x0301, 0x0345]), (0x1F96, 0x03B7, [0x0313, 0x0342, 0x0345]),
    (0x1F97, 0x03B7, [0x0314, 0x0342, 0x0345]), (0x1FA0, 0x03C9, [0x0313, 0x0345, 0x0000]), (0x1FA1, 0x03C9, [0x0314, 0x0345, 0x0000]),
    (0x1FA2, 0x03C9, [0x0313, 0x0300, 0x0345]), (0x1FA3, 0x03C9, [0x0314, 0x0300, 0x0345]), (0x1FA4, 0x03C9, [0x0313, 0x0301, 0x0345]),
    (0x1FA5, 0x03C9, [0x0314, 0x0301, 0x0345]), (0x1FA6, 0x03C9, [0x0313, 0x0342, 0x0345]), (0x1FA7, 0x03C9, [0x0314, 0x0342, 0x0345]),
    (0x1FB0, 0x03B1, [0x0306, 0x0000, 0x0000]), (0x1FB1, 0x03B1, [0x0304, 0x0000, 0x0000]), (0x1FB2, 0x03B1, [0x0300, 0x0345, 0x0000]),
    (0x1FB3, 0x03B1, [0x0345, 0x0000, 0x0000]), (0x1FB4, 0x03B1, [0x0301, 0x0345, 0x0000]), (0x1FB6, 0x03B1, [0x0342, 0x0000, 0x0000]),
    (0x1FB7, 0x03B1, [0x0342, 0x0345, 0x0000]), (0x1FC1, 0x00A8, [0x0342, 0x0000, 0x0000]), (0x1FC2, 0x03B7, [0x0300, 0x0345, 0x0000]),
    (0x1FC3, 0x03B7, [0x0345, 0x0000, 0x0000]), (0x1FC4, 0x03B7, [0x0301, 0x0345, 0x0000]), (0x1FC6, 0x03B7, [0x0342, 0x0000, 0x0000]),
    (0x1FC7, 0x03B7, [0x0342, 0x0345, 0x0000]), (0x1FCD, 0x1FBF, [0x0300, 0x0000, 0x0000]), (0x1FCE, 0x1FBF, [0x0301, 0x0000, 0x0000]),
    (0x1FCF, 0x1FBF, [0x0342, 0x0000, 0x0000]), (0x1FD0, 0x03B9, [0x0306, 0x0000, 0x0000]), (0x1FD1, 0x03B9, [0x0304, 0x0000, 0x0000]),
    (0x1FD2, 0x03B9, [0x0308, 0x0300, 0x0000]), (0x1FD3, 0x03B9, [0x0308, 0x0301, 0x0000]), (0x1FD6, 0x03B9, [0x0342, 0x0000, 0x0000]),
    (0x1FD7, 0x03B9, [0x0308, 0x0342, 0x0000]), (0x1FDD, 0x1FFE, [0x0300, 0x0000, 0x0000]), (0x1FDE, 0x1FFE, [0x0301, 0x0000, 0x0000]),
    (0x1FDF, 0x1FFE, [0x0342, 0x0000, 0x0000]), (0x1FE0, 0x03C5, [0x0306, 0x0000, 0x0000]), (0x1FE1, 0x03C5, [0x0304, 0x0000, 0x0000]),
    (0x1FE2, 0x03C5, [0x0308, 0x0300, 0x0000]), (0x1FE3, 0x03C5, [0x0308, 0x0301, 0x0000]), (0x1FE4, 0x03C1, [0x0313, 0x0000, 0x0000]),
    (0x1FE5, 0x03C1, [0x0314, 0x0000, 0x0000]), (0x1FE6, 0x03C5, [0x0342, 0x0000, 0x0000]), (0x1FE7, 0x03C5, [0x0308, 0x0342, 0x0000]),
    (0x1FED, 0x00A8, [0x0300, 0x0000, 0x0000]), (0x1FEE, 0x00A8, [0x0301, 0x0000, 0x0000]), (0x1FF2, 0x03C9, [0x0300, 0x0345, 0x0000]),
    (0x1FF3, 0x03C9, [0x0345, 0x0000, 0x0000]), (0x1FF4, 0x03C9, [0x0301, 0x0345, 0x0000]), (0x1FF6, 0x03C9, [0x0342, 0x0000, 0x0000]),
    (0x1FF7, 0x03C9, [0x0342, 0x0345, 0x0000]), (0x304C, 0x304B, [0x3099, 0x0000, 0x0000]), (0x304E, 0x304D, [0x3099, 0x0000, 0x0000]),
    (0x3050, 0x304F, [0x3099, 0x0000, 0x0000]), (0x3052, 0x3051, [0x3099, 0x0000, 0x0000]), (0x3054, 0x3053, [0x3099, 0x0000, 0x0000]),
    (0x3056, 0x3055, [0x3099, 0x0000, 0x0000]), (0x3058, 0x3057, [0x3099, 0x0000, 0x0000]), (0x305A, 0x3059, [0x3099, 0x0000, 0x0000]),
    (0x305C, 0x305B, [0x3099, 0x0000, 0x0000]), (0x305E, 0x305D, [0x3099, 0x0000, 0x0000]), (0x3060, 0x305F, [0x3099, 0x0000, 0x0000]),
    (0x3062, 0x3061, [0x3099, 0x0000, 0x0000]), (0x3065, 0x3064, [0x3099, 0x0000, 0x0000]), (0x3067, 0x3066, [0x3099, 0x0000, 0x0000]),
    (0x3069, 0x3068, [0x3099, 0x0000, 0x0000]), (0x3070, 0x306F, [0x3099, 0x0000, 0x0000]), (0x3071, 0x306F, [0x309A, 0x0000, 0x0000]),
    (0x3073, 0x3072, [0x3099, 0x0000, 0x0000]), (0x3074, 0x3072, [0x309A, 0x0000, 0x0000]), (0x3076, 0x3075, [0x3099, 0x0000, 0x0000]),
    (0x3077, 0x3075, [0x309A, 0x0000, 0x0000]), (0x3079, 0x3078, [0x3099, 0x0000, 0x0000]), (0x307A, 0x3078, [0x309A, 0x0000, 0x0000]),
    (0x307C, 0x307B, [0x3099, 0x0000, 0x0000]), (0x307D, 0x307B, [0x309A, 0x0000, 0x0000]), (0x3094, 0x3046, [0x3099, 0x0000, 0x0000]),
    (0x309E, 0x309D, [0x3099, 0x0000, 0x0000]), (0x30AC, 0x30AB, [0x3099, 0x0000, 0x0000]), (0x30AE, 0x30AD, [0x3099, 0x0000, 0x0000]),
    (0x30B0, 0x30AF, [0x3099, 0x0000, 0x0000]), (0x30B2, 0x30B1, [0x3099, 0x0000, 0x0000]), (0x30B4, 0x30B3, [0x3099, 0x0000, 0x0000]),
    (0x30B6, 0x30B5, [0x3099, 0x0000, 0x0000]), (0x30B8, 0x30B7, [0x3099, 0x0000, 0x0000]), (0x30BA, 0x30B9, [0x3099, 0x0000, 0x0000]),
    (0x30BC, 0x30BB, [0x3099, 0x0000, 0x0000]), (0x30BE, 0x30BD, [0x3099, 0x0000, 0x0000]), (0x30C0, 0x30BF, [0x3099, 0x0000, 0x0000]),
    (0x30C2, 0x30C1, [0x3099, 0x0000, 0x0000]), (0x30C5, 0x30C4, [0x3099, 0x0000, 0x0000]), (0x30C7, 0x30C6, [0x3099, 0x0000, 0x0000]),
    (0x30C9, 0x30C8, [0x3099, 0x0000, 0x0000]), (0x30D0, 0x30CF, [0x3099, 0x0000, 0x0000]), (0x30D1, 0x30CF, [0x309A, 0x0000, 0x0000]),
    (0x30D3, 0x30D2, [0x3099, 0x0000, 0x0000]), (0x30D4, 0x30D2, [0x309A, 0x0000, 0x0000]), (0x30D6, 0x30D5, [0x3099, 0x0000, 0x0000]),
    (0x30D7, 0x30D5, [0x309A, 0x0000, 0x0000]), (0x30D9, 0x30D8, [0x3099, 0x0000, 0x0000]), (0x30DA, 0x30D8, [0x309A, 0x0000, 0x0000]),
    (0x30DC, 0x30DB, [0x3099, 0x0000, 0x0000]), (0x30DD, 0x30DB, [0x309A, 0x0000, 0x0000]), (0x30F4, 0x30A6, [0x3099, 0x0000, 0x0000]),
    (0x30F7, 0x30EF, [0x3099, 0x0000, 0x0000]), (0x30F8, 0x30F0, [0x3099, 0x0000, 0x0000]), (0x30F9, 0x30F1, [0x3099, 0x0000, 0x0000]),
    (0x30FA, 0x30F2, [0x3099, 0x0000, 0x0000]), (0x30FE, 0x30FD, [0x3099, 0x0000, 0x0000]),
];

/// The small katakana and their full size letters.
const SMALL_KANA: &[(u16, u16)] = &[
    (0x30A1, 0x30A2), (0x30A3, 0x30A4), (0x30A5, 0x30A6), (0x30A7, 0x30A8), (0x30A9, 0x30AA), (0x30C3, 0x30C4),
    (0x30E3, 0x30E4), (0x30E5, 0x30E6), (0x30E7, 0x30E8), (0x30EE, 0x30EF), (0x30F5, 0x30AB), (0x30F6, 0x30B1),
    (0x31F0, 0x30AF), (0x31F1, 0x30B7), (0x31F2, 0x30B9), (0x31F3, 0x30C8), (0x31F4, 0x30CC), (0x31F5, 0x30CF),
    (0x31F6, 0x30D2), (0x31F7, 0x30D5), (0x31F8, 0x30D8), (0x31F9, 0x30DB), (0x31FA, 0x30E0), (0x31FB, 0x30E9),
    (0x31FC, 0x30EA), (0x31FD, 0x30EB), (0x31FE, 0x30EC), (0x31FF, 0x30ED),
];

/// The half-width katakana U+FF65..U+FF9F as full-width ones (NFKC); the
/// last two are the voiced sound marks.
const HALF_KANA: [u16; 59] = [
    0x30FB, 0x30F2, 0x30A1, 0x30A3, 0x30A5, 0x30A7, 0x30A9, 0x30E3, 0x30E5, 0x30E7, 0x30C3, 0x30FC, 0x30A2, 0x30A4,
    0x30A6, 0x30A8, 0x30AA, 0x30AB, 0x30AD, 0x30AF, 0x30B1, 0x30B3, 0x30B5, 0x30B7, 0x30B9, 0x30BB, 0x30BD, 0x30BF,
    0x30C1, 0x30C4, 0x30C6, 0x30C8, 0x30CA, 0x30CB, 0x30CC, 0x30CD, 0x30CE, 0x30CF, 0x30D2, 0x30D5, 0x30D8, 0x30DB,
    0x30DE, 0x30DF, 0x30E0, 0x30E1, 0x30E2, 0x30E4, 0x30E6, 0x30E8, 0x30E9, 0x30EA, 0x30EB, 0x30EC, 0x30ED, 0x30EF,
    0x30F3, 0x3099, 0x309A,
];

/// The zero of each run of decimal digits Windows sorts as digits (Wine's
/// get_digit_zero_char).
const DIGIT_ZEROS: &[u32] = &[
    0x0030, 0x0660, 0x06f0, 0x0966, 0x09e6, 0x0a66, 0x0ae6, 0x0b66, 0x0be6, 0x0c66, 0x0ce6, 0x0d66, 0x0e50, 0x0ed0,
    0x0f20, 0x1040, 0x1090, 0x17e0, 0x1810, 0x1946, 0x1bb0, 0x1c40, 0x1c50, 0xa620, 0xa8d0, 0xa900, 0xaa50, 0xff10,
];

/// Characters no level counts: NUL, the soft hyphen, the zero-width and
/// direction marks, the invisible operators, the byte order mark, the
/// replacement character and unassigned specials.
fn unsortable(code: u32) -> bool {
    matches!(code, 0 | 0xAD | 0x034F | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2064 | 0xFEFF | 0xFFF0..=0xFFF8 | 0xFFFD)
}

/// A combining mark's accent weight.
fn mark_weight(code: u32) -> u8 {
    match code {
        0x0300..=0x036F => (code - 0x0300 + 3) as u8,
        0x3099 | 0xFF9E => 3,
        0x309A | 0xFF9F => 4,
        _ => 3 + (code & 0x3F) as u8,
    }
}

fn is_mark(code: u32) -> bool {
    super::combining(code) || matches!(code, 0x3099 | 0x309A)
}

/// What word sort leaves out of the first level, and string sort sorts
/// before every symbol: its weight, accent and case. The control
/// characters, apostrophes, hyphens and dashes.
fn punctuation(code: u32) -> Option<(u8, u8, u8)> {
    Some(match code {
        0x01..=0x08 | 0x0E..=0x1F | 0x7F..=0x9F => (code as u8 + 2, 2, 2),
        0x27 => (0xB0, 2, 2),
        0xFF07 => (0xB0, 2, 2 | CASE_FULLWIDTH),
        0x2019 => (0xB0, 3, 2),
        0x07F4 => (0xB0, 4, 2),
        0x07F5 => (0xB0, 5, 2),
        0x2D => (0xB1, 2, 2),
        0x2010 => (0xB1, 3, 2),
        0x058A => (0xB1, 4, 2),
        0x2011 => (0xB1, 5, 2),
        0xFF0D => (0xB1, 2, 2 | CASE_FULLWIDTH),
        0xFE63 => (0xB1, 2, 4),
        0x207B | 0x208B => (0xB1, 2, 2 | CASE_SUBSCRIPT),
        0x2013 => (0xB2, 2, 2),
        0xFE32 => (0xB2, 2, 4),
        0x2014 => (0xB3, 2, 2),
        0xFE58 => (0xB3, 2, 4),
        0xFE31 => (0xB3, 2, 5),
        0x2012 => (0xB4, 2, 2),
        0x2015 => (0xB5, 2, 2),
        0x2027 => (0xB6, 2, 2),
        0x301C => (0xB7, 2, 2),
        0x3030 => (0xB8, 2, 2),
        _ => return None,
    })
}

/// A digit's value and the accent that tells its run from the ASCII one;
/// whether it is a superscript or subscript; whether it is a decimal digit
/// (one SORT_DIGITSASNUMBERS reads).
fn digit(code: u32) -> Option<(u8, u8, bool, bool)> {
    match code {
        0xB2 => return Some((2, 2, true, false)),
        0xB3 => return Some((3, 2, true, false)),
        0xB9 => return Some((1, 2, true, false)),
        0x2070 => return Some((0, 2, true, false)),
        0x2074..=0x2079 => return Some(((code - 0x2070) as u8, 2, true, false)),
        0x2080..=0x2089 => return Some(((code - 0x2080) as u8, 3, true, false)),
        _ => {}
    }
    let at = DIGIT_ZEROS.partition_point(|&zero| zero <= code).checked_sub(1)?;
    let zero = DIGIT_ZEROS[at];
    (code <= zero + 9).then(|| ((code - zero) as u8, 2 + at as u8, false, true))
}

/// The script and weight of a letter (lower case, without its accents).
fn letter_weight(code: u32) -> (u8, u32) {
    match code {
        0x61..=0x7A => (LATIN, code - 0x61 + 2),
        0xAA | 0xBA | 0xC0..=0x2AF | 0x1D00..=0x1DBF | 0x1E00..=0x1EFF | 0x2C60..=0x2C7F | 0xA720..=0xA7FF | 0xAB30..=0xAB6F => (LATIN, 100 + code),
        0x370..=0x3FF | 0x1F00..=0x1FFF => (GREEK, code),
        0x400..=0x52F | 0x2DE0..=0x2DFF | 0xA640..=0xA69F => (CYRILLIC, code),
        0x2C80..=0x2CFF => (17, code),
        0x530..=0x58F => (18, code),
        0x10A0..=0x10FF | 0x2D00..=0x2D2F => (19, code),
        0x3041..=0x30FF | 0x31F0..=0x31FF => (KANA, code - 0x3000),
        0x3100..=0x312F | 0x31A0..=0x31BF => (35, code),
        0x590..=0x5FF | 0xFB1D..=0xFB4F => (40, code & 0x0FFF),
        0x600..=0x6FF | 0x750..=0x77F | 0x8A0..=0x8FF => (41, code),
        0xFB50..=0xFDFF | 0xFE70..=0xFEFF => (41, code - 0xF000 + 0x1000),
        0x2E80..=0x2FDF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF => (192 + (code >> 12) as u8, code & 0xFFF),
        0xE000..=0xF8FF => (169 + ((code - 0xE000) >> 12) as u8, code & 0xFFF),
        0..=0xFFFF => (48 + (code >> 11) as u8, code & 0x7FF),
        _ => (240 + ((code >> 16) * 2 + ((code >> 15) & 1)).min(9) as u8, code & 0x7FFF),
    }
}

/// A weight as two bytes, neither 0 nor 1 (they end a level).
fn weight_bytes(weight: u32) -> [u8; 2] {
    let weight = weight.min(254 * 254 - 1);
    [(weight / 254 + 2) as u8, (weight % 254 + 2) as u8]
}

/// A key's levels, built a character at a time.
struct Builder {
    flags: u32,
    primary: Vec<u8>,
    /// Elements of the first level so far (where a left-out hyphen was).
    elements: usize,
    accents: Vec<u8>,
    case: Vec<u8>,
    small: Vec<u8>,
    kana_type: Vec<u8>,
    width: Vec<u8>,
    kana: bool,
    special: Vec<u8>,
    /// The locale's changes to the order, none for the invariant one.
    tailoring: Option<&'static Tailoring>,
}

/// A letter a to z's weight in a tailored locale: eight apart.
fn spread(base: char) -> u32 {
    (base as u32 - 0x61 + 2) * 8
}

/// The lower case letter Unicode composes of `base` and the one mark.
fn compose(base: u32, mark: u32) -> Option<u32> {
    DECOMPOSED.iter().find(|e| e.1 as u32 == base && e.2 == [mark as u16, 0, 0]).map(|e| e.0 as u32)
}

impl Builder {
    fn has(&self, flag: u32) -> bool {
        self.flags & flag != 0
    }

    fn case_byte(&self, bits: u8) -> u8 {
        if self.has(LINGUISTIC_IGNORECASE) {
            return 2;
        }
        let mut bits = bits;
        if self.has(NORM_IGNORECASE) {
            bits &= !(CASE_UPPER | CASE_SUBSCRIPT | CASE_ALL_UPPER);
        }
        if self.has(NORM_IGNOREWIDTH) {
            bits &= !CASE_FULLWIDTH;
        }
        bits | 2
    }

    fn element(&mut self, script: u8, weight: u32, accent: u8, case: u8) {
        self.primary.push(script);
        self.primary.extend(weight_bytes(weight));
        self.elements += 1;
        if !self.has(NORM_IGNORENONSPACE) {
            self.accents.push(accent);
        }
        let case = self.case_byte(case);
        self.case.push(case);
    }

    /// A combining mark: its weight added to the accent before it.
    fn mark(&mut self, code: u32) {
        if self.has(NORM_IGNORENONSPACE | LINGUISTIC_IGNOREDIACRITIC) {
            return;
        }
        let weight = self.mark_weight(code);
        match self.accents.last_mut() {
            Some(last) => *last = last.saturating_add(weight),
            None => self.accents.push(2u8.saturating_add(weight)),
        }
    }

    /// A mark's accent weight: the invariant's, twice it (or the
    /// locale's own) in a tailored locale.
    fn mark_weight(&self, code: u32) -> u8 {
        match self.tailoring {
            None => mark_weight(code),
            Some(t) => t.marks.iter().find(|m| m.0 == code).map_or(mark_weight(code).saturating_mul(2), |m| m.1),
        }
    }

    /// A letter's accent: 2 and the weights of its marks.
    fn accent(&self, marks: &[u16]) -> u8 {
        if self.has(LINGUISTIC_IGNOREDIACRITIC) {
            return 2;
        }
        marks.iter().filter(|&&m| m != 0).fold(2u8, |accent, &m| accent.saturating_add(self.mark_weight(m as u32)))
    }

    /// A letter's script and first-level weight: on the tailored scale
    /// in a tailored locale (a moved letter where the locale has it).
    fn weigh(&self, code: u32) -> (u8, u32) {
        match self.tailoring {
            Some(t) if (0x61..=0x7A).contains(&code) => {
                let c = code as u8 as char;
                match t.letter(c) {
                    Some(Place::After(base, rank)) => (LATIN, spread(base) + rank as u32),
                    _ => (LATIN, spread(c)),
                }
            }
            _ => letter_weight(code),
        }
    }

    /// The first-level weight of a letter (lower case) a tailored locale
    /// sorts `letter` as.
    fn primary_of(&self, t: &Tailoring, letter: char) -> u32 {
        match t.letter(letter) {
            Some(Place::After(base, rank)) => spread(base) + rank as u32,
            Some(Place::As(other, _)) if other != letter => self.primary_of(t, other),
            _ => self.weigh(letter as u32).1,
        }
    }

    /// A tailored letter or contraction with the case bits `case`.
    fn place(&mut self, t: &Tailoring, place: Place, case: u8) {
        match place {
            Place::After(base, rank) => self.element(LATIN, spread(base) + rank as u32, 2, case),
            Place::As(letter, accent) => {
                let weight = self.primary_of(t, letter);
                let accent = if self.has(LINGUISTIC_IGNOREDIACRITIC) { 2 } else { accent };
                self.element(LATIN, weight, accent, case)
            }
            Place::Expand(letters) => {
                let mut rest = letters;
                while let Some(first) = rest.chars().next() {
                    if let Some(&(seq, place)) = t.contractions.iter().find(|c| rest.starts_with(c.0)) {
                        self.place(t, place, case);
                        rest = &rest[seq.len()..];
                        continue;
                    }
                    match t.letter(first) {
                        Some(place) if !matches!(place, Place::Expand(_)) => self.place(t, place, case),
                        _ => {
                            let (script, weight) = self.weigh(first as u32);
                            self.element(script, weight, 2, case);
                        }
                    }
                    rest = &rest[first.len_utf8()..];
                }
            }
        }
    }

    /// A letter at `codes[at]` in a tailored locale: a contraction that
    /// starts there, or a letter of the locale's own (with the mark after
    /// it composed). Where the next character is; None for a letter the
    /// locale leaves as the invariant has it.
    fn tailored(&mut self, t: &Tailoring, codes: &[u32], at: usize) -> Option<usize> {
        let turkish = t.turkish && self.has(NORM_LINGUISTIC_CASING);
        // A letter's lower case (one letter) and whether it was upper.
        let lower = |code: u32| -> Option<(char, bool)> {
            let c = char::from_u32(width(code).0)?;
            if !c.is_alphabetic() {
                return None;
            }
            match c {
                'I' if turkish => return Some(('ı', true)),
                'İ' if turkish => return Some(('i', true)),
                _ => {}
            }
            let upper = c.is_uppercase() || (!c.is_lowercase() && c.to_lowercase().next() != Some(c));
            let mut low = c.to_lowercase();
            let first = low.next()?;
            low.next().is_none().then_some((first, upper))
        };
        let (first, upper) = lower(codes[at])?;
        let wide = width(codes[at]).1;
        let wide_bit = if wide { CASE_FULLWIDTH } else { 0 };
        for &(seq, place) in t.contractions {
            let mut all_upper = upper;
            let mut n = 0;
            let matched = seq.chars().all(|want| {
                let Some((got, up)) = codes.get(at + n).and_then(|&c| lower(c)) else { return false };
                // "cH" is two letters.
                if got != want || (n > 0 && up && !upper) {
                    return false;
                }
                all_upper &= up;
                n += 1;
                true
            });
            if matched {
                let case = if all_upper && n > 1 { CASE_UPPER | CASE_ALL_UPPER } else if upper { CASE_UPPER } else { 0 };
                self.place(t, place, case | wide_bit);
                return Some(at + n);
            }
        }
        let case = if upper { CASE_UPPER } else { 0 } | wide_bit;
        let mut letter = first;
        let mut next = at + 1;
        if let Some(&mark) = codes.get(next) {
            if is_mark(mark) {
                if let Some(composed) = compose(first as u32, mark).and_then(char::from_u32) {
                    // The phone book's "a\u{308}" is an a with an accent.
                    if t.letter(composed).is_some_and(|p| !matches!(p, Place::Expand(_))) {
                        letter = composed;
                        next += 1;
                    }
                }
            }
        }
        if turkish && letter == 'ı' {
            self.element(LATIN, spread('h') + 1, 2, case);
            return Some(next);
        }
        if turkish && letter == 'i' && upper {
            self.place(t, Place::As('i', 2), case);
            return Some(next);
        }
        let place = t.letter(letter)?;
        self.place(t, place, case);
        Some(next)
    }

    fn punctuation(&mut self, (weight, accent, case): (u8, u8, u8)) {
        if self.has(NORM_IGNORESYMBOLS) {
            return;
        }
        if self.has(SORT_STRINGSORT) {
            return self.element(PUNCTUATION, weight as u32, accent, case);
        }
        let at = 0xFFFF - self.elements.min(0xFEFF) as u16;
        let case = self.case_byte(case);
        let accent = if self.has(LINGUISTIC_IGNOREDIACRITIC) { 2 } else { accent };
        self.special.extend(at.to_be_bytes());
        self.special.push(weight);
        self.special.push(case | (accent << 3));
    }

    fn symbol(&mut self, code: u32, wide: bool, accent: u8) {
        if self.has(NORM_IGNORESYMBOLS) {
            return;
        }
        let case = if wide { CASE_FULLWIDTH } else { 0 };
        match ASCII_SYMBOLS.iter().position(|&s| s as u32 == code) {
            Some(rank) => self.element(SYMBOL, rank as u32, accent, case),
            None if code < 0x8000 => self.element(SYMBOL_OTHER, code, accent, case),
            None => self.element(SYMBOL_OTHER + 1, code - 0x8000, accent, case),
        }
    }

    /// A kana letter (katakana, hiragana as katakana): its syllable at the
    /// first level, the voiced sound marks as accents, and the kana levels.
    fn kana(&mut self, code: u32, half: bool) {
        let (mut code, hiragana) = match code {
            0x3041..=0x3096 | 0x309D..=0x309E => (code + 0x60, true),
            _ => (code, false),
        };
        let mut marks = [0u16; 3];
        if let Ok(at) = DECOMPOSED.binary_search_by_key(&(code as u16), |e| e.0) {
            code = DECOMPOSED[at].1 as u32;
            marks = DECOMPOSED[at].2;
        }
        let small = match SMALL_KANA.binary_search_by_key(&(code as u16), |e| e.0) {
            Ok(at) => {
                code = SMALL_KANA[at].1 as u32;
                true
            }
            Err(_) => false,
        };
        let accent = self.accent(&marks);
        self.element(KANA, code - 0x3000, accent, 0);
        self.kana = true;
        if !self.has(NORM_IGNORENONSPACE) {
            self.small.push(if small { 2 } else { 3 });
        }
        if !self.has(NORM_IGNOREKANATYPE) {
            self.kana_type.push(if hiragana { 3 } else { 2 });
        }
        if !self.has(NORM_IGNOREWIDTH) {
            self.width.push(if half { 2 } else { 3 });
        }
    }

    /// A letter, lower case: its base letter and accents.
    fn letter(&mut self, code: u32, upper: bool, wide: bool) {
        let case = if upper { CASE_UPPER } else { 0 } | if wide { CASE_FULLWIDTH } else { 0 };
        let (mut base, mut marks) = (code, [0u16; 3]);
        if code < 0x10000 {
            if let Ok(at) = DECOMPOSED.binary_search_by_key(&(code as u16), |e| e.0) {
                base = DECOMPOSED[at].1 as u32;
                marks = DECOMPOSED[at].2;
            }
        }
        let mut accent = self.accent(&marks);
        // Letters Unicode leaves whole: two letters ("æ" is "ae", as "Æ"
        // is "AE" on Windows), or a letter with a mark of its own.
        let expansion: Option<&str> = match base {
            0xDF => Some("ss"),
            0xE6 => Some("ae"),
            0x153 => Some("oe"),
            0x133 => Some("ij"),
            0xFE => Some("th"),
            _ => None,
        };
        if let Some(letters) = expansion {
            for l in letters.chars() {
                let (script, weight) = self.weigh(l as u32);
                self.element(script, weight, accent, case);
            }
            return;
        }
        let stroke = match base {
            0x131 => Some(('i', 1)),
            0x142 | 0x140 | 0x19A => Some(('l', 0x50)),
            0xF8 => Some(('o', 0x50)),
            0x111 => Some(('d', 0x50)),
            0xF0 => Some(('d', 0x51)),
            0x127 => Some(('h', 0x50)),
            0x167 => Some(('t', 0x50)),
            0x268 => Some(('i', 0x50)),
            0x180 => Some(('b', 0x50)),
            0x1B6 => Some(('z', 0x50)),
            0x3C2 => Some(('σ', 1)),
            _ => None,
        };
        if let Some((plain, weight)) = stroke {
            base = plain as u32;
            if !self.has(LINGUISTIC_IGNOREDIACRITIC) {
                let weight: u8 = if self.tailoring.is_some() { (weight as u8).saturating_mul(2) } else { weight };
                accent = accent.saturating_add(weight);
            }
        }
        let (script, weight) = self.weigh(base);
        self.element(script, weight, accent, case);
    }

    fn digits(&mut self, value: u8, accent: u8, superscript: bool, wide: bool) {
        let case = if superscript { CASE_SUBSCRIPT } else { 0 } | if wide { CASE_FULLWIDTH } else { 0 };
        self.element(DIGIT, value as u32, accent, case);
    }

    /// A run of decimal digits (at most 19, as Windows) as one number:
    /// its count of digits without the leading zeros, the digits two to a
    /// byte, and fewer leading zeros last (Wine's append_digit_weights).
    fn number(&mut self, values: &[u8], accent: u8, wide: bool) {
        let zeros = values.iter().take_while(|&&v| v == 0).count();
        let len = values.len();
        self.primary.extend([DIGIT, 2, (2 + len - zeros) as u8]);
        let mut pending = 2u8;
        for (i, &v) in values.iter().enumerate().skip(zeros) {
            if (len - i) % 2 == 1 {
                self.primary.push((pending << 4) + v + 2);
            } else {
                pending = v + 2;
            }
        }
        self.primary.push(0xFE - zeros as u8);
        self.elements += 1;
        if !self.has(NORM_IGNORENONSPACE) {
            self.accents.push(accent);
        }
        let case = self.case_byte(if wide { CASE_FULLWIDTH } else { 0 });
        self.case.push(case);
    }

    fn finish(mut self) -> Key {
        if self.tailoring.is_some_and(|t| t.french) {
            self.accents.reverse();
        }
        while self.accents.last() == Some(&2) {
            self.accents.pop();
        }
        while self.case.last() == Some(&2) {
            self.case.pop();
        }
        let primary = self.primary.len();
        let mut bytes = self.primary;
        for level in [self.accents, self.case] {
            bytes.push(1);
            bytes.extend(level);
        }
        bytes.push(1);
        if self.kana {
            for level in [self.small, self.kana_type, self.width] {
                bytes.extend(level);
                bytes.push(1);
            }
        }
        bytes.push(1);
        bytes.extend(self.special);
        bytes.push(0);
        Key { bytes, primary }
    }
}

/// A text's sort key: its bytes compare as the texts do.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key {
    bytes: Vec<u8>,
    /// How many of the bytes are the first level.
    primary: usize,
}

impl Key {
    /// The bytes LCMapStringEx(LCMAP_SORTKEY) gives, the last one 0.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    fn primary(&self) -> &[u8] {
        &self.bytes[..self.primary]
    }
}

/// What a character is before it is weighed: full-width ASCII and the
/// ideographic space as the ASCII ones (and wide), half-width katakana as
/// the full-width ones (and half).
fn width(code: u32) -> (u32, bool, bool) {
    match code {
        0xFF01..=0xFF5E => (code - 0xFEE0, true, false),
        0x3000 => (0x20, true, false),
        0xFFE0 => (0xA2, true, false),
        0xFFE1 => (0xA3, true, false),
        0xFFE2 => (0xAC, true, false),
        0xFFE3 => (0xAF, true, false),
        0xFFE4 => (0xA6, true, false),
        0xFFE5 => (0xA5, true, false),
        0xFFE6 => (0x20A9, true, false),
        0xFF65..=0xFF9F => (HALF_KANA[(code - 0xFF65) as usize] as u32, false, true),
        _ => (code, false, false),
    }
}

fn is_kana(code: u32) -> bool {
    matches!(code, 0x3041..=0x3096 | 0x309D..=0x309F | 0x30A1..=0x30FA | 0x30FC..=0x30FF | 0x31F0..=0x31FF)
}

/// The sort key of `text` (UTF-16) with CompareStringEx's `flags`, in the
/// invariant locale.
pub fn sort_key(text: &[u16], flags: u32) -> Key {
    sort_key_in(text, flags, None)
}

/// The sort key of `text` with `flags` in a locale with `tailoring`
/// (`super::tailor::of_lcid`; none for the invariant order).
pub fn sort_key_in(text: &[u16], flags: u32, tailoring: Option<&'static Tailoring>) -> Key {
    let mut b = Builder {
        flags,
        primary: Vec::with_capacity(text.len() * 3),
        elements: 0,
        accents: Vec::new(),
        case: Vec::new(),
        small: Vec::new(),
        kana_type: Vec::new(),
        width: Vec::new(),
        kana: false,
        special: Vec::new(),
        tailoring,
    };
    // Code points; a lone surrogate stays a unit of its own.
    let codes: Vec<u32> = core::char::decode_utf16(text.iter().copied()).map(|c| c.map(|c| c as u32).unwrap_or_else(|e| e.unpaired_surrogate() as u32)).collect();
    let mut i = 0;
    while i < codes.len() {
        let original = codes[i];
        i += 1;
        if unsortable(original) {
            continue;
        }
        let (code, wide, half) = width(original);
        if is_mark(code) {
            b.mark(code);
            continue;
        }
        if let Some(weights) = punctuation(code) {
            b.punctuation(weights);
            continue;
        }
        if let Some((value, accent, superscript, decimal)) = digit(code) {
            if decimal && b.has(SORT_DIGITSASNUMBERS) {
                let mut values = vec![value];
                while values.len() < 19 {
                    match codes.get(i).map(|&c| width(c).0).and_then(digit) {
                        Some((v, a, _, true)) if a == accent => {
                            values.push(v);
                            i += 1;
                        }
                        _ => break,
                    }
                }
                b.number(&values, accent, wide);
            } else {
                b.digits(value, accent, superscript, wide);
            }
            continue;
        }
        if (0xD800..=0xDFFF).contains(&code) {
            b.element(250, code - 0xD800, 2, 0);
            continue;
        }
        if is_kana(code) {
            b.kana(code, half);
            continue;
        }
        let Some(c) = char::from_u32(code) else { continue };
        if code == 0xA0 {
            b.symbol(0x20, wide, 3);
            continue;
        }
        if !c.is_alphabetic() {
            b.symbol(code, wide, 2);
            continue;
        }
        if let Some(t) = tailoring {
            if let Some(next) = b.tailored(t, &codes, i - 1) {
                i = next;
                continue;
            }
        }
        let upper = c.is_uppercase() || (c.is_alphabetic() && !c.is_lowercase() && c.to_lowercase().next() != Some(c));
        let mut lower = c.to_lowercase();
        if let Some(first) = lower.next() {
            b.letter(first as u32, upper, wide);
            // "İ" is "i" and a dot above.
            for rest in lower {
                if is_mark(rest as u32) {
                    b.mark(rest as u32);
                } else {
                    b.letter(rest as u32, upper, wide);
                }
            }
        }
    }
    b.finish()
}

/// How `a` and `b` compare with CompareStringEx's `flags`.
pub fn compare(a: &[u16], b: &[u16], flags: u32) -> Ordering {
    compare_in(a, b, flags, None)
}

/// How `a` and `b` compare with `flags` in a locale with `tailoring`.
pub fn compare_in(a: &[u16], b: &[u16], flags: u32, tailoring: Option<&'static Tailoring>) -> Ordering {
    if a == b {
        return Ordering::Equal;
    }
    sort_key_in(a, flags, tailoring).cmp(&sort_key_in(b, flags, tailoring))
}

/// FindNLSStringEx: where `value` is in `source` compared with `flags`
/// (FIND_FROMSTART, the default, FIND_FROMEND, FIND_STARTSWITH,
/// FIND_ENDSWITH and the compare flags): its start and length in
/// `source`, the shortest stretch from that start that compares equal.
pub fn find(source: &[u16], value: &[u16], flags: u32) -> Option<(usize, usize)> {
    find_in(source, value, flags, None)
}

/// FindNLSStringEx in a locale with `tailoring`.
pub fn find_in(source: &[u16], value: &[u16], flags: u32, tailoring: Option<&'static Tailoring>) -> Option<(usize, usize)> {
    let compare_flags = flags & COMPARE_FLAGS;
    let wanted = sort_key_in(value, compare_flags, tailoring);
    let mut found = None;
    for start in 0..source.len() {
        for end in start + 1..=source.len() {
            let key = sort_key_in(&source[start..end], compare_flags, tailoring);
            if !wanted.primary().starts_with(key.primary()) {
                break;
            }
            if key == wanted {
                found = Some((start, end - start));
                break;
            }
        }
        if flags & FIND_STARTSWITH != 0 {
            break;
        }
        if found.is_some() && flags & (FIND_FROMEND | FIND_ENDSWITH) == 0 {
            break;
        }
    }
    match found {
        Some((start, len)) if flags & FIND_ENDSWITH != 0 && start + len != source.len() => None,
        found => found,
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use Ordering::{Equal, Greater, Less};

    fn w(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    fn cmp(flags: u32, a: &str, b: &str) -> Ordering {
        let (a, b) = (w(a), w(b));
        let by_compare = compare(&a, &b, flags);
        // The sort keys order the same way.
        assert_eq!(sort_key(&a, flags).bytes().cmp(sort_key(&b, flags).bytes()), by_compare, "keys of {a:?} {b:?}");
        by_compare
    }

    /// Wine's comparestringa_data (dlls/kernel32/tests/locale.c), which
    /// passes on Windows.
    #[test]
    fn letters_digits_and_symbols_sort_as_windows_sorts_them() {
        assert_eq!(cmp(0, "EndDialog", "_Property"), Greater);
        assert_eq!(cmp(0, "osp_vba.sreg0070", "_IEWWBrowserComp"), Greater);
        assert_eq!(cmp(0, "r", "\\"), Greater);
        assert_eq!(cmp(0, "osp_vba.sreg0031", "OriginalDatabase"), Greater);
        assert_eq!(cmp(0, "AAA", "aaa"), Greater);
        assert_eq!(cmp(0, "AAA", "aab"), Less);
        assert_eq!(cmp(0, "AAA", "Aab"), Less);
        assert_eq!(cmp(0, ".AAA", "Aab"), Less);
        assert_eq!(cmp(0, ".AAA", "A.ab"), Less);
        assert_eq!(cmp(0, "aa", "AB"), Less);
        assert_eq!(cmp(0, "aa", "Aab"), Less);
        assert_eq!(cmp(0, "aB", "Aab"), Greater);
        assert_eq!(cmp(0, "Ba", "bab"), Less);
        assert_eq!(cmp(0, "{100}{83}{71}{71}{71}", "Global_DataAccess_JRO"), Less);
        assert_eq!(cmp(0, "a", "{"), Greater);
        assert_eq!(cmp(0, "A", "{"), Greater);
        assert_eq!(cmp(0, "", "4.0"), Less);
        assert_eq!(cmp(0, "3.5", "4.0"), Less);
        assert_eq!(cmp(0, "3.520.4403.2", "4.0.2927.10"), Less);
        assert_eq!(cmp(NORM_IGNORECASE, "#", "."), Less);
        assert_eq!(cmp(NORM_IGNORECASE, "_", "."), Greater);
    }

    /// lstrcmpW(L"a", L"B") is -1 on Windows: the letter first, case only
    /// where nothing else differs, small letters first (#700).
    #[test]
    fn case_counts_after_the_letters_and_accents() {
        assert_eq!(cmp(0, "a", "B"), Less);
        assert_eq!(cmp(0, "a", "A"), Less);
        assert_eq!(cmp(0, "z", "Z"), Less);
        assert_eq!(cmp(0, "a \u{103}", "A a"), Greater, "accents before case");
        assert_eq!(cmp(0, "a b", "\u{103} a"), Greater, "letters before accents");
        assert_eq!(cmp(NORM_IGNORECASE, "Salut", "SaLuT"), Equal);
        assert_eq!(cmp(NORM_IGNORECASE, "Salut", "Salute"), Less);
        assert_eq!(cmp(NORM_IGNORECASE, "Salut", "hola"), Greater);
        assert_eq!(cmp(NORM_IGNORECASE, "haha", ""), Greater);
        assert_eq!(cmp(LINGUISTIC_IGNORECASE, "i", "I"), Equal);
        assert_eq!(cmp(NORM_IGNORECASE, "i", "\u{130}"), Less, "İ is I with a dot");
        assert_eq!(cmp(NORM_IGNORECASE, "\u{130}", "\u{131}"), Greater);
        assert_eq!(cmp(NORM_IGNORECASE, "I", "\u{131}"), Less);
        assert_eq!(cmp(NORM_LINGUISTIC_CASING, "NULL", "NULL"), Equal);
    }

    #[test]
    fn accents_sort_beside_their_letters_composed_or_not() {
        assert_eq!(cmp(0, "\u{C9}clair", "zebra"), Less);
        assert_eq!(cmp(NORM_IGNORECASE, "\u{C9}clair", "zebra"), Less);
        assert_eq!(cmp(0, "resume", "r\u{E9}sum\u{E9}"), Less);
        assert_eq!(cmp(0, "r\u{E9}sume", "resum\u{E9}"), Greater, "the first accent decides");
        assert_eq!(cmp(0, "\u{C1}BC", "A\u{301}BC"), Equal);
        assert_eq!(cmp(0, "ABC", "\u{C1}BC"), Less);
        assert_eq!(cmp(NORM_IGNORENONSPACE, "ABC", "\u{C1}BC"), Equal);
        assert_eq!(cmp(NORM_IGNORENONSPACE, "ABC", "A\u{301}BC"), Equal);
        assert_eq!(cmp(NORM_IGNORENONSPACE, "r\u{E9}sum\u{E9}", "resume"), Equal);
        assert_eq!(cmp(LINGUISTIC_IGNOREDIACRITIC, "r\u{E9}sum\u{E9}", "resume"), Equal);
        assert_eq!(cmp(LINGUISTIC_IGNOREDIACRITIC, "r\u{E9}sum\u{E9}", "Resume"), Less, "case still counts");
        assert_eq!(cmp(0, "c", "\u{109}"), Less);
        // Two marks in either order are the same accents.
        assert_eq!(cmp(0, "q\u{307}\u{323}", "q\u{323}\u{307}"), Equal);
        assert_eq!(cmp(0, "\u{1E69}", "s\u{323}\u{307}"), Equal);
    }

    #[test]
    fn ligatures_and_sharp_s_are_their_letters() {
        assert_eq!(cmp(0, "\u{C6}", "AE"), Equal);
        assert_eq!(cmp(0, "\u{E6}", "ae"), Equal);
        assert_eq!(cmp(0, "Stra\u{DF}e", "Strasse"), Equal);
        assert_eq!(cmp(0, "\u{C6}", "Ae"), Greater);
    }

    /// Word sort (the default) leaves hyphens and apostrophes to the last
    /// level; SORT_STRINGSORT sorts them as symbols (Microsoft's
    /// documentation of the flag: "co-op" and "coop" stay together).
    #[test]
    fn hyphens_and_apostrophes_count_last_unless_string_sort() {
        assert_eq!(cmp(0, "-o", "/m"), Greater);
        assert_eq!(cmp(SORT_STRINGSORT, "-o", "/m"), Less);
        assert_eq!(cmp(0, "'o", "/m"), Greater);
        assert_eq!(cmp(SORT_STRINGSORT, "'o", "/m"), Less);
        assert_eq!(cmp(0, "'o", "-o"), Less);
        assert_eq!(cmp(SORT_STRINGSORT, "'o", "-o"), Less);
        assert_eq!(cmp(0, "'", "-"), Less);
        assert_eq!(cmp(0, "`o", "/m"), Greater);
        assert_eq!(cmp(0, "`o", "-m"), Less);
        assert_eq!(cmp(SORT_STRINGSORT, "`o", "-m"), Greater);
        assert_eq!(cmp(0, "co-op", "coop"), Greater);
        assert_eq!(cmp(0, "co-op", "cop"), Less);
        assert_eq!(cmp(0, "co-op", "Coop"), Less, "case before the hyphen");
        assert_eq!(cmp(SORT_STRINGSORT, "co-op", "coop"), Less);
        assert_eq!(cmp(0, "don't", "dont"), Greater);
        assert_eq!(cmp(0, "a-", "a"), Greater);
        assert_eq!(cmp(SORT_STRINGSORT, "a-", "a"), Greater);
        assert_eq!(cmp(0, "co-op", "coo-p"), Greater, "an earlier hyphen after");
    }

    #[test]
    fn nul_and_invisible_characters_count_for_nothing() {
        assert_eq!(compare(&w("a"), &w("a\0\0"), 0), Equal);
        assert_eq!(compare(&w("a"), &w("a\0x"), 0), Less);
        assert_eq!(compare(&w("ABC\0"), &w("A\0BC"), 0), Equal);
        assert_eq!(compare(&w("ABC\0\u{EE}"), &w("ABC\0\u{FF}"), 0), Less);
        assert_eq!(cmp(0, "a \u{2060} b", "a  b"), Equal);
        assert_eq!(cmp(0, "A\u{301}\u{301}", "A\u{301}\u{AD}\u{301}"), Equal);
    }

    #[test]
    fn ignoring_symbols_leaves_out_punctuation_and_spaces() {
        assert_eq!(compare(&w("a."), &w("a\0"), NORM_IGNORESYMBOLS), Equal);
        assert_eq!(compare(&w("a "), &w("a\0"), NORM_IGNORESYMBOLS), Equal);
        assert_eq!(cmp(NORM_IGNORESYMBOLS, "a-b c.d", "abcd"), Equal);
        assert_eq!(cmp(NORM_IGNORESYMBOLS | SORT_STRINGSORT, "\u{207B}", "\u{8}"), Equal);
        assert_eq!(cmp(SORT_STRINGSORT, "\u{4}", "\u{11}"), Less);
        assert_eq!(cmp(SORT_STRINGSORT, "\u{2027}", "\u{2011}"), Greater);
    }

    #[test]
    fn digits_by_character_or_as_numbers() {
        assert_eq!(cmp(0, "1230", "321"), Less);
        assert_eq!(cmp(SORT_DIGITSASNUMBERS, "1230", "321"), Greater);
        assert_eq!(cmp(SORT_DIGITSASNUMBERS, "\u{c6f}\u{c6c}\u{c6a}", "\u{c6f}\u{c6e}"), Greater, "Telugu digits");
        assert_eq!(cmp(SORT_DIGITSASNUMBERS, "file2", "file10"), Less);
        assert_eq!(cmp(0, "file2", "file10"), Greater);
        assert_eq!(cmp(SORT_DIGITSASNUMBERS, "a01", "a1"), Less, "more leading zeros first");
        // A number is at most 19 digits, as on Windows: the rest starts
        // another one.
        assert_eq!(cmp(SORT_DIGITSASNUMBERS, "x123456789012345678901234567890", "x99999999999999999999999999999"), Less);
        assert_eq!(cmp(SORT_DIGITSASNUMBERS, "x1234567890123456789", "x999999999999999999"), Greater);
        assert_eq!(cmp(0, "9", "a"), Less, "digits before letters");
        assert_eq!(cmp(0, "+", "0"), Less, "symbols before digits");
    }

    #[test]
    fn width_and_kana() {
        assert_eq!(cmp(0, "R", "\u{FF32}"), Less);
        assert_eq!(cmp(NORM_IGNOREWIDTH, "cat", "\u{FF43}\u{FF41}\u{FF54}"), Equal, "Microsoft's example");
        assert_eq!(cmp(0, "\u{30d5}", "\u{3075}"), Less, "katakana before hiragana");
        assert_eq!(cmp(0, "\u{306a}", "\u{30ca}"), Greater);
        assert_eq!(cmp(NORM_IGNOREKANATYPE, "\u{30d5}", "\u{3075}"), Equal);
        assert_eq!(cmp(0, "\u{30bf}", "\u{ff80}"), Greater, "half width first");
        assert_eq!(cmp(NORM_IGNOREWIDTH, "\u{30bf}", "\u{ff80}"), Equal);
        assert_eq!(cmp(0, "\u{31fb}", "\u{30e9}"), Less, "small first");
        assert_eq!(cmp(0, "\u{ff6d}", "\u{ff95}"), Less);
        assert_eq!(cmp(NORM_IGNORENONSPACE, "\u{31fb}", "\u{30e9}"), Equal);
        assert_eq!(cmp(0, "\u{30d3}", "\u{30d4}"), Less, "bi before pi");
        assert_eq!(cmp(0, "\u{307b}", "\u{307c}"), Less, "ho before bo");
        assert_eq!(cmp(0, "\u{305a} a", "\u{30ba} A"), Less, "case before kana type");
        assert_eq!(cmp(0, "\u{30b1}\u{30f6}", "\u{ff79}\u{30b1}"), Less, "small before width");
        assert_eq!(cmp(0, "\u{30a6}\u{30a8}", "\u{ff73}\u{3048}"), Less, "kana type before width");
        assert_eq!(cmp(0, "\u{3046}\u{30a9}", "\u{30a6}\u{30aa}"), Less, "small before kana type");
        assert_eq!(cmp(0, "\u{0027}\u{31ff}", "\u{007f}\u{ff9b}"), Less, "kana before hyphens");
        assert_eq!(cmp(NORM_IGNOREWIDTH, "\u{ff68}", "\u{30a3}"), Equal);
        assert_eq!(cmp(0, "\u{30f4}", "\u{30a6}\u{3099}"), Equal, "vu is u and the voiced mark");
    }

    #[test]
    fn scripts_sort_in_windows_order() {
        assert_eq!(cmp(NORM_IGNORECASE, "\u{2cff}", "\u{30ba}"), Less, "Coptic before kana");
        assert_eq!(cmp(NORM_IGNORECASE, "\u{5d3}", "\u{30ba}"), Greater, "Hebrew after kana");
        assert_eq!(cmp(0, "\u{8db6}", "\u{d198}"), Greater, "ideographs after Hangul");
        assert_eq!(cmp(0, "\u{6c69}", "\u{7f8a}"), Less);
        assert_eq!(cmp(0, "zebra", "\u{3b1}"), Less, "Latin before Greek");
        assert_eq!(cmp(0, "\u{3c9}", "\u{430}"), Less, "Greek before Cyrillic");
        assert_eq!(compare(&[0xD847], &w("\u{382a}"), 0), Greater, "a lone surrogate after the ideographs");
    }

    /// Wine's strings_sorted: lstrcmpA, CompareStringA and sort keys all
    /// sort the ASCII symbols, digits and letters this way.
    #[test]
    fn the_ascii_order() {
        let sorted = ["'", "-", "!", "\"", ".", ":", "\\", "_", "`", "{", "}", "+", "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "a", "A", "b", "B", "c", "C"];
        let mut got = sorted.to_vec();
        got.reverse();
        got.sort_by(|a, b| cmp(0, a, b));
        assert_eq!(got, sorted);
        let mut by_key = sorted.to_vec();
        by_key.reverse();
        by_key.sort_by_cached_key(|s| sort_key(&w(s), 0));
        assert_eq!(by_key, sorted);
    }

    #[test]
    fn a_sort_key_is_its_levels() {
        let key = sort_key(&w("Ab"), 0);
        // a and b (Latin), no accents, the capital A, no kana, no specials.
        assert_eq!(key.bytes(), [LATIN, 2, 4, LATIN, 2, 5, 1, 1, 0x12, 1, 1, 0]);
        assert_eq!(sort_key(&w(""), 0).bytes(), [1, 1, 1, 1, 0]);
        assert_eq!(sort_key(&w("ABC"), NORM_IGNORECASE), sort_key(&w("abc"), 0));
    }

    /// Wine's test_FindNLSStringEx, which passes on Windows.
    #[test]
    fn finding_a_string_where_it_compares_equal() {
        let find = |flags: u32, source: &str, value: &str| super::find(&w(source), &w(value), flags);
        assert_eq!(find(FIND_FROMSTART, "SimpleSimple", "Simple"), Some((0, 6)));
        assert_eq!(find(FIND_FROMEND, "SimpleSimple", "Simp"), Some((6, 4)));
        assert_eq!(find(FIND_STARTSWITH, "SimpleSimple", "Simp"), Some((0, 4)));
        assert_eq!(find(FIND_ENDSWITH, "SimpleSimple", "Simple"), Some((6, 6)));
        assert_eq!(find(FIND_ENDSWITH, "SimpleSimple", "Simp"), None);
        assert_eq!(find(FIND_FROMSTART, "\u{1e69}ource", "s\u{323}\u{307}ource"), Some((0, 6)));
        assert_eq!(find(FIND_FROMSTART, "abq\u{307}\u{323}uote\n", "q\u{323}\u{307}uote"), Some((2, 7)));
        assert_eq!(find(FIND_STARTSWITH, "--Option", "--"), Some((0, 2)));
        assert_eq!(find(FIND_ENDSWITH, "Option--", "--"), Some((6, 2)));
        assert_eq!(find(FIND_FROMSTART, "----", "--"), Some((0, 2)));
        assert_eq!(find(FIND_FROMEND, "----", "--"), Some((2, 2)));
        assert_eq!(find(FIND_FROMSTART, "opt1--opt2--opt3", "--"), Some((4, 2)));
        assert_eq!(find(FIND_FROMEND, "opt1--opt2--opt3", "--"), Some((10, 2)));
        assert_eq!(find(FIND_FROMSTART, "x-oss-security", "x-oss-"), Some((0, 6)));
        assert_eq!(find(FIND_FROMSTART, "x-oss-security", "-oss"), Some((1, 4)));
        assert_eq!(find(FIND_FROMSTART, "x-oss-security", "-oss--"), None);
        assert_eq!(find(FIND_FROMEND, "x-oss-oss2", "-oss"), Some((5, 4)));
        assert_eq!(find(FIND_FROMSTART | NORM_IGNORECASE, "Hello World", "WORLD"), Some((6, 5)));
        assert_eq!(find(FIND_FROMSTART | LINGUISTIC_IGNORECASE, "Program Files", "FILES"), Some((8, 5)));
        assert_eq!(find(FIND_FROMSTART, "Program Files", "FILES"), None);
        assert_eq!(find(FIND_FROMSTART | NORM_IGNORENONSPACE, "caf\u{E9} noir", "cafe"), Some((0, 4)));
        assert_eq!(find(0, "abc", "c"), Some((2, 1)), "from the start by default");
    }
}
