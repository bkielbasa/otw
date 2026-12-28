//! `iswctype` (#2146): the classes of a wide character, as the UCRT and
//! MSVCRT give them (`crt2146.c`, `testdata/crt2146-windows.txt`): the
//! same in every locale ("C", the user's, ".UTF-8"), and the class bits
//! of `mask` the character has (not just 1) come back. GIMP 3's GTK
//! classified about 2,000 characters with it while OTW's stub answered 0
//! for all of them.
//!
//! Windows' classes are its CT_CTYPE1 table, which is older than today's
//! Unicode: Latin-1 as measured (`LATIN1`: "ª", "º" and "µ" are letters
//! and punctuation, "²", "³" and "¹" digits and punctuation, the soft
//! hyphen control and punctuation); above it letters, cases and spaces
//! as Unicode has them, the decimal digits and punctuation of the blocks
//! Windows knows (`DIGIT_ZEROS`, `PUNCTUATION`), symbols, marks and
//! private, surrogate and unassigned units in no class. (Letters newer
//! than Windows' table are letters here; Windows puts them in none.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::ApiOutcome;

pub const UPPER: u16 = 0x1;
pub const LOWER: u16 = 0x2;
pub const DIGIT: u16 = 0x4;
pub const SPACE: u16 = 0x8;
pub const PUNCT: u16 = 0x10;
pub const CONTROL: u16 = 0x20;
pub const BLANK: u16 = 0x40;
pub const HEX: u16 = 0x80;
pub const ALPHA: u16 = 0x100;

/// U+0000 to U+00FF, as measured.
const LATIN1: [u16; 256] = [
    0x020, 0x020, 0x020, 0x020, 0x020, 0x020, 0x020, 0x020, 0x020, 0x028, 0x028, 0x028, 0x028, 0x028, 0x020, 0x020,
    0x020, 0x020, 0x020, 0x020, 0x020, 0x020, 0x020, 0x020, 0x020, 0x020, 0x020, 0x020, 0x020, 0x020, 0x020, 0x020,
    0x048, 0x010, 0x010, 0x010, 0x010, 0x010, 0x010, 0x010, 0x010, 0x010, 0x010, 0x010, 0x010, 0x010, 0x010, 0x010,
    0x084, 0x084, 0x084, 0x084, 0x084, 0x084, 0x084, 0x084, 0x084, 0x084, 0x010, 0x010, 0x010, 0x010, 0x010, 0x010,
    0x010, 0x181, 0x181, 0x181, 0x181, 0x181, 0x181, 0x101, 0x101, 0x101, 0x101, 0x101, 0x101, 0x101, 0x101, 0x101,
    0x101, 0x101, 0x101, 0x101, 0x101, 0x101, 0x101, 0x101, 0x101, 0x101, 0x101, 0x010, 0x010, 0x010, 0x010, 0x010,
    0x010, 0x182, 0x182, 0x182, 0x182, 0x182, 0x182, 0x102, 0x102, 0x102, 0x102, 0x102, 0x102, 0x102, 0x102, 0x102,
    0x102, 0x102, 0x102, 0x102, 0x102, 0x102, 0x102, 0x102, 0x102, 0x102, 0x102, 0x010, 0x010, 0x010, 0x010, 0x020,
    0x020, 0x020, 0x020, 0x020, 0x020, 0x028, 0x020, 0x020, 0x020, 0x020, 0x020, 0x020, 0x020, 0x020, 0x020, 0x020,
    0x020, 0x020, 0x020, 0x020, 0x020, 0x020, 0x020, 0x020, 0x020, 0x020, 0x020, 0x020, 0x020, 0x020, 0x020, 0x020,
    0x008, 0x010, 0x010, 0x010, 0x010, 0x010, 0x010, 0x010, 0x010, 0x010, 0x112, 0x010, 0x010, 0x030, 0x010, 0x010,
    0x010, 0x010, 0x014, 0x014, 0x010, 0x112, 0x010, 0x010, 0x010, 0x014, 0x112, 0x010, 0x010, 0x010, 0x010, 0x010,
    0x101, 0x101, 0x101, 0x101, 0x101, 0x101, 0x101, 0x101, 0x101, 0x101, 0x101, 0x101, 0x101, 0x101, 0x101, 0x101,
    0x101, 0x101, 0x101, 0x101, 0x101, 0x101, 0x101, 0x010, 0x101, 0x101, 0x101, 0x101, 0x101, 0x101, 0x101, 0x102,
    0x102, 0x102, 0x102, 0x102, 0x102, 0x102, 0x102, 0x102, 0x102, 0x102, 0x102, 0x102, 0x102, 0x102, 0x102, 0x102,
    0x102, 0x102, 0x102, 0x102, 0x102, 0x102, 0x102, 0x010, 0x102, 0x102, 0x102, 0x102, 0x102, 0x102, 0x102, 0x102,
];

/// The first of each run of ten decimal digits above Latin-1 that
/// Windows' table has (the Arabic-Indic, the Indic scripts', Thai,
/// Tibetan, Myanmar, Khmer, Mongolian, ..., the fullwidth ones).
const DIGIT_ZEROS: [u16; 30] = [
    0x0660, 0x06F0, 0x07C0, 0x0966, 0x09E6, 0x0A66, 0x0AE6, 0x0B66, 0x0BE6, 0x0C66, 0x0CE6, 0x0D66, 0x0E50, 0x0ED0,
    0x0F20, 0x1040, 0x1090, 0x17E0, 0x1810, 0x1946, 0x19D0, 0x1B50, 0x1BB0, 0x1C40, 0x1C50, 0xA620, 0xA8D0, 0xA900,
    0xAA50, 0xFF10,
];

/// The punctuation above Latin-1 Windows' table has, as ranges.
const PUNCTUATION: [(u16, u16); 91] = [
    (0x037E, 0x037E), (0x0387, 0x0387), (0x055A, 0x055F), (0x0589, 0x058A), (0x05BE, 0x05BE),
    (0x05C0, 0x05C0), (0x05C3, 0x05C3), (0x05C6, 0x05C6), (0x05F3, 0x05F4), (0x0609, 0x060A),
    (0x060C, 0x060D), (0x061B, 0x061B), (0x061E, 0x061F), (0x066A, 0x066D), (0x06D4, 0x06D4),
    (0x0700, 0x070D), (0x07F7, 0x07F9), (0x0964, 0x0965), (0x0970, 0x0970), (0x0DF4, 0x0DF4),
    (0x0E4F, 0x0E4F), (0x0E5A, 0x0E5B), (0x0F04, 0x0F12), (0x0F3A, 0x0F3D), (0x0F85, 0x0F85),
    (0x0FD0, 0x0FD4), (0x104A, 0x104F), (0x10FB, 0x10FB), (0x1361, 0x1368), (0x166D, 0x166E),
    (0x169B, 0x169C), (0x16EB, 0x16ED), (0x1735, 0x1736), (0x17D4, 0x17D6), (0x17D8, 0x17DA),
    (0x1800, 0x180A), (0x1944, 0x1945), (0x19DE, 0x19DF), (0x1A1E, 0x1A1F), (0x1B5A, 0x1B60),
    (0x1C3B, 0x1C3F), (0x1C7E, 0x1C7F), (0x2010, 0x2027), (0x2030, 0x2043), (0x2045, 0x2051),
    (0x2053, 0x205E), (0x207D, 0x207E), (0x208D, 0x208E), (0x2329, 0x232A), (0x2768, 0x2775),
    (0x27C5, 0x27C6), (0x27E6, 0x27EF), (0x2983, 0x2998), (0x29D8, 0x29DB), (0x29FC, 0x29FD),
    (0x2CF9, 0x2CFC), (0x2CFE, 0x2CFF), (0x2E00, 0x2E2E), (0x2E30, 0x2E30), (0x3001, 0x3003),
    (0x3008, 0x3011), (0x3014, 0x301F), (0x3030, 0x3030), (0x303D, 0x303D), (0x30A0, 0x30A0),
    (0x30FB, 0x30FB), (0xA60D, 0xA60F), (0xA673, 0xA673), (0xA67E, 0xA67E), (0xA874, 0xA877),
    (0xA8CE, 0xA8CF), (0xA92E, 0xA92F), (0xA95F, 0xA95F), (0xAA5C, 0xAA5F), (0xFD3E, 0xFD3F),
    (0xFE10, 0xFE19), (0xFE30, 0xFE52), (0xFE54, 0xFE61), (0xFE63, 0xFE63), (0xFE68, 0xFE68),
    (0xFE6A, 0xFE6B), (0xFF01, 0xFF03), (0xFF05, 0xFF0A), (0xFF0C, 0xFF0F), (0xFF1A, 0xFF1B),
    (0xFF1F, 0xFF20), (0xFF3B, 0xFF3D), (0xFF3F, 0xFF3F), (0xFF5B, 0xFF5B), (0xFF5D, 0xFF5D),
    (0xFF5F, 0xFF65),
];

/// The format characters Windows calls controls (the zero widths, the
/// direction marks and embeddings, the invisible operators, the Arabic
/// and Syriac signs, the interlinear annotations, two Khmer vowels).
const CONTROLS: [(u16, u16); 9] = [
    (0x0600, 0x0603), (0x06DD, 0x06DD), (0x070F, 0x070F), (0x17B4, 0x17B5), (0x200B, 0x200F),
    (0x202A, 0x202E), (0x2060, 0x2064), (0x206A, 0x206F), (0xFFF9, 0xFFFB),
];

fn within(ranges: &[(u16, u16)], unit: u16) -> bool {
    ranges.binary_search_by(|&(first, last)| {
        if last < unit {
            core::cmp::Ordering::Less
        } else if first > unit {
            core::cmp::Ordering::Greater
        } else {
            core::cmp::Ordering::Equal
        }
    }).is_ok()
}

/// The classes of `unit` (CT_CTYPE1's bits, without C1_DEFINED).
pub fn classes(unit: u16) -> u16 {
    if let Some(&class) = LATIN1.get(usize::from(unit)) {
        return class;
    }
    match unit {
        0x3000 => return SPACE | BLANK,
        0xFEFF => return CONTROL | BLANK,
        0x180E => return SPACE,
        // The fullwidth hex digits and letters.
        0xFF10..=0xFF19 => return DIGIT | HEX,
        0xFF21..=0xFF26 => return ALPHA | HEX | UPPER,
        0xFF41..=0xFF46 => return ALPHA | HEX | LOWER,
        // The circled letters: symbols to Windows.
        0x24B6..=0x24E9 => return 0,
        // The accents and tone marks by themselves the ANSI code pages
        // have (ˆ ˇ ˉ ˊ ˋ ˍ): no letters, nothing to print (`crt2256.c`,
        // #2256: `_isalpha_l` in 1252, `_ismbcalpha` in 936, 949, 950).
        0x02C6 | 0x02C7 | 0x02C9..=0x02CB | 0x02CD => return 0,
        _ => {}
    }
    if DIGIT_ZEROS.iter().any(|&zero| (zero..zero + 10).contains(&unit)) {
        return DIGIT;
    }
    if within(&PUNCTUATION, unit) {
        return PUNCT;
    }
    if within(&CONTROLS, unit) {
        return CONTROL;
    }
    let Some(c) = char::from_u32(u32::from(unit)) else { return 0 };
    if c.is_whitespace() {
        return SPACE;
    }
    if !c.is_alphabetic() {
        return 0;
    }
    // (A letter that is a number, the Roman numerals, and the spacing
    // modifier letters ("ʰ", lowercase to Unicode): no case.)
    if c.is_numeric() || (0x02B0..=0x02FF).contains(&unit) {
        return ALPHA;
    }
    let upper = c.is_uppercase();
    let lower = c.is_lowercase();
    // A titlecase letter ("ǅ") is neither, and has both other cases.
    let title = !upper && !lower && c.to_lowercase().ne(core::iter::once(c)) && c.to_uppercase().ne(core::iter::once(c));
    ALPHA | if title { UPPER | LOWER } else { u16::from(upper) * UPPER | u16::from(lower) * LOWER }
}

/// `iswctype(c, mask)`: the bits of `mask` `c` has (a `wint_t` is 16
/// bits: the rest of the argument is not looked at).
pub fn iswctype(c: u64, mask: u64) -> u64 {
    u64::from(classes(c as u16) & mask as u16)
}

/// `wctype(name)` (#2003): the mask of the class C names, as the UCRT
/// answers (`d2d2003.cpp`, `testdata/wctype2003-windows.txt`): the
/// twelve names exactly as written, in lower case; any other name (upper
/// case, a trailing space, the empty name) is 0. Inkscape's GTK asked
/// for ten classes this way and classified with 0 while OTW stubbed it.
pub fn wctype(name: &[u8]) -> u16 {
    match name {
        b"alnum" => ALPHA | UPPER | LOWER | DIGIT,
        b"alpha" => ALPHA | UPPER | LOWER,
        b"blank" => BLANK,
        b"cntrl" => CONTROL,
        b"digit" => DIGIT,
        b"graph" => ALPHA | UPPER | LOWER | DIGIT | PUNCT,
        b"lower" => LOWER,
        b"print" => ALPHA | UPPER | LOWER | DIGIT | PUNCT | BLANK,
        b"punct" => PUNCT,
        b"space" => SPACE,
        b"upper" => UPPER,
        b"xdigit" => HEX,
        _ => 0,
    }
}

/// The C string at `at` (at most eight bytes: no class name is longer).
fn class_name(memory: &mut dyn crate::win32::GuestMemory, at: u64) -> Vec<u8> {
    let mut name = Vec::new();
    while name.len() < 8 {
        match memory.read_bytes_at(at + name.len() as u64, 1).and_then(|b| b.first().copied()) {
            Some(0) | None => break,
            Some(byte) => name.push(byte),
        }
    }
    name
}

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "iswctype" | "is_wctype" => 2,
        "_iswctype_l" => 3,
        "wctype" => 1,
        _ => return None,
    })
}

/// (`_iswctype_l`'s locale changes nothing: every locale classifies
/// alike. `wctype` of the older runtime is MSVCP60.DLL's, which knows no
/// class "blank": testdata/ntcrt2489-windows.txt.)
pub(super) fn call(ctx: &crate::win32::ApiContext, memory: &mut dyn crate::win32::GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    if name == "wctype" {
        let mask = if arg(0) == 0 { 0 } else { wctype(&class_name(memory, arg(0))) };
        let mask = if mask == BLANK && super::invalid::is_msvcrt(ctx, memory) { 0 } else { mask };
        return Some(ApiOutcome::wide(u64::from(mask), count));
    }
    Some(ApiOutcome::wide(iswctype(arg(0), arg(1)), count))
}

#[cfg(test)]
#[path = "wctype2003_tests.rs"]
mod wctype2003_tests;
