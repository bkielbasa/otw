//! The Unicode ("W") half of the Win32 API, on top of the ANSI core.
//!
//! Windows 95 is an ANSI system; programs built for Windows NT/2000/XP call
//! the W functions. As Microsoft's Layer for Unicode did on Windows 9x, a W
//! function here converts its UTF-16 string arguments to ANSI, calls the A
//! function, and converts what it returns back. Windows whose procedures
//! were registered through W functions (`RegisterClassW`,
//! `SetWindowLongW`, `CreateDialogIndirectParamW`, ...) receive their
//! messages with UTF-16 text: [`call_proc`] converts the string parameters
//! of messages around the call.
//!
//! The ANSI code page is Windows-1252. Text a program is given in a code
//! page (WideCharToMultiByte, a typed character, GetWindowTextA, the
//! clipboard's CF_TEXT) has a character the code page lacks as its best
//! fit from Microsoft's tables (ą as 'a'), else `?`, as Windows gives it
//! (#707); the ANSI text OTW holds for itself (`wide_to_ansi`) has `?`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

mod bestfit;
mod compose;
mod dbcs;
mod dbcs_tables;
mod oem;
mod oem_bestfit;

pub use dbcs::{dbcs, Dbcs};

use crate::{
    kernel::pe::ImportName,
    win32::{collate, dispatch_with_memory, read_cstr, ApiContext, ApiOutcome, GuestMemory},
};

// ── Text ─────────────────────────────────────────────────────────────────

/// The ANSI code page (GetACP): Windows-1252, the code page of an
/// English or Western European system. It stays so whatever layout is on:
/// a layout's own code page is the input code page (`input_code_page`),
/// which only typed characters follow (#696).
pub const ACP: u32 = 1252;

/// The OEM code page (GetOEMCP, CP_OEMCP): 437, an English (US)
/// system's, the code page a console starts in (#787).
pub const OEMCP: u32 = 437;

/// Windows-1252's characters at 0x80-0xFF, as MultiByteToWideChar gives
/// them: its five undefined bytes (0x81, 0x8D, 0x8F, 0x90, 0x9D) as the
/// controls of the same number, as Windows maps them (#695).
const CP1252: [u16; 128] = [
    0x20AC, 0x0081, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021,
    0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0x008D, 0x017D, 0x008F,
    0x0090, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014,
    0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x009D, 0x017E, 0x0178,
    0x00A0, 0x00A1, 0x00A2, 0x00A3, 0x00A4, 0x00A5, 0x00A6, 0x00A7,
    0x00A8, 0x00A9, 0x00AA, 0x00AB, 0x00AC, 0x00AD, 0x00AE, 0x00AF,
    0x00B0, 0x00B1, 0x00B2, 0x00B3, 0x00B4, 0x00B5, 0x00B6, 0x00B7,
    0x00B8, 0x00B9, 0x00BA, 0x00BB, 0x00BC, 0x00BD, 0x00BE, 0x00BF,
    0x00C0, 0x00C1, 0x00C2, 0x00C3, 0x00C4, 0x00C5, 0x00C6, 0x00C7,
    0x00C8, 0x00C9, 0x00CA, 0x00CB, 0x00CC, 0x00CD, 0x00CE, 0x00CF,
    0x00D0, 0x00D1, 0x00D2, 0x00D3, 0x00D4, 0x00D5, 0x00D6, 0x00D7,
    0x00D8, 0x00D9, 0x00DA, 0x00DB, 0x00DC, 0x00DD, 0x00DE, 0x00DF,
    0x00E0, 0x00E1, 0x00E2, 0x00E3, 0x00E4, 0x00E5, 0x00E6, 0x00E7,
    0x00E8, 0x00E9, 0x00EA, 0x00EB, 0x00EC, 0x00ED, 0x00EE, 0x00EF,
    0x00F0, 0x00F1, 0x00F2, 0x00F3, 0x00F4, 0x00F5, 0x00F6, 0x00F7,
    0x00F8, 0x00F9, 0x00FA, 0x00FB, 0x00FC, 0x00FD, 0x00FE, 0x00FF,
];

/// Windows-1250 (Central European: Polish, Czech, Hungarian, ...) at
/// 0x80-0xFF.
const CP1250: [u16; 128] = [
    0x20AC, 0x0081, 0x201A, 0x0083, 0x201E, 0x2026, 0x2020, 0x2021,
    0x0088, 0x2030, 0x0160, 0x2039, 0x015A, 0x0164, 0x017D, 0x0179,
    0x0090, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014,
    0x0098, 0x2122, 0x0161, 0x203A, 0x015B, 0x0165, 0x017E, 0x017A,
    0x00A0, 0x02C7, 0x02D8, 0x0141, 0x00A4, 0x0104, 0x00A6, 0x00A7,
    0x00A8, 0x00A9, 0x015E, 0x00AB, 0x00AC, 0x00AD, 0x00AE, 0x017B,
    0x00B0, 0x00B1, 0x02DB, 0x0142, 0x00B4, 0x00B5, 0x00B6, 0x00B7,
    0x00B8, 0x0105, 0x015F, 0x00BB, 0x013D, 0x02DD, 0x013E, 0x017C,
    0x0154, 0x00C1, 0x00C2, 0x0102, 0x00C4, 0x0139, 0x0106, 0x00C7,
    0x010C, 0x00C9, 0x0118, 0x00CB, 0x011A, 0x00CD, 0x00CE, 0x010E,
    0x0110, 0x0143, 0x0147, 0x00D3, 0x00D4, 0x0150, 0x00D6, 0x00D7,
    0x0158, 0x016E, 0x00DA, 0x0170, 0x00DC, 0x00DD, 0x0162, 0x00DF,
    0x0155, 0x00E1, 0x00E2, 0x0103, 0x00E4, 0x013A, 0x0107, 0x00E7,
    0x010D, 0x00E9, 0x0119, 0x00EB, 0x011B, 0x00ED, 0x00EE, 0x010F,
    0x0111, 0x0144, 0x0148, 0x00F3, 0x00F4, 0x0151, 0x00F6, 0x00F7,
    0x0159, 0x016F, 0x00FA, 0x0171, 0x00FC, 0x00FD, 0x0163, 0x02D9,
];

/// Windows-1251 (Cyrillic: Russian, Ukrainian, Bulgarian, ...) at
/// 0x80-0xFF.
const CP1251: [u16; 128] = [
    0x0402, 0x0403, 0x201A, 0x0453, 0x201E, 0x2026, 0x2020, 0x2021,
    0x20AC, 0x2030, 0x0409, 0x2039, 0x040A, 0x040C, 0x040B, 0x040F,
    0x0452, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014,
    0x0098, 0x2122, 0x0459, 0x203A, 0x045A, 0x045C, 0x045B, 0x045F,
    0x00A0, 0x040E, 0x045E, 0x0408, 0x00A4, 0x0490, 0x00A6, 0x00A7,
    0x0401, 0x00A9, 0x0404, 0x00AB, 0x00AC, 0x00AD, 0x00AE, 0x0407,
    0x00B0, 0x00B1, 0x0406, 0x0456, 0x0491, 0x00B5, 0x00B6, 0x00B7,
    0x0451, 0x2116, 0x0454, 0x00BB, 0x0458, 0x0405, 0x0455, 0x0457,
    0x0410, 0x0411, 0x0412, 0x0413, 0x0414, 0x0415, 0x0416, 0x0417,
    0x0418, 0x0419, 0x041A, 0x041B, 0x041C, 0x041D, 0x041E, 0x041F,
    0x0420, 0x0421, 0x0422, 0x0423, 0x0424, 0x0425, 0x0426, 0x0427,
    0x0428, 0x0429, 0x042A, 0x042B, 0x042C, 0x042D, 0x042E, 0x042F,
    0x0430, 0x0431, 0x0432, 0x0433, 0x0434, 0x0435, 0x0436, 0x0437,
    0x0438, 0x0439, 0x043A, 0x043B, 0x043C, 0x043D, 0x043E, 0x043F,
    0x0440, 0x0441, 0x0442, 0x0443, 0x0444, 0x0445, 0x0446, 0x0447,
    0x0448, 0x0449, 0x044A, 0x044B, 0x044C, 0x044D, 0x044E, 0x044F,
];

/// The upper half of a code page OTW has (1250, 1251, 1253, the OEM ones
/// 437, 850, 852 and 866; any other: 1252).
fn upper_half(code_page: u32) -> &'static [u16; 128] {
    match code_page {
        1250 => &CP1250,
        1251 => &CP1251,
        1253 => &dbcs_tables::CP1253,
        437 => &oem::CP437,
        850 => &oem::CP850,
        852 => &oem::CP852,
        866 => &oem::CP866,
        _ => &CP1252,
    }
}

/// Whether MultiByteToWideChar's MB_ERR_INVALID_CHARS refuses a byte of
/// `code_page`: 1253's 0xAA, 0xD2 and 0xFF, which are no character of it
/// (measured, #915; the other single-byte code pages OTW has refuse
/// none).
pub fn cp_refuses(code_page: u32, byte: u8) -> bool {
    code_page == 1253 && dbcs_tables::REFUSED_1253.contains(&byte)
}

/// A byte of `code_page` as UTF-16 (MultiByteToWideChar of one byte).
pub fn cp_unit(code_page: u32, byte: u8) -> u16 {
    match byte {
        0..=0x7F => u16::from(byte),
        _ => upper_half(code_page)[usize::from(byte - 0x80)],
    }
}

/// MultiByteToWideChar's MB_USEGLYPHCHARS.
pub const MB_USEGLYPHCHARS: u32 = 4;

/// The characters an OEM code page's bytes 0x01-0x1F are drawn as (☺ ☻ ♥
/// ... ▼; 0x7F is ⌂, `GLYPH_7F`): what MultiByteToWideChar gives for them
/// with MB_USEGLYPHCHARS, the same in 437, 850, 852 and 866. Measured on
/// Windows Server 2025 (10.0.26100.34034, windows-oracle run 50305170450,
/// oemfit.py's M lines; the same on Server 2022), #826.
const GLYPHS: [u16; 32] = [
    0x0000, 0x263A, 0x263B, 0x2665, 0x2666, 0x2663, 0x2660, 0x2022, 0x25D8, 0x25CB, 0x25D9, 0x2642, 0x2640, 0x266A, 0x266B, 0x263C,
    0x25BA, 0x25C4, 0x2195, 0x203C, 0x00B6, 0x00A7, 0x25AC, 0x21A8, 0x2191, 0x2193, 0x2192, 0x2190, 0x221F, 0x2194, 0x25B2, 0x25BC,
];
const GLYPH_7F: u16 = 0x2302;

/// Whether `code_page` is one of the OEM code pages OTW has.
fn is_oem(code_page: u32) -> bool {
    matches!(code_page, 437 | 850 | 852 | 866)
}

/// A byte of `code_page` as UTF-16 with MB_USEGLYPHCHARS: an OEM code
/// page's 0x01-0x1F and 0x7F as the characters they are drawn as
/// (`GLYPHS`), every other byte (and code page) as `cp_unit` (#826).
pub fn cp_glyph_unit(code_page: u32, byte: u8) -> u16 {
    match byte {
        0x01..=0x1F if is_oem(code_page) => GLYPHS[usize::from(byte)],
        0x7F if is_oem(code_page) => GLYPH_7F,
        _ => cp_unit(code_page, byte),
    }
}

/// The byte of `code_page` a UTF-16 unit is, if it has one.
pub fn cp_byte(code_page: u32, unit: u16) -> Option<u8> {
    match unit {
        0..=0x7F => Some(unit as u8),
        _ => upper_half(code_page).iter().position(|&c| c == unit).map(|index| 0x80 + index as u8),
    }
}

/// Bytes of `code_page` as UTF-16.
pub fn cp_to_wide(code_page: u32, bytes: &[u8]) -> Vec<u16> {
    bytes.iter().map(|&byte| cp_unit(code_page, byte)).collect()
}

/// The best-fit mappings of `code_page` (`upper_half`'s code pages): the
/// ANSI ones from Microsoft's published tables, the OEM ones and 1253 as
/// measured on real Windows (no published table, #781; #915).
fn best_fits(code_page: u32) -> &'static [(u16, u8)] {
    match code_page {
        1250 => bestfit::BEST_FIT_1250,
        1251 => bestfit::BEST_FIT_1251,
        1253 => dbcs_tables::BEST_FIT_1253,
        437 => oem_bestfit::BEST_FIT_437,
        850 => oem_bestfit::BEST_FIT_850,
        852 => oem_bestfit::BEST_FIT_852,
        866 => oem_bestfit::BEST_FIT_866,
        _ => bestfit::BEST_FIT_1252,
    }
}

/// The byte Windows gives a UTF-16 unit in `code_page` by default
/// (WideCharToMultiByte without WC_NO_BEST_FIT_CHARS, RtlUnicodeToMultiByteN):
/// its own, else its best fit from Microsoft's table (ą as 'a' in 1252,
/// ä as 'a' in 1251, ∞ as '8'), #707. None: '?' (the default character).
pub fn cp_fit_byte(code_page: u32, unit: u16) -> Option<u8> {
    cp_byte(code_page, unit).or_else(|| {
        let table = best_fits(code_page);
        table.binary_search_by_key(&unit, |&(u, _)| u).ok().map(|index| table[index].1)
    })
}

/// UTF-16 as bytes of `code_page`, one for each unit, as Windows converts
/// text a program is given (WideCharToMultiByte with no flags,
/// RtlUnicodeToMultiByteN): a character the code page lacks as its best
/// fit (`cp_fit_byte`), else '?' (each half of a surrogate pair too).
pub fn wide_to_cp(code_page: u32, units: &[u16]) -> Vec<u8> {
    units.iter().map(|&unit| cp_fit_byte(code_page, unit).unwrap_or(b'?')).collect()
}

/// WideCharToMultiByte's flags.
pub const WC_DISCARDNS: u32 = 0x10;
pub const WC_SEPCHARS: u32 = 0x20;
pub const WC_DEFAULTCHAR: u32 = 0x40;
pub const WC_ERR_INVALID_CHARS: u32 = 0x80;
pub const WC_COMPOSITECHECK: u32 = 0x200;
pub const WC_NO_BEST_FIT_CHARS: u32 = 0x400;
/// ERROR_NO_UNICODE_TRANSLATION (ERROR_INVALID_FLAGS is CompareString's, #700).
const ERROR_NO_UNICODE_TRANSLATION: u32 = 1113;

/// The precomposed character of a letter and a combining mark, if
/// Unicode has one: its canonical composition (Uniscribe's shaping of a
/// letter with one mark, #829). WideCharToMultiByte composes with
/// Windows' own pairs, `composed`.
pub fn compose(base: u16, mark: u16) -> Option<u16> {
    bestfit::COMPOSE.binary_search_by_key(&(base, mark), |&(b, m, _)| (b, m)).ok().map(|index| bestfit::COMPOSE[index].2)
}

/// The character WC_COMPOSITECHECK makes of `base` and the nonspacing
/// `mark` after it, if Windows has one for the two; 0 for one that is
/// not known, which no code page here holds (`compose::COMPOSE`: every
/// BMP base with every mark, as measured on Windows, #838). Windows'
/// own pairs, not Unicode's: o and U+0338 are ø, Greek's tonos is
/// U+030D and not U+0301, and Unicode's later compositions are missing.
fn composed(base: u16, mark: u16) -> Option<u16> {
    compose::COMPOSE.binary_search_by_key(&(base, mark), |&(b, m, _)| (b, m)).ok().map(|index| compose::COMPOSE[index].2)
}

/// Whether WC_COMPOSITECHECK takes `unit` for a nonspacing mark
/// (`compose::NONSPACING`: every BMP unit as measured on Windows, #838:
/// the combining marks of many scripts, the kana's voicing marks, the
/// variation selectors; not the Unicode marks Windows' table is older
/// than).
fn nonspacing(unit: u16) -> bool {
    compose::NONSPACING
        .binary_search_by(|&(first, last)| if unit < first { core::cmp::Ordering::Greater } else if unit > last { core::cmp::Ordering::Less } else { core::cmp::Ordering::Equal })
        .is_ok()
}

/// What MultiByteToWideChar's MB_COMPOSITE takes the character `unit`
/// apart into, if anything: its letter and marks (é as e and U+0301, ø
/// as o and U+0338, Ậ's â as a, U+0302 and U+0323 stay two characters'
/// worth), as measured on Windows for every character of 38 code pages
/// (`compose::DECOMPOSE`, #838).
fn decomposed(unit: u16) -> Option<&'static [u16]> {
    let index = compose::DECOMPOSE.binary_search_by_key(&unit, |&(u, _)| u).ok()?;
    let units = &compose::DECOMPOSE[index].1;
    Some(&units[..units.iter().position(|&u| u == 0).unwrap_or(units.len())])
}

/// MultiByteToWideChar's MB_COMPOSITE of `units` (a code page's text
/// converted): each character Windows takes apart as its letter and
/// marks, and how many units the last character became (1 when it is
/// kept whole), which is what a buffer too small may cut (#838).
pub fn to_composite(units: &[u16]) -> (Vec<u16>, usize) {
    let mut out = Vec::with_capacity(units.len() + 8);
    let mut last = 1;
    for &unit in units {
        match decomposed(unit) {
            Some(parts) => {
                out.extend_from_slice(parts);
                last = parts.len();
            }
            None => {
                out.push(unit);
                last = 1;
            }
        }
    }
    (out, last)
}

/// WideCharToMultiByte's conversion of `units` to `code_page` (as the
/// program named it: CP_UTF8, or one `named_code_page` takes) with
/// `flags` and the program's default character (`lpDefaultChar`): the
/// bytes and whether a character became the default one
/// (`lpUsedDefaultChar`), or the error (#707). As measured on Windows
/// Server 2025 (10.0.26100.34034; WCTOMB.EXE in the windows-oracle runs
/// 50305170450, 50307884638 and 50309333321; the first the same on
/// Server 2022), #823:
/// - a character the code page lacks is its best fit, unless
///   WC_NO_BEST_FIT_CHARS, else the default character ('?' or the
///   program's), and only then is the default character "used": ¿ to
///   1250's '?' is, a '?' given is not;
/// - WC_COMPOSITECHECK makes a character and the nonspacing mark after
///   it the one character Windows has for the two (`composed`), which is
///   then converted as any character (é as 1252's own, ż as its best fit
///   'z', й or ż without best fits as the default character), whatever
///   WC_SEPCHARS, WC_DISCARDNS and WC_DEFAULTCHAR say. Only the first
///   mark, and only the mark right after the character: a second mark is
///   left over even where the two would compose again, and a mark after
///   one that composes with nothing is too. Those three flags are for
///   the marks left over (after a character with no such pair, a second
///   mark, a mark with no character before it): WC_DISCARDNS drops them,
///   else WC_DEFAULTCHAR makes the character and its marks one default
///   character, else (WC_SEPCHARS, the default) each mark is converted on
///   its own. WC_DISCARDNS wins over WC_DEFAULTCHAR, and that over
///   WC_SEPCHARS (compose-windows.txt's F lines with the flags together,
///   #838). Each UTF-16 unit is a character here: a mark after a
///   surrogate pair goes with the pair's second unit;
/// - WC_SEPCHARS, WC_DISCARDNS and WC_DEFAULTCHAR without
///   WC_COMPOSITECHECK, WC_ERR_INVALID_CHARS in any code page but UTF-8,
///   and other flags: ERROR_INVALID_FLAGS;
/// - UTF-8 takes all of these flags and heeds only WC_ERR_INVALID_CHARS,
///   with which a lone surrogate is ERROR_NO_UNICODE_TRANSLATION (else
///   U+FFFD); nothing is composed. Its default character and "used" are
///   allowed and say whether a U+FFFD was put in.
pub fn wide_to_multibyte(code_page: u32, flags: u32, units: &[u16], default: Option<u8>) -> Result<(Vec<u8>, bool), u32> {
    let composing = WC_DISCARDNS | WC_SEPCHARS | WC_DEFAULTCHAR;
    if flags & !(composing | WC_ERR_INVALID_CHARS | WC_COMPOSITECHECK | WC_NO_BEST_FIT_CHARS) != 0 {
        return Err(ERROR_INVALID_FLAGS);
    }
    if code_page == CP_UTF8 {
        let mut bytes = Vec::with_capacity(units.len());
        let mut used = false;
        for decoded in char::decode_utf16(units.iter().copied()) {
            let c = match decoded {
                Ok(c) => c,
                Err(_) if flags & WC_ERR_INVALID_CHARS != 0 => return Err(ERROR_NO_UNICODE_TRANSLATION),
                Err(_) => {
                    used = true;
                    char::REPLACEMENT_CHARACTER
                }
            };
            let mut buffer = [0; 4];
            bytes.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
        }
        return Ok((bytes, used));
    }
    if flags & WC_ERR_INVALID_CHARS != 0 || (flags & composing != 0 && flags & WC_COMPOSITECHECK == 0) {
        return Err(ERROR_INVALID_FLAGS);
    }
    let double = dbcs(code_page);
    let code_page = named_code_page(code_page);
    let default = default.unwrap_or(b'?');
    // The unit's byte, if it is a good one: its own, or (without
    // WC_NO_BEST_FIT_CHARS) its best fit other than the default character.
    // In a double-byte code page (#934): its one or two bytes
    // (`Dbcs::bytes_of`).
    let good = |unit: u16| -> Option<u16> {
        if let Some(table) = double {
            return table.bytes_of(unit, flags & WC_NO_BEST_FIT_CHARS != 0);
        }
        let byte = cp_fit_byte(code_page, unit)?;
        (cp_unit(code_page, byte) == unit || (flags & WC_NO_BEST_FIT_CHARS == 0 && byte != b'?')).then_some(u16::from(byte))
    };
    let mut bytes = Vec::with_capacity(units.len());
    let mut used = false;
    let convert = |bytes: &mut Vec<u8>, used: &mut bool, unit: u16| match good(unit) {
        Some(byte) => dbcs::push(bytes, byte),
        None => {
            bytes.push(default);
            *used = true;
        }
    };
    if flags & WC_COMPOSITECHECK == 0 {
        for &unit in units {
            convert(&mut bytes, &mut used, unit);
        }
        return Ok((bytes, used));
    }
    let mut index = 0;
    while index < units.len() {
        // A character (none when a mark comes first), with the mark after
        // it when Windows has a character for the two. Only that one: a
        // second mark is left over even where the two compose again (a,
        // a circumflex and an acute are â and an acute, not ấ).
        let mut letter = None;
        let mut unknown = false;
        if !nonspacing(units[index]) {
            let mut letter_unit = units[index];
            index += 1;
            if let Some(next) = units.get(index).filter(|&&mark| nonspacing(mark)).and_then(|&mark| composed(letter_unit, mark)) {
                // (0: a character no code page here has.)
                letter_unit = next;
                unknown = next == 0;
                index += 1;
            }
            letter = Some(letter_unit);
        }
        // The marks left over.
        let left = index;
        while units.get(index).is_some_and(|&unit| nonspacing(unit)) {
            index += 1;
        }
        if left != index && flags & (WC_DEFAULTCHAR | WC_DISCARDNS) == WC_DEFAULTCHAR {
            bytes.push(default);
            used = true;
            continue;
        }
        match letter {
            Some(_) if unknown => {
                bytes.push(default);
                used = true;
            }
            Some(letter) => convert(&mut bytes, &mut used, letter),
            None => {}
        }
        if flags & WC_DISCARDNS == 0 {
            for &mark in &units[left..index] {
                convert(&mut bytes, &mut used, mark);
            }
        }
    }
    Ok((bytes, used))
}

/// The ANSI code page of a language (a LANGID, or an LCID's low word), as
/// LOCALE_IDEFAULTANSICODEPAGE gives it: 1250 for Central European
/// languages, 1251 for Cyrillic ones, 1252 for the rest OTW knows.
pub fn code_page_of_language(langid: u32) -> u32 {
    match langid & 0x3FF {
        // Czech, Hungarian, Polish, Romanian, Croatian (and Serbian and
        // Bosnian in Latin), Slovak, Albanian, Slovenian.
        0x05 | 0x0E | 0x15 | 0x18 | 0x1A | 0x1B | 0x1C | 0x24 => 1250,
        // Bulgarian, Russian, Ukrainian, Belarusian, Macedonian, Kazakh,
        // Kyrgyz, Tatar, Mongolian.
        0x02 | 0x19 | 0x22 | 0x23 | 0x2F | 0x3F | 0x40 | 0x44 | 0x50 => 1251,
        _ => 1252,
    }
}

/// CharToOemA: ANSI text in the OEM code page, as Windows converts it
/// (through UTF-16, `wide_to_oem`, #787, #781).
pub fn ansi_to_oem(bytes: &[u8]) -> Vec<u8> {
    wide_to_oem(&cp_to_wide(ACP, bytes))
}

/// CharToOemW: UTF-16 text in the OEM code page. As measured on Windows
/// (#781): a character the code page lacks is its best fit, as
/// WideCharToMultiByte's, else '_' (not WideCharToMultiByte's '?': € and
/// 中 are '_').
pub fn wide_to_oem(units: &[u16]) -> Vec<u8> {
    units.iter().map(|&unit| cp_fit_byte(OEMCP, unit).unwrap_or(b'_')).collect()
}

/// OemToCharA: OEM text in the ANSI code page (a character Windows-1252
/// lacks as its best fit: ╔ as '+'). The control bytes stay themselves,
/// but three whose glyphs Windows-1252 has or nearly has: 0x0F (☼) is ¤,
/// 0x14 is ¶ and 0x15 is §; 0x07 (•) and 0x7F (⌂) stay. Every byte
/// measured on Windows Server 2025 (10.0.26100.34034, windows-oracle run
/// 50305170450, oemfit.py's chartooem.txt; the same on Server 2022), #826.
pub fn oem_to_ansi(bytes: &[u8]) -> Vec<u8> {
    bytes
        .iter()
        .map(|&byte| match byte {
            0x0F => 0xA4,
            0x14 => 0xB6,
            0x15 => 0xA7,
            _ => cp_fit_byte(ACP, cp_unit(OEMCP, byte)).unwrap_or(b'?'),
        })
        .collect()
}

/// OemToCharW: OEM text in UTF-16, the bytes 0x01-0x1F and 0x7F as the
/// characters they are drawn as (☺ for 0x01, ⌂ for 0x7F), as
/// MultiByteToWideChar with MB_USEGLYPHCHARS and as Windows gives them
/// (`cp_glyph_unit`, #826).
pub fn oem_to_wide(bytes: &[u8]) -> Vec<u16> {
    bytes.iter().map(|&byte| cp_glyph_unit(OEMCP, byte)).collect()
}

/// The OEM code page of a language (LOCALE_IDEFAULTCODEPAGE): 852 for
/// Central European languages, 866 for Cyrillic ones, 437 for English
/// (United States), 850 for the other Western ones (English (United
/// Kingdom), German, French, ...), as Windows gives them.
pub fn oem_code_page_of_language(langid: u32) -> u32 {
    match code_page_of_language(langid) {
        1250 => 852,
        1251 => 866,
        _ if langid & 0xFFFF == 0x0409 => OEMCP,
        _ => 850,
    }
}

/// The character set (LOGFONT, WM_INPUTLANGCHANGE) of a code page:
/// EASTEUROPE_CHARSET (238) for 1250, RUSSIAN_CHARSET (204) for 1251,
/// ANSI_CHARSET (0) for 1252.
pub fn charset_of_code_page(code_page: u32) -> u32 {
    match code_page {
        1250 => 238,
        1251 => 204,
        _ => 0,
    }
}

/// The code page a MultiByteToWideChar or WideCharToMultiByte call names:
/// CP_OEMCP (1) as the OEM code page (437), CP_ACP (0), CP_THREAD_ACP (3)
/// and code pages OTW lacks as the ANSI one; 1250, 1251, 1252, 1253 and
/// the OEM code pages 437, 850, 852 and 866 as themselves (#787, #915).
/// (The double-byte ones, `dbcs`, are asked for before this.)
pub fn named_code_page(code_page: u32) -> u32 {
    match code_page {
        1250 | 1251 | 1252 | 1253 | 437 | 850 | 852 | 866 => code_page,
        1 => OEMCP,
        _ => ACP,
    }
}

/// The code page of a character set (`charset_of_code_page`'s other way).
pub fn code_page_of_charset(charset: u32) -> u32 {
    match charset {
        238 => 1250,
        204 => 1251,
        _ => ACP,
    }
}

/// The code page a program's typed characters are in: its input
/// language's (the keyboard layout's), as Windows converts WM_CHAR for an
/// ANSI window (Wine's `get_input_codepage`, #696).
pub fn input_code_page(ctx: &ApiContext) -> u32 {
    code_page_of_language(crate::win32::kbdapi::layout(ctx) & 0xFFFF)
}

/// Symbols the shell and programs use as labels (Notepad++'s menu bar
/// buttons, arrows): (character, byte). They are not in the code page
/// (programs get Windows-1252 whole, #695): OTW keeps them, in text it
/// holds as ANSI for itself (a menu's, a title, the shell's), at control
/// bytes no text draws, and the built-in font draws them there.
pub const SYMBOLS: [(u16, u8); 12] = [
    (0x25BC, 0x0E), // ▼
    (0x25B2, 0x0F), // ▲
    (0x2715, 0x10), // ✕
    (0x2716, 0x11), // ✖
    (0x274C, 0x12), // ❌
    (0x2795, 0x13), // ➕
    (0xFF0B, 0x14), // ＋
    (0x25B6, 0x15), // ▶
    (0x25C0, 0x16), // ◀
    (0x25CF, 0x17), // ●
    (0x02C4, 0x18), // ˄
    (0x02C5, 0x19), // ˅
];

/// The first and last byte `SYMBOLS` take.
pub const SYMBOL_BYTES: core::ops::RangeInclusive<u8> = 0x0E..=0x19;

/// MultiByteToWideChar's code page for UTF-8, and the flag that makes an
/// invalid sequence an error (ERROR_NO_UNICODE_TRANSLATION) instead of
/// U+FFFD; the only flag UTF-8 takes (any other: ERROR_INVALID_FLAGS).
pub const CP_UTF8: u32 = 65001;

/// The most characters a text copied between a W function and its ANSI
/// version has room for: 32768, a path's limit and more than any window
/// text. The program's count may be anything; Windows writes only what
/// the text needs, and OTW's copy is not made gigabytes long for it
/// (#348).
pub const TEXT_LARGEST: u32 = 32768;
pub const MB_ERR_INVALID_CHARS: u32 = 8;

/// UTF-8 as UTF-16, as MultiByteToWideChar(CP_UTF8) converts it, and
/// whether it was all valid: each invalid sequence (a stray continuation
/// byte, a sequence cut short, an overlong form, a surrogate, past
/// U+10FFFF) is one U+FFFD. Shared by the call with the process's lock and
/// the one without it (`lockless`), so the two cannot differ.
pub fn utf8_to_wide(bytes: &[u8]) -> (Vec<u16>, bool) {
    match core::str::from_utf8(bytes) {
        Ok(text) => (text.encode_utf16().collect(), true),
        Err(_) => (String::from_utf8_lossy(bytes).encode_utf16().collect(), false),
    }
}

/// UTF-16 as the ANSI text OTW holds for itself (a W function's
/// arguments to the A one, a menu's or window's text, the shell's): the
/// code page, with `SYMBOLS` at their bytes, '?' for what it lacks; a
/// byte-order mark left out. What a program is given converts with
/// `wide_to_cp` instead.
pub fn wide_to_ansi(units: &[u16]) -> Vec<u8> {
    units
        .iter()
        .filter(|&&unit| unit != 0xFEFF) // byte-order mark / zero-width no-break space
        .map(|&unit| match held_byte(unit) {
            Some(byte) => byte,
            None => {
                if std::env::var_os("OTW_TRACE_UNMAPPED").is_some() {
                    eprintln!("[unicode] no ANSI form for U+{unit:04X}");
                }
                b'?'
            }
        })
        .collect()
}

/// A unit's byte in the ANSI text OTW holds: the code page's, else a
/// symbol's (`SYMBOLS`).
fn held_byte(unit: u16) -> Option<u8> {
    cp_byte(ACP, unit).or_else(|| SYMBOLS.iter().find(|(c, _)| *c == unit).map(|(_, b)| *b))
}

/// UTF-16 text as ANSI with one byte for each unit (a character the code
/// page lacks, each half of a surrogate pair, a byte-order mark: '?'), as
/// OTW holds it (`wide_to_ansi`): a list item's, what the built-in font
/// draws of a control's text, whose offsets are its UTF-16 text's (#668).
pub fn ansi_per_unit(units: &[u16]) -> Vec<u8> {
    units.iter().map(|&unit| ansi_byte(unit)).collect()
}

/// A UTF-16 unit's byte in the ANSI text OTW holds ('?' if it has none).
pub fn ansi_byte(unit: u16) -> u8 {
    held_byte(unit).unwrap_or(b'?')
}

/// A window's UTF-16 text as the ANSI text WM_GETTEXT gives (GetWindowTextA),
/// one byte for each unit: as `ansi_per_unit`, but a character the code
/// page lacks as its best fit, as Windows' RtlUnicodeToMultiByteN gives it
/// (#707). OTW's symbols keep their bytes (a W caller further out gets the
/// text whole, `wide_reply`).
pub fn fit_per_unit(units: &[u16]) -> Vec<u8> {
    units.iter().map(|&unit| held_byte(unit).or_else(|| cp_fit_byte(ACP, unit)).unwrap_or(b'?')).collect()
}

/// The UTF-16 unit a WM_CHAR's wParam is inside OTW: a UTF-16 unit (the
/// keyboard's, a Unicode window's), but 0x80 to 0x9F, which are no
/// characters in Unicode, as the code page's bytes (an ANSI program's
/// euro sign, its curly quotes), #668, #676.
pub fn char_unit(wparam: u32) -> u16 {
    char_unit_in(wparam, ACP)
}

/// `char_unit` with the bytes in `code_page` (the input code page).
pub fn char_unit_in(wparam: u32, code_page: u32) -> u16 {
    let unit = wparam as u16;
    if (0x80..=0x9F).contains(&unit) {
        cp_unit(code_page, unit as u8)
    } else {
        unit
    }
}

/// The UTF-16 unit of a character message an ANSI built-in control gets
/// (an EDIT made by CreateWindowExA): a byte in the input code page
/// `code_page` (what GetMessageA gave the program's loop: Polish's 0xB9
/// is ą), a unit above 0xFF as it is (a W function's), as Wine's EDIT
/// converts it (#696).
pub fn ansi_window_char(wparam: u32, code_page: u32) -> u16 {
    match wparam {
        0x80..=0xFF => cp_unit(code_page, wparam as u8),
        _ => wparam as u16,
    }
}

/// The character in a WM_CHAR to built-in window `hwnd`: `ansi_window_char`
/// for an ANSI one, `char_unit_in` for a Unicode one, in the program's
/// input code page.
pub fn window_char(ctx: &ApiContext, hwnd: u32, wparam: u32) -> u16 {
    let code_page = input_code_page(ctx);
    let wide = ctx.shared.borrow().gui.window(hwnd).is_none_or(|w| w.wide_created);
    if wide {
        char_unit_in(wparam, code_page)
    } else {
        ansi_window_char(wparam, code_page)
    }
}

/// A message's wParam as a message loop's GetMessage or PeekMessage
/// gives it: a character message's in the input code page `code_page` to
/// the A function (U+2019 as 0x92, Polish's ą as 0xB9 in Windows-1250, a
/// character it lacks as its best fit or '?', #707) and as UTF-16 to the W one (an ANSI
/// program's posted 0x92 as U+2019), as Windows converts it when the
/// message is fetched (#691, #696). Other messages keep theirs.
pub fn fetched_wparam(msg: u32, wparam: u32, wide: bool, code_page: u32) -> u32 {
    if !is_char_message(msg) || wparam > 0xFFFF {
        wparam
    } else if wide {
        u32::from(char_unit_in(wparam, code_page))
    } else {
        ansi_char_in(wparam, code_page)
    }
}

/// WM_MENUCHAR: a character typed in a menu that matched no item's
/// mnemonic, in the low word of its wParam.
pub const WM_MENUCHAR: u32 = 0x0120;

/// WM_MENUCHAR's wParam as a window procedure gets it: the character (low
/// word) as UTF-16 to a Unicode one (`wide`), in the code page to an ANSI
/// one, the menu's flags (high word) as they are (#771).
pub fn menuchar_wparam(wparam: u32, wide: bool) -> u32 {
    let unit = wparam & 0xFFFF;
    let converted = if wide { u32::from(char_unit(unit)) } else { ansi_char(unit) };
    (wparam & 0xFFFF_0000) | converted
}

/// WM_CHAR, WM_DEADCHAR, WM_SYSCHAR and WM_SYSDEADCHAR: the messages
/// whose wParam is a character.
pub fn is_char_message(msg: u32) -> bool {
    matches!(msg, 0x0102 | 0x0103 | 0x0106 | 0x0107)
}

/// A character message's wParam as an ANSI window procedure gets it: the
/// character in Windows-1252, its best fit or '?' if it lacks it (each
/// half of a surrogate pair: '?'), as Windows converts it (#676, #707).
pub fn ansi_char(wparam: u32) -> u32 {
    ansi_char_in(wparam, ACP)
}

/// `ansi_char` in `code_page`, the input code page: what Windows'
/// WideCharToMultiByte(input code page) of the character gives (Wine's
/// `map_wparam_WtoA`, #696), best fit included: ż typed under a US layout
/// reaches an ANSI program as 'z' (#707). A byte stays a byte (a character a program
/// posted with its own; the keyboard's below 0x100 are Latin-1's, which
/// the layouts type only where their code page has them too: Polish's
/// ó is 0xF3 in both).
pub fn ansi_char_in(wparam: u32, code_page: u32) -> u32 {
    if wparam > 0xFFFF || wparam < 0x80 {
        return wparam;
    }
    if wparam <= 0xFF {
        // (A byte of the code page; 0x80-0x9F as one, the others too.)
        return wparam;
    }
    u32::from(cp_fit_byte(code_page, wparam as u16).unwrap_or(b'?'))
}

/// Whether `units` say more than their ANSI form `ansi` does (characters
/// the code page lacks).
fn says_more(ansi: &[u8], units: &[u16]) -> bool {
    cp_to_wide(ACP, ansi) != units
}

/// The UTF-16 text a W function or message passes on as `ansi` to an
/// ANSI one, while that call lasts (`ApiContext`'s `wide_arg`): what an
/// EDIT control given `ansi` by WM_SETTEXT or EM_REPLACESEL keeps
/// (#668). None: `ansi` is all there is.
pub fn wide_arg(ctx: &ApiContext, ansi: &[u8]) -> Option<Vec<u16>> {
    let shared = ctx.shared.borrow();
    shared.gui.wide_arg.as_ref().filter(|(a, _)| a == ansi).map(|(_, units)| units.clone())
}

/// The text `ansi` a window is given (WM_SETTEXT, LB_ADDSTRING...) as
/// UTF-16: a W caller's whole (`wide_arg`), else through the code page.
pub fn text_units(ctx: &ApiContext, ansi: &[u8]) -> Vec<u16> {
    text_units_in(ctx, ansi, ACP)
}

/// `text_units` with a program's text in `code_page` (an ANSI EDIT's,
/// #696).
pub fn text_units_in(ctx: &ApiContext, ansi: &[u8], code_page: u32) -> Vec<u16> {
    wide_arg(ctx, ansi).unwrap_or_else(|| cp_to_wide(code_page, ansi))
}

/// A window's title (kept as a string) as UTF-16 with one unit for each
/// byte of its ANSI form (`string_to_ansi`): without byte-order marks.
pub fn title_units(title: &str) -> Vec<u16> {
    title.encode_utf16().filter(|&unit| unit != 0xFEFF).collect()
}

/// Offer `units` (passed on as `ansi`) as `wide_arg` for a call; what to
/// put back after it (`restore_wide_arg`). An offer of the same ANSI text
/// made further out stays: it is the original, this perhaps a copy that
/// went through the code page already.
fn offer_wide_arg(ctx: &ApiContext, ansi: &[u8], units: &[u16]) -> Option<Option<(Vec<u8>, Vec<u16>)>> {
    let mut shared = ctx.shared.borrow_mut();
    if !says_more(ansi, units) || shared.gui.wide_arg.as_ref().is_some_and(|(a, _)| a == ansi) {
        return None;
    }
    Some(shared.gui.wide_arg.replace((ansi.to_vec(), units.to_vec())))
}

fn restore_wide_arg(ctx: &ApiContext, previous: Option<Option<(Vec<u8>, Vec<u16>)>>) {
    if let Some(previous) = previous {
        ctx.shared.borrow_mut().gui.wide_arg = previous;
    }
}

/// Run `call` with `units` offered as what `ansi` says in UTF-16
/// (`wide_arg`): a control passing text on to another window of its own
/// (a combo box to its edit and list, #861) passes it whole.
pub fn with_text<R>(ctx: &ApiContext, ansi: &[u8], units: &[u16], call: impl FnOnce() -> R) -> R {
    let offered = offer_wide_arg(ctx, ansi, units);
    let result = call();
    restore_wide_arg(ctx, offered);
    result
}

/// A window answered WM_GETTEXT or EM_GETLINE with `ansi`, which is
/// `units` in UTF-16: a W caller it goes back to gets `units` (#668).
pub fn wide_reply(ctx: &ApiContext, ansi: &[u8], units: &[u16]) {
    ctx.shared.borrow_mut().gui.wide_reply = says_more(ansi, units).then(|| (ansi.to_vec(), units.to_vec()));
}

/// The UTF-16 form of `ansi`, an answer just read back: the one the
/// window gave (`wide_reply`) when it is that text, else the code page's.
fn reply_units(ctx: &ApiContext, ansi: &[u8]) -> Vec<u16> {
    match ctx.shared.borrow_mut().gui.wide_reply.take() {
        Some((a, units)) if a == ansi => units,
        _ => ansi_to_wide(ansi),
    }
}

/// ANSI text (Windows-1252, with OTW's symbols) as a Rust string.
pub fn ansi_to_string(bytes: &[u8]) -> String {
    String::from_utf16_lossy(&ansi_to_wide(bytes))
}

/// A Rust string as Windows gives it to a program in the ANSI code page
/// (RtlUnicodeToMultiByteN: GetCommandLineA, the A file and registry
/// functions): a character the code page lacks as its best fit, else '?'
/// (`wide_to_cp`), #707.
pub fn string_to_cp(text: &str) -> Vec<u8> {
    wide_to_cp(ACP, &text.encode_utf16().collect::<Vec<_>>())
}

/// `text` in the ANSI code page when the code page says all of it (its
/// bytes read back as `text`), else None: for a file or structure that
/// holds text in the code page or, when that would lose some, in UTF-16
/// (an INI file, a STRRET, #728, #703). OTW's symbols are no program's
/// characters: text with them is not said by the code page (#777).
pub fn string_to_cp_exact(text: &str) -> Option<Vec<u8>> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let bytes = wide_to_cp(ACP, &units);
    (cp_to_wide(ACP, &bytes) == units).then_some(bytes)
}

/// A Rust string as the ANSI text OTW holds for itself (`wide_to_ansi`:
/// OTW's symbols at their bytes, '?' for what the code page lacks). Text
/// a program is given converts with `string_to_cp` (#707, #777).
pub fn string_to_ansi(text: &str) -> Vec<u8> {
    wide_to_ansi(&text.encode_utf16().collect::<Vec<_>>())
}

/// The ANSI text OTW holds as UTF-16 (`wide_to_ansi`'s other way): the
/// code page, with `SYMBOLS` at their bytes. A program's text converts
/// with `cp_to_wide` instead.
pub fn ansi_to_wide(bytes: &[u8]) -> Vec<u16> {
    bytes
        .iter()
        .map(|&byte| match SYMBOL_BYTES.contains(&byte) {
            true => SYMBOLS[usize::from(byte - SYMBOL_BYTES.start())].0,
            false => cp_unit(ACP, byte),
        })
        .collect()
}

/// Read a NUL-terminated UTF-16 string (at most 32K characters).
pub fn read_wstr(memory: &mut dyn GuestMemory, va: u32) -> Vec<u16> {
    let mut units = Vec::new();
    if va == 0 {
        return units;
    }
    let mut offset = 0u32;
    while units.len() < 32768 {
        let Some(bytes) = memory.read_bytes(va.wrapping_add(offset), 64) else {
            break;
        };
        for pair in bytes.chunks_exact(2) {
            let unit = u16::from_le_bytes([pair[0], pair[1]]);
            if unit == 0 {
                return units;
            }
            units.push(unit);
        }
        offset += 64;
    }
    units
}

/// Read a NUL-terminated UTF-16 string of any length (a document an
/// EDIT is handed with EM_SETHANDLE, #678), a page at a time: no page past
/// the string's own is read.
pub fn read_long_wstr(memory: &mut dyn GuestMemory, va: u32) -> Vec<u16> {
    const LIMIT: u32 = 1 << 28;
    let mut units = Vec::new();
    if va == 0 {
        return units;
    }
    let mut odd: Option<u8> = None;
    let mut offset = 0u32;
    while offset < LIMIT {
        let at = va.wrapping_add(offset);
        let chunk = 0x1000 - (at & 0xFFF);
        let Some(bytes) = memory.read_bytes(at, chunk as usize) else {
            break;
        };
        let mut bytes = bytes.as_slice();
        if let Some(low) = odd.take() {
            let Some((&high, rest)) = bytes.split_first() else { break };
            let unit = u16::from_le_bytes([low, high]);
            if unit == 0 {
                return units;
            }
            units.push(unit);
            bytes = rest;
        }
        for pair in bytes.chunks(2) {
            if pair.len() == 1 {
                odd = Some(pair[0]);
                break;
            }
            let unit = u16::from_le_bytes([pair[0], pair[1]]);
            if unit == 0 {
                return units;
            }
            units.push(unit);
        }
        offset = offset.wrapping_add(chunk);
    }
    units
}

fn read_wide_n(memory: &mut dyn GuestMemory, va: u32, count: usize) -> Vec<u16> {
    memory
        .read_bytes(va, count.min(32768) * 2)
        .unwrap_or_default()
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect()
}

/// Write UTF-16 units, followed by a NUL when `nul`.
pub fn write_wide(memory: &mut dyn GuestMemory, va: u32, units: &[u16], nul: bool) {
    let mut bytes: Vec<u8> = units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
    if nul {
        bytes.extend_from_slice(&[0, 0]);
    }
    let _ = memory.write_bytes(va, &bytes);
}

/// Copy an ANSI string to a UTF-16 buffer of `capacity` characters
/// (including the NUL), truncating like Win32.
fn store_wide(memory: &mut dyn GuestMemory, va: u32, ansi: &[u8], capacity: u32) {
    if va == 0 || capacity == 0 {
        return;
    }
    let count = ansi.len().min(capacity as usize - 1);
    write_wide(memory, va, &ansi_to_wide(&ansi[..count]), true);
}

/// Guest heap blocks that live for one call.
#[derive(Default)]
struct Temps(Vec<u32>);

impl Temps {
    fn alloc(&mut self, ctx: &ApiContext, size: u32) -> u32 {
        let block = ctx.shared.borrow_mut().heap.alloc(size.max(4)).unwrap_or(0);
        if block != 0 {
            self.0.push(block);
        }
        block
    }

    fn bytes(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, bytes: &[u8]) -> u32 {
        let block = self.alloc(ctx, bytes.len() as u32 + 2);
        let _ = memory.write_bytes(block, bytes);
        let _ = memory.write_bytes(block + bytes.len() as u32, &[0, 0]);
        block
    }

    fn wide(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, units: &[u16]) -> u32 {
        let block = self.alloc(ctx, units.len() as u32 * 2 + 2);
        write_wide(memory, block, units, true);
        block
    }

    fn zeroed(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, size: u32) -> u32 {
        let block = self.alloc(ctx, size);
        if block != 0 {
            let _ = memory.fill_bytes(block, 0, size.max(4) as usize);
        }
        block
    }

    fn free(self, ctx: &ApiContext) {
        let shared = ctx.shared.borrow_mut();
        for block in self.0 {
            shared.heap.free(block);
        }
    }
}

/// A string argument (`LPCWSTR`) converted to an ANSI copy; resource and
/// atom names (`MAKEINTRESOURCE`) pass through.
fn ansi_arg(ctx: &ApiContext, memory: &mut dyn GuestMemory, temps: &mut Temps, va: u32) -> u32 {
    if va < 0x10000 {
        return va;
    }
    let text = wide_to_ansi(&read_wstr(memory, va));
    temps.bytes(ctx, memory, &text)
}

/// A path argument (`LPCWSTR`) as a copy in UTF-8, OTW's form of a
/// path, which the A function the W one calls takes as it is (the call is
/// OTW's own: `crt::PathText`, #706). Not through the code page: a name
/// with a character it lacks is still that name.
fn path_arg(ctx: &ApiContext, memory: &mut dyn GuestMemory, temps: &mut Temps, va: u32) -> u32 {
    if va < 0x10000 {
        return va;
    }
    let path = crate::win32::crt::wide_path(&read_wstr(memory, va));
    temps.bytes(ctx, memory, &path)
}

// ── Generic wrappers ────────────────────────────────────────────────────

/// How a W function's argument differs from its A function's.
#[derive(Clone, Copy, Debug)]
enum P {
    /// A NUL-terminated input string.
    In(usize),
    /// A NUL-terminated path, passed on in UTF-8 ([`path_arg`]).
    Path(usize),
    /// An input string of `count` characters (or NUL-terminated if -1).
    Counted(usize, usize),
    /// An output buffer whose size in characters is in another argument.
    Out(usize, usize),
}

/// What a W function becomes.
enum Plan {
    /// The A function with converted strings.
    Wrap(&'static str, &'static [P]),
    /// The same, for a W function taking more arguments than its A
    /// function (the extra ones are ignored).
    WrapN(&'static str, &'static [P], usize),
    /// Implemented here, taking this many stack arguments.
    Native(usize),
}

fn plan(name: &str) -> Option<Plan> {
    use P::*;
    use Plan::*;
    Some(match name {
        // KERNEL32
        // Paths pass in UTF-8, whole (#706).
        "CreateFileW" => Wrap("CreateFileA", &[Path(0)]),
        "DeleteFileW" => Wrap("DeleteFileA", &[Path(0)]),
        "CreateDirectoryW" => Wrap("CreateDirectoryA", &[Path(0)]),
        "SetCurrentDirectoryW" => Wrap("SetCurrentDirectoryA", &[Path(0)]),
        "GetCurrentDirectoryW" => Native(2),
        "GetDriveTypeW" => Wrap("GetDriveTypeA", &[In(0)]),
        "GetVolumeInformationW" => Wrap("GetVolumeInformationA", &[In(0), Out(1, 2), Out(6, 7)]),
        "OutputDebugStringW" => Wrap("OutputDebugStringA", &[In(0)]),
        "GlobalAddAtomW" => Wrap("GlobalAddAtomA", &[In(0)]),
        "GlobalFindAtomW" => Wrap("GlobalFindAtomA", &[In(0)]),
        "LoadLibraryW" => Wrap("LoadLibraryA", &[Path(0)]),
        "LoadLibraryExW" => Wrap("LoadLibraryExA", &[Path(0)]),
        "GetTempPathW" => Native(2),
        "GetModuleFileNameW" => Native(3),
        "GetModuleHandleW" => Wrap("GetModuleHandleA", &[Path(0)]),
        "MoveFileExW" => Wrap("MoveFileExA", &[Path(0), Path(1)]),
        // (from, to, progress routine, its data, flags): moved at once.
        "MoveFileWithProgressW" => WrapN("MoveFileA", &[Path(0), Path(1)], 5),
        "GetCompressedFileSizeW" | "SetPriorityClass" => Native(2),
        "FindFirstChangeNotificationW" => Native(3),
        "FindNextChangeNotification" | "FindCloseChangeNotification" => Native(1),
        "MoveFileW" => Wrap("MoveFileA", &[Path(0), Path(1)]),
        // (directory, prefix, unique, buffer of MAX_PATH characters)
        "GetTempFileNameW" => Native(4),
        "CopyFileW" => Wrap("CopyFileA", &[Path(0), Path(1)]),
        "FindResourceW" => Wrap("FindResourceA", &[In(1), In(2)]),
        "GetDateFormatW" => Wrap("GetDateFormatA", &[In(3), Out(4, 5)]),
        "GetTimeFormatW" => Wrap("GetTimeFormatA", &[In(3), Out(4, 5)]),
        "GetSystemDirectoryW" => Wrap("GetSystemDirectoryA", &[Out(0, 1)]),
        "GetWindowsDirectoryW" => Wrap("GetWindowsDirectoryA", &[Out(0, 1)]),
        "GetFileAttributesW" => Wrap("GetFileAttributesA", &[Path(0)]),
        "SetFileAttributesW" => Wrap("SetFileAttributesA", &[Path(0)]),
        "RemoveDirectoryW" => Wrap("RemoveDirectoryA", &[Path(0)]),
        "FindResourceExW" | "GetFullPathNameW" | "FindFirstFileW" | "FindNextFileW" | "GetFileAttributesExW"
        | "GetModuleHandleExW" | "GetModuleHandleExA" => Native(match name {
            "GetFullPathNameW" | "FindResourceExW" => 4,
            "FindFirstFileW" | "FindNextFileW" => 2,
            _ => 3,
        }),
        "lstrcmpW" | "lstrcmpiW" | "lstrcpyW" | "lstrcatW" => Native(2),
        "lstrcpynW" => Native(3),
        "GetCommandLineW" | "GetEnvironmentStringsW" => Native(0),
        "GetLogicalDriveStringsW" => Native(2),
        "FreeEnvironmentStringsW" | "GetStartupInfoW" | "GetVersionExW" | "GetVersionExA" => Native(1),
        "GetEnvironmentVariableW" | "GetEnvironmentVariableA" => Native(3),
        "SetEnvironmentVariableW" | "SetEnvironmentVariableA" => Native(2),
        "CompareStringW" | "LCMapStringW" | "CompareStringA" | "LCMapStringA" => Native(6),
        "GetStringTypeA" => Native(5),
        "GetStringTypeW" => Native(4),
        "FormatMessageW" => Native(7),
        "WinExec" => Native(2),
        // USER32
        "CreateWindowExW" => Wrap("CreateWindowExA", &[In(1), In(2)]),
        "SetWindowTextW" => Wrap("SetWindowTextA", &[In(1)]),
        "GetWindowTextW" => Wrap("GetWindowTextA", &[Out(1, 2)]),
        "GetWindowTextLengthW" => Wrap("GetWindowTextLengthA", &[]),
        "GetClassNameW" => Wrap("GetClassNameA", &[Out(1, 2)]),
        "SetDlgItemTextW" => Wrap("SetDlgItemTextA", &[In(2)]),
        "GetDlgItemTextW" => Wrap("GetDlgItemTextA", &[Out(2, 3)]),
        "SetPropW" => Wrap("SetPropA", &[In(1)]),
        "GetPropW" => Wrap("GetPropA", &[In(1)]),
        "RemovePropW" => Wrap("RemovePropA", &[In(1)]),
        "UnregisterClassW" => Wrap("UnregisterClassA", &[In(0)]),
        "RegisterWindowMessageW" => Wrap("RegisterWindowMessageA", &[In(0)]),
        "FindWindowW" => Wrap("FindWindowA", &[In(0), In(1)]),
        "WinHelpW" => Wrap("WinHelpA", &[In(1)]),
        "LoadIconW" => Wrap("LoadIconA", &[In(1)]),
        "LoadCursorW" => Wrap("LoadCursorA", &[In(1)]),
        "LoadCursorFromFileW" => Wrap("LoadCursorFromFileA", &[In(0)]),
        "LoadBitmapW" => Wrap("LoadBitmapA", &[In(1)]),
        "LoadImageW" => Wrap("LoadImageA", &[In(1)]),
        "LoadAcceleratorsW" => Wrap("LoadAcceleratorsA", &[In(1)]),
        "DrawTextW" => Wrap("DrawTextA", &[Counted(1, 2)]),
        "DrawTextExW" => Wrap("DrawTextExA", &[Counted(1, 2)]),
        "TabbedTextOutW" => Wrap("TabbedTextOutA", &[Counted(3, 4)]),
        "GetTabbedTextExtentW" => Wrap("GetTabbedTextExtentA", &[Counted(1, 2)]),
        "GetMessageW" => Wrap("GetMessageA", &[]),
        "PeekMessageW" => Wrap("PeekMessageA", &[]),
        "DispatchMessageW" => Wrap("DispatchMessageA", &[]),
        "PostMessageW" => Wrap("PostMessageA", &[]),
        "PostThreadMessageW" => Wrap("PostThreadMessageA", &[]),
        "IsDialogMessageW" => Wrap("IsDialogMessageA", &[]),
        "CallMsgFilterW" => Wrap("CallMsgFilterA", &[]),
        "GetWindowLongW" => Wrap("GetWindowLongA", &[]),
        "CopyAcceleratorTableW" => Wrap("CopyAcceleratorTableA", &[]),
        "TranslateAcceleratorW" => Wrap("TranslateAcceleratorA", &[]),
        "CharNextW" | "CharPrevW" => Native(if name == "CharNextW" { 1 } else { 2 }),
        "CharUpperW" | "CharLowerW" => Native(1),
        "SetWindowLongW" | "CallWindowProcW" | "DefWindowProcW" | "SendMessageW" | "SendDlgItemMessageW"
        | "RegisterClassW" | "RegisterClassExW" | "GetClassInfoW" | "GetClassInfoExW" | "CreateDialogIndirectParamW"
        | "SetWindowsHookExW" | "SystemParametersInfoW" | "GrayStringW" | "GetClassLongW" | "GetClassLongA"
        | "FindWindowExW" | "FindWindowExA" | "MonitorFromWindow" | "GetMonitorInfoW"
        | "GetMonitorInfoA" | "CopyIcon" | "DefDlgProcW" | "DialogBoxIndirectParamW" => Native(match name {
            "CallWindowProcW" | "SendDlgItemMessageW" | "CreateDialogIndirectParamW" | "DialogBoxIndirectParamW" => 5,
            "DefWindowProcW" | "SendMessageW" | "SetWindowsHookExW" | "SystemParametersInfoW" | "FindWindowExW"
            | "FindWindowExA" | "DefDlgProcW" => 4,
            "SetWindowLongW" | "GetClassInfoW" | "GetClassInfoExW" => 3,
            "GrayStringW" => 9,
            "GetClassLongW" | "GetClassLongA" | "MonitorFromWindow" | "GetMonitorInfoW" | "GetMonitorInfoA" => 2,
            _ => 1,
        }),
        // GDI32
        "TextOutW" => Wrap("TextOutA", &[Counted(3, 4)]),
        "GetTextExtentPoint32W" | "GetTextExtentPointW" => Wrap("GetTextExtentPoint32A", &[Counted(1, 2)]),
        "CreateDCW" => Wrap("CreateDCA", &[In(0), In(1), In(2)]),
        "CreateICW" => Wrap("CreateICA", &[In(0), In(1), In(2)]),
        // COMDLG32: CHOOSECOLOR holds no strings the dialog uses.
        "ChooseColorW" => Wrap("ChooseColorA", &[]),
        "CreateFontIndirectW" | "GetObjectW" | "EnumFontFamiliesExW" => {
            Native(if name == "CreateFontIndirectW" { 1 } else if name == "GetObjectW" { 3 } else { 5 })
        }
        // SHLWAPI
        "PathFindFileNameW" | "PathFindExtensionW" | "PathIsUNCW" | "PathStripToRootW" | "PathFileExistsW"
        | "PathRemoveFileSpecW" | "PathAddBackslashW" | "PathQuoteSpacesW" | "PathUnquoteSpacesW" => Native(1),
        "PathAppendW" | "PathCombineW" => Native(if name == "PathAppendW" { 2 } else { 3 }),
        // SHELL32
        "SHGetSpecialFolderLocation" | "SHGetPathFromIDListW" | "SHGetSpecialFolderPathW" | "SHBrowseForFolderW"
        | "ShellExecuteW" | "SHChangeNotify" | "SHGetFolderPathW" | "ILFree" => Native(match name {
            "SHGetSpecialFolderLocation" => 3,
            "SHGetPathFromIDListW" => 2,
            "SHGetSpecialFolderPathW" | "SHChangeNotify" => 4,
            "SHGetFolderPathW" => 5,
            "ShellExecuteW" => 6,
            _ => 1,
        }),
        // OLE32, OLEACC, WINSPOOL
        "CoCreateGuid" => Native(1),
        "LresultFromObject" | "CreateStdAccessibleObject" => Native(if name == "LresultFromObject" { 3 } else { 4 }),
        "OpenPrinterW" | "DocumentPropertiesW" => Native(if name == "OpenPrinterW" { 3 } else { 6 }),
        "GetDefaultPrinterW" => Native(2),
        "EnumPrintersW" => Native(7),
        // COMCTL32
        "InitCommonControlsEx" | "InitCommonControls" => Native(if name == "InitCommonControls" { 0 } else { 1 }),
        _ => return None,
    })
}

/// Argument count of a function implemented here (`None` if not).
pub fn arg_count(dll: &str, name: &str) -> Option<usize> {
    match plan(name)? {
        Plan::Wrap(a_name, _) => super::arg_count(dll, ImportName::named(a_name)),
        Plan::WrapN(a_name, _, count) => super::arg_count(dll, ImportName::named(a_name)).map(|_| count),
        Plan::Native(count) => Some(count),
    }
}

pub fn dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    dll: &str,
    name: &str,
    args: &[u32],
    caller: u32,
) -> Option<ApiOutcome> {
    let count = arg_count(dll, name)?;
    if args.len() < count {
        return None;
    }
    match plan(name)? {
        Plan::Wrap(a_name, params) | Plan::WrapN(a_name, params, _) => wrap(ctx, memory, dll, a_name, args, params, count, caller),
        Plan::Native(_) => native(ctx, memory, dll, name, args, count, caller),
    }
}

/// Call `a_name` with the converted arguments, then convert outputs back.
#[allow(clippy::too_many_arguments)]
fn wrap(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    dll: &str,
    a_name: &'static str,
    args: &[u32],
    params: &[P],
    count: usize,
    caller: u32,
) -> Option<ApiOutcome> {
    let mut temps = Temps::default();
    // The A function's arguments: on the stack (#394).
    let mut inline = [0u32; 16];
    let mut spilled: Vec<u32> = Vec::new();
    let a_args: &mut [u32] = if args.len() <= inline.len() {
        inline[..args.len()].copy_from_slice(args);
        &mut inline[..args.len()]
    } else {
        spilled.extend_from_slice(args);
        &mut spilled
    };
    let mut outputs = Vec::new();
    // Functions with a window's text: its UTF-16 form passes (#668).
    let keeps_wide = matches!(a_name, "SetWindowTextA" | "SetDlgItemTextA" | "GetWindowTextA" | "GetDlgItemTextA" | "CreateWindowExA");
    let mut offered = None;
    if keeps_wide {
        ctx.shared.borrow_mut().gui.wide_reply = None;
    }
    for param in params {
        // Parameters past the arguments the A function reads are absent.
        let highest = match *param {
            P::In(index) | P::Path(index) => index,
            P::Counted(index, length) | P::Out(index, length) => index.max(length),
        };
        if highest >= args.len() {
            continue;
        }
        match *param {
            P::In(index) if keeps_wide && args[index] >= 0x10000 && (a_name != "CreateWindowExA" || index == 2) => {
                // (A window's text: an EDIT keeps what the code page lacks.)
                let units = read_wstr(memory, args[index]);
                let ansi = wide_to_ansi(&units);
                a_args[index] = temps.bytes(ctx, memory, &ansi);
                offered = offer_wide_arg(ctx, &ansi, &units);
            }
            // LoadImageW's name with LR_LOADFROMFILE: a file's path.
            P::In(1) if a_name == "LoadImageA" && args.get(5).is_some_and(|flags| flags & 0x10 != 0) => {
                a_args[1] = path_arg(ctx, memory, &mut temps, args[1]);
            }
            P::In(index) => a_args[index] = ansi_arg(ctx, memory, &mut temps, args[index]),
            P::Path(index) => a_args[index] = path_arg(ctx, memory, &mut temps, args[index]),
            P::Counted(index, length) => {
                let va = args[index];
                if va >= 0x10000 {
                    let units = if args[length] as i32 >= 0 {
                        read_wide_n(memory, va, args[length] as usize)
                    } else {
                        read_wstr(memory, va)
                    };
                    a_args[index] = temps.bytes(ctx, memory, &wide_to_ansi(&units));
                }
            }
            P::Out(index, size) => {
                if args[index] != 0 {
                    // The program's count may be anything (#348): the ANSI
                    // copy has room for TEXT_LARGEST characters at most,
                    // and the ANSI function is told so.
                    let capacity = args[size].min(TEXT_LARGEST);
                    a_args[size] = capacity;
                    a_args[index] = temps.zeroed(ctx, memory, capacity + 1);
                    outputs.push((args[index], a_args[index], capacity));
                }
            }
        }
    }
    if a_name == "CreateWindowExA" {
        // (A Unicode window, #675: CreateWindowExA takes the mark.)
        ctx.shared.borrow_mut().gui.creating_wide = true;
    }
    if matches!(a_name, "GetMessageA" | "PeekMessageA") {
        // (A character message as UTF-16, #691: the A function takes it.)
        ctx.shared.borrow_mut().gui.fetching_wide = true;
    }
    let outcome = dispatch_with_memory(ctx, memory, dll, ImportName::named(a_name), a_args, caller);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.creating_wide = false;
        shared.gui.fetching_wide = false;
    }
    restore_wide_arg(ctx, offered);
    let mut outcome = outcome?;
    for (original, temp, capacity) in outputs {
        let ansi = read_cstr(memory, temp);
        if keeps_wide && original != 0 && capacity != 0 {
            let mut units = reply_units(ctx, &ansi);
            units.truncate(capacity as usize - 1);
            write_wide(memory, original, &units, true);
            continue;
        }
        store_wide(memory, original, &ansi, capacity);
    }
    temps.free(ctx);
    outcome.arg_count = count;
    Some(outcome)
}

/// Call the A function `a_name`, which gives a path in its argument
/// `buffer` (with room for as many bytes as its argument `size` says):
/// its value, and the path as UTF-16. The call is OTW's own, so the path
/// comes in UTF-8, whole (`crt::PathText`, #706); the buffer is OTW's,
/// with room for the longest.
#[allow(clippy::too_many_arguments)]
fn a_path_out(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    dll: &str,
    a_name: &'static str,
    args: &[u32],
    buffer: usize,
    size: Option<usize>,
    caller: u32,
) -> (u32, Vec<u16>) {
    let mut temps = Temps::default();
    let room = TEXT_LARGEST * 3 + 1;
    let block = temps.alloc(ctx, room);
    let _ = memory.write_bytes(block, &[0]);
    let mut a_args = args.to_vec();
    a_args[buffer] = block;
    if let Some(size) = size {
        a_args[size] = room;
    }
    let value = call_a(ctx, memory, dll, a_name, &a_args, caller);
    let path = crate::win32::crt::path_wide(&read_cstr(memory, block));
    temps.free(ctx);
    (value, path)
}

/// A path a W function gives in `buffer`, which has room for `capacity`
/// characters: its length when it fits (written, with its NUL), else the
/// room it needs, NUL included (nothing written), as GetCurrentDirectoryW,
/// GetTempPathW and GetFullPathNameW give it.
pub fn give_path(memory: &mut dyn GuestMemory, buffer: u32, capacity: u32, path: &[u16]) -> u32 {
    if buffer != 0 && (path.len() as u32) < capacity {
        write_wide(memory, buffer, path, true);
        path.len() as u32
    } else {
        path.len() as u32 + 1
    }
}

/// A WIN32_FIND_DATAW: the fields before the names (`head`, 44 bytes, as
/// WIN32_FIND_DATAA has them), the name (MAX_PATH characters) and its
/// alternate name (14).
pub fn find_data_wide(head: &[u8], name: &[u16], short: &[u16]) -> Vec<u8> {
    let mut data = head.to_vec();
    data.resize(44, 0);
    let mut names = [0u16; 274];
    let kept = name.len().min(259);
    names[..kept].copy_from_slice(&name[..kept]);
    let short = &short[..short.len().min(13)];
    names[260..260 + short.len()].copy_from_slice(short);
    data.extend(names.iter().flat_map(|unit| unit.to_le_bytes()));
    data
}

fn call_a(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    dll: &str,
    a_name: &'static str,
    args: &[u32],
    caller: u32,
) -> u32 {
    dispatch_with_memory(ctx, memory, dll, ImportName::named(a_name), args, caller)
        .map(|outcome| outcome.value)
        .unwrap_or(0)
}

fn set_last_error(ctx: &ApiContext, code: u32) {
    ctx.shared.borrow_mut().last_error = code;
}

/// Whether a window procedure expects UTF-16 messages.
pub fn is_unicode_proc(ctx: &ApiContext, proc_va: u32) -> bool {
    ctx.shared.borrow().gui.unicode_procs.contains(&proc_va)
}

pub fn mark_unicode(ctx: &ApiContext, proc_va: u32) {
    if proc_va != 0 && !ctx.procs.contains_key(&proc_va) {
        ctx.shared.borrow_mut().gui.unicode_procs.insert(proc_va);
    }
}

// ── Messages ────────────────────────────────────────────────────────────

const WM_CREATE: u32 = 0x0001;
const WM_SETTEXT: u32 = 0x000C;
const WM_GETTEXT: u32 = 0x000D;
const WM_SETTINGCHANGE: u32 = 0x001A;
const WM_NCCREATE: u32 = 0x0081;
const EM_GETLINE: u32 = 0x00C4;
const EM_REPLACESEL: u32 = 0x00C2;
const CB_GETLBTEXT: u32 = 0x0148;
const LB_GETTEXT: u32 = 0x0189;

/// List and combo box messages whose lParam is a string — unless the box is
/// owner-drawn without `HASSTRINGS`, when it is item data.
fn list_string_message(msg: u32) -> bool {
    matches!(msg, 0x143 | 0x14A | 0x14C | 0x14D | 0x158 | 0x180 | 0x181 | 0x18C | 0x18F | 0x1A2)
}

fn holds_strings(ctx: &ApiContext, hwnd: u32, msg: u32) -> bool {
    let style = ctx.shared.borrow().gui.window(hwnd).map(|w| w.style).unwrap_or(0);
    if msg < 0x180 {
        // CBS_OWNERDRAWFIXED/VARIABLE and CBS_HASSTRINGS
        style & 0x30 == 0 || style & 0x200 != 0
    } else {
        // LBS_OWNERDRAWFIXED/VARIABLE and LBS_HASSTRINGS
        style & 0x30 == 0 || style & 0x40 != 0
    }
}

/// Call `call` with a message's text converted: to UTF-16 when `to_wide`
/// (an ANSI message reaching a Unicode procedure), to ANSI otherwise.
#[allow(clippy::too_many_arguments)]
pub fn convert_message(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    to_wide: bool,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
    call: impl FnOnce(&mut dyn GuestMemory, u32, u32) -> u32,
) -> u32 {
    let mut temps = Temps::default();
    let read = |memory: &mut dyn GuestMemory, va: u32| -> Vec<u16> {
        if to_wide {
            ansi_to_wide(&read_cstr(memory, va))
        } else {
            read_wstr(memory, va)
        }
    };
    let result = if to_wide && is_char_message(msg) {
        // A character an ANSI caller gave in the code page reaches a
        // Unicode procedure as UTF-16 (#676), in the input code page
        // (#696); OTW's own are UTF-16 already.
        call(memory, u32::from(char_unit_in(wparam, input_code_page(ctx))), lparam)
    } else if to_wide && msg == WM_MENUCHAR {
        call(memory, menuchar_wparam(wparam, true), lparam)
    } else if lparam >= 0x10000
        && (matches!(msg, WM_SETTEXT | WM_SETTINGCHANGE | EM_REPLACESEL)
            || (list_string_message(msg) && holds_strings(ctx, hwnd, msg)))
    {
        let mut offered = None;
        let converted = if to_wide {
            // (The text's UTF-16 form, if a W caller further out gave it.)
            let ansi = read_cstr(memory, lparam);
            let units = wide_arg(ctx, &ansi).unwrap_or_else(|| ansi_to_wide(&ansi));
            temps.wide(ctx, memory, &units)
        } else {
            let units = read_wstr(memory, lparam);
            let ansi = wide_to_ansi(&units);
            offered = offer_wide_arg(ctx, &ansi, &units);
            temps.bytes(ctx, memory, &ansi)
        };
        let result = call(memory, wparam, converted);
        restore_wide_arg(ctx, offered);
        result
    } else if lparam != 0 && matches!(msg, WM_GETTEXT | EM_GETLINE | LB_GETTEXT | CB_GETLBTEXT) {
        let capacity = match msg {
            // (As many characters as a text may have here, #348.)
            WM_GETTEXT => wparam.min(TEXT_LARGEST),
            EM_GETLINE => memory.read_bytes(lparam, 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as u32).unwrap_or(0),
            _ => 1024,
        };
        let unit = if to_wide { 2 } else { 1 };
        let temp = temps.zeroed(ctx, memory, (capacity.max(1) + 1) * unit);
        if msg == EM_GETLINE {
            let _ = memory.write_bytes(temp, &(capacity as u16).to_le_bytes());
        }
        // (WM_GETTEXT: the count the copy has room for.)
        ctx.shared.borrow_mut().gui.wide_reply = None;
        let copied = call(memory, if msg == WM_GETTEXT { capacity } else { wparam }, temp);
        if to_wide {
            let units = read_wide_n(memory, temp, copied.min(capacity.max(1)) as usize);
            // (Best fit for what the code page lacks, #707.)
            let shown: Vec<u16> = units.iter().copied().filter(|&unit| unit != 0xFEFF).collect();
            let bytes = fit_per_unit(&shown);
            let mut out = bytes.clone();
            if msg != EM_GETLINE {
                out.push(0);
            }
            let _ = memory.write_bytes(lparam, &out);
            // (A W caller further out gets the UTF-16 text whole.)
            wide_reply(ctx, &bytes, &units);
        } else {
            let bytes = memory.read_bytes(temp, copied.min(capacity.max(1)) as usize).unwrap_or_default();
            // (The UTF-16 text the window gave, #668, #677.)
            let units = reply_units(ctx, &bytes);
            write_wide(memory, lparam, &units, msg != EM_GETLINE);
        }
        copied
    } else if lparam != 0 && matches!(msg, WM_CREATE | WM_NCCREATE) {
        // CREATESTRUCT (in the process's layout): lpszName and lpszClass,
        // fields 9 and 10.
        let layout = crate::win32::x64::CREATESTRUCT;
        let size = layout.size(memory.ptr_size() == 8) as usize;
        let block = memory.read_bytes(lparam, size).unwrap_or_else(|| vec![0; size]);
        let copy = temps.bytes(ctx, memory, &block);
        let view = crate::win32::x64::View::new(memory, &layout, copy);
        for index in [9, 10] {
            let va = view.get32(memory, index);
            if va >= 0x10000 {
                // (The title CreateWindowExW gave, whole, #677.)
                let text = if to_wide && index == 9 { text_units(ctx, &read_cstr(memory, va)) } else { read(memory, va) };
                let converted = if to_wide { temps.wide(ctx, memory, &text) } else { temps.bytes(ctx, memory, &wide_to_ansi(&text)) };
                view.set(memory, index, converted);
            }
        }
        call(memory, wparam, copy)
    } else {
        call(memory, wparam, lparam)
    };
    temps.free(ctx);
    result
}

/// Call a guest window or dialog procedure, giving a Unicode procedure its
/// messages' text as UTF-16.
pub fn call_proc(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    proc_va: u32,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> Option<u32> {
    if !is_unicode_proc(ctx, proc_va) {
        // (A character in the input code page, #676, #696; WM_MENUCHAR's
        // in its low word, #771.)
        let wparam = if is_char_message(msg) {
            ansi_char_in(wparam, input_code_page(ctx))
        } else if msg == WM_MENUCHAR {
            menuchar_wparam(wparam, false)
        } else {
            wparam
        };
        return program_text(ctx, memory, hwnd, msg, lparam, |memory, lparam| call_proc_as_is(ctx, memory, proc_va, hwnd, msg, wparam, lparam));
    }
    let mut result = None;
    convert_message(ctx, memory, true, hwnd, msg, wparam, lparam, |memory, wparam, lparam| {
        result = call_proc_as_is(ctx, memory, proc_va, hwnd, msg, wparam, lparam);
        result.unwrap_or(0)
    });
    result
}

/// The ANSI form a W caller's text (`wide_arg`, held as `ansi`) has in an
/// ANSI program's code: a character the code page lacks as its best fit
/// (ż as 'z'), as Windows' RtlUnicodeToMultiByteN gives it to an ANSI hook
/// or window procedure, not OTW's own '?' (#788). None: `ansi` is no W
/// caller's text, or reads the same.
fn program_form(ctx: &ApiContext, ansi: &[u8]) -> Option<(Vec<u8>, Vec<u16>)> {
    let units = wide_arg(ctx, ansi)?;
    let shown: Vec<u16> = units.iter().copied().filter(|&unit| unit != 0xFEFF).collect();
    let bytes = fit_per_unit(&shown);
    (bytes != ansi).then_some((bytes, units))
}

/// Text OTW is handing an ANSI program's code at `va`, in its program form
/// (`program_form`): a copy, and the `wide_arg` offered for it while the
/// call lasts (what to put back), so the text handed on unchanged (to
/// DefWindowProcA, CallWindowProcA) still says all the W caller's did.
fn program_copy(ctx: &ApiContext, memory: &mut dyn GuestMemory, temps: &mut Temps, va: u32) -> Option<(u32, Option<(Vec<u8>, Vec<u16>)>)> {
    if va < 0x10000 || ctx.shared.borrow().gui.wide_arg.is_none() {
        return None;
    }
    let (bytes, units) = program_form(ctx, &read_cstr(memory, va))?;
    let copy = temps.bytes(ctx, memory, &bytes);
    let previous = ctx.shared.borrow_mut().gui.wide_arg.replace((bytes, units));
    Some((copy, previous))
}

/// Call an ANSI program's code that a CREATESTRUCT at `cs` is handed to
/// (WM_NCCREATE, WM_CREATE, a WH_CBT hook's HCBT_CREATEWND) with its
/// window name in its program form (`program_form`), #788. The structure
/// is the window's own: what the call changes in it stays.
pub fn with_program_names<R>(ctx: &ApiContext, memory: &mut dyn GuestMemory, cs: u32, call: impl FnOnce(&mut dyn GuestMemory) -> R) -> R {
    if cs < 0x10000 || ctx.shared.borrow().gui.wide_arg.is_none() {
        return call(memory);
    }
    let mut temps = Temps::default();
    let layout = crate::win32::x64::CREATESTRUCT;
    let view = crate::win32::x64::View::new(memory, &layout, cs);
    let mut swapped = Vec::new();
    let mut previous = None;
    for index in [9, 10] {
        let va = view.get32(memory, index);
        if previous.is_none() {
            if let Some((copy, before)) = program_copy(ctx, memory, &mut temps, va) {
                view.set(memory, index, copy);
                swapped.push((index, va, copy));
                previous = Some(before);
            }
        }
    }
    let result = call(memory);
    for (index, va, copy) in swapped {
        // (Unless the call pointed it elsewhere.)
        if view.get32(memory, index) == copy {
            view.set(memory, index, va);
        }
    }
    if let Some(previous) = previous {
        ctx.shared.borrow_mut().gui.wide_arg = previous;
    }
    temps.free(ctx);
    result
}

/// Call a Unicode WH_CBT hook's HCBT_CREATEWND (`call`, with the lParam
/// to pass) with a CBT_CREATEWNDW (#793): a copy of the CBT_CREATEWND at
/// `cbt` whose CREATESTRUCT has the window's names in UTF-16
/// (CreateWindowExW's whole, an ANSI caller's through the code page), as
/// Windows gives a hook set with SetWindowsHookExW (Wine's
/// call_hook_AtoW). What the hook changes in the copy (place, size,
/// style, hwndInsertAfter) goes back to the window's own.
pub fn with_wide_create<R>(ctx: &ApiContext, memory: &mut dyn GuestMemory, cbt: u32, call: impl FnOnce(&mut dyn GuestMemory, u32) -> R) -> R {
    let layout = crate::win32::x64::CBT_CREATEWND;
    let cs = crate::win32::x64::View::new(memory, &layout, cbt).get32(memory, 0);
    let mut temps = Temps::default();
    let size = layout.size(memory.ptr_size() == 8);
    let copy = if cs < 0x10000 { 0 } else { temps.zeroed(ctx, memory, size) };
    if copy == 0 {
        temps.free(ctx);
        return call(memory, cbt);
    }
    let mut result = None;
    convert_message(ctx, memory, true, 0, WM_CREATE, 0, cs, |memory, _, wide_cs| {
        let original = crate::win32::x64::View::new(memory, &layout, cbt);
        let view = crate::win32::x64::View::new(memory, &layout, copy);
        view.set(memory, 0, wide_cs);
        let after = original.get(memory, 1);
        view.set_wide(memory, 1, after);
        result = Some(call(memory, copy));
        create_fields_back(memory, copy, cbt);
        0
    });
    temps.free(ctx);
    result.expect("convert_message calls on")
}

/// Copy what a hook may change in a CBT_CREATEWND (hwndInsertAfter) and
/// its CREATESTRUCT (all but the names) from the one at `from` to the one
/// at `to`: a Unicode hook's copy and the window's own (#793).
pub fn create_fields_back(memory: &mut dyn GuestMemory, from: u32, to: u32) {
    if from == to || from < 0x10000 || to < 0x10000 {
        return;
    }
    let cbt = crate::win32::x64::CBT_CREATEWND;
    let (source, target) = (crate::win32::x64::View::new(memory, &cbt, from), crate::win32::x64::View::new(memory, &cbt, to));
    let after = source.get(memory, 1);
    target.set_wide(memory, 1, after);
    let (from_cs, to_cs) = (source.get32(memory, 0), target.get32(memory, 0));
    if from_cs == to_cs || from_cs < 0x10000 || to_cs < 0x10000 {
        return;
    }
    let layout = crate::win32::x64::CREATESTRUCT;
    let (source, target) = (crate::win32::x64::View::new(memory, &layout, from_cs), crate::win32::x64::View::new(memory, &layout, to_cs));
    for index in (0..12).filter(|index| !matches!(index, 9 | 10)) {
        let value = source.get(memory, index);
        target.set_wide(memory, index, value);
    }
}

/// Hand on text an ANSI hook was given in its program form (#788) as
/// all there is of it: while `call` lasts no W caller's text is offered
/// (`wide_arg`), so a Unicode hook further on gets the ANSI text through
/// the code page, as Windows converts along a hook chain (#825).
pub fn with_text_alone<R>(ctx: &ApiContext, call: impl FnOnce() -> R) -> R {
    let previous = ctx.shared.borrow_mut().gui.wide_arg.take();
    let result = call();
    ctx.shared.borrow_mut().gui.wide_arg = previous;
    result
}

/// Call a WH_CALLWNDPROC or WH_CALLWNDPROCRET hook (`call`, with the
/// wParam and lParam to put in its CWPSTRUCT or CWPRETSTRUCT) with a
/// message's text in the hook's own form (#793), as a window procedure of
/// its kind gets it: UTF-16 for one set with SetWindowsHookExW, the ANSI
/// form for an ANSI one (a W caller's text as its best fit, #788). `done`:
/// after the window procedure, when the text it answered (WM_GETTEXT,
/// LB_GETTEXT, CB_GETLBTEXT) is in the buffer: a Unicode hook gets it in
/// UTF-16, in a copy. Nothing a hook is handed is copied back.
#[allow(clippy::too_many_arguments)]
pub fn hook_message(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    unicode: bool,
    done: bool,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
    call: impl FnOnce(&mut dyn GuestMemory, u32, u32) -> u32,
) -> u32 {
    let answers = matches!(msg, WM_GETTEXT | EM_GETLINE | LB_GETTEXT | CB_GETLBTEXT);
    if !unicode {
        let wparam = if is_char_message(msg) {
            ansi_char_in(wparam, input_code_page(ctx))
        } else if msg == WM_MENUCHAR {
            menuchar_wparam(wparam, false)
        } else {
            wparam
        };
        if answers {
            return call(memory, wparam, lparam);
        }
        return program_text(ctx, memory, hwnd, msg, lparam, |memory, lparam| Some(call(memory, wparam, lparam))).unwrap_or(0);
    }
    if !answers {
        return convert_message(ctx, memory, true, hwnd, msg, wparam, lparam, call);
    }
    if !done || lparam < 0x10000 || msg == EM_GETLINE {
        return call(memory, wparam, lparam);
    }
    let ansi = read_cstr(memory, lparam);
    // (The UTF-16 text the window gave, if a W window answered.)
    let units = {
        let shared = ctx.shared.borrow();
        shared.gui.wide_reply.as_ref().filter(|(a, _)| *a == ansi).map(|(_, units)| units.clone())
    };
    let units = units.unwrap_or_else(|| cp_to_wide(ACP, &ansi));
    let mut temps = Temps::default();
    let copy = temps.wide(ctx, memory, &units);
    let result = call(memory, wparam, copy);
    temps.free(ctx);
    result
}

/// Call an ANSI program's window procedure (`call`, with the lParam to
/// pass) with a message's text as Windows gives an ANSI procedure a W
/// caller's (#788): best fit for what the code page lacks (WM_SETTEXT,
/// the list and combo box strings, CREATESTRUCT's names); the text it
/// answers (WM_GETTEXT, ...) is the program's, in the code page.
fn program_text(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    msg: u32,
    lparam: u32,
    call: impl FnOnce(&mut dyn GuestMemory, u32) -> Option<u32>,
) -> Option<u32> {
    if lparam >= 0x10000
        && (matches!(msg, WM_SETTEXT | WM_SETTINGCHANGE | EM_REPLACESEL) || (list_string_message(msg) && holds_strings(ctx, hwnd, msg)))
    {
        let mut temps = Temps::default();
        let Some((copy, previous)) = program_copy(ctx, memory, &mut temps, lparam) else {
            return call(memory, lparam);
        };
        let result = call(memory, copy);
        ctx.shared.borrow_mut().gui.wide_arg = previous;
        temps.free(ctx);
        result
    } else if lparam != 0 && matches!(msg, WM_CREATE | WM_NCCREATE) {
        with_program_names(ctx, memory, lparam, |memory| call(memory, lparam))
    } else if lparam != 0 && matches!(msg, WM_GETTEXT | EM_GETLINE | LB_GETTEXT | CB_GETLBTEXT) {
        ctx.shared.borrow_mut().gui.wide_reply = None;
        let result = call(memory, lparam);
        if let Some(copied) = result.filter(|&copied| copied as i32 > 0) {
            program_reply(ctx, &memory.read_bytes(lparam, copied.min(TEXT_LARGEST) as usize).unwrap_or_default());
        }
        result
    } else {
        call(memory, lparam)
    }
}

/// An ANSI program's procedure answered with `ansi`: unless it is the text
/// a window gave it (`wide_reply`, handed on), a W caller it goes back to
/// gets it through the code page (`cp_to_wide`), not as OTW's own text
/// with its symbols (#788).
fn program_reply(ctx: &ApiContext, ansi: &[u8]) {
    let mut shared = ctx.shared.borrow_mut();
    if shared.gui.wide_reply.as_ref().is_some_and(|(a, _)| a == ansi) {
        return;
    }
    let units = cp_to_wide(ACP, ansi);
    shared.gui.wide_reply = (units != ansi_to_wide(ansi)).then(|| (ansi.to_vec(), units));
}

/// Call a guest window procedure with the message as it is.
fn call_proc_as_is(ctx: &ApiContext, memory: &mut dyn GuestMemory, proc_va: u32, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> Option<u32> {
    if ctx.shared.borrow().x64 {
        crate::win32::x64::call_proc(ctx, memory, proc_va, hwnd, msg, wparam, lparam)
    } else {
        memory.call_guest(proc_va, &[hwnd, msg, wparam, lparam])
    }
}

/// Whether CallWindowProcW hands `proc_va` the message as it is, its text
/// in UTF-16. Windows calls a procedure's address so: only the handles
/// GetWindowLongW gives for an ANSI procedure get their text converted
/// (#461: WPF passes its HwndWrapper windows' messages on to its own
/// managed DefWndProc stub, which passes them to DefWindowProcW's address
/// from GetProcAddress, both with CallWindowProcW). OTW gives no such
/// handles, so it converts for the procedures it knows as ANSI ones: its
/// own (built-in) procedures and the guest procedures of windows and
/// classes not marked Unicode.
fn passes_wide(ctx: &ApiContext, proc_va: u32) -> bool {
    if ctx.procs.contains_key(&proc_va) {
        return false;
    }
    if is_unicode_proc(ctx, proc_va) {
        return true;
    }
    let shared = ctx.shared.borrow();
    let gui = &shared.gui;
    !(gui.windows.iter().any(|w| w.wndproc == proc_va) || gui.classes.iter().any(|c| c.wndproc == proc_va))
}

// ── Native W functions ──────────────────────────────────────────────────

/// LOGFONTA is 60 bytes (32-byte face name); LOGFONTW is 92 (32 WCHARs).
fn logfont_w_to_a(wide: &[u8]) -> Vec<u8> {
    let mut out = wide[..28].to_vec();
    let face: Vec<u16> = wide[28..92].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let mut face = wide_to_ansi(&face);
    face.resize(32, 0);
    out.extend_from_slice(&face);
    out
}

fn logfont_a_to_w(ansi: &[u8]) -> Vec<u8> {
    let mut out = ansi[..28].to_vec();
    for &byte in &ansi[28..60] {
        out.extend_from_slice(&(byte as u16).to_le_bytes());
    }
    out
}

fn string_type(unit: u16) -> u16 {
    // CT_CTYPE1 flags for Latin-1.
    let ch = char::from_u32(unit as u32).unwrap_or('\0');
    let mut flags = 0u16;
    if ch.is_uppercase() {
        flags |= 0x1;
    }
    if ch.is_lowercase() {
        flags |= 0x2;
    }
    if ch.is_ascii_digit() {
        flags |= 0x4;
    }
    if ch.is_whitespace() {
        flags |= 0x8;
    }
    if ch.is_ascii_punctuation() {
        flags |= 0x10;
    }
    if ch.is_control() {
        flags |= 0x20;
    }
    if ch == ' ' || ch == '\t' {
        flags |= 0x40;
    }
    if ch.is_ascii_hexdigit() {
        flags |= 0x80;
    }
    if ch.is_alphabetic() {
        flags |= 0x100;
    }
    flags
}

pub fn case_map(unit: u16, upper: bool) -> u16 {
    let Some(ch) = char::from_u32(unit as u32) else {
        return unit;
    };
    let mapped = if upper { ch.to_uppercase().next() } else { ch.to_lowercase().next() };
    mapped.map(|c| c as u32).filter(|&c| c < 0x10000).unwrap_or(unit as u32) as u16
}

const ERROR_INVALID_FLAGS: u32 = 1004;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
pub const LCMAP_SORTKEY: u32 = 0x400;

/// CompareStringEx: CSTR_LESS_THAN (1), CSTR_EQUAL (2) or
/// CSTR_GREATER_THAN (3) in Windows' linguistic order with `flags`; 0 with
/// ERROR_INVALID_FLAGS or ERROR_INVALID_PARAMETER (a NULL string) (#700).
pub fn compare_string(ctx: &ApiContext, flags: u32, a: Option<&[u16]>, b: Option<&[u16]>) -> u32 {
    if flags & !collate::nls::COMPARE_FLAGS != 0 {
        set_last_error(ctx, ERROR_INVALID_FLAGS);
        return 0;
    }
    let (Some(a), Some(b)) = (a, b) else {
        set_last_error(ctx, ERROR_INVALID_PARAMETER);
        return 0;
    };
    (collate::nls::compare(a, b, flags) as i32 + 2) as u32
}

/// lstrcmp(i)W/A: -1, 0 or 1 as CompareString with `flags`; a NULL
/// string is before every other one, and two are equal.
pub fn lstrcmp(a: u32, b: u32, mut read: impl FnMut(u32) -> Vec<u16>, flags: u32) -> u32 {
    match (a, b) {
        (0, 0) => 0,
        (0, _) => u32::MAX,
        (_, 0) => 1,
        _ => {
            let (a, b) = (read(a), read(b));
            collate::nls::compare(&a, &b, flags) as i32 as u32
        }
    }
}

/// LCMapString(LCMAP_SORTKEY) of `text` into `buffer` (`capacity` bytes):
/// the key's length in bytes with its last 0, or that needed when
/// `capacity` is 0; 0 and ERROR_INSUFFICIENT_BUFFER when it does not fit.
pub fn give_sort_key(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &[u16], flags: u32, buffer: u32, capacity: u32) -> u32 {
    let flags = flags & collate::nls::COMPARE_FLAGS;
    let key = collate::nls::sort_key(text, flags);
    let bytes = key.bytes();
    if capacity == 0 {
        return bytes.len() as u32;
    }
    if (capacity as usize) < bytes.len() {
        set_last_error(ctx, ERROR_INSUFFICIENT_BUFFER);
        return 0;
    }
    let _ = memory.write_bytes(buffer, bytes);
    bytes.len() as u32
}

/// A counted UTF-16 argument (`-1` = NUL-terminated).
fn counted(memory: &mut dyn GuestMemory, va: u32, count: u32) -> Vec<u16> {
    if count as i32 >= 0 {
        read_wide_n(memory, va, count as usize)
    } else {
        read_wstr(memory, va)
    }
}

/// A string allocated once per process and kept (GetCommandLineW etc.).
fn cached_wide(ctx: &ApiContext, memory: &mut dyn GuestMemory, key: &str, units: impl FnOnce(&mut dyn GuestMemory) -> Vec<u16>) -> u32 {
    if let Some(&va) = ctx.shared.borrow().wide_strings.get(key) {
        return va;
    }
    let units = units(memory);
    let va = ctx.shared.borrow_mut().heap.alloc(units.len() as u32 * 2 + 4).unwrap_or(0);
    write_wide(memory, va, &units, true);
    let _ = memory.write_bytes(va + units.len() as u32 * 2, &[0, 0, 0, 0]);
    ctx.shared.borrow_mut().wide_strings.insert(key.to_string(), va);
    va
}

fn native(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    dll: &str,
    name: &str,
    args: &[u32],
    count: usize,
    caller: u32,
) -> Option<ApiOutcome> {
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    let mut temps = Temps::default();
    let value = match name {
        // ── KERNEL32 ──
        // CompareStringW's order in the user's locale (lstrcmpiW without
        // case): -1, 0, 1; NULL before any string (#700).
        "lstrcmpW" | "lstrcmpiW" => {
            let flags = if name == "lstrcmpiW" { collate::nls::NORM_IGNORECASE } else { 0 };
            lstrcmp(args[0], args[1], |va| read_wstr(memory, va), flags)
        }
        "lstrcpyW" => {
            let text = read_wstr(memory, args[1]);
            write_wide(memory, args[0], &text, true);
            args[0]
        }
        "lstrcpynW" => {
            let text = read_wstr(memory, args[1]);
            let max = (args[2] as usize).saturating_sub(1);
            write_wide(memory, args[0], &text[..text.len().min(max)], true);
            args[0]
        }
        "lstrcatW" => {
            let mut text = read_wstr(memory, args[0]);
            text.extend(read_wstr(memory, args[1]));
            write_wide(memory, args[0], &text, true);
            args[0]
        }
        // (path, &high): the size the file takes, which is its size here.
        "GetCompressedFileSizeW" => {
            let path = crate::win32::crt::wide_path(&read_wstr(memory, args[0]));
            match crate::win32::crt::host_path_in(ctx, &path).and_then(|host| std::fs::metadata(host).ok()) {
                Some(metadata) if metadata.is_file() => {
                    let size = metadata.len();
                    if args[1] != 0 {
                        let _ = memory.write_u32(args[1], (size >> 32) as u32);
                    }
                    size as u32
                }
                _ => {
                    set_last_error(ctx, 2); // ERROR_FILE_NOT_FOUND
                    u32::MAX // INVALID_FILE_SIZE
                }
            }
        }
        "SetPriorityClass" => 1,
        // Changes in a directory are not watched: the program looks
        // again itself (7-Zip refreshes when asked).
        "FindFirstChangeNotificationW" => {
            set_last_error(ctx, 50); // ERROR_NOT_SUPPORTED
            u32::MAX
        }
        "FindNextChangeNotification" => 0,
        "FindCloseChangeNotification" => 1,
        // (buffer length in characters, buffer): "C:\\", "D:\\" when
        // there is one, then an empty string; the length without the last
        // zero, or what is needed when the buffer is too small.
        "GetLogicalDriveStringsW" => {
            let units: Vec<u16> = crate::win32::crt::drive_strings().into_iter().map(u16::from).collect();
            if args[0] as usize >= units.len() {
                let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
                let _ = memory.write_bytes(args[1], &bytes);
                (units.len() - 1) as u32
            } else {
                units.len() as u32
            }
        }
        // The line whole, not its code-page form (#726).
        "GetCommandLineW" => cached_wide(ctx, memory, "command line", |memory| crate::win32::command_line_wide(ctx, memory)),
        "GetEnvironmentStringsW" => {
            let mut units: Vec<u16> = Vec::new();
            for entry in crate::win32::env::block(ctx) {
                units.extend(entry.encode_utf16());
                units.push(0);
            }
            units.push(0);
            let va = ctx.shared.borrow_mut().heap.alloc(units.len() as u32 * 2 + 2).unwrap_or(0);
            write_wide(memory, va, &units, true);
            va
        }
        "FreeEnvironmentStringsW" => {
            ctx.shared.borrow_mut().heap.free(args[0]);
            1
        }
        "GetEnvironmentVariableW" | "GetEnvironmentVariableA" => {
            // (name, buffer, size in characters)
            // An A caller's name in the code page and its value there, a
            // character it lacks as its best fit (#783); OTW's own call in
            // UTF-8 (`crt::text_in`, `crt::path_out`).
            let wide = name.ends_with('W');
            let key = if wide { String::from_utf16_lossy(&read_wstr(memory, args[0])) } else { {
                let bytes = read_cstr(memory, args[0]);
                crate::win32::crt::text_in(ctx, memory, &bytes)
            } };
            match crate::win32::env::get(ctx, &key) {
                Some(value) => {
                    let units: Vec<u16> = value.encode_utf16().collect();
                    let bytes = if wide { Vec::new() } else { crate::win32::crt::path_out(ctx, memory, value.as_bytes()) };
                    let length = if wide { units.len() } else { bytes.len() } as u32;
                    if args[1] == 0 || args[2] <= length {
                        length + 1
                    } else {
                        if wide {
                            write_wide(memory, args[1], &units, true);
                        } else {
                            let mut bytes = bytes;
                            bytes.push(0);
                            let _ = memory.write_bytes(args[1], &bytes);
                        }
                        set_last_error(ctx, 0);
                        length
                    }
                }
                None => {
                    set_last_error(ctx, 203); // ERROR_ENVVAR_NOT_FOUND
                    0
                }
            }
        }
        "SetEnvironmentVariableW" | "SetEnvironmentVariableA" => {
            // (An A caller's name and value in the code page, #783.)
            let wide = name.ends_with('W');
            let read = |memory: &mut dyn GuestMemory, va: u32| {
                if wide {
                    String::from_utf16_lossy(&read_wstr(memory, va))
                } else {
                    let bytes = read_cstr(memory, va);
                    crate::win32::crt::text_in(ctx, memory, &bytes)
                }
            };
            let key = read(memory, args[0]);
            let value = (args[1] != 0).then(|| read(memory, args[1]));
            crate::win32::env::set(ctx, &key, value.as_deref());
            1
        }
        "GetStartupInfoW" => {
            crate::win32::x64::write_struct(memory, &crate::win32::x64::STARTUPINFO, args[0], &[]);
            0
        }
        "GetVersionExW" | "GetVersionExA" => {
            // OSVERSIONINFO: Windows 95 (4.0.950), or for programs that
            // need NT and 64-bit ones Windows 10 if their manifest says
            // they support it, else 8.1 or 8 (`compat_version`).
            write_version_info(memory, args[0], &compat_version(ctx), name == "GetVersionExW");
            1
        }
        // (locale, flags, string, count, string, count): Windows'
        // linguistic order (win32::collate::nls), CSTR_LESS_THAN (1),
        // CSTR_EQUAL or CSTR_GREATER_THAN; 0 with the last error for flags
        // it does not take or a NULL string (#700).
        "CompareStringW" => {
            let text = |memory: &mut dyn GuestMemory, va: u32, count: u32| (va != 0).then(|| counted(memory, va, count));
            let (a, b) = (text(memory, args[2], args[3]), text(memory, args[4], args[5]));
            compare_string(ctx, args[1], a.as_deref(), b.as_deref())
        }
        // LCMAP_SORTKEY: the key's bytes (their count, the last one 0;
        // the count needed for a capacity of 0) (#700).
        "LCMapStringW" if args[1] & LCMAP_SORTKEY != 0 => {
            let text = counted(memory, args[2], args[3]);
            give_sort_key(ctx, memory, &text, args[1], args[4], args[5])
        }
        "LCMapStringW" => {
            let mut text = counted(memory, args[2], args[3]);
            if args[3] as i32 == -1 {
                text.push(0);
            }
            if args[1] & 0x200 != 0 || args[1] & 0x100 != 0 {
                let upper = args[1] & 0x200 != 0;
                text = text.into_iter().map(|u| case_map(u, upper)).collect();
            }
            if args[5] == 0 {
                text.len() as u32
            } else if (text.len() as u32) > args[5] {
                set_last_error(ctx, 122);
                0
            } else {
                write_wide(memory, args[4], &text, false);
                text.len() as u32
            }
        }
        "CompareStringA" | "LCMapStringA" | "GetStringTypeA" => {
            // The ANSI forms over the wide implementations (Latin-1).
            let narrow = |memory: &mut dyn GuestMemory, va: u32, count: u32| -> Vec<u16> {
                let bytes = if count as i32 == -1 {
                    read_cstr(memory, va)
                } else {
                    memory.read_bytes(va, count as usize).unwrap_or_default()
                };
                ansi_to_wide(&bytes)
            };
            match name {
                // As CompareStringW, on the texts in the ANSI code page; a
                // NUL in a counted one counts for nothing, as in the wide
                // one. SORT_DIGITSASNUMBERS is the W function's only.
                "CompareStringA" => {
                    if args[1] & collate::nls::SORT_DIGITSASNUMBERS != 0 {
                        set_last_error(ctx, ERROR_INVALID_FLAGS);
                        return ok(0);
                    }
                    let a = (args[2] != 0).then(|| narrow(memory, args[2], args[3]));
                    let b = (args[4] != 0).then(|| narrow(memory, args[4], args[5]));
                    compare_string(ctx, args[1], a.as_deref(), b.as_deref())
                }
                "LCMapStringA" if args[1] & LCMAP_SORTKEY != 0 => {
                    let text = narrow(memory, args[2], args[3]);
                    give_sort_key(ctx, memory, &text, args[1], args[4], args[5])
                }
                "LCMapStringA" => {
                    let mut text = narrow(memory, args[2], args[3]);
                    if args[3] as i32 == -1 {
                        text.push(0);
                    }
                    if args[1] & 0x300 != 0 {
                        let upper = args[1] & 0x200 != 0;
                        text = text.into_iter().map(|u| case_map(u, upper)).collect();
                    }
                    let bytes = wide_to_ansi(&text);
                    if args[5] == 0 {
                        bytes.len() as u32
                    } else if bytes.len() as u32 > args[5] {
                        set_last_error(ctx, 122);
                        0
                    } else {
                        let _ = memory.write_bytes(args[4], &bytes);
                        bytes.len() as u32
                    }
                }
                _ => {
                    // GetStringTypeA(locale, info type, text, count, types)
                    let text = narrow(memory, args[2], args[3]);
                    let flags: Vec<u8> = text.iter().flat_map(|&u| string_type(u).to_le_bytes()).collect();
                    let _ = memory.write_bytes(args[4], &flags);
                    1
                }
            }
        }
        "GetStringTypeW" => {
            let text = counted(memory, args[1], args[2]);
            let flags: Vec<u8> = text.iter().flat_map(|&u| string_type(u).to_le_bytes()).collect();
            let _ = memory.write_bytes(args[3], &flags);
            1
        }
        "FormatMessageW" => crate::win32::misc::format_message(ctx, memory, args, true),
        "WinExec" => 33,
        // Paths given back whole, their lengths in UTF-16 units (#706).
        "GetFullPathNameW" => {
            let path = path_arg(ctx, memory, &mut temps, args[0]);
            let (value, full) = a_path_out(ctx, memory, dll, "GetFullPathNameA", &[path, 0, 0, 0], 2, Some(1), caller);
            if value == 0 {
                0
            } else {
                let result = give_path(memory, args[2], args[1], &full);
                if args[3] != 0 && result < args[1] {
                    // lpFilePart: the last path component.
                    let start = full.iter().rposition(|&u| u == b'\\' as u16).map(|i| i + 1).unwrap_or(0);
                    let _ = memory.write_u32(args[3], args[2] + start as u32 * 2);
                }
                result
            }
        }
        "GetCurrentDirectoryW" | "GetTempPathW" => {
            let a_name = if name == "GetCurrentDirectoryW" { "GetCurrentDirectoryA" } else { "GetTempPathA" };
            let (value, path) = a_path_out(ctx, memory, dll, a_name, &[0, 0], 1, Some(0), caller);
            if value == 0 { 0 } else { give_path(memory, args[1], args[0], &path) }
        }
        "GetModuleFileNameW" => {
            let (value, path) = a_path_out(ctx, memory, dll, "GetModuleFileNameA", &[args[0], 0, 0], 1, Some(2), caller);
            if value == 0 {
                0
            } else if args[2] == 0 {
                set_last_error(ctx, 122); // ERROR_INSUFFICIENT_BUFFER
                0
            } else if (path.len() as u32) < args[2] {
                write_wide(memory, args[1], &path, true);
                path.len() as u32
            } else {
                // Cut to the buffer, with its NUL, as Windows XP and later.
                write_wide(memory, args[1], &path[..args[2] as usize - 1], true);
                set_last_error(ctx, 122);
                args[2]
            }
        }
        // (directory, prefix, unique, buffer of MAX_PATH characters)
        "GetTempFileNameW" => {
            let (directory, prefix) = (path_arg(ctx, memory, &mut temps, args[0]), path_arg(ctx, memory, &mut temps, args[1]));
            let (value, path) = a_path_out(ctx, memory, dll, "GetTempFileNameA", &[directory, prefix, args[2], 0], 3, None, caller);
            if value != 0 && args[3] != 0 {
                write_wide(memory, args[3], &path[..path.len().min(259)], true);
            }
            value
        }
        "FindResourceExW" => {
            // FindResourceExW(module, type, name, language) -> FindResourceA(module, name, type)
            let kind = ansi_arg(ctx, memory, &mut temps, args[1]);
            let resource = ansi_arg(ctx, memory, &mut temps, args[2]);
            call_a(ctx, memory, dll, "FindResourceA", &[args[0], resource, kind], caller)
        }
        "FindFirstFileW" | "FindNextFileW" => {
            // WIN32_FIND_DATAA (320 bytes) to WIN32_FIND_DATAW (592 bytes),
            // the name as the search found it (UTF-8), whole (#706).
            let data = temps.zeroed(ctx, memory, 320);
            let (a_name, first) = if name == "FindFirstFileW" {
                ("FindFirstFileA", path_arg(ctx, memory, &mut temps, args[0]))
            } else {
                ("FindNextFileA", args[0])
            };
            let result = call_a(ctx, memory, dll, a_name, &[first, data], caller);
            if result != 0 && result != u32::MAX {
                let handle = if name == "FindFirstFileW" { result } else { args[0] };
                let found = {
                    let shared = ctx.shared.borrow();
                    shared.finds.get(&handle).and_then(|search| search.entries.get(search.next.checked_sub(1)?)).map(|(entry, _)| entry.clone())
                };
                let ansi = memory.read_bytes(data, 320).unwrap_or_else(|| vec![0; 320]);
                // A search of a share: the name as the server gave it.
                let found = found.or_else(|| crate::win32::netfs::found_name(ctx, handle).map(String::into_bytes));
                let units = match found {
                    Some(entry) => crate::win32::crt::path_wide(&entry),
                    None => ansi_to_wide(&ansi[44..44 + ansi[44..304].iter().position(|&b| b == 0).unwrap_or(260)]),
                };
                // cAlternateFileName: the 8.3 name (ASCII), if any.
                let short: Vec<u16> = ansi[304..318].iter().take_while(|&&b| b != 0).map(|&b| u16::from(b)).collect();
                let _ = memory.write_bytes(args[1], &find_data_wide(&ansi[..44], &units, &short));
            }
            result
        }
        "GetFileAttributesExW" => {
            let path = crate::win32::crt::wide_path(&read_wstr(memory, args[0]));
            // A share's file (#479).
            if let Some(done) = crate::win32::netfs::attributes_ex(ctx, memory, &path, args[2]) {
                return ok(done);
            }
            let paths = crate::win32::crt::Paths::of(ctx);
            let found = crate::win32::slow::io(ctx, || {
                paths.resolve(&path, crate::win32::security::FileOp::Read).map(|p| std::fs::metadata(&p).ok().map(|m| (crate::win32::fileattr::of(&p, &m), m)))
            });
            if std::env::var_os("OTW_TRACE_FILES").is_some() {
                eprintln!("[file] GetFileAttributesExW {:?}: {}", String::from_utf8_lossy(&path), if matches!(found, Ok(Some(_))) { "there" } else { "not there" });
            }
            match found {
                Err(code) => {
                    // A sandboxed process: its broker may ask for it
                    // (through its interception of NtQueryFullAttributesFile).
                    let text = String::from_utf8_lossy(&path).into_owned();
                    if let Some(found) = (code == 5).then(|| crate::win32::ntfile::brokered_attributes(ctx, memory, &text)).flatten() {
                        let _ = memory.write_bytes(args[2], &found.win32_data());
                        set_last_error(ctx, 0);
                        1
                    } else {
                        set_last_error(ctx, code);
                        0
                    }
                }
                Ok(None) => {
                    set_last_error(ctx, 2);
                    0
                }
                Ok(Some((attributes, meta))) => {
                    let (created, accessed, written) = crate::win32::kernel32::metadata_times(&meta);
                    let mut data = attributes.to_le_bytes().to_vec();
                    for time in [created, accessed, written] {
                        data.extend_from_slice(&time.to_le_bytes());
                    }
                    data.extend_from_slice(&((meta.len() >> 32) as u32).to_le_bytes());
                    data.extend_from_slice(&(meta.len() as u32).to_le_bytes());
                    let _ = memory.write_bytes(args[2], &data);
                    1
                }
            }
        }
        // ANGLE (libGLESv2.dll) finds its own module with the A form.
        "GetModuleHandleExW" | "GetModuleHandleExA" => {
            // GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS: the module holding an address.
            let module = if args[0] & 4 != 0 {
                let address = args[1];
                std::iter::once((ctx.image_base, u32::MAX))
                    .chain(ctx.modules.borrow().iter().map(|m| (m.image_base, m.size)))
                    .filter(|(base, _)| address >= *base)
                    .max_by_key(|(base, _)| *base)
                    .map(|(base, _)| base)
                    .unwrap_or(ctx.image_base)
            } else {
                let module = if name == "GetModuleHandleExA" { args[1] } else { ansi_arg(ctx, memory, &mut temps, args[1]) };
                call_a(ctx, memory, dll, "GetModuleHandleA", &[module], caller)
            };
            let _ = memory.write_ptr(args[2], u64::from(module));
            u32::from(module != 0)
        }
        // ── USER32 ──
        "CharUpperW" | "CharLowerW" => {
            let upper = name == "CharUpperW";
            if args[0] < 0x10000 {
                case_map(args[0] as u16, upper) as u32
            } else {
                let text: Vec<u16> = read_wstr(memory, args[0]).into_iter().map(|u| case_map(u, upper)).collect();
                write_wide(memory, args[0], &text, true);
                args[0]
            }
        }
        "CharNextW" => {
            let unit = read_wide_n(memory, args[0], 1);
            if unit.first().copied().unwrap_or(0) == 0 {
                args[0]
            } else {
                args[0] + 2
            }
        }
        "CharPrevW" => {
            if args[1] > args[0] {
                args[1] - 2
            } else {
                args[0]
            }
        }
        "SetWindowLongW" => {
            // GWL_WNDPROC (and DWL_DLGPROC on dialogs) set a Unicode procedure.
            if args[1] as i32 == -4 || (args[1] == 4 && !ctx.shared.borrow().x64) {
                mark_unicode(ctx, args[2]);
            }
            call_a(ctx, memory, dll, "SetWindowLongA", args, caller)
        }
        "CallWindowProcW" => {
            let (proc_va, hwnd, msg) = (args[0], args[1], args[2]);
            if proc_va != 0 && passes_wide(ctx, proc_va) {
                return ok(call_proc_as_is(ctx, memory, proc_va, hwnd, msg, args[3], args[4]).unwrap_or(0));
            }
            convert_message(ctx, memory, false, hwnd, msg, args[3], args[4], |memory, wparam, lparam| {
                call_a(ctx, memory, dll, "CallWindowProcA", &[proc_va, hwnd, msg, wparam, lparam], caller)
            })
        }
        "DefWindowProcW" | "SendMessageW" | "DefDlgProcW" => {
            let a_name = match name {
                "DefWindowProcW" => "DefWindowProcA",
                "SendMessageW" => "SendMessageA",
                _ => "DefDlgProcA",
            };
            let (hwnd, msg) = (args[0], args[1]);
            convert_message(ctx, memory, false, hwnd, msg, args[2], args[3], |memory, wparam, lparam| {
                call_a(ctx, memory, dll, a_name, &[hwnd, msg, wparam, lparam], caller)
            })
        }
        "SendDlgItemMessageW" => {
            let (dialog, id, msg) = (args[0], args[1], args[2]);
            let control = call_a(ctx, memory, dll, "GetDlgItem", &[dialog, id], caller);
            convert_message(ctx, memory, false, control, msg, args[3], args[4], |memory, wparam, lparam| {
                call_a(ctx, memory, dll, "SendDlgItemMessageA", &[dialog, id, msg, wparam, lparam], caller)
            })
        }
        "RegisterClassW" | "RegisterClassExW" => {
            // A copy with ANSI menu and class names (WNDCLASS(EX) fields
            // 8 and 9, after cbSize in the Ex form).
            let ex = name == "RegisterClassExW";
            let (layout, first) = crate::win32::x64::window_class(ex);
            let size = layout.size(memory.ptr_size() == 8) as usize;
            let class = memory.read_bytes(args[0], size).unwrap_or_else(|| vec![0; size]);
            let copy = temps.bytes(ctx, memory, &class);
            let view = crate::win32::x64::View::new(memory, &layout, copy);
            let procedure = view.get_code(ctx, memory, first + 1);
            mark_unicode(ctx, procedure);
            for index in [first + 8, first + 9] {
                let va = view.get32(memory, index);
                let converted = ansi_arg(ctx, memory, &mut temps, va);
                view.set(memory, index, converted);
            }
            call_a(ctx, memory, dll, if ex { "RegisterClassExA" } else { "RegisterClassA" }, &[copy], caller)
        }
        "GetClassInfoW" | "GetClassInfoExW" => {
            let class_name = ansi_arg(ctx, memory, &mut temps, args[1]);
            let ex = name == "GetClassInfoExW";
            let a_name = if ex { "GetClassInfoExA" } else { "GetClassInfoA" };
            let result = call_a(ctx, memory, dll, a_name, &[args[0], class_name, args[2]], caller);
            if result != 0 {
                // Point the names back at the caller's string; no menu name.
                let (layout, first) = crate::win32::x64::window_class(ex);
                let view = crate::win32::x64::View::new(memory, &layout, args[2]);
                view.set(memory, first + 8, 0);
                view.set(memory, first + 9, args[1]);
            }
            result
        }
        "CreateDialogIndirectParamW" | "DialogBoxIndirectParamW" => {
            mark_unicode(ctx, args[3]);
            let a_name = if name == "CreateDialogIndirectParamW" { "CreateDialogIndirectParamA" } else { "DialogBoxIndirectParamA" };
            call_a(ctx, memory, dll, a_name, args, caller)
        }
        "SetWindowsHookExW" => {
            mark_unicode(ctx, args[1]);
            call_a(ctx, memory, dll, "SetWindowsHookExA", args, caller)
        }
        "SystemParametersInfoW" => match args[0] {
            // SPI_GETNONCLIENTMETRICS: five LOGFONTs in NONCLIENTMETRICS.
            0x29 => {
                let size = memory.read_u32(args[2]).unwrap_or(500);
                let temp = temps.zeroed(ctx, memory, 340);
                let _ = memory.write_u32(temp, 340);
                let result = call_a(ctx, memory, dll, "SystemParametersInfoA", &[0x29, 340, temp, 0], caller);
                let ansi = memory.read_bytes(temp, 340).unwrap_or_else(|| vec![0; 340]);
                let mut wide = ansi[..24].to_vec();
                wide[..4].copy_from_slice(&size.to_le_bytes());
                wide.extend(logfont_a_to_w(&ansi[24..84]));
                wide.extend_from_slice(&ansi[84..92]);
                wide.extend(logfont_a_to_w(&ansi[92..152]));
                wide.extend_from_slice(&ansi[152..160]);
                for start in [160, 220, 280] {
                    wide.extend(logfont_a_to_w(&ansi[start..start + 60]));
                }
                wide.resize(size.clamp(500, 504) as usize, 0);
                if wide.len() >= 504 {
                    // iPaddedBorderWidth (#896).
                    wide[500..504].copy_from_slice(&crate::win32::user::PADDED_BORDER.to_le_bytes());
                }
                let _ = memory.write_bytes(args[2], &wide);
                result
            }
            // SPI_GETICONTITLELOGFONT
            0x1F => {
                let temp = temps.zeroed(ctx, memory, 60);
                let result = call_a(ctx, memory, dll, "SystemParametersInfoA", &[0x1F, 60, temp, 0], caller);
                let ansi = memory.read_bytes(temp, 60).unwrap_or_else(|| vec![0; 60]);
                let _ = memory.write_bytes(args[2], &logfont_a_to_w(&ansi));
                result
            }
            // SPI_SETDESKWALLPAPER: the picture's path (or NULL, or -1),
            // whole (`path_arg`, #782).
            0x14 => {
                let mut a_args = args.to_vec();
                if args[2] != u32::MAX {
                    a_args[2] = path_arg(ctx, memory, &mut temps, args[2]);
                }
                call_a(ctx, memory, dll, "SystemParametersInfoA", &a_args, caller)
            }
            // SPI_GETDESKWALLPAPER: uiParam is the buffer's size in
            // characters; the path whole, not its code-page form (#782).
            0x73 => {
                if args[2] == 0 || args[1] == 0 {
                    0
                } else {
                    let size = args[1].min(32768);
                    let (result, mut wide) = a_path_out(ctx, memory, dll, "SystemParametersInfoA", &[0x73, 0, 0, args[3]], 2, Some(1), caller);
                    wide.truncate(size as usize - 1);
                    write_wide(memory, args[2], &wide, true);
                    result
                }
            }
            // HIGHCONTRASTW: its scheme's name is Unicode (#553).
            0x42 | 0x43 => crate::win32::access::system_parameter(ctx, memory, args[0], args[2], args[3], true).unwrap_or(0),
            _ => call_a(ctx, memory, dll, "SystemParametersInfoA", args, caller),
        },
        "GrayStringW" => {
            // lpData is a string only without an output procedure.
            let mut a_args = args.to_vec();
            if args[2] == 0 && args[3] >= 0x10000 {
                let text = counted(memory, args[3], if args[4] == 0 { u32::MAX } else { args[4] });
                a_args[3] = temps.bytes(ctx, memory, &wide_to_ansi(&text));
            }
            call_a(ctx, memory, dll, "GrayStringA", &a_args, caller)
        }
        "GetClassLongW" | "GetClassLongA" => {
            let shared = ctx.shared.borrow();
            let class = shared
                .gui
                .window(args[0])
                .and_then(|w| shared.gui.classes.iter().find(|c| c.name.eq_ignore_ascii_case(&w.class)));
            match class {
                // A LONG of the class's extra bytes (#308).
                Some(_) if args[1] as i32 >= 0 => {
                    drop(shared);
                    crate::win32::user::class_extra(ctx, args[0], args[1], 4, None).unwrap_or(0) as u32
                }
                Some(class) => match args[1] as i32 {
                    -8 => class.menu_name,
                    -10 => class.background,
                    -12 => class.cursor,
                    -14 => class.icon,
                    // GCLP_HICONSM (#875).
                    -34 => class.small_icon(),
                    -16 => class.instance,
                    -18 => class.wnd_extra,
                    -20 => class.cls_extra,
                    -24 => class.wndproc,
                    -26 => class.style,
                    -32 => class.atom,
                    _ => 0,
                },
                None => 0,
            }
        }
        "FindWindowExW" | "FindWindowExA" => {
            // FindWindowEx(parent, after, class, title)
            let wide = name == "FindWindowExW";
            let mut text = |va: u32| -> Option<String> {
                (va != 0).then(|| {
                    if wide {
                        String::from_utf16_lossy(&read_wstr(memory, va))
                    } else {
                        ansi_to_string(&read_cstr(memory, va))
                    }
                })
            };
            let class = if args[2] != 0 && args[2] < 0x10000 {
                Some(crate::win32::user::class_name_of_atom(ctx, args[2]))
            } else {
                text(args[2])
            };
            let title = text(args[3]);
            crate::win32::user::find_any_window(ctx, args[0], args[1], class.as_deref(), title.as_deref())
        }
        "MonitorFromWindow" => 0x0001_0001,
        "GetMonitorInfoW" | "GetMonitorInfoA" => {
            // MONITORINFO: rcMonitor, rcWork, dwFlags (MONITORINFOF_PRIMARY).
            let (width, height) = ctx.shared.borrow().gui.screen;
            let size = memory.read_u32(args[1]).unwrap_or(40);
            let mut info = Vec::new();
            for value in [0, 0, width, height, 0, 0, width, height - crate::win32::user::TASKBAR_HEIGHT, 1] {
                info.extend_from_slice(&(value as u32).to_le_bytes());
            }
            let _ = memory.write_bytes(args[1] + 4, &info);
            if size >= 72 {
                if name == "GetMonitorInfoW" {
                    write_wide(memory, args[1] + 40, &"\\\\.\\DISPLAY1".encode_utf16().collect::<Vec<_>>(), true);
                } else {
                    let _ = memory.write_bytes(args[1] + 40, b"\\\\.\\DISPLAY1\0");
                }
            }
            1
        }
        "CopyIcon" => args[0],
        // ── GDI32 ──
        "CreateFontIndirectW" => {
            let wide = memory.read_bytes(args[0], 92).unwrap_or_else(|| vec![0; 92]);
            let font = temps.bytes(ctx, memory, &logfont_w_to_a(&wide));
            call_a(ctx, memory, dll, "CreateFontIndirectA", &[font], caller)
        }
        "GetObjectW" => {
            // Fonts return a LOGFONTW; other objects are the same in A and W.
            let size = call_a(ctx, memory, dll, "GetObjectA", &[args[0], 0, 0], caller);
            // (An extended pen with nine style entries is 60 bytes too.)
            let font = matches!(ctx.shared.borrow().gdi.objects.get(&args[0]), Some(crate::win32::gdi::GdiObject::Font(_)));
            if size == 60 && font {
                if args[2] == 0 {
                    92
                } else {
                    let temp = temps.zeroed(ctx, memory, 60);
                    call_a(ctx, memory, dll, "GetObjectA", &[args[0], 60, temp], caller);
                    let ansi = memory.read_bytes(temp, 60).unwrap_or_else(|| vec![0; 60]);
                    let wide = logfont_a_to_w(&ansi);
                    let _ = memory.write_bytes(args[2], &wide[..wide.len().min(args[1] as usize)]);
                    (args[1]).min(92)
                }
            } else {
                call_a(ctx, memory, dll, "GetObjectA", args, caller)
            }
        }
        "EnumFontFamiliesExW" => {
            let filter = (args[1] != 0).then(|| {
                let face = memory.read_bytes(args[1] + 28, 64).unwrap_or_default();
                let units: Vec<u16> = face.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
                wide_to_ansi(&units)
            });
            crate::win32::gdi::enum_font_families(ctx, memory, filter, args[2], args[3], true)
        }
        // ── SHLWAPI ──
        "PathFindFileNameW" => {
            let path = read_wstr(memory, args[0]);
            let start = path.iter().rposition(|&u| u == b'\\' as u16 || u == b'/' as u16 || u == b':' as u16).map(|i| i + 1).unwrap_or(0);
            args[0] + start as u32 * 2
        }
        "PathFindExtensionW" => {
            let path = read_wstr(memory, args[0]);
            let name_start = path.iter().rposition(|&u| u == b'\\' as u16).map(|i| i + 1).unwrap_or(0);
            let dot = path[name_start..].iter().rposition(|&u| u == b'.' as u16).map(|i| i + name_start);
            args[0] + dot.unwrap_or(path.len()) as u32 * 2
        }
        "PathIsUNCW" => {
            let path = read_wstr(memory, args[0]);
            u32::from(path.starts_with(&[b'\\' as u16, b'\\' as u16]))
        }
        "PathStripToRootW" => {
            let path = read_wstr(memory, args[0]);
            let root: Vec<u16> = if path.len() >= 2 && path[1] == b':' as u16 {
                let mut root = path[..2].to_vec();
                root.push(b'\\' as u16);
                root
            } else {
                path.iter().take_while(|&&u| u != b'\\' as u16).copied().collect()
            };
            write_wide(memory, args[0], &root, true);
            u32::from(!root.is_empty())
        }
        "PathFileExistsW" => {
            let path = crate::win32::crt::wide_path(&read_wstr(memory, args[0]));
            u32::from(crate::win32::crt::host_path_in(ctx, &path).is_some_and(|p| p.exists()))
        }
        "PathRemoveFileSpecW" => {
            let path = read_wstr(memory, args[0]);
            match path.iter().rposition(|&u| u == b'\\' as u16) {
                Some(index) => {
                    let keep = if index == 2 && path.get(1) == Some(&(b':' as u16)) { 3 } else { index };
                    write_wide(memory, args[0], &path[..keep], true);
                    u32::from(keep < path.len())
                }
                None => 0,
            }
        }
        "PathAddBackslashW" => {
            let mut path = read_wstr(memory, args[0]);
            if path.last() != Some(&(b'\\' as u16)) {
                path.push(b'\\' as u16);
                write_wide(memory, args[0], &path, true);
            }
            args[0] + path.len() as u32 * 2
        }
        // A path with a space in quotes (it fits in MAX_PATH), as a
        // command line or a service's ImagePath wants it; and back.
        "PathQuoteSpacesW" => {
            let path = read_wstr(memory, args[0]);
            if path.contains(&(b' ' as u16)) && path.len() + 3 <= 260 {
                let quoted: Vec<u16> = [b'"' as u16].into_iter().chain(path).chain([b'"' as u16]).collect();
                write_wide(memory, args[0], &quoted, true);
                1
            } else {
                0
            }
        }
        "PathUnquoteSpacesW" => {
            let path = read_wstr(memory, args[0]);
            if path.len() >= 2 && path.first() == Some(&(b'"' as u16)) && path.last() == Some(&(b'"' as u16)) {
                write_wide(memory, args[0], &path[1..path.len() - 1], true);
                1
            } else {
                0
            }
        }
        "PathAppendW" | "PathCombineW" => {
            let (target, first, second) = if name == "PathAppendW" { (args[0], args[0], args[1]) } else { (args[0], args[1], args[2]) };
            let mut path = read_wstr(memory, first);
            let more = read_wstr(memory, second);
            if !path.is_empty() && path.last() != Some(&(b'\\' as u16)) && more.first() != Some(&(b'\\' as u16)) {
                path.push(b'\\' as u16);
            }
            path.extend(more);
            write_wide(memory, target, &path, true);
            if name == "PathAppendW" { 1 } else { target }
        }
        // ── SHELL32 ──
        "SHGetSpecialFolderLocation" => {
            // The desktop and virtual folders as class items; file-system
            // folders by path.
            match crate::win32::shellfolder::special_items(args[1]).or_else(|| {
                special_folder(ctx, args[1]).and_then(|path| crate::win32::shellfolder::path_items("", &path))
            }) {
                Some(list) => {
                    let pidl = crate::win32::shellfolder::alloc_list(ctx, memory, &list);
                    let _ = memory.write_ptr(args[2], u64::from(pidl));
                    0
                }
                None => {
                    let _ = memory.write_ptr(args[2], 0);
                    0x8000_4005 // E_FAIL
                }
            }
        }
        "SHGetPathFromIDListW" => match pidl_path(memory, args[0]) {
            Some(path) => {
                // (The whole name, #703: not through the code page.)
                write_wide(memory, args[1], &path.encode_utf16().collect::<Vec<_>>(), true);
                1
            }
            None => 0,
        },
        "SHGetSpecialFolderPathW" | "SHGetFolderPathW" => {
            let (csidl, out) = if name == "SHGetFolderPathW" { (args[1] & 0xFF, args[4]) } else { (args[2] & 0xFF, args[1]) };
            match special_folder(ctx, csidl) {
                Some(path) => {
                    let _ = crate::win32::crt::resolve(ctx, path.as_bytes(), crate::win32::security::FileOp::Write).map(std::fs::create_dir_all);
                    write_wide(memory, out, &path.encode_utf16().collect::<Vec<_>>(), true);
                    if name == "SHGetFolderPathW" { 0 } else { 1 }
                }
                None => {
                    if name == "SHGetFolderPathW" { 0x8000_4005 } else { 0 }
                }
            }
        }
        "ILFree" => {
            ctx.shared.borrow_mut().heap.free(args[0]);
            0
        }
        "SHBrowseForFolderW" => 0, // cancelled
        "SHChangeNotify" => 0,
        "ShellExecuteW" => {
            let operation = String::from_utf8_lossy(&wide_to_ansi(&read_wstr(memory, args[1]))).into_owned();
            // (The file and the folder are paths: UTF-8, whole, #706.)
            let file = String::from_utf16_lossy(&read_wstr(memory, args[2]));
            let opens = operation.is_empty() || operation.eq_ignore_ascii_case("open") || operation.eq_ignore_ascii_case("runas");
            // (The parameters too: the program's command line whole, #726.)
            let parameters = if args[3] == 0 { Vec::new() } else { crate::win32::crt::wide_path(&read_wstr(memory, args[3])) };
            let directory = if args[4] == 0 { Vec::new() } else { crate::win32::crt::wide_path(&read_wstr(memory, args[4])) };
            // A folder: the shell's folder window (#122).
            if crate::win32::explorer::shell_execute(ctx, operation.as_bytes(), file.as_bytes(), &directory) {
                return ok(42);
            }
            // A document: the program associated with it opens it.
            let (opened, parameters) = crate::win32::assoc::for_shell_execute(ctx, operation.as_bytes(), file.as_bytes(), &parameters);
            // A picture no program that is there opens: the shell's
            // picture viewer (#1031).
            if crate::win32::explorer::open_picture(ctx, operation.as_bytes(), file.as_bytes(), &directory, &opened) {
                return ok(42);
            }
            let file = String::from_utf8_lossy(&opened).into_owned();
            if opens && crate::win32::sync::is_program(file.as_bytes()) {
                let started = crate::win32::sync::shell_start(ctx, memory, operation.as_bytes(), file.as_bytes(), &parameters, &directory);
                let (value, error) = crate::win32::security::elevation::shell_execute_result(started.map(|_| ()));
                if error != 0 {
                    ctx.shared.borrow_mut().last_error = error;
                }
                return ok(value);
            }
            // The shell asks which registered program opens it (#593).
            if crate::win32::explorer::offer_url_choice(ctx, operation.as_bytes(), file.as_bytes()) {
                return ok(42);
            }
            if crate::win32::assoc::unopened_url(file.as_bytes()) {
                ctx.shared.borrow_mut().last_error = 1155; // ERROR_NO_ASSOCIATION
                return ok(31); // SE_ERR_NOASSOC
            }
            eprintln!("[shell] ShellExecute {operation:?} {file:?} (only programs are started)");
            42 // > 32: success
        }
        // ── OLE32, OLEACC, WINSPOOL ──
        "CoCreateGuid" => {
            let seed = ctx.shared.borrow().started.elapsed().as_nanos() as u64 ^ 0x9E37_79B9_7F4A_7C15;
            let mut bytes = Vec::with_capacity(16);
            let mut state = seed;
            for _ in 0..16 {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                bytes.push(state as u8);
            }
            let _ = memory.write_bytes(args[0], &bytes);
            0
        }
        "LresultFromObject" => 0,
        "CreateStdAccessibleObject" => 0x8000_4001, // E_NOTIMPL
        // The printer (#644).
        "OpenPrinterW" | "DocumentPropertiesW" | "GetDefaultPrinterW" | "EnumPrintersW" => crate::win32::gdi::printer::winspool(ctx, memory, name, args).unwrap_or(0),
        // ── COMCTL32 ──
        "InitCommonControlsEx" => 1,
        "InitCommonControls" => 0,
        _ => {
            temps.free(ctx);
            return None;
        }
    };
    temps.free(ctx);
    ok(value)
}

/// Paths of the special folders (`CSIDL_*`).
pub(crate) fn special_folder(ctx: &ApiContext, csidl: u32) -> Option<String> {
    // CSIDL_SYSTEM: the system folder the process is told (System32,
    // which is SysWOW64 for it, for a 32-bit program under WOW64).
    if csidl & 0xFF == 0x25 {
        return Some(crate::win32::system_directory(ctx).to_string());
    }
    // CSIDL_PROGRAM_FILES, CSIDL_PROGRAM_FILES_COMMON: the (x86) folders
    // for a 32-bit program under WOW64 (#483).
    if crate::win32::wow64(ctx) {
        match csidl & 0xFF {
            0x26 => return Some(crate::win32::PROGRAM_FILES_X86.to_string()),
            0x2B => return Some(format!("{}\\Common Files", crate::win32::PROGRAM_FILES_X86)),
            _ => {}
        }
    }
    let token = ctx.shared.borrow().token.clone();
    crate::win32::security::profile::special_folder(&token, csidl)
}

/// An item ID list for a file-system path (see `shellfolder`).
pub(crate) fn make_pidl(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &str) -> u32 {
    let list = crate::win32::shellfolder::path_items("", path).unwrap_or_default();
    crate::win32::shellfolder::alloc_list(ctx, memory, &list)
}

pub(crate) fn pidl_path(memory: &mut dyn GuestMemory, pidl: u32) -> Option<String> {
    crate::win32::shellfolder::pidl_path(memory, pidl)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// #483: a 32-bit program under WOW64 is told the (x86) program files
    /// folders (CSIDL_PROGRAM_FILES, CSIDL_PROGRAM_FILES_COMMON); a 64-bit
    /// program and a Windows 95 one the plain ones; the X86 ones are the
    /// same for all.
    #[test]
    fn a_wow64_programs_program_files_folder_is_the_x86_one() {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().needs_nt = true;
        assert_eq!(special_folder(&ctx, 0x26).as_deref(), Some("C:\\Program Files (x86)"));
        assert_eq!(special_folder(&ctx, 0x8026).as_deref(), Some("C:\\Program Files (x86)"), "CSIDL_FLAG_CREATE");
        assert_eq!(special_folder(&ctx, 0x2B).as_deref(), Some("C:\\Program Files (x86)\\Common Files"));
        assert_eq!(special_folder(&ctx, 0x2A).as_deref(), Some("C:\\Program Files (x86)"));
        assert_eq!(crate::win32::program_files(&ctx), "C:\\Program Files (x86)");
        let x64 = ApiContext::default();
        x64.shared.borrow_mut().x64 = true;
        x64.shared.borrow_mut().needs_nt = true;
        assert_eq!(special_folder(&x64, 0x26).as_deref(), Some("C:\\Program Files"));
        assert_eq!(special_folder(&x64, 0x2B).as_deref(), Some("C:\\Program Files\\Common Files"));
        assert_eq!(special_folder(&x64, 0x2A).as_deref(), Some("C:\\Program Files (x86)"));
        let windows_95 = ApiContext::default();
        assert_eq!(special_folder(&windows_95, 0x26).as_deref(), Some("C:\\Program Files"));
        assert_eq!(crate::win32::program_files(&windows_95), "C:\\Program Files");
    }

    fn hello() -> crate::kernel::pe::PeImage {
        let bytes = std::fs::read(concat!(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."), "/binaries/guests/HELLO.EXE")).unwrap();
        crate::kernel::pe::PeImage::parse(bytes).unwrap()
    }

    fn importing(dll: &str, name: &str) -> crate::kernel::pe::PeImage {
        let mut image = hello();
        image.imports.push(crate::kernel::pe::DllImport {
            dll: dll.into(),
            names: vec![crate::kernel::pe::ImportName::ByName(name.into())],
            original_thunk_rva: 0,
            first_thunk_rva: 0,
        });
        image
    }

    struct Flat(Vec<u8>);
    impl GuestMemory for Flat {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.0.get(va as usize..va as usize + len).map(<[u8]>::to_vec)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.0.get_mut(va as usize..va as usize + bytes.len())?.copy_from_slice(bytes);
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn ptr_size(&self) -> u32 {
            4
        }
        fn current_thread(&self) -> u32 {
            1
        }
        fn current_tib(&self) -> u32 {
            0
        }
    }

    #[test]
    fn a_w_function_given_a_count_of_gigabytes_copies_only_what_the_text_needs() {
        // GetCurrentDirectoryW(0x7FFFFFFF, buffer) (#348): the ANSI copy
        // made for it had room for the count, 2 GiB of OTW's heap; and a
        // count of 0xFFFFFFFF overflowed. Windows writes the directory.
        let ctx = ApiContext::default();
        for count in [0x7FFF_FFFF, 0xFFFF_FFFF] {
            let mut memory = crate::win32::nt6::testing::Sparse::new(4);
            let length = dispatch(&ctx, &mut memory, "KERNEL32.dll", "GetCurrentDirectoryW", &[count, 0x5000], 0).unwrap().value;
            assert!(length > 0, "{count:#x}");
            let text = read_wstr(&mut memory, 0x5000);
            assert_eq!(text.len() as u32, length);
            assert_eq!(text.get(1), Some(&(b':' as u16)), "{}", String::from_utf16_lossy(&text));
        }
    }

    #[test]
    fn logical_drive_strings_wide() {
        if crate::win32::crt::drive_d_root().is_some() {
            return;
        }
        let ctx = ApiContext::default();
        let mut m = Flat(vec![0xAA; 0x200]);
        let call = |m: &mut Flat, length: u32| native(&ctx, m, "KERNEL32.dll", "GetLogicalDriveStringsW", &[length, 0x100], 2, 0).unwrap().value;
        // Too small: what is needed, nothing written.
        assert_eq!(call(&mut m, 2), 5);
        assert_eq!(m.0[0x100], 0xAA);
        assert_eq!(call(&mut m, 5), 4);
        let units: Vec<u16> = m.0[0x100..0x10A].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(units, "C:\\\0\0".encode_utf16().collect::<Vec<_>>());
    }

    #[test]
    fn paths_with_spaces_are_quoted_and_unquoted() {
        let ctx = ApiContext::default();
        let mut m = Flat(vec![0; 0x400]);
        let put = |m: &mut Flat, text: &str| {
            let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
            let _ = m.write_bytes(0x100, &units);
        };
        let read = |m: &mut Flat| String::from_utf16_lossy(&read_wstr(m, 0x100));
        let call = |m: &mut Flat, name: &str| native(&ctx, m, "SHLWAPI.dll", name, &[0x100], 1, 0).unwrap().value;
        // What Mozilla's maintenance service makes its ImagePath with.
        put(&mut m, r"C:\Program Files\Mozilla Maintenance Service\maintenanceservice.exe");
        assert_eq!(call(&mut m, "PathQuoteSpacesW"), 1);
        assert_eq!(read(&mut m), r#""C:\Program Files\Mozilla Maintenance Service\maintenanceservice.exe""#);
        assert_eq!(call(&mut m, "PathUnquoteSpacesW"), 1);
        assert_eq!(read(&mut m), r"C:\Program Files\Mozilla Maintenance Service\maintenanceservice.exe");
        put(&mut m, r"C:\WINDOWS\notepad.exe");
        assert_eq!(call(&mut m, "PathQuoteSpacesW"), 0);
        assert_eq!(read(&mut m), r"C:\WINDOWS\notepad.exe");
        assert_eq!(call(&mut m, "PathUnquoteSpacesW"), 0);
    }

    /// #676: a character message reaches an ANSI window procedure in the
    /// code page and a Unicode one as UTF-16, whoever gave it: the
    /// keyboard's UTF-16 WM_CHAR (dispatched or sent), an ANSI program's
    /// byte (SendMessageA, PostMessageA), a W caller's unit (SendMessageW).
    /// A character the code page lacks is '?' to the ANSI procedure. In a
    /// 32-bit and a 64-bit process.
    #[test]
    fn a_character_reaches_an_ansi_procedure_in_its_code_page() {
        const ANSI: u32 = 0x40_1000;
        const WIDE: u32 = 0x40_2000;
        const WM_CHAR: u32 = 0x0102;
        const WM_SYSCHAR: u32 = 0x0106;
        for x64 in [false, true] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = x64;
            {
                let mut shared = ctx.shared.borrow_mut();
                shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x10, wndproc: ANSI, ..Default::default() });
                shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x14, wndproc: WIDE, ..Default::default() });
            }
            mark_unicode(&ctx, WIDE);
            let mut memory = crate::win32::nt6::testing::Calls::new(crate::win32::nt6::testing::Sparse::new(if x64 { 8 } else { 4 }));
            // What the window procedure got as wParam, the message sent
            // inside OTW (TranslateMessage's WM_CHAR, a SendMessageA).
            let got = |memory: &mut crate::win32::nt6::testing::Calls, hwnd: u32, msg: u32, wparam: u32| {
                memory.calls.clear();
                crate::win32::user::send(&ctx, memory, hwnd, msg, wparam, 1);
                let (to, args) = memory.calls.pop().expect("the procedure is called");
                assert_eq!(to, u64::from(if hwnd == 0x10 { ANSI } else { WIDE }));
                args[2] as u32
            };
            // The keyboard's right single quotation mark.
            assert_eq!(got(&mut memory, 0x10, WM_CHAR, 0x2019), 0x92, "x64 {x64}");
            assert_eq!(got(&mut memory, 0x14, WM_CHAR, 0x2019), 0x2019);
            // A letter the code page lacks: its best fit (#707), else '?'.
            assert_eq!(got(&mut memory, 0x10, WM_CHAR, 0x017C), u32::from(b'z'));
            assert_eq!(got(&mut memory, 0x10, WM_CHAR, 0x4E2D), u32::from(b'?'));
            assert_eq!(got(&mut memory, 0x14, WM_CHAR, 0x017C), 0x017C);
            // Each half of an emoji.
            assert_eq!(got(&mut memory, 0x10, WM_CHAR, 0xD83D), u32::from(b'?'));
            assert_eq!(got(&mut memory, 0x14, WM_CHAR, 0xD83D), 0xD83D);
            // An ANSI program's byte: as it is to an ANSI procedure, as
            // UTF-16 to a Unicode one.
            assert_eq!(got(&mut memory, 0x10, WM_CHAR, 0x92), 0x92);
            assert_eq!(got(&mut memory, 0x14, WM_CHAR, 0x92), 0x2019);
            assert_eq!(got(&mut memory, 0x14, WM_CHAR, 0x80), 0x20AC, "Windows-1252's euro (#695)");
            // Latin-1 is itself either way; WM_SYSCHAR too.
            assert_eq!(got(&mut memory, 0x10, WM_SYSCHAR, 0xE9), 0xE9);
            assert_eq!(got(&mut memory, 0x14, WM_SYSCHAR, 0xE9), 0xE9);
            assert_eq!(got(&mut memory, 0x10, WM_SYSCHAR, 0x0105), u32::from(b'a'), "ą's best fit (#707)");
            // Other messages keep their wParam.
            assert_eq!(got(&mut memory, 0x10, 0x0100, 0x2019), 0x2019, "WM_KEYDOWN");
            // A W caller's SendMessageW to the ANSI window.
            memory.calls.clear();
            dispatch(&ctx, &mut memory, "USER32.dll", "SendMessageW", &[0x10, WM_CHAR, 0x2019, 1], 0).unwrap();
            assert_eq!(memory.calls.pop().unwrap().1[2], 0x92);
            memory.calls.clear();
            dispatch(&ctx, &mut memory, "USER32.dll", "SendMessageW", &[0x14, WM_CHAR, 0x017C, 1], 0).unwrap();
            assert_eq!(memory.calls.pop().unwrap().1[2], 0x017C);
        }
        // DispatchMessageW of a MSG the keyboard queued (32-bit).
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x10, wndproc: ANSI, ..Default::default() });
        let mut memory = crate::win32::nt6::testing::Calls::new(crate::win32::nt6::testing::Sparse::new(4));
        let msg = 0x2_0000;
        for (at, value) in [(0, 0x10), (4, WM_CHAR), (8, 0x2019), (12, 1)] {
            memory.write_u32(msg + at, value).unwrap();
        }
        dispatch(&ctx, &mut memory, "USER32.dll", "DispatchMessageW", &[msg], 0).unwrap();
        assert_eq!(memory.calls.pop().unwrap().1[2], 0x92);
    }

    /// #691: a message loop gets a character message as Windows gives it
    /// when the message is fetched: GetMessageA and PeekMessageA in the
    /// code page (the keyboard's U+2019 as 0x92, a letter the code page
    /// lacks as '?'), GetMessageW and PeekMessageW as UTF-16 (an ANSI
    /// program's posted 0x92 as U+2019); PostMessageA's and PostMessageW's
    /// characters reach either side so. Other messages keep their wParam.
    /// DispatchMessageA of what GetMessageA gave still reaches an ANSI
    /// procedure in the code page and a Unicode one as UTF-16. In a 32-bit
    /// and a 64-bit process (their MSG layouts).
    #[test]
    fn a_message_loop_gets_a_character_in_the_form_of_its_get_message() {
        const ANSI: u32 = 0x40_1000;
        const WIDE: u32 = 0x40_2000;
        const WM_KEYDOWN: u32 = 0x0100;
        const WM_CHAR: u32 = 0x0102;
        const WM_DEADCHAR: u32 = 0x0103;
        const WM_SYSCHAR: u32 = 0x0106;
        const WM_SYSDEADCHAR: u32 = 0x0107;
        const MSG: u32 = 0x2_0000;
        for x64 in [false, true] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = x64;
            {
                let mut shared = ctx.shared.borrow_mut();
                shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x10, wndproc: ANSI, ..Default::default() });
                shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x14, wndproc: WIDE, ..Default::default() });
            }
            mark_unicode(&ctx, WIDE);
            let mut memory = crate::win32::nt6::testing::Calls::new(crate::win32::nt6::testing::Sparse::new(if x64 { 8 } else { 4 }));
            let api = |memory: &mut crate::win32::nt6::testing::Calls, name: &str, args: &[u32]| {
                crate::win32::dispatch_with_memory(&ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).expect(name).value
            };
            // A message queued (as the keyboard's TranslateMessage does),
            // then fetched: (message, wParam) as the loop got them.
            let fetch = |memory: &mut crate::win32::nt6::testing::Calls, hwnd: u32, msg: u32, wparam: u32, how: &str| {
                ctx.shared.borrow_mut().gui.posted.push_back(crate::win32::GuestMessage { hwnd, message: msg, wparam, lparam: 1 });
                let got = match how {
                    "GetMessageA" | "GetMessageW" => api(memory, how, &[MSG, 0, 0, 0]),
                    _ => api(memory, how, &[MSG, 0, 0, 0, 1]),
                };
                assert_eq!(got, 1, "{how}");
                let view = crate::win32::x64::View::new(memory, &crate::win32::x64::MSG, MSG);
                assert_eq!(view.get32(memory, 1), msg, "{how}");
                view.get32(memory, 2)
            };
            for a in ["GetMessageA", "PeekMessageA"] {
                // The keyboard's right single quotation mark, é, ż, half an emoji.
                assert_eq!(fetch(&mut memory, 0x10, WM_CHAR, 0x2019, a), 0x92, "{a}, x64 {x64}");
                assert_eq!(fetch(&mut memory, 0x10, WM_CHAR, 0xE9, a), 0xE9, "{a}");
                assert_eq!(fetch(&mut memory, 0x10, WM_CHAR, 0x017C, a), u32::from(b'z'), "{a}: ż's best fit (#707)");
                assert_eq!(fetch(&mut memory, 0x10, WM_CHAR, 0xD83D, a), u32::from(b'?'), "{a}");
                // To a Unicode window's message too: the loop decides.
                assert_eq!(fetch(&mut memory, 0x14, WM_CHAR, 0x2019, a), 0x92, "{a}");
                for msg in [WM_DEADCHAR, WM_SYSCHAR, WM_SYSDEADCHAR] {
                    assert_eq!(fetch(&mut memory, 0x10, msg, 0x2019, a), 0x92, "{a} {msg:#x}");
                }
                assert_eq!(fetch(&mut memory, 0x10, WM_KEYDOWN, 0x2019, a), 0x2019, "{a}: no character");
            }
            for w in ["GetMessageW", "PeekMessageW"] {
                assert_eq!(fetch(&mut memory, 0x14, WM_CHAR, 0x2019, w), 0x2019, "{w}, x64 {x64}");
                assert_eq!(fetch(&mut memory, 0x14, WM_CHAR, 0x017C, w), 0x017C, "{w}");
                assert_eq!(fetch(&mut memory, 0x14, WM_CHAR, 0xD83D, w), 0xD83D, "{w}");
                // An ANSI program's byte, as UTF-16.
                assert_eq!(fetch(&mut memory, 0x10, WM_CHAR, 0x92, w), 0x2019, "{w}");
                assert_eq!(fetch(&mut memory, 0x10, WM_SYSCHAR, 0x80, w), 0x20AC, "{w}: the euro (#695)");
                assert_eq!(fetch(&mut memory, 0x10, WM_KEYDOWN, 0x92, w), 0x92, "{w}: no character");
            }
            // Posted: PostMessageA's byte to a GetMessageW loop, PostMessageW's
            // unit to a GetMessageA one; PeekMessage without PM_REMOVE
            // converts it too and leaves it as it was.
            let posted = |memory: &mut crate::win32::nt6::testing::Calls, post: &str, wparam: u32, peek: &str, get: &str| {
                assert_ne!(api(memory, post, &[0x10, WM_CHAR, wparam, 1]), 0);
                assert_eq!(api(memory, peek, &[MSG, 0, 0, 0, 0]), 1);
                let view = crate::win32::x64::View::new(memory, &crate::win32::x64::MSG, MSG);
                let peeked = view.get32(memory, 2);
                assert_ne!(api(memory, get, &[MSG, 0, 0, 0]), 0);
                (peeked, view.get32(memory, 2))
            };
            assert_eq!(posted(&mut memory, "PostMessageA", 0x92, "PeekMessageW", "GetMessageW"), (0x2019, 0x2019));
            assert_eq!(posted(&mut memory, "PostMessageW", 0x2019, "PeekMessageA", "GetMessageA"), (0x92, 0x92));
            assert_eq!(posted(&mut memory, "PostMessageW", 0x017C, "PeekMessageW", "GetMessageA"), (0x017C, u32::from(b'z')));
            assert_eq!(posted(&mut memory, "PostMessageA", 0x92, "PeekMessageA", "GetMessageA"), (0x92, 0x92));
            assert!(!ctx.shared.borrow().gui.fetching_wide, "the mark does not outlive the call");
            // DispatchMessageA of what GetMessageA gave: in the code page to
            // the ANSI procedure, as UTF-16 to the Unicode one.
            for (hwnd, proc_va, expected) in [(0x10, ANSI, 0x92), (0x14, WIDE, 0x2019)] {
                fetch(&mut memory, hwnd, WM_CHAR, 0x2019, "GetMessageA");
                memory.calls.clear();
                api(&mut memory, "DispatchMessageA", &[MSG]);
                let (to, args) = memory.calls.pop().expect("the procedure is called");
                assert_eq!((to, args[2] as u32), (u64::from(proc_va), expected), "x64 {x64}");
            }
            // And DispatchMessageW of what GetMessageW gave.
            for (hwnd, proc_va, expected) in [(0x10, ANSI, 0x92), (0x14, WIDE, 0x2019)] {
                fetch(&mut memory, hwnd, WM_CHAR, 0x92, "GetMessageW");
                memory.calls.clear();
                api(&mut memory, "DispatchMessageW", &[MSG]);
                let (to, args) = memory.calls.pop().expect("the procedure is called");
                assert_eq!((to, args[2] as u32), (u64::from(proc_va), expected), "x64 {x64}");
            }
        }
    }

    /// CHARMSG.EXE and CHARMSG32.EXE (charmsg.c until #1048, #691) line
    /// by line, without the program: "’éż" typed four times, fetched with
    /// GetMessageA, GetMessageW, GetMessageA and PeekMessageW in turn and
    /// dispatched with the same letter's DispatchMessage, into an ANSI
    /// window (rounds 1 and 2) and a Unicode one (3 and 4); then a
    /// character posted with PostMessageA fetched by GetMessageW and one
    /// posted with PostMessageW fetched by PeekMessageA and dispatched to
    /// the ANSI window. What the loop got in its MSG and what the window
    /// procedure got, as Windows (code page 1252): ż, which the code page
    /// lacks, is its best fit 'z' (#707) to the A functions and stays so
    /// for a Unicode procedure reached through them.
    #[test]
    fn charmsg_guest_lines_typed_and_posted_characters() {
        const ANSI: u32 = 0x40_1000;
        const WIDE: u32 = 0x40_2000;
        const WM_CHAR: u32 = 0x0102;
        const MSG: u32 = 0x2_0000;
        let expected = [
            // GetMessageA, DispatchMessageA to the ANSI window.
            "1 get 92", "1 procA 92", "1 get e9", "1 procA e9", "1 get 7a", "1 procA 7a",
            // GetMessageW, DispatchMessageW to the ANSI window.
            "2 get 2019", "2 procA 92", "2 get e9", "2 procA e9", "2 get 17c", "2 procA 7a",
            // GetMessageA, DispatchMessageA to the Unicode window: what the
            // code page lacks stays its best fit.
            "3 get 92", "3 procW 2019", "3 get e9", "3 procW e9", "3 get 7a", "3 procW 7a",
            // PeekMessageW, DispatchMessageW to the Unicode window.
            "4 get 2019", "4 procW 2019", "4 get e9", "4 procW e9", "4 get 17c", "4 procW 17c",
            // Posted: PostMessageA's 0x92 to GetMessageW, PostMessageW's ż
            // to PeekMessageA (then dispatched to the ANSI window).
            "p postA-getW 2019", "p postW-peekA 7a", "p procA 7a",
        ];
        for x64 in [false, true] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = x64;
            {
                let mut shared = ctx.shared.borrow_mut();
                shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x10, wndproc: ANSI, ..Default::default() });
                shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x14, wndproc: WIDE, ..Default::default() });
            }
            mark_unicode(&ctx, WIDE);
            let mut memory = crate::win32::nt6::testing::Calls::new(crate::win32::nt6::testing::Sparse::new(if x64 { 8 } else { 4 }));
            let api = |memory: &mut crate::win32::nt6::testing::Calls, name: &str, args: &[u32]| {
                crate::win32::dispatch_with_memory(&ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).expect(name).value
            };
            let wparam = |memory: &mut crate::win32::nt6::testing::Calls| {
                let view = crate::win32::x64::View::new(memory, &crate::win32::x64::MSG, MSG);
                assert_eq!(view.get32(memory, 1), WM_CHAR);
                view.get32(memory, 2)
            };
            // DispatchMessage `letter`: what the procedure got, as the guest says it.
            let dispatched = |memory: &mut crate::win32::nt6::testing::Calls, round: &str, letter: &str| {
                memory.calls.clear();
                api(memory, &format!("DispatchMessage{letter}"), &[MSG]);
                let (to, args) = memory.calls.pop().expect("the procedure is called");
                format!("{round} proc{} {:x}", if to == u64::from(ANSI) { "A" } else { "W" }, args[2] as u32)
            };
            let mut lines = Vec::new();
            for (round, focus, get, letter) in [("1", 0x10, "GetMessageA", "A"), ("2", 0x10, "GetMessageW", "W"), ("3", 0x14, "GetMessageA", "A"), ("4", 0x14, "PeekMessageW", "W")] {
                for typed in [0x2019, 0xE9, 0x017C] {
                    // As the keyboard's TranslateMessage queues it.
                    ctx.shared.borrow_mut().gui.posted.push_back(crate::win32::GuestMessage { hwnd: focus, message: WM_CHAR, wparam: typed, lparam: 1 });
                    let got = if get == "PeekMessageW" { api(&mut memory, get, &[MSG, 0, 0, 0, 1]) } else { api(&mut memory, get, &[MSG, 0, 0, 0]) };
                    assert_eq!(got, 1, "{get}");
                    lines.push(format!("{round} get {:x}", wparam(&mut memory)));
                    lines.push(dispatched(&mut memory, round, letter));
                }
            }
            assert_ne!(api(&mut memory, "PostMessageA", &[0x14, WM_CHAR, 0x92, 0]), 0);
            assert_eq!(api(&mut memory, "GetMessageW", &[MSG, 0, 0, 0]), 1);
            lines.push(format!("p postA-getW {:x}", wparam(&mut memory)));
            assert_ne!(api(&mut memory, "PostMessageW", &[0x10, WM_CHAR, 0x17C, 0]), 0);
            assert_eq!(api(&mut memory, "PeekMessageA", &[MSG, 0, WM_CHAR, WM_CHAR, 1]), 1);
            lines.push(format!("p postW-peekA {:x}", wparam(&mut memory)));
            lines.push(dispatched(&mut memory, "p", "A"));
            assert_eq!(lines, expected, "x64 {x64}");
        }
    }

    #[test]
    fn call_window_proc_w_passes_text_as_it_is_but_to_ansi_procedures() {
        // #461: WPF's HwndWrapper window procedure passes each message on
        // with CallWindowProcW to its managed DefWndProc stub, a procedure
        // OTW never saw installed, which passes it to DefWindowProcW's
        // address the same way. Windows calls a procedure's address with
        // the message as it is (scripts/windows-oracle/wpfuser.cpp: a
        // Unicode subclass's CallWindowProcW to DefWindowProcW's address
        // keeps "OTW WPF"); OTW gave both the text in ANSI, which the
        // second read as UTF-16, and the title became "???".
        const UNKNOWN: u32 = 0x7000;
        const ANSI_CLASS: u32 = 0x7100;
        const ANSI_WINDOW: u32 = 0x7200;
        const WIDE: u32 = 0x7300;
        // (Text above the first 64 KiB: below, lParam is no pointer.)
        const TEXT: u32 = 0x2_0000;
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.classes.push(crate::win32::GuestClass { name: "AnsiClass".into(), wndproc: ANSI_CLASS, ..Default::default() });
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x10, wndproc: ANSI_WINDOW, ..Default::default() });
        }
        mark_unicode(&ctx, WIDE);
        let mut memory = crate::win32::nt6::testing::Calls::new(crate::win32::nt6::testing::Sparse::new(4));
        write_wide(&mut memory, TEXT, &"OTW WPF".encode_utf16().collect::<Vec<_>>(), true);
        let mut call = |procedure: u32| {
            memory.calls.clear();
            dispatch(&ctx, &mut memory, "USER32.dll", "CallWindowProcW", &[procedure, 0x10, WM_SETTEXT, 0, TEXT], 0).unwrap();
            let (to, args) = memory.calls.pop().expect("the procedure is called");
            assert_eq!(to, u64::from(procedure));
            let lparam = args[3] as u32;
            (lparam, read_cstr(&mut memory, lparam), read_wstr(&mut memory, lparam))
        };
        for procedure in [UNKNOWN, WIDE] {
            let (lparam, _, wide) = call(procedure);
            assert_eq!(lparam, TEXT, "{procedure:#x}: the caller's text");
            assert_eq!(String::from_utf16_lossy(&wide), "OTW WPF");
        }
        for procedure in [ANSI_CLASS, ANSI_WINDOW] {
            let (lparam, ansi, _) = call(procedure);
            assert_ne!(lparam, TEXT, "{procedure:#x}: an ANSI copy");
            assert_eq!(ansi, b"OTW WPF");
        }
    }

    /// Memory whose guest calls note, as they happen, the ANSI text the
    /// program's code is handed: a window procedure's lParam (WM_SETTEXT,
    /// LB_ADDSTRING) or its CREATESTRUCT's name (WM_NCCREATE, WM_CREATE), a
    /// WH_CBT hook's CBT_CREATEWND's; and answer WM_GETTEXT with `answer`.
    struct Program {
        memory: crate::win32::nt6::testing::Sparse,
        /// (procedure, message or hook code, text).
        seen: Vec<(u32, u32, Vec<u8>)>,
        /// What the procedure had as `wide_arg` while it ran.
        offered: Vec<Option<(Vec<u8>, Vec<u16>)>>,
        answer: Vec<u8>,
        shared: std::rc::Rc<core::cell::RefCell<crate::win32::SharedState>>,
    }

    impl Program {
        fn new(ctx: &ApiContext, x64: bool) -> Self {
            let memory = crate::win32::nt6::testing::Sparse::new(if x64 { 8 } else { 4 });
            Self { memory, seen: Vec::new(), offered: Vec::new(), answer: Vec::new(), shared: ctx.shared.clone() }
        }

        fn name(&mut self, cs: u32) -> Vec<u8> {
            let va = crate::win32::x64::View::new(&mut self.memory, &crate::win32::x64::CREATESTRUCT, cs).get32(&mut self.memory, 9);
            read_cstr(&mut self.memory, va)
        }
    }

    impl GuestMemory for Program {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            self.memory.ptr_size()
        }
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            let func = func as u32;
            let args: Vec<u32> = args.iter().map(|&a| a as u32).collect();
            self.offered.push(self.shared.borrow().gui.wide_arg.clone());
            if args.len() == 3 {
                // A hook: HCBT_CREATEWND's CBT_CREATEWND; let it be made.
                let cs = crate::win32::x64::View::new(&mut self.memory, &crate::win32::x64::CBT_CREATEWND, args[2]).get32(&mut self.memory, 0);
                let name = self.name(cs);
                self.seen.push((func, args[0], name));
                return Some(0);
            }
            let (msg, wparam, lparam) = (args[1], args[2], args[3]);
            match msg {
                WM_SETTEXT | 0x0180 => {
                    let text = read_cstr(&mut self.memory, lparam);
                    self.seen.push((func, msg, text));
                }
                WM_NCCREATE | WM_CREATE => {
                    let name = self.name(lparam);
                    self.seen.push((func, msg, name));
                }
                WM_GETTEXT => {
                    let mut answer = self.answer.clone();
                    answer.truncate(wparam as usize - 1);
                    answer.push(0);
                    let _ = self.memory.write_bytes(lparam, &answer);
                    return Some(answer.len() as u64 - 1);
                }
                _ => {}
            }
            Some(1)
        }
        fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
            self.call_guest_at(func.into(), args)
        }
        fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
            let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
            self.call_guest_at(func.into(), &wide).map(|value| value as u32)
        }
    }

    /// #788: text a W caller gives reaches an ANSI program's window
    /// procedure (a W window subclassed with SetWindowLongA, a listbox's)
    /// in its best-fit form, as Windows' RtlUnicodeToMultiByteN gives it
    /// (ż as 'z', ó as itself), not OTW's own '?': SetWindowTextW,
    /// SendMessageW and CallWindowProcW, WM_SETTEXT and LB_ADDSTRING. What
    /// it hands on unchanged still says all the W caller's text did
    /// (`wide_arg`). A Unicode procedure gets the text whole. In a 32-bit
    /// and a 64-bit process.
    #[test]
    fn a_w_callers_text_reaches_an_ansi_procedure_in_its_best_fit() {
        const ANSI: u32 = 0x40_1000;
        const WIDE: u32 = 0x40_2000;
        const LB_ADDSTRING: u32 = 0x0180;
        const TEXT: u32 = 0x2_0000;
        let zolw: Vec<u16> = "Żółw".encode_utf16().collect();
        for x64 in [false, true] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = x64;
            {
                let mut shared = ctx.shared.borrow_mut();
                shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x10, wndproc: ANSI, ..Default::default() });
                shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x14, wndproc: WIDE, ..Default::default() });
            }
            mark_unicode(&ctx, WIDE);
            let mut memory = Program::new(&ctx, x64);
            write_wide(&mut memory, TEXT, &zolw, true);
            dispatch(&ctx, &mut memory, "USER32.dll", "SetWindowTextW", &[0x10, TEXT], 0).unwrap();
            assert_eq!(memory.seen.pop(), Some((ANSI, WM_SETTEXT, b"Z\xF3lw".to_vec())), "x64 {x64}");
            // What it hands on unchanged is the W caller's text whole.
            let offered = memory.offered.pop().unwrap();
            assert_eq!(offered, Some((b"Z\xF3lw".to_vec(), zolw.clone())));
            assert_eq!(ctx.shared.borrow().gui.wide_arg, None, "put back");
            for (name, args) in [
                ("SendMessageW", vec![0x10, WM_SETTEXT, 0, TEXT]),
                ("SendMessageW", vec![0x10, LB_ADDSTRING, 0, TEXT]),
                ("CallWindowProcW", vec![ANSI, 0x10, WM_SETTEXT, 0, TEXT]),
            ] {
                dispatch(&ctx, &mut memory, "USER32.dll", name, &args, 0).unwrap();
                let (to, _, text) = memory.seen.pop().expect(name);
                assert_eq!((to, text), (ANSI, b"Z\xF3lw".to_vec()), "{name} {args:x?}");
            }
            // A character neither the code page nor a best fit has: '?'.
            write_wide(&mut memory, TEXT, &"中ż".encode_utf16().collect::<Vec<_>>(), true);
            dispatch(&ctx, &mut memory, "USER32.dll", "SetWindowTextW", &[0x10, TEXT], 0).unwrap();
            assert_eq!(memory.seen.pop().unwrap().2, b"?z");
            // A Unicode procedure: UTF-16 whole.
            write_wide(&mut memory, TEXT, &zolw, true);
            memory.seen.clear();
            dispatch(&ctx, &mut memory, "USER32.dll", "SetWindowTextW", &[0x14, TEXT], 0).unwrap();
            assert!(memory.seen.pop().is_some_and(|(to, _, _)| to == WIDE));
            // An ANSI program's own text is as it gave it.
            let _ = memory.write_bytes(TEXT, b"?\xF3lw\0");
            dispatch_with_memory(&ctx, &mut memory, "USER32.dll", ImportName::named("SetWindowTextA"), &[0x10, TEXT], 0).unwrap();
            assert_eq!(memory.seen.pop().unwrap().2, b"?\xF3lw");
        }
    }

    /// #788: an ANSI program's WH_CBT hook (SetWindowsHookExA) and window
    /// procedure get CreateWindowExW's window name in CREATESTRUCTA in its
    /// best fit (HCBT_CREATEWND, WM_NCCREATE, WM_CREATE); the window keeps
    /// the name whole. In a 32-bit and a 64-bit process.
    #[test]
    fn an_ansi_hook_and_procedure_get_create_window_ex_ws_name_in_its_best_fit() {
        const ANSI: u32 = 0x40_1000;
        const HOOK: u32 = 0x40_3000;
        const CLASS: u32 = 0x2_0000;
        const TITLE: u32 = 0x2_1000;
        for x64 in [false, true] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = x64;
            ctx.shared.borrow_mut().gui.classes.push(crate::win32::GuestClass { name: "AnsiClass".into(), wndproc: ANSI, ..Default::default() });
            let mut memory = Program::new(&ctx, x64);
            write_wide(&mut memory, CLASS, &"AnsiClass".encode_utf16().collect::<Vec<_>>(), true);
            write_wide(&mut memory, TITLE, &"Żółw".encode_utf16().collect::<Vec<_>>(), true);
            let hook = dispatch_with_memory(&ctx, &mut memory, "USER32.dll", ImportName::named("SetWindowsHookExA"), &[5, HOOK, MODULE, 0], 0).unwrap().value;
            assert_ne!(hook, 0);
            let args = [0, CLASS, TITLE, 0, 0, 0, 100, 100, 0, 0, 0, 0];
            let hwnd = dispatch(&ctx, &mut memory, "USER32.dll", "CreateWindowExW", &args, 0).unwrap().value;
            assert_ne!(hwnd, 0, "x64 {x64}");
            let seen: Vec<_> = memory.seen.iter().map(|(to, msg, text)| (*to, *msg, text.clone())).collect();
            assert_eq!(
                seen[..3],
                [(HOOK, 3, b"Z\xF3lw".to_vec()), (ANSI, WM_NCCREATE, b"Z\xF3lw".to_vec()), (ANSI, WM_CREATE, b"Z\xF3lw".to_vec())],
                "x64 {x64}"
            );
            let title = ctx.shared.borrow().gui.window(hwnd).map(|w| w.title.clone());
            assert_eq!(title.as_deref(), Some("Żółw"), "kept whole");
        }
    }

    /// #788: an ANSI program's procedure answers WM_GETTEXT in its code
    /// page: a W caller (GetWindowTextW) gets its bytes through the code
    /// page, not as OTW's own text (its symbols' bytes, 0x0E-0x19).
    #[test]
    fn an_ansi_procedures_answer_reaches_a_w_caller_through_the_code_page() {
        const ANSI: u32 = 0x40_1000;
        const BUFFER: u32 = 0x2_0000;
        for x64 in [false, true] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = x64;
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x10, wndproc: ANSI, ..Default::default() });
            let mut memory = Program::new(&ctx, x64);
            memory.answer = b"Z\xF3lw \x0E".to_vec();
            let copied = dispatch(&ctx, &mut memory, "USER32.dll", "GetWindowTextW", &[0x10, BUFFER, 64], 0).unwrap().value;
            assert_eq!(copied, 6, "x64 {x64}");
            assert_eq!(String::from_utf16_lossy(&read_wstr(&mut memory, BUFFER)), "Zólw \u{0E}");
            memory.answer = b"\x92ok".to_vec();
            dispatch(&ctx, &mut memory, "USER32.dll", "SendMessageW", &[0x10, WM_GETTEXT, 64, BUFFER], 0).unwrap();
            assert_eq!(String::from_utf16_lossy(&read_wstr(&mut memory, BUFFER)), "\u{2019}ok");
        }
    }

    // ── #793: hooks in their own form ──

    /// A module a hook for every thread is in: a DLL (USER32's handle;
    /// Windows refuses the program's own EXE and what is no module, #835).
    const MODULE: u32 = 0xBFF6_0000;
    const CBT_A: u32 = 0x40_5000;
    const CBT_W: u32 = 0x40_5100;
    const CWP_A: u32 = 0x40_5200;
    const CWP_W: u32 = 0x40_5300;
    const RET_A: u32 = 0x40_5400;
    const RET_W: u32 = 0x40_5500;
    /// A Unicode window procedure (its text is read as UTF-16).
    const WIDE_PROC: u32 = 0x40_5600;
    const OTHER_THREADS: u32 = 0x40_5600;
    /// The window procedure of the class `hooked_class` registers.
    const WINDOW: u32 = 0x40_5700;

    /// A class "OtwHooked" whose procedure is the program's (`WINDOW`).
    fn hooked_class(ctx: &ApiContext) {
        ctx.shared.borrow_mut().gui.classes.push(crate::win32::GuestClass { name: "OtwHooked".into(), wndproc: WINDOW, ..Default::default() });
    }

    /// What a hook or window procedure was handed.
    #[derive(Clone, Debug, PartialEq)]
    struct Handed {
        to: u32,
        /// A hook's code or a procedure's message.
        code: u32,
        wparam: u32,
        /// The text it read: a CBT_CREATEWND's window name, a CWPSTRUCT's
        /// WM_SETTEXT text (UTF-16 for a W hook, else the bytes).
        text: Vec<u16>,
        /// HCBT_CREATEWND's class name; a CWP hook's message; a
        /// CWPRETSTRUCT's lResult; HCBT_ACTIVATE's window active now.
        more: Vec<u16>,
        lparam: u32,
    }

    /// Memory whose guest calls play hooks (a call with three arguments)
    /// and window procedures (four): each notes what it was handed;
    /// a hook refuses the CBT codes in `refuse`, unhooks `unhook` when it
    /// is that hook, and hands on with CallNextHookEx(0, ...) (its handle
    /// is ignored inside a hook).
    struct Hooked {
        memory: crate::win32::nt6::testing::Sparse,
        ctx: ApiContext,
        handed: Vec<Handed>,
        refuse: Vec<u32>,
        unhook: Option<(u32, u32)>,
    }

    impl Hooked {
        fn new(ctx: &ApiContext, x64: bool) -> Self {
            let memory = crate::win32::nt6::testing::Sparse::new(if x64 { 8 } else { 4 });
            Self { memory, ctx: ctx.clone(), handed: Vec::new(), refuse: Vec::new(), unhook: None }
        }

        fn text(&mut self, wide: bool, va: u32) -> Vec<u16> {
            if va < 0x10000 {
                Vec::new()
            } else if wide {
                read_wstr(self, va)
            } else {
                read_cstr(self, va).iter().map(|&b| u16::from(b)).collect()
            }
        }

        fn call(&mut self, name: &'static str, args: &[u32]) -> u32 {
            let ctx = self.ctx.clone();
            dispatch_with_memory(&ctx, self, "USER32.dll", ImportName::named(name), args, 0).map(|o| o.value).unwrap_or(0)
        }

        fn hook(&mut self, func: u32, code: u32, wparam: u32, lparam: u32) -> u64 {
            use crate::win32::x64::{View, CBTACTIVATESTRUCT, CBT_CREATEWND, CREATESTRUCT, CWPRETSTRUCT, CWPSTRUCT};
            let wide = matches!(func, CBT_W | CWP_W | RET_W);
            let (mut text, mut more) = (Vec::new(), Vec::new());
            match func {
                CBT_A | CBT_W if code == 3 => {
                    let cs = View::new(self, &CBT_CREATEWND, lparam).get32(self, 0);
                    let view = View::new(self, &CREATESTRUCT, cs);
                    let (name, class) = (view.get32(self, 9), view.get32(self, 10));
                    text = self.text(wide, name);
                    more = self.text(wide, class);
                }
                CBT_A | CBT_W if code == 5 => more = vec![View::new(self, &CBTACTIVATESTRUCT, lparam).get32(self, 1) as u16],
                CWP_A | CWP_W => {
                    let view = View::new(self, &CWPSTRUCT, lparam);
                    let (l, msg) = (view.get32(self, 0), view.get32(self, 2));
                    more = vec![msg as u16];
                    if msg == WM_SETTEXT {
                        text = self.text(wide, l);
                    }
                }
                RET_A | RET_W => {
                    let view = View::new(self, &CWPRETSTRUCT, lparam);
                    let (result, l, msg) = (view.get32(self, 0), view.get32(self, 1), view.get32(self, 3));
                    more = vec![result as u16, msg as u16];
                    if msg == WM_SETTEXT {
                        text = self.text(wide, l);
                    }
                }
                _ => {}
            }
            self.handed.push(Handed { to: func, code, wparam, text, more, lparam });
            if let Some((hook, handle)) = self.unhook {
                if hook == func {
                    assert_eq!(self.call("UnhookWindowsHookEx", &[handle]), 1);
                }
            }
            if matches!(func, CBT_A | CBT_W) && self.refuse.contains(&code) {
                return 1;
            }
            u64::from(self.call("CallNextHookEx", &[0, code, wparam, lparam]))
        }
    }

    impl GuestMemory for Hooked {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            self.memory.ptr_size()
        }
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            let args: Vec<u32> = args.iter().map(|&a| a as u32).collect();
            if args.len() == 3 {
                return Some(self.hook(func as u32, args[0], args[1], args[2]));
            }
            let text = if args[1] == WM_SETTEXT { self.text(func as u32 == WIDE_PROC, args[3]) } else { Vec::new() };
            self.handed.push(Handed { to: func as u32, code: args[1], wparam: args[2], text, more: Vec::new(), lparam: args[3] });
            if args[1] == 0x0112 {
                // WM_SYSCOMMAND: as DefWindowProc carries it out.
                return Some(u64::from(self.call("DefWindowProcA", &args)));
            }
            Some(1)
        }
        fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
            self.call_guest_at(func.into(), args)
        }
        fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
            let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
            self.call_guest_at(func.into(), &wide).map(|value| value as u32)
        }
    }

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    fn bytes(text: &[u8]) -> Vec<u16> {
        text.iter().map(|&b| u16::from(b)).collect()
    }

    /// #793: a WH_CBT hook set with SetWindowsHookExW gets HCBT_CREATEWND's
    /// CBT_CREATEWNDW: CreateWindowExW's names in UTF-16 whole,
    /// CreateWindowExA's through the code page (Wine's call_hook_AtoW),
    /// not the ANSI bytes OTW's CreateWindowExA works with; an ANSI hook it
    /// hands on to (CallNextHookEx with the copy) gets the window's own
    /// CREATESTRUCTA, the W name in its best fit (#788). In a 32-bit and a
    /// 64-bit process.
    #[test]
    fn a_unicode_cbt_hook_gets_create_structw_names() {
        const CLASS_W: u32 = 0x2_0000;
        const TITLE_W: u32 = 0x2_1000;
        const CLASS_A: u32 = 0x2_2000;
        const TITLE_A: u32 = 0x2_3000;
        for x64 in [false, true] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = x64;
            let mut memory = Hooked::new(&ctx, x64);
            hooked_class(&ctx);
            write_wide(&mut memory, CLASS_W, &units("OtwHooked"), true);
            write_wide(&mut memory, TITLE_W, &units("Żółw"), true);
            let _ = memory.write_bytes(CLASS_A, b"OtwHooked\0");
            let _ = memory.write_bytes(TITLE_A, b"caf\xE9\0");
            assert_ne!(memory.call("SetWindowsHookExA", &[5, CBT_A, MODULE, 0]), 0);
            assert_ne!(memory.call("SetWindowsHookExW", &[5, CBT_W, MODULE, 0]), 0);
            let hwnd = memory.call("CreateWindowExW", &[0, CLASS_W, TITLE_W, 0x8000_0000, 0, 0, 100, 20, 0, 0, 0, 0]);
            assert_ne!(hwnd, 0, "x64 {x64}: {:x?}", memory.handed);
            memory.handed.retain(|h| h.to != WINDOW);
            let seen: Vec<_> = memory.handed.iter().map(|h| (h.to, h.code, h.wparam, h.text.clone(), h.more.clone())).collect();
            assert_eq!(
                seen,
                [(CBT_W, 3, hwnd, units("Żółw"), units("OtwHooked")), (CBT_A, 3, hwnd, bytes(b"Z\xF3lw"), bytes(b"OtwHooked"))],
                "x64 {x64}: the W hook first, handing on to the ANSI one"
            );
            assert_ne!(memory.handed[0].lparam, memory.handed[1].lparam, "a CBT_CREATEWNDW copy");
            memory.handed.clear();
            let hwnd = memory.call("CreateWindowExA", &[0, CLASS_A, TITLE_A, 0x8000_0000, 0, 0, 100, 20, 0, 0, 0, 0]);
            assert_ne!(hwnd, 0);
            memory.handed.retain(|h| h.to != WINDOW);
            assert_eq!((memory.handed[0].text.clone(), memory.handed[0].more.clone()), (units("café"), units("OtwHooked")));
            assert_eq!(memory.handed[1].text, bytes(b"caf\xE9"));
            assert!(ctx.shared.borrow().gui.running_hooks.is_empty(), "none left running");
        }
    }

    /// #793: Windows asks a WH_CBT hook before a window is minimized or
    /// maximized (HCBT_MINMAX: the window, the SW_ command), a system
    /// command is carried out (HCBT_SYSCOMMAND: the SC_ command), the focus
    /// moves (HCBT_SETFOCUS: the window gaining it, the one losing it),
    /// a window is activated (HCBT_ACTIVATE: it, a CBTACTIVATESTRUCT with
    /// the window active now) and destroyed (HCBT_DESTROYWND); a nonzero
    /// answer keeps things as they are (Wine's win32u call sites).
    #[test]
    fn a_cbt_hook_is_asked_before_min_max_syscommand_focus_activation_and_destruction() {
        const CLASS: u32 = 0x2_2000;
        // (Its windows take the system's foreground.)
        let _foreground = crate::win32::foreground::TEST_FOREGROUND.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let ctx = ApiContext::default();
        let mut memory = Hooked::new(&ctx, false);
        hooked_class(&ctx);
        let _ = memory.write_bytes(CLASS, b"OtwHooked\0");
        let popup = |memory: &mut Hooked, style: u32, parent: u32| {
            memory.call("CreateWindowExA", &[0, CLASS, 0, style, 0, 0, 100, 50, parent, 0, 0, 0])
        };
        let frame = popup(&mut memory, 0x9000_0000, 0);
        let child = popup(&mut memory, 0x5000_0000, frame);
        let other = popup(&mut memory, 0x9000_0000, 0);
        assert_ne!(memory.call("SetWindowsHookExW", &[5, CBT_W, MODULE, 0]), 0);
        assert!([frame, child, other].iter().all(|&w| w != 0));
        let codes = |memory: &mut Hooked| -> Vec<(u32, u32, u32)> { memory.handed.drain(..).filter(|h| h.to == CBT_W).map(|h| (h.code, h.wparam, h.lparam)).collect() };

        // Activation, with the window active before it.
        assert_eq!(memory.call("GetActiveWindow", &[]), other);
        memory.call("SetActiveWindow", &[frame]);
        let asked = memory.handed.iter().find(|h| h.to == CBT_W && h.code == 5).cloned();
        let asked = asked.unwrap_or_else(|| panic!("HCBT_ACTIVATE: {:x?} active {:x}", memory.handed, ctx.shared.borrow().gui.active_hwnd));
        assert_eq!((asked.wparam, asked.more.clone()), (frame, vec![other as u16]));
        memory.handed.clear();
        memory.refuse = vec![5];
        memory.call("SetActiveWindow", &[other]);
        assert_eq!(memory.call("GetActiveWindow", &[]), frame, "refused");
        memory.refuse.clear();
        memory.handed.clear();

        // The focus: the window gaining it and the one losing it.
        let before = memory.call("GetFocus", &[]);
        memory.call("SetFocus", &[child]);
        assert_eq!(codes(&mut memory), [(9, child, before)]);
        memory.refuse = vec![9];
        assert_eq!(memory.call("SetFocus", &[frame]), 0);
        assert_eq!(memory.call("GetFocus", &[]), child, "refused");
        memory.refuse.clear();
        memory.handed.clear();

        // A system command, then the minimizing it asks for.
        memory.call("SendMessageA", &[frame, 0x0112, 0xF020, 0]);
        let asked: Vec<(u32, u32, u32)> = codes(&mut memory).into_iter().filter(|c| matches!(c.0, 1 | 8)).collect();
        assert_eq!(asked, [(8, 0xF020, 0), (1, frame, 6)]);
        assert_eq!(memory.call("IsIconic", &[frame]), 1);
        memory.call("ShowWindow", &[frame, 9]);
        assert_eq!(memory.call("IsIconic", &[frame]), 0);
        memory.refuse = vec![1];
        memory.call("ShowWindow", &[frame, 6]);
        assert_eq!(memory.call("IsIconic", &[frame]), 0, "HCBT_MINMAX refused");
        memory.refuse = vec![8];
        memory.call("SendMessageA", &[frame, 0x0112, 0xF020, 0]);
        assert_eq!(memory.call("IsIconic", &[frame]), 0, "HCBT_SYSCOMMAND refused");
        // Showing a window as it is asks nothing.
        memory.refuse.clear();
        memory.handed.clear();
        memory.call("ShowWindow", &[frame, 5]);
        assert!(codes(&mut memory).iter().all(|c| c.0 != 1));

        // Destruction: refused, the window stays; then for the window
        // alone, not its children.
        memory.refuse = vec![4];
        assert_eq!(memory.call("DestroyWindow", &[frame]), 0);
        assert_eq!(memory.call("IsWindow", &[frame]), 1);
        memory.refuse.clear();
        memory.handed.clear();
        assert_eq!(memory.call("DestroyWindow", &[frame]), 1);
        let destroyed: Vec<_> = codes(&mut memory).into_iter().filter(|c| c.0 == 4).collect();
        assert_eq!(destroyed, [(4, frame, 0)]);
        assert_eq!(memory.call("IsWindow", &[child]), 0);
        crate::win32::foreground::set_by_user(0, 0);
    }

    /// #793, #825: WH_CALLWNDPROC and WH_CALLWNDPROCRET hooks are called
    /// around every message sent to a window (not one dispatched from the
    /// queue), the latest first, each handing on with CallNextHookEx: a
    /// CWPSTRUCT and a CWPRETSTRUCT with the result. A hook set for
    /// another thread sees none. In a 32-bit and a 64-bit process. As
    /// WCTOMB.EXE measured on Windows Server 2025 (10.0.26100.34034,
    /// windows-oracle run 50307884638; cwp-w-settext and cwp-sent-here
    /// the same on Server 2022, run 50303745427):
    /// - the text is converted along the chain: a Unicode hook called
    ///   first gets SendMessageW's Żółw whole and the ANSI one after it
    ///   the best fit "Zólw" (cwp-w-first-*); an ANSI hook called first
    ///   gets "Zólw" and the Unicode one after it "Zólw" too, in UTF-16
    ///   (cwp-a-first-*); the window gets its text whole either way
    ///   (cwp-a-first-title);
    /// - wParam is 0 for the thread's own SendMessage and 1 for a message
    ///   another thread sent (cwp-a-first-wparam, cwp-other-thread-wparam),
    ///   the opposite of Microsoft's documentation.
    #[test]
    fn call_wnd_proc_hooks_see_sent_messages_converted_along_the_chain() {
        const WIDE: u32 = WIDE_PROC;
        const TEXT: u32 = 0x2_0000;
        const WM_USER: u32 = 0x0400;
        for (x64, ansi_first) in [(false, true), (true, true), (false, false), (true, false)] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = x64;
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x10, wndproc: WIDE, ..Default::default() });
            mark_unicode(&ctx, WIDE);
            let mut memory = Hooked::new(&ctx, x64);
            let me = memory.current_thread();
            write_wide(&mut memory, TEXT, &units("Żółw"), true);
            // (The hook set last is called first.)
            let ansi = [("SetWindowsHookExA", 4, CWP_A, me), ("SetWindowsHookExA", 12, RET_A, me)];
            let wide = [("SetWindowsHookExW", 4, CWP_W, 0), ("SetWindowsHookExW", 12, RET_W, 0)];
            let (first, second) = if ansi_first { (wide, ansi) } else { (ansi, wide) };
            for (name, kind, hook, thread) in first.into_iter().chain(second) {
                assert_ne!(memory.call(name, &[kind, hook, MODULE, thread]), 0);
            }
            // A thread there is not: no hook (ERROR_INVALID_PARAMETER).
            assert_eq!(memory.call("SetWindowsHookExA", &[4, OTHER_THREADS, MODULE, 0x7FFF_FFF0]), 0);
            assert_eq!(ctx.shared.borrow().last_error, 87);
            memory.call("SendMessageW", &[0x10, WM_SETTEXT, 0, TEXT]);
            let seen: Vec<_> = memory.handed.iter().map(|h| (h.to, h.code, h.wparam, h.text.clone(), h.more.clone())).collect();
            let (whole, fit, fit_wide) = (units("Żółw"), bytes(b"Z\xF3lw"), units("Zólw"));
            let expected = if ansi_first {
                [
                    (CWP_A, 0, 0, fit.clone(), vec![WM_SETTEXT as u16]),
                    (CWP_W, 0, 0, fit_wide.clone(), vec![WM_SETTEXT as u16]),
                    (WIDE, WM_SETTEXT, 0, whole.clone(), vec![]),
                    (RET_A, 0, 0, fit.clone(), vec![1, WM_SETTEXT as u16]),
                    (RET_W, 0, 0, fit_wide.clone(), vec![1, WM_SETTEXT as u16]),
                ]
            } else {
                [
                    (CWP_W, 0, 0, whole.clone(), vec![WM_SETTEXT as u16]),
                    (CWP_A, 0, 0, fit.clone(), vec![WM_SETTEXT as u16]),
                    (WIDE, WM_SETTEXT, 0, whole.clone(), vec![]),
                    (RET_W, 0, 0, whole.clone(), vec![1, WM_SETTEXT as u16]),
                    (RET_A, 0, 0, fit.clone(), vec![1, WM_SETTEXT as u16]),
                ]
            };
            assert_eq!(seen, expected, "x64 {x64}, the ANSI hooks first {ansi_first}");
            assert!(ctx.shared.borrow().gui.wide_arg.is_none(), "nothing left offered");
            // SendMessageA's text, in the code page: café to each
            // (cwp-a-first-a-sent-a, cwp-a-first-w-sent-a).
            memory.handed.clear();
            let _ = memory.write_bytes(TEXT + 0x100, b"caf\xE9\0");
            memory.call("SendMessageA", &[0x10, WM_SETTEXT, 0, TEXT + 0x100]);
            let texts: Vec<_> = memory.handed.iter().filter(|h| matches!(h.to, CWP_A | CWP_W)).map(|h| (h.to, h.text.clone())).collect();
            let (a, w) = ((CWP_A, bytes(b"caf\xE9")), (CWP_W, units("café")));
            assert_eq!(texts, if ansi_first { [a, w] } else { [w, a] }, "x64 {x64}");
            // Dispatched from the queue: the procedure alone.
            memory.handed.clear();
            let msg = 0x2_1000;
            crate::win32::x64::write_struct(&mut memory, &crate::win32::x64::MSG, msg, &[0x10, WM_USER, 0, 0]);
            memory.call("DispatchMessageA", &[msg]);
            assert_eq!(memory.handed.iter().map(|h| h.to).collect::<Vec<_>>(), [WIDE]);
            // Another thread's message being delivered: wParam 1, in
            // both hooks; the thread's own after it 0 again.
            memory.handed.clear();
            ctx.shared.borrow_mut().gui.foreign_send = me;
            memory.call("SendMessageA", &[0x10, WM_USER, 0, 0]);
            memory.call("SendMessageA", &[0x10, WM_USER + 1, 0, 0]);
            let cwp: Vec<_> = memory.handed.iter().filter(|h| matches!(h.to, CWP_A | RET_A)).map(|h| (h.to, *h.more.last().unwrap() as u32, h.wparam)).collect();
            assert_eq!(cwp, [(CWP_A, WM_USER, 1), (RET_A, WM_USER, 1), (CWP_A, WM_USER + 1, 0), (RET_A, WM_USER + 1, 0)]);
        }
    }

    /// #825: which hooks SetWindowsHookEx refuses, as WCTOMB.EXE measured
    /// on Windows Server 2025 (10.0.26100.34034, windows-oracle runs
    /// 50307884638 and 50309333321: hook-global-nomodule,
    /// hooks-global-nomodule, hooks-thread-nomodule, hooks-thread-module,
    /// hooks-no-such-thread) for WH_MSGFILTER, WH_KEYBOARD, WH_GETMESSAGE,
    /// WH_CALLWNDPROC, WH_CBT, WH_SYSMSGFILTER, WH_MOUSE, WH_DEBUG,
    /// WH_SHELL, WH_FOREGROUNDIDLE, WH_CALLWNDPROCRET, WH_KEYBOARD_LL and
    /// WH_MOUSE_LL. The first run's ANSI WH_CALLWNDPROCRET hook for every
    /// thread with no module was refused so (cwpret-a-settext never
    /// called, on Server 2022 too).
    #[test]
    fn set_windows_hook_ex_refuses_what_windows_refuses() {
        const KINDS: [i32; 13] = [-1, 2, 3, 4, 5, 6, 7, 9, 10, 11, 12, 13, 14];
        const HOOK_NEEDS_HMOD: u32 = 1428;
        const GLOBAL_ONLY_HOOK: u32 = 1429;
        let ctx = ApiContext::default();
        let mut memory = Hooked::new(&ctx, false);
        let me = memory.current_thread();
        // Each kind's error, 0 for a hook made (and unhooked again).
        let mut errors = |module: u32, thread: u32| -> Vec<u32> {
            KINDS
                .iter()
                .map(|&kind| {
                    ctx.shared.borrow_mut().last_error = 0;
                    let hook = memory.call("SetWindowsHookExA", &[kind as u32, CWP_A, module, thread]);
                    if hook == 0 {
                        return ctx.shared.borrow().last_error;
                    }
                    assert_eq!(memory.call("UnhookWindowsHookEx", &[hook]), 1, "kind {kind}");
                    0
                })
                .collect()
        };
        // Every thread, no module: only the low-level ones.
        let low_level_only = [[HOOK_NEEDS_HMOD; 11].as_slice(), &[0, 0]].concat();
        assert_eq!(errors(0, 0), low_level_only);
        // This thread, with a module or none: all but the ones that are
        // for every thread only (WH_SYSMSGFILTER, the low-level ones).
        let thread_only = [0, 0, 0, 0, 0, GLOBAL_ONLY_HOOK, 0, 0, 0, 0, 0, GLOBAL_ONLY_HOOK, GLOBAL_ONLY_HOOK];
        assert_eq!(errors(0, me), thread_only);
        assert_eq!(errors(MODULE, me), thread_only);
        // A thread there is not: ERROR_INVALID_PARAMETER for each.
        assert_eq!(errors(0, 0x7FFF_FFF0), [87; 13]);
        // Every thread with a DLL's module: each (the program's own EXE
        // and other handles: `user`'s tests, #835).
        assert_eq!(errors(MODULE, 0), [0; 13]);
        assert!(ctx.shared.borrow().gui.hooks.is_empty());
        // The W function the same.
        assert_eq!(memory.call("SetWindowsHookExW", &[12, RET_W, 0, 0]), 0);
        assert_eq!(ctx.shared.borrow().last_error, HOOK_NEEDS_HMOD);
    }

    /// #793: a hook that unhooks itself while it runs still hands on
    /// (CallNextHookEx goes on from the thread's running hook, as Windows'
    /// does whatever handle it is given) and is gone once it returns;
    /// unhooking it again fails. No hook: SendMessage makes no structure.
    #[test]
    fn a_hook_unhooked_while_it_runs_hands_on_and_is_gone_after() {
        const ANSI: u32 = 0x40_1000;
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x10, wndproc: ANSI, ..Default::default() });
        let mut memory = Hooked::new(&ctx, false);
        assert!(!crate::win32::user::hooked(&ctx, &memory, 4));
        let wide = memory.call("SetWindowsHookExW", &[4, CWP_W, MODULE, 0]);
        let ansi = memory.call("SetWindowsHookExA", &[4, CWP_A, MODULE, 0]);
        assert!(crate::win32::user::hooked(&ctx, &memory, 4));
        memory.unhook = Some((CWP_A, ansi));
        memory.call("SendMessageA", &[0x10, 0x0400, 0, 0]);
        assert_eq!(memory.handed.iter().map(|h| h.to).collect::<Vec<_>>(), [CWP_A, CWP_W, ANSI]);
        assert!(ctx.shared.borrow().gui.hooks.iter().all(|h| h.handle != ansi), "gone");
        memory.handed.clear();
        memory.unhook = None;
        memory.call("SendMessageA", &[0x10, 0x0400, 0, 0]);
        assert_eq!(memory.handed.iter().map(|h| h.to).collect::<Vec<_>>(), [CWP_W, ANSI]);
        assert_eq!(memory.call("UnhookWindowsHookEx", &[ansi]), 0);
        assert_eq!(memory.call("UnhookWindowsHookEx", &[wide]), 1);
        assert!(!crate::win32::user::hooked(&ctx, &memory, 4));
        assert!(ctx.shared.borrow().gui.running_hooks.is_empty());
    }

    #[test]
    fn temporary_file_names_in_utf16() {
        assert_eq!(arg_count("KERNEL32.dll", "GetTempFileNameW"), Some(4));
        // (Its own: the name is given back whole, #706.)
        assert!(matches!(plan("GetTempFileNameW"), Some(Plan::Native(4))));
    }

    #[test]
    fn functions_7zip_file_manager_needs() {
        let ctx = ApiContext::default();
        let mut m = Flat(vec![0; 0x200]);
        let call = |m: &mut Flat, name: &str, args: &[u32]| native(&ctx, m, "KERNEL32.dll", name, args, args.len(), 0).unwrap().value;
        // Directories are not watched: the program refreshes itself.
        assert_eq!(call(&mut m, "FindFirstChangeNotificationW", &[0x100, 0, 1]), u32::MAX);
        assert_eq!(call(&mut m, "FindCloseChangeNotification", &[u32::MAX]), 1);
        assert_eq!(call(&mut m, "SetPriorityClass", &[u32::MAX, 0x80]), 1);
        let path: Vec<u8> = "C:\\no such file.7z".encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
        let _ = m.write_bytes(0x100, &path);
        assert_eq!(call(&mut m, "GetCompressedFileSizeW", &[0x100, 0]), u32::MAX);
    }

    #[test]
    fn unicode_programs_need_nt() {
        assert!(!needs_nt(&hello()));
        assert!(needs_nt(&importing("KERNEL32.dll", "CreateFileW")));
        assert!(needs_nt(&importing("USER32.dll", "RegisterClassW")));
        // Wide functions Windows 95 has do not count, nor other DLLs'.
        assert!(!needs_nt(&importing("USER32.dll", "MessageBoxW")));
        assert!(!needs_nt(&importing("MYLIB.dll", "CreateFileW")));
    }

    #[test]
    fn a_header_asking_for_windows_2000_needs_nt() {
        let mut image = hello();
        let pe = u32::from_le_bytes(image.bytes[0x3C..0x40].try_into().unwrap()) as usize;
        std::sync::Arc::make_mut(&mut image.bytes)[pe + 24 + 48..pe + 24 + 50].copy_from_slice(&5u16.to_le_bytes());
        assert!(needs_nt(&image));
    }

    #[test]
    fn every_wrapper_has_an_a_function() {
        // The Wrap plans must point at implemented A functions.
        let names = [
            "CreateFileW", "DeleteFileW", "CreateDirectoryW", "SetCurrentDirectoryW", "GetCurrentDirectoryW", "GetDriveTypeW",
            "GetVolumeInformationW", "OutputDebugStringW",
            "GlobalAddAtomW", "GlobalFindAtomW", "LoadLibraryW",
            "LoadLibraryExW", "GetTempPathW", "GetModuleFileNameW", "GetModuleHandleW", "MoveFileExW", "FindResourceW",
            "GetDateFormatW", "GetSystemDirectoryW", "GetWindowsDirectoryW", "CreateWindowExW", "SetWindowTextW",
            "GetWindowTextW", "GetWindowTextLengthW", "GetClassNameW", "SetDlgItemTextW", "GetDlgItemTextW", "SetPropW",
            "GetPropW", "RemovePropW", "UnregisterClassW", "RegisterWindowMessageW", "FindWindowW", "WinHelpW",
            "LoadIconW", "LoadCursorW", "LoadBitmapW", "DrawTextW", "DrawTextExW", "TabbedTextOutW",
            "GetTabbedTextExtentW", "GetMessageW", "PeekMessageW", "DispatchMessageW", "PostMessageW", "IsDialogMessageW", "GetWindowLongW",
            "TextOutW", "GetTextExtentPoint32W", "CreateDCW",
        ];
        let dll_of = |name: &str| {
            if ["TextOutW", "GetTextExtentPoint32W", "CreateDCW"].contains(&name) {
                "GDI32.dll"
            } else if name.starts_with("Get") && ["GetMessageW", "GetWindowTextW", "GetWindowTextLengthW", "GetClassNameW", "GetDlgItemTextW", "GetPropW", "GetWindowLongW"].contains(&name)
                || ["CreateWindowExW", "SetWindowTextW", "SetDlgItemTextW", "SetPropW", "RemovePropW", "UnregisterClassW", "RegisterWindowMessageW", "MessageBoxW", "FindWindowW", "WinHelpW", "LoadIconW", "LoadCursorW", "LoadBitmapW", "LoadStringW", "DrawTextW", "DrawTextExW", "TabbedTextOutW", "GetTabbedTextExtentW", "PeekMessageW", "DispatchMessageW", "PostMessageW", "IsDialogMessageW"].contains(&name)
            {
                "USER32.dll"
            } else {
                "KERNEL32.dll"
            }
        };
        let missing: Vec<&str> = names.iter().copied().filter(|name| arg_count(dll_of(name), name).is_none()).collect();
        assert!(missing.is_empty(), "W wrappers without an A function: {missing:?}");
    }

    #[test]
    fn text_converts_through_windows_1252() {
        assert_eq!(wide_to_ansi(&"Grüße €".encode_utf16().collect::<Vec<_>>()), b"Gr\xfc\xdfe \x80");
        assert_eq!(ansi_to_wide(b"A\xe9"), vec![0x41, 0xE9]);
        // The ellipsis of NSIS's "Browse…" is Windows-1252's 0x85 (#695).
        let browse: Vec<u16> = "Browse\u{2026}".encode_utf16().collect();
        assert_eq!(wide_to_ansi(&browse), b"Browse\x85");
        assert_eq!(ansi_to_wide(&wide_to_ansi(&browse)), browse);
        assert_eq!(logfont_a_to_w(&logfont_w_to_a(&{
            let mut font = vec![0u8; 92];
            font[28] = b'T';
            font
        }))[28..30], [b'T', 0]);
    }

    /// #695: programs get Windows-1252 whole: every byte of 0x80-0x9F is
    /// its character (the five it leaves undefined as the controls of the
    /// same number, as MultiByteToWideChar gives them) and back, through
    /// every conversion a program meets: `ansi_byte`, `cp_to_wide`,
    /// `char_unit`, a WM_CHAR to an ANSI procedure (`ansi_char`) and the
    /// text OTW holds (`wide_to_ansi`/`ansi_to_wide`).
    #[test]
    fn programs_get_windows_1252_whole() {
        let windows: [u16; 32] = [
            0x20AC, 0x0081, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0x008D, 0x017D, 0x008F,
            0x0090, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x009D, 0x017E, 0x0178,
        ];
        for (index, &unit) in windows.iter().enumerate() {
            let byte = 0x80 + index as u8;
            assert_eq!(cp_unit(ACP, byte), unit, "{byte:#x}");
            assert_eq!(ansi_to_wide(&[byte]), [unit], "{byte:#x}");
            assert_eq!(char_unit(u32::from(byte)), unit, "{byte:#x}");
            assert_eq!(cp_byte(ACP, unit), Some(byte), "U+{unit:04X}");
            assert_eq!(ansi_byte(unit), byte, "U+{unit:04X}");
            assert_eq!(wide_to_ansi(&[unit]), [byte], "U+{unit:04X}");
            assert_eq!(ansi_char(u32::from(unit)), u32::from(byte), "U+{unit:04X}");
            assert_eq!(ansi_char(u32::from(byte)), u32::from(byte), "a byte stays");
        }
        assert_eq!(wide_to_cp(ACP, &"€ Šlep ‚quoted‘".encode_utf16().collect::<Vec<_>>()), b"\x80 \x8Alep \x82quoted\x91");
        // OTW's symbols are no program's: '?' or their best fit to one
        // (＋ as '+', #707), a control byte in the text OTW holds, which
        // comes back as the symbol.
        for (unit, byte) in SYMBOLS {
            assert!(SYMBOL_BYTES.contains(&byte) && byte < 0x20);
            assert_eq!(cp_byte(ACP, unit), None);
            let given = cp_fit_byte(ACP, unit).unwrap_or(b'?');
            assert!(given >= 0x20, "U+{unit:04X}");
            assert_eq!(ansi_char(u32::from(unit)), u32::from(given));
            assert_eq!(wide_to_cp(ACP, &[unit]), [given]);
            assert_eq!(wide_to_ansi(&[unit]), [byte]);
            assert_eq!(ansi_to_wide(&[byte]), [unit]);
            assert_eq!(cp_to_wide(ACP, &[byte]), [u16::from(byte)], "a program's control byte is itself");
        }
        assert_eq!(string_to_ansi("▼ ▲"), [0x0E, b' ', 0x0F]);
        assert_eq!(ansi_to_string(&string_to_ansi("Files ▼ ✕")), "Files ▼ ✕");
        // What a program is given (GetCommandLineA, the A file and
        // registry functions): best fits, '?' for the rest (#707).
        assert_eq!(string_to_cp("Zażółć 漢"), b"Zaz\xF3lc ?");
        assert_eq!(string_to_ansi("Zażółć 漢"), b"Za?\xF3?? ?", "the text OTW holds keeps '?'");
        // Text a file or structure keeps in the code page only when the
        // code page says all of it (#777): a symbol of OTW's is not said.
        assert_eq!(string_to_cp_exact("Café € naïve").as_deref(), Some(&b"Caf\xE9 \x80 na\xEFve"[..]));
        assert_eq!(string_to_cp_exact("Żółw"), None, "a best fit is not the text");
        assert_eq!(string_to_cp_exact("Files ▼"), None, "OTW's symbols are no program's");
        // A W caller's symbol says more than its ANSI form: the UTF-16
        // text goes along (`wide_arg`).
        assert!(says_more(&wide_to_ansi(&[0x25BC]), &[0x25BC]));
        assert!(!says_more(b"\x80", &[0x20AC]));
    }

    /// #696: Windows-1250 and 1251 as Windows has them, the code page of a
    /// language and its character set (WM_INPUTLANGCHANGE's wParam).
    #[test]
    fn code_pages_of_input_languages() {
        let polish: Vec<u16> = "ążźęóńćłĄŻŹĘÓŃĆŁśŚ€".encode_utf16().collect();
        let bytes = wide_to_cp(1250, &polish);
        assert_eq!(bytes, b"\xB9\xBF\x9F\xEA\xF3\xF1\xE6\xB3\xA5\xAF\x8F\xCA\xD3\xD1\xC6\xA3\x9C\x8C\x80");
        assert_eq!(cp_to_wide(1250, &bytes), polish);
        let russian: Vec<u16> = "Привет, мир ё Ё №".encode_utf16().collect();
        let bytes = wide_to_cp(1251, &russian);
        assert_eq!(&bytes[..6], b"\xCF\xF0\xE8\xE2\xE5\xF2");
        assert_eq!(cp_to_wide(1251, &bytes), russian);
        assert_eq!(wide_to_cp(1252, &polish[..2]), b"az", "1252 has no ą, ż: their best fits (#707)");
        for code_page in [1250, 1251, 1252] {
            for byte in 0..=255u8 {
                assert_eq!(cp_byte(code_page, cp_unit(code_page, byte)), Some(byte), "{code_page}: {byte:#x}");
            }
            assert_eq!(code_page_of_charset(charset_of_code_page(code_page)), code_page);
        }
        assert_eq!(code_page_of_language(0x0415), 1250, "Polish");
        assert_eq!(code_page_of_language(0x0405), 1250, "Czech");
        assert_eq!(code_page_of_language(0x0419), 1251, "Russian");
        assert_eq!(code_page_of_language(0x0422), 1251, "Ukrainian");
        assert_eq!(code_page_of_language(0x0409), 1252);
        assert_eq!(code_page_of_language(0x0407), 1252, "German");
        assert_eq!((charset_of_code_page(1250), charset_of_code_page(1251), charset_of_code_page(1252)), (238, 204, 0));
        assert_eq!(named_code_page(0), ACP);
        assert_eq!(named_code_page(1250), 1250);
        assert_eq!(named_code_page(3), ACP, "CP_THREAD_ACP");
        assert_eq!(named_code_page(1361), ACP, "a code page OTW lacks");
    }

    /// #915: code page 1253 (Greek), as Windows Server 2025 converts it
    /// (oemfit.py's cp1253.txt, windows-oracle run 50482772179, of which
    /// dbcs_tables.rs's CP1253 and BEST_FIT_1253 are made): "M b3 00b3",
    /// "M 80 20ac", "M e6 03b6", "M aa f8f9 f8f9 !1113".
    #[test]
    fn code_page_1253_as_windows_measured() {
        assert_eq!(named_code_page(1253), 1253);
        assert_eq!(cp_to_wide(1253, b"\xB3\x80\xE6A\xC1\xAA"), [0xB3, 0x20AC, 0x3B6, 0x41, 0x391, 0xF8F9]);
        for byte in 0..=255u8 {
            assert_eq!(cp_byte(1253, cp_unit(1253, byte)), Some(byte), "{byte:#x}");
            assert_eq!(cp_refuses(1253, byte), matches!(byte, 0xAA | 0xD2 | 0xFF), "{byte:#x}");
        }
        assert!(!cp_refuses(1252, 0xAA));
        // "W 03b6 e6 0 e6 0", "W 00e9 65 0 3f 1" (a best fit), "W 0416 3f 1
        // 3f 1" (none).
        let wide = |text: &str| text.encode_utf16().collect::<Vec<_>>();
        assert_eq!(wide_to_multibyte(1253, 0, &wide("ζ€Aé"), None), Ok((b"\xE6\x80Ae".to_vec(), false)));
        assert_eq!(wide_to_multibyte(1253, WC_NO_BEST_FIT_CHARS, &wide("é"), None), Ok((b"?".to_vec(), true)));
        assert_eq!(wide_to_multibyte(1253, 0, &wide("Ж"), None), Ok((b"?".to_vec(), true)));
        // Through the API, MB_ERR_INVALID_CHARS too.
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let mut call = |bytes: &[u8], flags: u32| {
            memory.write_bytes(0x1000, bytes).unwrap();
            let got = crate::win32::dispatch_with_memory(&ctx, &mut memory, "KERNEL32.dll", &ImportName::ByName("MultiByteToWideChar".into()), &[1253, flags, 0x1000, bytes.len() as u32, 0x2000, 8], 0).unwrap().value;
            (got, ctx.shared.borrow().last_error, memory.read_bytes(0x2000, 2).unwrap())
        };
        assert_eq!(call(b"\xE6", 8).0, 1);
        assert_eq!(call(b"\xE6", 8).2, [0xB6, 0x03]);
        assert_eq!(call(b"\xAA", 0).2, [0xF9, 0xF8]);
        let refused = call(b"A\xAA", 8);
        assert_eq!((refused.0, refused.1), (0, 1113));
    }

    /// #787: CP_OEMCP is 437 and the OEM code pages convert with their own
    /// tables, not Windows-1252's; what they lack is its best fit as
    /// measured on Windows (#781), else the default character.
    #[test]
    fn oem_code_pages() {
        assert_eq!(named_code_page(1), OEMCP);
        assert_eq!(OEMCP, 437);
        for code_page in [437, 850, 852, 866] {
            assert_eq!(named_code_page(code_page), code_page);
            for byte in 0..=255u8 {
                assert_eq!(cp_byte(code_page, cp_unit(code_page, byte)), Some(byte), "{code_page}: {byte:#x}");
            }
        }
        // MultiByteToWideChar(CP_OEMCP, "\x82") is é, not 1252's ‚.
        assert_eq!(cp_to_wide(named_code_page(1), b"\x82"), [0x00E9]);
        // Box drawing: ╔═╗ │ ░ █.
        assert_eq!(cp_to_wide(437, b"\xC9\xCD\xBB\xB3\xB0\xDB"), [0x2554, 0x2550, 0x2557, 0x2502, 0x2591, 0x2588]);
        assert_eq!(cp_to_wide(850, b"\x9D\xB5"), [0x00D8, 0x00C1], "850: Ø Á where 437 has ¥ ╡");
        assert_eq!(cp_to_wide(437, b"\x9D\xB5"), [0x00A5, 0x2561]);
        assert_eq!(cp_to_wide(852, b"\xA5\x88\xBE"), [0x0105, 0x0142, 0x017C], "852: ą ł ż");
        assert_eq!(cp_to_wide(866, b"\x8F\xE0\xA8"), [0x041F, 0x0440, 0x0438], "866: При");
        // WideCharToMultiByte back.
        let wide = |text: &str| text.encode_utf16().collect::<Vec<_>>();
        assert_eq!(wide_to_multibyte(850, 0, &wide("Ø"), None), Ok((vec![0x9D], false)));
        assert_eq!(wide_to_multibyte(named_code_page(1), 0, &wide("é╔═╗"), None), Ok((b"\x82\xC9\xCD\xBB".to_vec(), false)));
        assert_eq!(wide_to_multibyte(852, 0, &wide("Żółw"), None), Ok((b"\xBD\xA2\x88w".to_vec(), false)));
        // A character the code page lacks: its best fit (#781), else the
        // default character, "used" (€ is in none of them).
        assert_eq!(wide_to_multibyte(437, 0, &wide("ż€"), None), Ok((b"z?".to_vec(), true)));
        assert_eq!(wide_to_multibyte(437, 0, &wide("ż"), Some(b'#')), Ok((b"z".to_vec(), false)));
        assert_eq!(wide_to_multibyte(437, WC_NO_BEST_FIT_CHARS, &wide("ż"), Some(b'#')), Ok((b"#".to_vec(), true)));
        assert_eq!(wide_to_multibyte(437, 0, &wide("中"), Some(b'#')), Ok((b"#".to_vec(), true)));
        // CharToOem and OemToChar.
        assert_eq!(ansi_to_oem(b"caf\xE9 \x80"), b"caf\x82 _");
        assert_eq!(oem_to_ansi(b"caf\x82"), b"caf\xE9");
        // The OEM code page of a language (LOCALE_IDEFAULTCODEPAGE).
        assert_eq!(oem_code_page_of_language(0x0409), 437);
        assert_eq!(oem_code_page_of_language(0x0809), 850, "English (United Kingdom)");
        assert_eq!(oem_code_page_of_language(0x0407), 850, "German");
        assert_eq!(oem_code_page_of_language(0x0415), 852, "Polish");
        assert_eq!(oem_code_page_of_language(0x0419), 866, "Russian");
    }

    /// #826: OemToCharW and MultiByteToWideChar with MB_USEGLYPHCHARS give
    /// an OEM code page's bytes 0x01-0x1F and 0x7F as the characters they
    /// are drawn as; OemToCharA keeps them but three. As measured on
    /// Windows Server 2025 (10.0.26100.34034, windows-oracle run
    /// 50305170450: oemfit.py's cp437/850/852/866.txt M lines and
    /// chartooem.txt C lines; the same on Server 2022 20348, run
    /// 50303745427).
    #[test]
    fn oem_control_bytes_are_their_glyph_characters_as_windows_gives_them() {
        // OemToCharW: ☺ ☻ ♥ ♦ ♣ ♠ • ... ▼ and ⌂.
        assert_eq!(oem_to_wide(b"\x01\x02\x03\x04\x05\x06\x07"), [0x263A, 0x263B, 0x2665, 0x2666, 0x2663, 0x2660, 0x2022]);
        assert_eq!(oem_to_wide(b"\x0F\x14\x15\x1E\x1F\x7F"), [0x263C, 0x00B6, 0x00A7, 0x25B2, 0x25BC, 0x2302]);
        // Every other byte as the code page's: space, ~, Ç, é, ╔, 0xFF.
        assert_eq!(oem_to_wide(b" ~\x80\x82\xC9\xFF"), [0x20, 0x7E, 0x00C7, 0x00E9, 0x2554, 0x00A0]);
        let all: Vec<u8> = (1..=0xFF).collect();
        let wide = oem_to_wide(&all);
        for (&byte, &unit) in all.iter().zip(&wide) {
            let glyph = matches!(byte, 0x01..=0x1F | 0x7F);
            assert_eq!(unit != cp_unit(437, byte), glyph, "byte {byte:#04x}");
            // (No glyph is a control character or another byte's own.)
            assert!(!glyph || unit >= 0xA7, "byte {byte:#04x}");
        }
        // MB_USEGLYPHCHARS: the same glyphs in each OEM code page, none
        // in an ANSI one.
        for code_page in [437, 850, 852, 866] {
            assert_eq!(cp_glyph_unit(code_page, 0x01), 0x263A, "{code_page}");
            assert_eq!(cp_glyph_unit(code_page, 0x1B), 0x2190, "{code_page}");
            assert_eq!(cp_glyph_unit(code_page, 0x7F), 0x2302, "{code_page}");
            assert_eq!(cp_glyph_unit(code_page, 0x00), 0, "{code_page}");
            assert_eq!(cp_glyph_unit(code_page, 0x80), cp_unit(code_page, 0x80), "{code_page}");
        }
        // OemToCharA: 0x0F (☼) as ¤, 0x14 as ¶, 0x15 as §; the other
        // control bytes and 0x7F stay, 0x07 too though 1252 has •.
        assert_eq!(oem_to_ansi(b"\x0F\x14\x15"), b"\xA4\xB6\xA7");
        assert_eq!(oem_to_ansi(b"\x01\x07\x0E\x10\x13\x16\x1F\x7F"), b"\x01\x07\x0E\x10\x13\x16\x1F\x7F");
        for byte in (1..=0x7Fu8).filter(|b| !matches!(b, 0x0F | 0x14 | 0x15)) {
            assert_eq!(oem_to_ansi(&[byte]), [byte], "byte {byte:#04x}");
        }
        // The upper half through UTF-16, with best fits: é, ╔ as '+', ¥.
        assert_eq!(oem_to_ansi(b"caf\x82\xC9\x9D"), b"caf\xE9+\xA5");
    }

    /// #781: the OEM code pages' best fits, as WideCharToMultiByte gave them
    /// on Windows Server 2022 (oem_bestfit.rs, scripts/gen-oem-bestfit.py).
    #[test]
    fn oem_code_pages_best_fit_as_windows_does() {
        let wide = |text: &str| text.encode_utf16().collect::<Vec<_>>();
        let fit = |code_page, text: &str| wide_to_multibyte(code_page, 0, &wide(text), None);
        // Polish letters: ż ł ć as z l c, Ż ó in 437/850 (ó is its own).
        assert_eq!(fit(437, "Żółw"), Ok((b"Z\xA2lw".to_vec(), false)));
        assert_eq!(fit(850, "zażółć"), Ok((b"zaz\xA2lc".to_vec(), false)));
        assert_eq!(fit(866, "zażółć"), Ok((b"zazolc".to_vec(), false)), "866 has no ó either");
        assert_eq!(fit(852, "zażółć"), Ok((b"za\xBE\xA2\x88\x86".to_vec(), false)), "852's own");
        // Not only letters: ☺ as the byte its glyph is drawn for, ' — ＂ ©.
        assert_eq!(fit(437, "☺\u{2018}\u{2014}＂©"), Ok((b"\x01`-\"c".to_vec(), false)));
        assert_eq!(fit(850, "\u{2018}©"), Ok((b"'\xB8".to_vec(), false)), "850 has ©");
        // Each code page its own: ∞ is 437's 0xEC, '8' in 850, none in 852.
        assert_eq!(fit(437, "∞"), Ok((vec![0xEC], false)));
        assert_eq!(fit(850, "∞"), Ok((b"8".to_vec(), false)));
        assert_eq!(fit(852, "∞"), Ok((b"?".to_vec(), true)));
        // ä is 866's 'a'; ¾ is 437's '_'; ¿ has none in 852.
        assert_eq!(fit(866, "ä"), Ok((b"a".to_vec(), false)));
        assert_eq!(fit(437, "¾"), Ok((b"_".to_vec(), false)));
        assert_eq!(fit(852, "¿"), Ok((b"?".to_vec(), true)));
        // No best fit with WC_NO_BEST_FIT_CHARS: the default character.
        assert_eq!(wide_to_multibyte(437, WC_NO_BEST_FIT_CHARS, &wide("Żółw"), None), Ok((b"?\xA2?w".to_vec(), true)));
        // CP_OEMCP is 437's.
        assert_eq!(wide_to_multibyte(1, 0, &wide("ż"), None), Ok((b"z".to_vec(), false)));
        // CharToOem best-fits the same, but what has none is '_' (€, the
        // five bytes 1252 leaves undefined, 中), as Windows gives it; a
        // '?' given stays '?'.
        assert_eq!(wide_to_oem(&wide("Żółw ¾ ☺ € 中 ?")), b"Z\xA2lw _ \x01 _ _ ?");
        assert_eq!(ansi_to_oem(b"\x80\x81\x8D\x8F\x90\x9D\x9A\xBE\xA9"), b"______s_c", "€, undefined, š ¾ ©");
        // The tables: by unit, only characters the code page lacks, never
        // to '?' (that is the default character, "used").
        for (code_page, len) in [(437, 483), (850, 479), (852, 439), (866, 384)] {
            let table = best_fits(code_page);
            assert_eq!(table.len(), len, "{code_page}");
            assert!(table.windows(2).all(|pair| pair[0].0 < pair[1].0), "{code_page}: sorted");
            for &(unit, byte) in table {
                assert_eq!(cp_byte(code_page, unit), None, "{code_page}: U+{unit:04X} is the code page's own");
                assert_ne!(cp_unit(code_page, byte), unit);
                assert_ne!(byte, b'?', "{code_page}: U+{unit:04X}");
            }
        }
    }

    /// #696: a character typed under the Polish layout reaches an ANSI
    /// program in Windows-1250, as Windows (and Wine's
    /// `map_wparam_WtoA`/`get_input_codepage`) converts it by the
    /// thread's keyboard layout: GetMessageA gives ą as 0xB9 and ż as
    /// 0xBF, an ANSI procedure gets them so, GetMessageW gives UTF-16; a
    /// Unicode procedure gets the euro an ANSI program typed in 1250 as
    /// U+20AC. Under a Western layout, Windows-1252 as before. GetACP
    /// stays 1252.
    #[test]
    fn a_typed_character_is_in_the_input_languages_code_page() {
        const ANSI: u32 = 0x40_1000;
        const WIDE: u32 = 0x40_2000;
        const WM_CHAR: u32 = 0x0102;
        const MSG: u32 = 0x2_0000;
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x10, wndproc: ANSI, ..Default::default() });
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x14, wndproc: WIDE, ..Default::default() });
        }
        mark_unicode(&ctx, WIDE);
        let mut memory = crate::win32::nt6::testing::Calls::new(crate::win32::nt6::testing::Sparse::new(4));
        let api = |memory: &mut crate::win32::nt6::testing::Calls, name: &str, args: &[u32]| {
            crate::win32::dispatch_with_memory(&ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).expect(name).value
        };
        let fetch = |memory: &mut crate::win32::nt6::testing::Calls, wparam: u32, how: &str| {
            ctx.shared.borrow_mut().gui.posted.push_back(crate::win32::GuestMessage { hwnd: 0x10, message: WM_CHAR, wparam, lparam: 1 });
            assert_eq!(api(memory, how, &[MSG, 0, 0, 0]), 1);
            crate::win32::x64::View::new(memory, &crate::win32::x64::MSG, MSG).get32(memory, 2)
        };
        let sent = |memory: &mut crate::win32::nt6::testing::Calls, hwnd: u32, wparam: u32| {
            memory.calls.clear();
            crate::win32::user::send(&ctx, memory, hwnd, WM_CHAR, wparam, 1);
            memory.calls.pop().expect("the procedure is called").1[2] as u32
        };
        let polish = crate::win32::kbdlayout::POLISH.hkl();
        ctx.shared.borrow_mut().gui.keyboard_layout = polish;
        assert_eq!(input_code_page(&ctx), 1250);
        for (c, byte) in [('ą', 0xB9), ('ż', 0xBF), ('ź', 0x9F), ('ł', 0xB3), ('ó', 0xF3), ('Ś', 0x8C), ('€', 0x80)] {
            assert_eq!(fetch(&mut memory, c as u32, "GetMessageA"), byte, "{c}");
            assert_eq!(fetch(&mut memory, c as u32, "GetMessageW"), c as u32, "{c}");
            assert_eq!(sent(&mut memory, 0x10, c as u32), byte, "{c} to an ANSI procedure");
        }
        assert_eq!(fetch(&mut memory, 'ğ' as u32, "GetMessageA"), u32::from(b'g'), "none in 1250: its best fit (#707)");
        assert_eq!(fetch(&mut memory, '中' as u32, "GetMessageA"), u32::from(b'?'), "no best fit either");
        assert_eq!(sent(&mut memory, 0x14, 0x80), 0x20AC, "1250's euro to a Unicode procedure");
        assert_eq!(sent(&mut memory, 0x14, 0x8C), 0x015A, "1250's Ś");
        let acp = crate::win32::dispatch_with_memory(&ctx, &mut memory, "KERNEL32.dll", &ImportName::ByName("GetACP".into()), &[], 0).unwrap().value;
        assert_eq!(acp, 1252, "the system's, whatever the layout");
        // Russian: 1251.
        ctx.shared.borrow_mut().gui.keyboard_layout = 0x0419_0419;
        assert_eq!(input_code_page(&ctx), 1251);
        assert_eq!(fetch(&mut memory, 'ж' as u32, "GetMessageA"), 0xE6);
        // Back to a Western layout: 1252, ą as its best fit 'a' (#707).
        ctx.shared.borrow_mut().gui.keyboard_layout = crate::win32::kbdlayout::GERMAN.hkl();
        assert_eq!(fetch(&mut memory, 'ą' as u32, "GetMessageA"), u32::from(b'a'));
        assert_eq!(sent(&mut memory, 0x10, 'ż' as u32), u32::from(b'z'), "to an ANSI procedure");
        assert_eq!(fetch(&mut memory, 'ä' as u32, "GetMessageA"), 0xE4);
        assert_eq!(fetch(&mut memory, '€' as u32, "GetMessageA"), 0x80);
    }

    /// #695: MultiByteToWideChar and WideCharToMultiByte of the ANSI code
    /// page are Windows-1252's (the euro, Š), of 1250 and 1251 those code
    /// pages'; OTW's symbols are no characters of them.
    #[test]
    fn multi_byte_conversions_are_the_code_pages() {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| {
            crate::win32::dispatch_with_memory(&ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).expect(name).value
        };
        memory.write_bytes(0x1000, b"\x80\x8A\xB9\0").unwrap();
        for (code_page, expected) in [(0, "€Š¹"), (1252, "€Š¹"), (1250, "€Šą"), (1251, "ЂЉ№")] {
            assert_eq!(call(&mut memory, "MultiByteToWideChar", &[code_page, 0, 0x1000, u32::MAX, 0x2000, 16]), 4, "{code_page}");
            let units = read_wstr(&mut memory, 0x2000);
            assert_eq!(String::from_utf16_lossy(&units), expected, "{code_page}");
        }
        write_wide(&mut memory, 0x3000, &"€Šą▼".encode_utf16().collect::<Vec<_>>(), true);
        // (ą's best fit in 1252 is 'a', #707; ▼'s in 1250 is ˇ.)
        for (code_page, expected) in [(0u32, &b"\x80\x8Aa?\0"[..]), (1250, b"\x80\x8A\xB9\xA1\0")] {
            assert_eq!(call(&mut memory, "WideCharToMultiByte", &[code_page, 0, 0x3000, u32::MAX, 0x4000, 16, 0, 0]), 5, "{code_page}");
            assert_eq!(memory.read_bytes(0x4000, 5).unwrap(), expected, "{code_page}");
        }
    }

    /// #934: the double-byte code pages 932, 936, 949 and 950 in
    /// MultiByteToWideChar, WideCharToMultiByte, GetCPInfo,
    /// IsValidCodePage and IsDBCSLeadByteEx, as measured on Windows
    /// Server 2025 (windows-oracle run 50482772179: oemfit.py's
    /// cpNNN.txt, of which dbcs_tables.rs is made, and compose.py's "F
    /// mb-kana-long", "mb-hangul", "mb-han", "mb-big5", "mb-lone-lead"
    /// lines).
    #[test]
    fn multi_byte_conversions_of_the_double_byte_code_pages() {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| {
            let value = crate::win32::dispatch_with_memory(&ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).expect(name).value;
            (value, ctx.shared.borrow().last_error)
        };
        let to_wide = |memory: &mut crate::win32::nt6::testing::Sparse, cp: u32, flags: u32, bytes: &[u8]| -> Result<Vec<u16>, u32> {
            memory.write_bytes(0x1000, bytes).unwrap();
            match call(memory, "MultiByteToWideChar", &[cp, flags, 0x1000, bytes.len() as u32, 0x2000, 32]) {
                (0, error) => Err(error),
                (count, _) => Ok(memory.read_bytes(0x2000, count as usize * 2).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()),
            }
        };
        // "F mb-kana-long 932 0 : 0041 3042 304c 0042", "... 2 : 0041 3042
        // 304b ff9e 0042" (MB_COMPOSITE), "... 3 : !1004".
        assert_eq!(to_wide(&mut memory, 932, 0, b"A\x82\xa0\x82\xaaB"), Ok(vec![0x41, 0x3042, 0x304C, 0x42]));
        assert_eq!(to_wide(&mut memory, 932, 2, b"A\x82\xa0\x82\xaaB"), Ok(vec![0x41, 0x3042, 0x304B, 0xFF9E, 0x42]));
        assert_eq!(to_wide(&mut memory, 932, 3, b"A\x82\xa0"), Err(1004));
        assert_eq!(to_wide(&mut memory, 949, 0, b"\xb0\xa1\xb0\xa2"), Ok(vec![0xAC00, 0xAC01]));
        assert_eq!(to_wide(&mut memory, 936, 8, b"\xd6\xd0A"), Ok(vec![0x4E2D, 0x41]));
        assert_eq!(to_wide(&mut memory, 950, 0, b"\xa4\xa4A"), Ok(vec![0x4E2D, 0x41]));
        // "F mb-lone-lead 932 0 : 0041 30fb", "... a : !1113"; "P 82 41
        // 30fb !1113"; "M a0 f8f0 f8f0 !1113"; 936's default is '?'.
        assert_eq!(to_wide(&mut memory, 932, 0, b"A\x82"), Ok(vec![0x41, 0x30FB]));
        assert_eq!(to_wide(&mut memory, 932, 8, b"A\x82"), Err(1113));
        assert_eq!(to_wide(&mut memory, 932, 0, b"\x82AB"), Ok(vec![0x30FB, 0x42]));
        assert_eq!(to_wide(&mut memory, 932, 8, b"\x82AB"), Err(1113));
        assert_eq!(to_wide(&mut memory, 932, 0, b"\xa0\xb1"), Ok(vec![0xF8F0, 0xFF71]));
        assert_eq!(to_wide(&mut memory, 932, 8, b"\xa0"), Err(1113));
        assert_eq!(to_wide(&mut memory, 936, 0, b"\xd6 A"), Ok(vec![0x3F, 0x41]));
        // The other way: "W 3042 82a0 0 82a0 0", "W 00e9 65 0 3f 1" (a
        // best fit, not without WC_NO_BEST_FIT_CHARS), "W ac00 3f 1 3f 1".
        let mut to_bytes = |cp: u32, flags: u32, units: &[u16]| -> (Vec<u8>, u32) {
            write_wide(&mut memory, 0x3000, units, false);
            memory.write_bytes(0x5000, &[9, 9, 9, 9]).unwrap();
            let (count, _) = call(&mut memory, "WideCharToMultiByte", &[cp, flags, 0x3000, units.len() as u32, 0x4000, 32, 0, 0x5000]);
            (memory.read_bytes(0x4000, count as usize).unwrap(), memory.read_u32(0x5000).unwrap())
        };
        assert_eq!(to_bytes(932, 0, &[0x41, 0x3042, 0xFF71, 0x4E2D]), (b"A\x82\xa0\xb1\x92\x86".to_vec(), 0));
        assert_eq!(to_bytes(932, 0, &[0xE9, 0x3042]), (b"e\x82\xa0".to_vec(), 0));
        assert_eq!(to_bytes(932, WC_NO_BEST_FIT_CHARS, &[0xE9, 0x3042]), (b"?\x82\xa0".to_vec(), 1));
        assert_eq!(to_bytes(932, 0, &[0xAC00]), (b"?".to_vec(), 1));
        assert_eq!(to_bytes(949, 0, &[0xAC00, 0x41]), (b"\xb0\xa1A".to_vec(), 0));
        assert_eq!(to_bytes(936, 0, &[0x4E2D, 0xE9]), (b"\xd6\xd0\xa8\xa6".to_vec(), 0));
        assert_eq!(to_bytes(950, 0, &[0x4E2D]), (b"\xa4\xa4".to_vec(), 0));
        // WC_COMPOSITECHECK: か and the voiced mark are が ("F wc-ka-voiced
        // 932 200 : 82aa78 used=0").
        assert_eq!(to_bytes(932, WC_COMPOSITECHECK, &[0x304B, 0x3099, 0x78]), (b"\x82\xaax".to_vec(), 0));
        // GetCPInfo: "I 2 3f00 819fe0fc0000... 30fb", "I 2 3f00 81fe0000...".
        for (cp, info) in [(932u32, &[2u8, 0, 0, 0, b'?', 0, 0x81, 0x9F, 0xE0, 0xFC, 0, 0][..]), (936, &[2, 0, 0, 0, b'?', 0, 0x81, 0xFE, 0, 0, 0, 0]), (1252, &[1, 0, 0, 0, b'?', 0, 0, 0, 0, 0, 0, 0])] {
            assert_eq!(call(&mut memory, "GetCPInfo", &[cp, 0x6000]).0, 1);
            assert_eq!(memory.read_bytes(0x6000, 12).unwrap(), info, "{cp}");
        }
        for cp in [932, 936, 949, 950, 1250, 866] {
            assert_eq!(call(&mut memory, "IsValidCodePage", &[cp]).0, 1, "{cp}");
        }
        assert_eq!(call(&mut memory, "IsValidCodePage", &[933]).0, 0);
        for (cp, byte, lead) in [(932, 0x82, 1), (932, 0xA0, 0), (932, 0xE0, 1), (932, 0xFD, 0), (936, 0xFE, 1), (936, 0x80, 0), (1252, 0x82, 0), (0, 0x82, 0)] {
            assert_eq!(call(&mut memory, "IsDBCSLeadByteEx", &[cp, byte]).0, lead, "{cp} {byte:02x}");
        }
    }

    /// #707: a character the code page lacks is its best fit from
    /// Microsoft's tables (bestfit1250/1251/1252.txt), as Windows gives
    /// it: ą ż ł ć as a z l c and ∞ as 8 in 1252, ä é as a e in 1251
    /// (Wine's test_string_conversion, run on Windows), the fullwidth
    /// quotation mark as '"'; what has no best fit stays '?'.
    #[test]
    fn a_character_the_code_page_lacks_is_its_best_fit() {
        let fit = |code_page: u32, text: &str| wide_to_cp(code_page, &text.encode_utf16().collect::<Vec<_>>());
        assert_eq!(fit(1252, "Zażółć gęślą jaźń"), b"Zaz\xF3lc gesla jazn");
        assert_eq!(fit(1252, "∞ ＂x＂ 中"), b"8 \"x\" ?");
        assert_eq!(fit(1251, "äé р"), b"ae \xF0");
        assert_eq!(fit(1250, "Straße ¿"), b"Stra\xDFe ?");
        assert_eq!(fit(1252, "😀"), b"??", "each half of a surrogate pair");
        // The tables: by unit (binary search), only characters the code
        // page lacks.
        for code_page in [1250, 1251, 1252] {
            let table = best_fits(code_page);
            assert!(table.len() > 300, "{code_page}");
            assert!(table.windows(2).all(|pair| pair[0].0 < pair[1].0), "{code_page}: sorted");
            for &(unit, byte) in table {
                assert_eq!(cp_byte(code_page, unit), None, "{code_page}: U+{unit:04X} is the code page's own");
                assert_ne!(cp_unit(code_page, byte), unit);
            }
        }
        assert!(bestfit::COMPOSE.windows(2).all(|pair| (pair[0].0, pair[0].1) < (pair[1].0, pair[1].1)));
        assert_eq!(compose(u16::from(b'e'), 0x0301), Some(0x00E9));
        assert_eq!(compose(0x0438, 0x0306), Some(0x0439), "и and breve: й");
        assert_eq!(compose(u16::from(b'e'), u16::from(b'e')), None);
    }

    /// #707: WideCharToMultiByte's flags and default character, as
    /// Microsoft documents them and Wine's tests (run on Windows) check.
    #[test]
    fn wide_char_to_multi_byte_takes_its_flags() {
        let convert = |code_page: u32, flags: u32, text: &str, default: Option<u8>| {
            wide_to_multibyte(code_page, flags, &text.encode_utf16().collect::<Vec<_>>(), default)
        };
        let got = |code_page: u32, flags: u32, text: &str| convert(code_page, flags, text, None).unwrap();
        // Best fit is no default character; WC_NO_BEST_FIT_CHARS makes it one.
        assert_eq!(got(1252, 0, "ą"), (b"a".to_vec(), false));
        assert_eq!(got(1252, WC_NO_BEST_FIT_CHARS, "ą"), (b"?".to_vec(), true));
        assert_eq!(got(1252, WC_NO_BEST_FIT_CHARS, "é€"), (b"\xE9\x80".to_vec(), false));
        assert_eq!(got(1252, 0, "Th\u{440}i"), (b"Th?i".to_vec(), true), "Russian р in 1252");
        assert_eq!(got(1251, 0, "\u{440}"), (b"\xF0".to_vec(), false));
        assert_eq!(got(1251, 0, "ä"), (b"a".to_vec(), false));
        assert_eq!(got(1252, 0, "?"), (b"?".to_vec(), false), "a '?' given is no default character");
        // A best fit to '?' (1250's ¿) is the default character.
        assert_eq!(got(1250, 0, "¿"), (b"?".to_vec(), true));
        assert_eq!(convert(1250, 0, "¿", Some(b'#')).unwrap(), (b"#".to_vec(), true));
        // lpDefaultChar.
        assert_eq!(convert(1252, 0, "a中b", Some(b'*')).unwrap(), (b"a*b".to_vec(), true));
        assert_eq!(convert(1252, WC_NO_BEST_FIT_CHARS, "ż", Some(b'_')).unwrap(), (b"_".to_vec(), true));
        // WC_COMPOSITECHECK: e and U+0301 as é; z and U+0307 as ż, 'z'
        // as its best fit.
        assert_eq!(got(1252, WC_COMPOSITECHECK, "e\u{301}"), (b"\xE9".to_vec(), false));
        assert_eq!(got(1252, 0, "e\u{301}"), (b"e\xB4".to_vec(), false), "U+0301's best fit (´), separately");
        assert_eq!(got(1252, WC_COMPOSITECHECK, "z\u{307}"), (b"z".to_vec(), false));
        assert_eq!(got(1250, WC_COMPOSITECHECK, "z\u{307}"), (b"\xBF".to_vec(), false));
        // Unknown flags.
        for flags in [0x100, 0x800, 1] {
            assert_eq!(convert(1252, flags, "a", None), Err(1004), "{flags:#x}");
            assert_eq!(convert(CP_UTF8, flags, "a", None), Err(1004), "{flags:#x}");
        }
        assert_eq!(got(CP_UTF8, 0, "ż€😀"), ("ż€😀".as_bytes().to_vec(), false));
        let lone = [u16::from(b'a'), 0xD800, u16::from(b'b')];
        assert_eq!(wide_to_multibyte(CP_UTF8, 0, &lone, None), Ok((b"a\xEF\xBF\xBDb".to_vec(), true)));
        assert_eq!(wide_to_multibyte(CP_UTF8, WC_ERR_INVALID_CHARS, &lone, None), Err(1113));
        assert_eq!(wide_to_multibyte(CP_UTF8, WC_ERR_INVALID_CHARS, &[0xD83D, 0xDE00], None), Ok(("😀".as_bytes().to_vec(), false)));
    }

    /// #823: WideCharToMultiByte's flags as WCTOMB.EXE measured them on
    /// Windows Server 2025 (10.0.26100.34034, windows-oracle runs
    /// 50305170450, 50307884638 and 50309333321; the four lines of the
    /// first the same on Server 2022 20348, run 50303745427). Each case
    /// is a line the program printed there: the bytes and
    /// lpUsedDefaultChar, lpDefaultChar '#'.
    #[test]
    fn wide_char_to_multi_byte_composes_and_takes_flags_as_windows_does() {
        const CC: u32 = WC_COMPOSITECHECK;
        const NBF: u32 = WC_NO_BEST_FIT_CHARS;
        let convert = |code_page: u32, flags: u32, units: &[u16]| wide_to_multibyte(code_page, flags, units, Some(b'#'));
        let x = u16::from(b'x');
        // (name there, code page, the text, then for no flag more,
        // WC_SEPCHARS, WC_DISCARDNS and WC_DEFAULTCHAR: the result
        // without best fits and with them.)
        type Row = [(&'static [u8], bool); 4];
        let cases: [(&str, u32, &[u16], Row, Row); 11] = [
            // é: Windows-1252's own, whatever the flags.
            ("cc-eacute", 1252, &[0x65, 0x301, x], [(b"\xE9x", false); 4], [(b"\xE9x", false); 4]),
            // ż: composed, then 'z' by best fit or the default character;
            // WC_SEPCHARS and WC_DISCARDNS do not take it apart again.
            ("cc-zdot", 1252, &[0x7A, 0x307, x], [(b"#x", true); 4], [(b"zx", false); 4]),
            ("cc-zdot-437", 437, &[0x7A, 0x307, x], [(b"#x", true); 4], [(b"zx", false); 4]),
            // й: no best fit in 1252 either; 1251's own.
            ("cc-ibreve", 1252, &[0x438, 0x306, x], [(b"#x", true); 4], [(b"#x", true); 4]),
            ("cc-ibreve-1251", 1251, &[0x438, 0x306, x], [(b"\xE9x", false); 4], [(b"\xE9x", false); 4]),
            // q and an acute, which Unicode does not compose: the mark on
            // its own (´ by best fit), dropped, or one default character
            // for the two.
            (
                "cc-qacute",
                1252,
                &[0x71, 0x301, x],
                [(b"q#x", true), (b"q#x", true), (b"qx", false), (b"#x", true)],
                [(b"q\xB4x", false), (b"q\xB4x", false), (b"qx", false), (b"#x", true)],
            ),
            // e, an acute and a circumflex: é, the second mark left over.
            (
                "cc-two",
                1252,
                &[0x65, 0x301, 0x302, x],
                [(b"\xE9#x", true), (b"\xE9#x", true), (b"\xE9x", false), (b"#x", true)],
                [(b"\xE9^x", false), (b"\xE9^x", false), (b"\xE9x", false), (b"#x", true)],
            ),
            // a, a circumflex and an acute: â and the acute, though
            // Unicode has ấ for the three.
            (
                "cc-atwo",
                1252,
                &[0x61, 0x302, 0x301, x],
                [(b"\xE2#x", true), (b"\xE2#x", true), (b"\xE2x", false), (b"#x", true)],
                [(b"\xE2\xB4x", false), (b"\xE2\xB4x", false), (b"\xE2x", false), (b"#x", true)],
            ),
            // A mark with no letter, and two of them.
            (
                "cc-lone",
                1252,
                &[0x301, x],
                [(b"#x", true), (b"#x", true), (b"x", false), (b"#x", true)],
                [(b"\xB4x", false), (b"\xB4x", false), (b"x", false), (b"#x", true)],
            ),
            (
                "cc-twolone",
                1252,
                &[0x301, 0x302, x],
                [(b"##x", true), (b"##x", true), (b"x", false), (b"#x", true)],
                [(b"\xB4^x", false), (b"\xB4^x", false), (b"x", false), (b"#x", true)],
            ),
            // A digit and two acutes.
            (
                "cc-digit",
                1252,
                &[0x31, 0x301, 0x301, x],
                [(b"1##x", true), (b"1##x", true), (b"1x", false), (b"#x", true)],
                [(b"1\xB4\xB4x", false), (b"1\xB4\xB4x", false), (b"1x", false), (b"#x", true)],
            ),
        ];
        for (name, code_page, text, exact, fit) in cases {
            for (index, mode) in [0, WC_SEPCHARS, WC_DISCARDNS, WC_DEFAULTCHAR].into_iter().enumerate() {
                let (bytes, used) = exact[index];
                assert_eq!(convert(code_page, CC | NBF | mode, text), Ok((bytes.to_vec(), used)), "{name}-nobestfit, mode {mode:#x}");
                let (bytes, used) = fit[index];
                assert_eq!(convert(code_page, CC | mode, text), Ok((bytes.to_vec(), used)), "{name}, mode {mode:#x}");
            }
        }
        // 1252-composite-sepchars and -discardns (#823's first lines, '?'
        // the default character there), 1252-sep-discard.
        let z_dot = [0x7A, 0x307, x];
        assert_eq!(wide_to_multibyte(1252, CC | NBF | WC_SEPCHARS, &z_dot, None), Ok((b"?x".to_vec(), true)));
        assert_eq!(wide_to_multibyte(1252, CC | NBF | WC_DISCARDNS, &z_dot, None), Ok((b"?x".to_vec(), true)));
        assert_eq!(convert(1252, CC | WC_SEPCHARS | WC_DISCARDNS, &z_dot), Ok((b"zx".to_vec(), false)));
        // 1252-sepchars-alone, -discardns-alone, -defaultchar-alone: the
        // three need WC_COMPOSITECHECK (ERROR_INVALID_FLAGS).
        for flags in [WC_SEPCHARS, WC_DISCARDNS, WC_DEFAULTCHAR, WC_SEPCHARS | NBF] {
            assert_eq!(convert(1252, flags, &z_dot), Err(1004), "{flags:#x}");
        }
        // 1252-errinvalid, 437-, 1250-, acp-, oemcp-errinvalid,
        // 1252-errinvalid-nobestfit: WC_ERR_INVALID_CHARS is UTF-8's.
        for code_page in [1252, 437, 1250, 0, 1] {
            assert_eq!(convert(code_page, WC_ERR_INVALID_CHARS, &z_dot), Err(1004), "{code_page}");
        }
        assert_eq!(convert(1252, WC_ERR_INVALID_CHARS | NBF, &z_dot), Err(1004));
        // UTF-8 takes them all and composes nothing (utf8-nobestfit,
        // utf8-composite, -sepchars, -discardns, -defaultchar,
        // -composite-discardns, -errinvalid): e and U+0301 stay two.
        let e_acute = [0x65, 0x301];
        for flags in [0, NBF, CC, WC_SEPCHARS, WC_DISCARDNS, WC_DEFAULTCHAR, CC | WC_DISCARDNS, WC_ERR_INVALID_CHARS] {
            assert_eq!(wide_to_multibyte(CP_UTF8, flags, &e_acute, None), Ok((b"e\xCC\x81".to_vec(), false)), "{flags:#x}");
        }
        // utf8-badflag; utf8-nobestfit-lone (U+FFFD), -lone-err
        // (ERROR_NO_UNICODE_TRANSLATION); utf8-default: "used", '#' not.
        assert_eq!(wide_to_multibyte(CP_UTF8, 0x100, &e_acute, None), Err(1004));
        let lone = [u16::from(b'a'), 0xD800, u16::from(b'b')];
        assert_eq!(wide_to_multibyte(CP_UTF8, NBF, &lone, None), Ok((b"a\xEF\xBF\xBDb".to_vec(), true)));
        assert_eq!(wide_to_multibyte(CP_UTF8, NBF | WC_ERR_INVALID_CHARS, &lone, None), Err(1113));
        assert_eq!(convert(CP_UTF8, 0, &lone), Ok((b"a\xEF\xBF\xBDb".to_vec(), true)));
    }

    /// #707: WideCharToMultiByte through KERNEL32: lpUsedDefaultChar
    /// written, lpDefaultChar read, too small a buffer
    /// ERROR_INSUFFICIENT_BUFFER (what fits written, 0 returned), the
    /// parameter errors.
    #[test]
    fn wide_char_to_multi_byte_reports_the_default_character() {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let call = |memory: &mut crate::win32::nt6::testing::Sparse, args: &[u32]| {
            ctx.shared.borrow_mut().last_error = 0;
            crate::win32::dispatch_with_memory(&ctx, memory, "KERNEL32.dll", &ImportName::ByName("WideCharToMultiByte".into()), args, 0).expect("WideCharToMultiByte").value
        };
        let error = || ctx.shared.borrow().last_error;
        write_wide(&mut memory, 0x1000, &"Thр ż".encode_utf16().collect::<Vec<_>>(), true);
        memory.write_bytes(0x3000, b"*").unwrap();
        // (code page, flags, source, units, destination, bytes, default, used)
        memory.write_u32(0x3100, 7).unwrap();
        assert_eq!(call(&mut memory, &[1252, 0, 0x1000, u32::MAX, 0x2000, 16, 0, 0x3100]), 6);
        assert_eq!(memory.read_bytes(0x2000, 6).unwrap(), b"Th? z\0");
        assert_eq!(memory.read_u32(0x3100), Some(1));
        assert_eq!(call(&mut memory, &[1252, WC_NO_BEST_FIT_CHARS, 0x1000, u32::MAX, 0x2000, 16, 0x3000, 0x3100]), 6);
        assert_eq!(memory.read_bytes(0x2000, 6).unwrap(), b"Th* *\0");
        // Only the best fit: no default character used.
        assert_eq!(call(&mut memory, &[1252, 0, 0x1000 + 8, u32::MAX, 0x2000, 16, 0, 0x3100]), 2);
        assert_eq!(memory.read_u32(0x3100), Some(0));
        // The size only.
        assert_eq!(call(&mut memory, &[1252, 0, 0x1000, u32::MAX, 0, 0, 0, 0]), 6);
        // Too small: what fits, 0 and ERROR_INSUFFICIENT_BUFFER.
        memory.write_bytes(0x2000, b"xxxxxx").unwrap();
        assert_eq!(call(&mut memory, &[1252, 0, 0x1000, u32::MAX, 0x2000, 2, 0, 0]), 0);
        assert_eq!(error(), 122);
        assert_eq!(memory.read_bytes(0x2000, 3).unwrap(), b"Thx");
        // UTF-8 cut between characters, not inside one.
        memory.write_bytes(0x2000, b"xxxxxx").unwrap();
        assert_eq!(call(&mut memory, &[CP_UTF8, 0, 0x1000, u32::MAX, 0x2000, 3, 0, 0]), 0);
        assert_eq!(error(), 122);
        assert_eq!(memory.read_bytes(0x2000, 4).unwrap(), b"Thxx");
        // A destination's size without one, or below 0.
        assert_eq!(call(&mut memory, &[1252, 0, 0x1000, u32::MAX, 0, 16, 0, 0]), 0);
        assert_eq!(error(), 87);
        assert_eq!(call(&mut memory, &[1252, 0, 0x1000, u32::MAX, 0x2000, u32::MAX, 0, 0]), 0);
        assert_eq!(error(), 87);
        // Bad flags.
        assert_eq!(call(&mut memory, &[1252, 0x100, 0x1000, u32::MAX, 0x2000, 16, 0, 0]), 0);
        assert_eq!(error(), 1004);
        // (WC_NO_BEST_FIT_CHARS is one UTF-8 takes, #823; a flag there
        // is not, and WC_ERR_INVALID_CHARS in a code page, leave
        // lpUsedDefaultChar as it was.)
        assert_eq!(call(&mut memory, &[CP_UTF8, WC_NO_BEST_FIT_CHARS, 0x1000, u32::MAX, 0x2000, 16, 0, 0]), 8);
        assert_eq!(call(&mut memory, &[CP_UTF8, 0x100, 0x1000, u32::MAX, 0x2000, 16, 0, 0]), 0);
        assert_eq!(error(), 1004);
        memory.write_u32(0x3100, 7).unwrap();
        assert_eq!(call(&mut memory, &[1252, WC_ERR_INVALID_CHARS, 0x1000, u32::MAX, 0x2000, 16, 0, 0x3100]), 0);
        assert_eq!((error(), memory.read_u32(0x3100)), (1004, Some(7)));
        // UTF-8 takes lpDefaultChar and lpUsedDefaultChar (Windows 10
        // 1709 and later).
        assert_eq!(call(&mut memory, &[CP_UTF8, 0, 0x1000, u32::MAX, 0x2000, 16, 0x3000, 0x3100]), 8);
        assert_eq!(memory.read_u32(0x3100), Some(0));
    }
}

/// Functions Windows 95 has only as stubs that fail: a program that
/// imports one is a Unicode program, built for Windows NT (7-Zip and
/// IrfanView, say, refuse to run on Windows 95).
const NT_ONLY: &[&str] = &[
    "CreateFileW",
    "CreateProcessW",
    "LoadLibraryW",
    "RegisterClassW",
    "RegisterClassExW",
    "CreateWindowExW",
    "DialogBoxParamW",
    "CreateDialogParamW",
    "GetMessageW",
    "PeekMessageW",
    "DispatchMessageW",
];

/// Whether a 32-bit program needs Windows NT: it says so in its header
/// (subsystem version 5 or later: Windows 2000 and up), or it imports
/// functions that only NT has (`NT_ONLY`).
pub fn needs_nt(image: &crate::kernel::pe::PeImage) -> bool {
    let header = |offset: usize| -> Option<u16> {
        let pe = u32::from_le_bytes(image.bytes.get(0x3C..0x40)?.try_into().ok()?) as usize;
        let at = pe + 24 + offset;
        Some(u16::from_le_bytes(image.bytes.get(at..at + 2)?.try_into().ok()?))
    };
    // MajorSubsystemVersion, 48 bytes into the optional header.
    if header(48).is_some_and(|major| major >= 5) {
        return true;
    }
    image.imports.iter().any(|dll| {
        let system = ["kernel32.dll", "user32.dll"].iter().any(|n| dll.dll.eq_ignore_ascii_case(n));
        system && dll.names.iter().any(|name| name.as_str().is_some_and(|n| NT_ONLY.contains(&n)))
    })
}

/// The Windows version programs are told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OsVersion {
    pub major: u32,
    pub minor: u32,
    pub build: u32,
    pub platform: u32,
    pub service_pack: u32,
}

/// Windows 95 (4.0.950) for 32-bit programs, and Windows 10 (10.0.19045)
/// for those that need Windows NT (`needs_nt`: current installers refuse
/// anything older) and for 64-bit programs (which cannot run on Windows 95
/// and require it too).
pub fn os_version(ctx: &ApiContext) -> OsVersion {
    let shared = ctx.shared.borrow();
    if shared.x64 || shared.needs_nt {
        OsVersion { major: 10, minor: 0, build: 19045, platform: 2, service_pack: 0 }
    } else {
        OsVersion { major: 4, minor: 0, build: 950, platform: 1, service_pack: 0 }
    }
}

/// What GetVersion(Ex) and VerifyVersionInfo tell a program (#131): on
/// Windows 8.1 and later, the version its manifest says it supports
/// (`<supportedOS>`) at most: 6.3 (build 9600) with Windows 8.1 the
/// newest, 6.2 (Windows 8, build 9200) with an older one or none, the
/// real version with Windows 10. RtlGetVersion (and KUSER_SHARED_DATA)
/// tell the real version (`os_version`): that is how such programs tell
/// Windows 10 from 8. A program told Windows 95 is told it everywhere.
pub fn compat_version(ctx: &ApiContext) -> OsVersion {
    let supported = ctx.shared.borrow().supported_os;
    lowered_version(os_version(ctx), supported)
}

/// `real`, as a program whose manifest's newest supported Windows is
/// `supported` is told it.
pub fn lowered_version(real: OsVersion, supported: Option<crate::kernel::resources::SupportedOs>) -> OsVersion {
    use crate::kernel::resources::SupportedOs;
    if real.platform != 2 || (real.major, real.minor) < (6, 3) {
        return real;
    }
    match supported {
        Some(SupportedOs::Windows10) => real,
        Some(SupportedOs::Windows81) => OsVersion { major: 6, minor: 3, build: 9600, ..real },
        _ => OsVersion { major: 6, minor: 2, build: 9200, ..real },
    }
}

/// Fills the OSVERSIONINFO at `info` (its size field already set by the
/// caller) with `version`: major, minor, build, platform, an empty CSD
/// string (128 characters for the A form, 256 for W), and, when the size
/// says it is the Ex form (OSVERSIONINFOEX, RTL_OSVERSIONINFOEXW), the
/// service pack, an empty suite mask and VER_NT_WORKSTATION.
/// GetVersionEx and ntdll's RtlGetVersion share it (the layout; the
/// version GetVersionEx tells may be lowered: `compat_version`, #43, #131).
pub fn write_version_info(memory: &mut dyn GuestMemory, info: u32, version: &OsVersion, wide: bool) {
    let size = memory.read_u32(info).unwrap_or(0);
    for (offset, value) in [(4, version.major), (8, version.minor), (12, version.build), (16, version.platform)] {
        let _ = memory.write_u32(info + offset, value);
    }
    let csd_size: u32 = if wide { 256 } else { 128 };
    let _ = memory.write_bytes(info + 20, &vec![0u8; csd_size as usize]);
    if size >= 20 + csd_size + 8 {
        // wServicePackMajor, wServicePackMinor, wSuiteMask, wProductType
        // (VER_NT_WORKSTATION), wReserved.
        let _ = memory.write_bytes(info + 20 + csd_size, &[version.service_pack as u8, 0, 0, 0, 0, 0, 1, 0]);
    }
}

/// `VerifyVersionInfo(info, type mask, condition mask low, high)`, against
/// the version the program is told (`compat_version`).
pub fn verify_version(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], wide: bool) -> u32 {
    let ok = version_matches(memory, args, wide, compat_version(ctx));
    if !ok {
        ctx.shared.borrow_mut().last_error = 0x47E; // ERROR_OLD_WIN_VERSION
    }
    u32::from(ok)
}

/// Whether `ours` meets what `(info, type mask, condition mask low, high)`
/// asks, as VerifyVersionInfo and ntdll's RtlVerifyVersionInfo compare.
pub fn version_matches(memory: &mut dyn GuestMemory, args: &[u32], wide: bool, ours: OsVersion) -> bool {
    let (info, types) = (args[0], args[1]);
    let mask = args[2] as u64 | (args[3] as u64) << 32;
    let condition = |bit: u32| ((mask >> (bit.trailing_zeros() * 3)) & 7) as u32;
    let csd = if wide { 256 } else { 128 };
    let read = |memory: &mut dyn GuestMemory, offset: u32, size: u32| -> u32 {
        let bytes = memory.read_bytes(info + offset, size as usize).unwrap_or_default();
        bytes.iter().rev().fold(0, |value, &b| value << 8 | b as u32)
    };
    let compare = |ours: u64, theirs: u64, how: u32| match how {
        1 => ours == theirs,
        2 => ours > theirs,
        3 => ours >= theirs,
        4 => ours < theirs,
        5 => ours <= theirs,
        _ => true,
    };
    // Major, minor and service pack compare as one version number, with
    // the condition of the most significant part asked about.
    let parts = [
        (2u32, ours.major, read(memory, 4, 4)),
        (1, ours.minor, read(memory, 8, 4)),
        (0x20, ours.service_pack, read(memory, 20 + csd, 2)),
        (0x10, 0, read(memory, 22 + csd, 2)),
    ];
    let asked: Vec<_> = parts.iter().filter(|(bit, _, _)| types & bit != 0).collect();
    let mut ok = true;
    if let Some(first) = asked.first() {
        let pack = |values: &[u32]| values.iter().fold(0u64, |acc, &v| acc << 16 | v as u64 & 0xFFFF);
        let mine: Vec<u32> = asked.iter().map(|p| p.1).collect();
        let theirs: Vec<u32> = asked.iter().map(|p| p.2).collect();
        ok &= compare(pack(&mine), pack(&theirs), condition(first.0));
    }
    if types & 4 != 0 {
        ok &= compare(ours.build as u64, read(memory, 12, 4) as u64, condition(4));
    }
    if types & 8 != 0 {
        ok &= compare(ours.platform as u64, read(memory, 16, 4) as u64, condition(8));
    }
    if types & 0x80 != 0 {
        ok &= compare(1, read(memory, 26 + csd, 1) as u64, condition(0x80));
    }
    ok
}

/// CompareString, lstrcmp, LCMapString(LCMAP_SORTKEY), CompareStringOrdinal
/// and FindNLSString as 32- and 64-bit programs call them (#700): what
/// COLLATE.EXE and COLLATE32.EXE (collate.c until #1048) check when
/// they are run (on Windows too), without the programs: the
/// `collate_guest_*` tests hold all of their tables.
#[cfg(test)]
mod nls_api_tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use crate::kernel::pe::ImportName;
    use crate::win32::nt6::testing::{call32, Sparse};
    use crate::win32::{ApiContext, GuestMemory};

    const A: u64 = 0x1000;
    const B: u64 = 0x2000;
    const OUT: u64 = 0x3000;

    /// A 32- or 64-bit process with `a` and `b` written at A and B (UTF-16
    /// with a NUL, and in ANSI 0x100 after).
    fn process(x64: bool, a: &str, b: &str) -> (ApiContext, Sparse) {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut m = Sparse::new(if x64 { 8 } else { 4 });
        for (at, text) in [(A, a), (B, b)] {
            let wide: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
            m.write_bytes(at as u32, &wide).unwrap();
            let narrow: Vec<u8> = text.chars().map(|c| c as u32 as u8).chain([0]).collect();
            m.write_bytes(at as u32 + 0x800, &narrow).unwrap();
        }
        (ctx, m)
    }

    fn call(x64: bool, ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u64 {
        if x64 {
            let call = crate::kernel::syscall::Args::new(args.to_vec(), true);
            let outcome = crate::win32::x64::call(ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &call, 0).unwrap_or_else(|| panic!("{name}"));
            outcome.wide.unwrap_or(outcome.value as u64)
        } else {
            let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
            call32(ctx, m, "KERNEL32.dll", name, &narrow)
        }
    }

    fn compare_w(x64: bool, flags: u64, a: &str, b: &str) -> u64 {
        let (ctx, mut m) = process(x64, a, b);
        call(x64, &ctx, &mut m, "CompareStringW", &[0x400, flags, A, u32::MAX as u64, B, u32::MAX as u64])
    }

    const NEG: u64 = u32::MAX as u64;

    #[test]
    fn compare_string_w_and_ex_in_windows_order() {
        for x64 in [false, true] {
            assert_eq!(compare_w(x64, 0, "a", "B"), 1, "x64 {x64}");
            assert_eq!(compare_w(x64, 0, "AAA", "aaa"), 3);
            assert_eq!(compare_w(x64, 1, "\u{C9}clair", "zebra"), 1, "NORM_IGNORECASE: É with E");
            assert_eq!(compare_w(x64, 0, "co-op", "coop"), 3);
            assert_eq!(compare_w(x64, 0x1000, "co-op", "coop"), 1, "SORT_STRINGSORT");
            assert_eq!(compare_w(x64, 8, "file2", "file10"), 1, "SORT_DIGITSASNUMBERS");
            assert_eq!(compare_w(x64, 2, "r\u{E9}sum\u{E9}", "resume"), 2, "NORM_IGNORENONSPACE");
            assert_eq!(compare_w(x64, 4, "a-b c", "abc"), 2, "NORM_IGNORESYMBOLS");
            assert_eq!(compare_w(x64, 0x2_0000, "cat", "\u{FF43}\u{FF41}\u{FF54}"), 2, "NORM_IGNOREWIDTH");
            assert_eq!(compare_w(x64, 0x1_0000, "\u{30d5}", "\u{3075}"), 2, "NORM_IGNOREKANATYPE");
            assert_eq!(compare_w(x64, 0x10, "i", "I"), 2, "LINGUISTIC_IGNORECASE");
            assert_eq!(compare_w(x64, 0x20, "\u{E1}", "a"), 2, "LINGUISTIC_IGNOREDIACRITIC");
            assert_eq!(compare_w(x64, 0x800_0000, "NULL", "NULL"), 2, "NORM_LINGUISTIC_CASING");
            // Counted, with NULs that count for nothing.
            let (ctx, mut m) = process(x64, "a\0x", "a");
            m.write_bytes(A as u32, &[b'a', 0, 0, 0, b'x', 0]).unwrap();
            assert_eq!(call(x64, &ctx, &mut m, "CompareStringW", &[0x400, 0, A, 3, B, 1]), 3);
            assert_eq!(call(x64, &ctx, &mut m, "CompareStringW", &[0x400, 0, A, 2, B, 1]), 2);
            // CompareStringEx: a locale name.
            let (ctx, mut m) = process(x64, "a", "B");
            assert_eq!(call(x64, &ctx, &mut m, "CompareStringEx", &[0, 0, A, NEG, B, NEG, 0, 0, 0]), 1);
        }
    }

    #[test]
    fn flags_it_does_not_take_and_null_strings_fail() {
        for x64 in [false, true] {
            let (ctx, mut m) = process(x64, "a", "b");
            ctx.shared.borrow_mut().last_error = 0xdead;
            assert_eq!(call(x64, &ctx, &mut m, "CompareStringW", &[0x400, 0x100, A, NEG, B, NEG]), 0, "LCMAP_LOWERCASE");
            assert_eq!(ctx.shared.borrow().last_error, 1004);
            assert_eq!(call(x64, &ctx, &mut m, "CompareStringW", &[0x400, 0, 0, NEG, B, NEG]), 0);
            assert_eq!(ctx.shared.borrow().last_error, 87);
            ctx.shared.borrow_mut().last_error = 0xdead;
            assert_eq!(call(x64, &ctx, &mut m, "CompareStringW", &[0x400, 8, A, NEG, A, NEG]), 2, "SORT_DIGITSASNUMBERS");
            assert_eq!(ctx.shared.borrow().last_error, 0xdead, "kept");
            // CompareStringA: no SORT_DIGITSASNUMBERS.
            assert_eq!(call(x64, &ctx, &mut m, "CompareStringA", &[0x400, 8, A + 0x800, NEG, A + 0x800, NEG]), 0);
            assert_eq!(ctx.shared.borrow().last_error, 1004);
        }
    }

    #[test]
    fn compare_string_a_and_lstrcmp() {
        for x64 in [false, true] {
            let (ctx, mut m) = process(x64, "a", "B");
            let (a, b) = (A + 0x800, B + 0x800);
            assert_eq!(call(x64, &ctx, &mut m, "CompareStringA", &[0x400, 0, a, NEG, b, NEG]), 1);
            assert_eq!(call(x64, &ctx, &mut m, "CompareStringA", &[0x400, 0x4000_0000, a, NEG, b, NEG]), 1, "LOCALE_USE_CP_ACP");
            assert_eq!(call(x64, &ctx, &mut m, "lstrcmpW", &[A, B]) as u32 as i32, -1);
            assert_eq!(call(x64, &ctx, &mut m, "lstrcmpW", &[B, A]) as u32, 1);
            assert_eq!(call(x64, &ctx, &mut m, "lstrcmpA", &[a, b]) as u32 as i32, -1);
            assert_eq!(call(x64, &ctx, &mut m, "lstrcmpiW", &[A, A]) as u32, 0);
            assert_eq!(call(x64, &ctx, &mut m, "lstrcmpW", &[0, 0]) as u32, 0, "NULL and NULL");
            assert_eq!(call(x64, &ctx, &mut m, "lstrcmpW", &[A, 0]) as u32, 1);
            assert_eq!(call(x64, &ctx, &mut m, "lstrcmpA", &[0, a]) as u32 as i32, -1);
            let (ctx, mut m) = process(x64, "#", ".");
            assert_eq!(call(x64, &ctx, &mut m, "lstrcmpiA", &[A + 0x800, B + 0x800]) as u32 as i32, -1, "# before .");
            let (ctx, mut m) = process(x64, "_", "a");
            assert_eq!(call(x64, &ctx, &mut m, "lstrcmpiA", &[A + 0x800, B + 0x800]) as u32 as i32, -1, "symbols before letters");
            assert_eq!(call(x64, &ctx, &mut m, "lstrcmpiW", &[A, B]) as u32 as i32, -1);
            let (ctx, mut m) = process(x64, "\u{C9}clair", "zebra");
            assert_eq!(call(x64, &ctx, &mut m, "lstrcmpiW", &[A, B]) as u32 as i32, -1);
            assert_eq!(call(x64, &ctx, &mut m, "CompareStringA", &[0x400, 1, A + 0x800, NEG, B + 0x800, NEG]), 1, "É in ANSI");
        }
    }

    #[test]
    fn compare_string_ordinal_stays_code_units() {
        for x64 in [false, true] {
            let (ctx, mut m) = process(x64, "a", "B");
            assert_eq!(call(x64, &ctx, &mut m, "CompareStringOrdinal", &[A, NEG, B, NEG, 0]), 3, "a after B");
            let (ctx, mut m) = process(x64, "_", "a");
            assert_eq!(call(x64, &ctx, &mut m, "CompareStringOrdinal", &[A, NEG, B, NEG, 1]), 3, "_ after A");
            let (ctx, mut m) = process(x64, "test", "TeSt");
            assert_eq!(call(x64, &ctx, &mut m, "CompareStringOrdinal", &[A, NEG, B, NEG, 1]), 2);
            assert_eq!(call(x64, &ctx, &mut m, "CompareStringOrdinal", &[A, NEG, B, NEG, 0]), 3);
            let (ctx, mut m) = process(x64, "co-op", "coop");
            assert_eq!(call(x64, &ctx, &mut m, "CompareStringOrdinal", &[B, NEG, A, NEG, 0]), 3, "coop after co-op");
            let (ctx, mut m) = process(x64, "\u{DF}", "SS");
            assert_eq!(call(x64, &ctx, &mut m, "CompareStringOrdinal", &[A, NEG, B, NEG, 1]), 3, "ß stays itself");
            assert_eq!(call(x64, &ctx, &mut m, "CompareStringOrdinal", &[0, 0, B, NEG, 0]), 0);
            assert_eq!(ctx.shared.borrow().last_error, 87);
        }
    }

    #[test]
    fn sort_keys_as_lcmapstring_gives_them() {
        for x64 in [false, true] {
            let (ctx, mut m) = process(x64, "abc", "ABC");
            let need = call(x64, &ctx, &mut m, "LCMapStringW", &[0x400, 0x400, A, NEG, OUT, 0]);
            assert_eq!(need, 14, "three letters, the levels' ends and the 0");
            assert_eq!(call(x64, &ctx, &mut m, "LCMapStringW", &[0x400, 0x400, A, NEG, OUT, 64]), need);
            assert_eq!(m.read_bytes(OUT as u32, need as usize).unwrap(), crate::win32::collate::nls::sort_key(&[0x61, 0x62, 0x63], 0).bytes());
            assert_eq!(call(x64, &ctx, &mut m, "LCMapStringW", &[0x400, 0x400, A, NEG, OUT, 2]), 0, "too small");
            assert_eq!(ctx.shared.borrow().last_error, 122);
            // NORM_IGNORECASE: "ABC"'s key is "abc"'s.
            let lower = call(x64, &ctx, &mut m, "LCMapStringW", &[0x400, 0x401, A, NEG, OUT, 64]);
            let key = m.read_bytes(OUT as u32, lower as usize).unwrap();
            assert_eq!(call(x64, &ctx, &mut m, "LCMapStringW", &[0x400, 0x401, B, NEG, OUT, 64]), lower);
            assert_eq!(m.read_bytes(OUT as u32, lower as usize).unwrap(), key);
            // The ANSI one and LCMapStringEx give the same bytes.
            assert_eq!(call(x64, &ctx, &mut m, "LCMapStringA", &[0x400, 0x400, A + 0x800, NEG, OUT, 64]), need);
            assert_eq!(call(x64, &ctx, &mut m, "LCMapStringEx", &[0, 0x400, A, NEG, OUT, 64, 0, 0, 0]), need);
        }
    }

    #[test]
    fn find_nls_string_finds_linguistically() {
        for x64 in [false, true] {
            let (ctx, mut m) = process(x64, "x-oss-security", "-oss");
            let at = call(x64, &ctx, &mut m, "FindNLSStringEx", &[0, 0x40_0000, A, NEG, B, NEG, OUT, 0, 0, 0]);
            assert_eq!(at, 1);
            assert_eq!(m.read_u32(OUT as u32), Some(4));
            let (ctx, mut m) = process(x64, "\u{1e69}ource", "s\u{323}\u{307}ource");
            assert_eq!(call(x64, &ctx, &mut m, "FindNLSStringEx", &[0, 0x40_0000, A, NEG, B, NEG, OUT, 0, 0, 0]), 0);
            assert_eq!(m.read_u32(OUT as u32), Some(6), "the length in the source");
            let (ctx, mut m) = process(x64, "Hello World", "world");
            assert_eq!(call(x64, &ctx, &mut m, "FindNLSString", &[0x400, 0x40_0001, A, NEG, B, NEG, OUT]), 6);
            assert_eq!(call(x64, &ctx, &mut m, "FindNLSString", &[0x400, 0x40_0000, A, NEG, B, NEG, OUT]) as u32, u32::MAX);
            assert_eq!(call(x64, &ctx, &mut m, "FindNLSStringEx", &[0, 0x40_0000, 0, NEG, B, NEG, OUT, 0, 0, 0]) as u32, u32::MAX);
            assert_eq!(ctx.shared.borrow().last_error, 87);
        }
    }

    // COLLATE.EXE's tables (collate.c until #1048), which it checks on
    // Windows too: Wine's tests of these functions that pass on Windows
    // (dlls/kernel32/tests/locale.c), Microsoft's examples of the flags
    // and #700's. 368 checks a program; all of them are below, asked as
    // a 32- and a 64-bit program asks.
    use crate::win32::collate::nls::{
        FIND_ENDSWITH, FIND_FROMEND, FIND_FROMSTART, FIND_STARTSWITH, LINGUISTIC_IGNORECASE, LINGUISTIC_IGNOREDIACRITIC, NORM_IGNORECASE,
        NORM_IGNOREKANATYPE, NORM_IGNORENONSPACE, NORM_IGNORESYMBOLS, NORM_IGNOREWIDTH, NORM_LINGUISTIC_CASING, SORT_DIGITSASNUMBERS, SORT_STRINGSORT,
    };
    const LESS: u64 = 1;
    const EQUAL: u64 = 2;
    const GREATER: u64 = 3;
    /// flags, a, its length (-1: to its NUL), b, its length, CSTR_*.
    const PAIRS: &[(u32, &str, i32, &str, i32, u64)] = &[
        (0, "EndDialog", -1, "_Property", -1, GREATER),
        (0, "osp_vba.sreg0070", -1, "_IEWWBrowserComp", -1, GREATER),
        (0, "r", -1, "\\", -1, GREATER),
        (0, "osp_vba.sreg0031", -1, "OriginalDatabase", -1, GREATER),
        (0, "AAA", -1, "aaa", -1, GREATER),
        (0, "AAA", -1, "aab", -1, LESS),
        (0, "AAA", -1, "Aab", -1, LESS),
        (0, ".AAA", -1, "Aab", -1, LESS),
        (0, ".AAA", -1, "A.ab", -1, LESS),
        (0, "aa", -1, "AB", -1, LESS),
        (0, "aa", -1, "Aab", -1, LESS),
        (0, "aB", -1, "Aab", -1, GREATER),
        (0, "Ba", -1, "bab", -1, LESS),
        (0, "{100}{83}{71}{71}{71}", -1, "Global_DataAccess_JRO", -1, LESS),
        (0, "a", -1, "{", -1, GREATER),
        (0, "A", -1, "{", -1, GREATER),
        (0, "3.5", 0, "4.0", -1, LESS),
        (0, "3.5", -1, "4.0", -1, LESS),
        (0, "3.520.4403.2", -1, "4.0.2927.10", -1, LESS),
        // Hyphens and apostrophes: word sort leaves them to the end
        (0, "-o", -1, "/m", -1, GREATER),
        (0, "/m", -1, "-o", -1, LESS),
        (SORT_STRINGSORT, "-o", -1, "/m", -1, LESS),
        (SORT_STRINGSORT, "/m", -1, "-o", -1, GREATER),
        (0, "'o", -1, "/m", -1, GREATER),
        (SORT_STRINGSORT, "'o", -1, "/m", -1, LESS),
        (0, "'o", -1, "-o", -1, LESS),
        (SORT_STRINGSORT, "'o", -1, "-o", -1, LESS),
        (0, "'", -1, "-", -1, LESS),
        (0, "`o", -1, "/m", -1, GREATER),
        (SORT_STRINGSORT, "`o", -1, "/m", -1, GREATER),
        (0, "`o", -1, "-m", -1, LESS),
        (SORT_STRINGSORT, "`o", -1, "-m", -1, GREATER),
        (0, "co-op", -1, "coop", -1, GREATER),
        (0, "co-op", -1, "cop", -1, LESS),
        (SORT_STRINGSORT, "co-op", -1, "coop", -1, LESS),
        (0, "don't", -1, "dont", -1, GREATER),
        // Counted strings and NULs (nothing to sorting)
        (0, "aLuZkUtZ", 8, "aLuZkUtZ", 9, EQUAL),
        (0, "aLuZkUtZ", 7, "aLuZkUtZ\0A", 10, LESS),
        (0, "a-", 3, "a\0", 3, GREATER),
        (0, "a'", 3, "a\0", 3, GREATER),
        (SORT_STRINGSORT, "a-", 3, "a\0", 3, GREATER),
        (NORM_IGNORESYMBOLS, "a.", 3, "a\0", 3, EQUAL),
        (NORM_IGNORESYMBOLS, "a ", 3, "a\0", 3, EQUAL),
        (0, "a", 1, "a\0\0", 4, EQUAL),
        (0, "a\0\0", 4, "a", 2, EQUAL),
        (0, "a", 1, "a\0x", 4, LESS),
        (0, "a\0x", 4, "a", 1, GREATER),
        (0, "ABC\0\u{EE}", 3, "ABC\0\u{FF}", 3, EQUAL),
        (0, "ABC\0\u{EE}", 5, "ABC\0\u{FF}", 3, GREATER),
        (0, "ABC\0\u{EE}", 5, "ABC\0\u{FF}", 5, LESS),
        // Accents beside their letters, composed or not
        (0, "ABC\0\u{EE}", 4, "\u{C1}BC", 4, LESS),
        (0, "ABC\0\u{EE}", 4, "A\u{301}BC", 5, LESS),
        (0, "\u{C1}BC", 4, "A\u{301}BC", 5, EQUAL),
        (NORM_IGNORENONSPACE, "ABC\0\u{EE}", 3, "\u{C1}BC", 4, EQUAL),
        (NORM_IGNORENONSPACE, "ABC\0\u{EE}", 4, "A\u{301}BC", 5, EQUAL),
        (0, "ABC\0\u{EE}", 4, "A\0BC", 4, EQUAL),
        (0, "A\0BC", 4, "\u{C1}BC", 4, LESS),
        (0, "\u{C9}clair", -1, "zebra", -1, LESS),
        (NORM_IGNORECASE, "\u{C9}clair", -1, "zebra", -1, LESS),
        (0, "resume", -1, "r\u{E9}sum\u{E9}", -1, LESS),
        (0, "a b", -1, "\u{103} a", -1, GREATER),
        (0, "a \u{103}", -1, "A a", -1, GREATER),
        (0, "c", -1, "\u{109}", -1, LESS),
        (0, "\u{C6}", -1, "AE", -1, EQUAL),
        (LINGUISTIC_IGNOREDIACRITIC, "r\u{E9}sum\u{E9}", -1, "resume", -1, EQUAL),
        (NORM_IGNORENONSPACE, "r\u{E9}sum\u{E9}", -1, "resume", -1, EQUAL),
        // Case: small letters first, only where nothing else differs
        (0, "a", -1, "A", -1, LESS),
        (0, "z", -1, "Z", -1, LESS),
        (0, "a", -1, "B", -1, LESS),
        (NORM_IGNORECASE, "Salut", -1, "SaLuT", -1, EQUAL),
        (NORM_IGNORECASE, "Salut", -1, "Salute", -1, LESS),
        (NORM_IGNORECASE, "Salut", -1, "hola", -1, GREATER),
        (NORM_IGNORECASE, "haha", -1, "hoho", 0, GREATER),
        (NORM_IGNORECASE, "#", -1, ".", -1, LESS),
        (NORM_IGNORECASE, "_", -1, ".", -1, GREATER),
        (LINGUISTIC_IGNORECASE, "i", -1, "I", -1, EQUAL),
        (NORM_IGNORECASE, "i", -1, "\u{130}", -1, LESS),
        (NORM_IGNORECASE, "\u{130}", -1, "\u{131}", -1, GREATER),
        (NORM_LINGUISTIC_CASING, "NULL", -1, "NULL", -1, EQUAL),
        // Width and kana
        (0, "R", -1, "\u{FF32}", -1, LESS),
        (NORM_IGNOREWIDTH, "cat", -1, "\u{FF43}\u{FF41}\u{FF54}", -1, EQUAL),
        (0, "\u{30D5}", -1, "\u{3075}", -1, LESS),
        (NORM_IGNOREKANATYPE, "\u{30D5}", -1, "\u{3075}", -1, EQUAL),
        (0, "\u{30BF}", -1, "\u{FF80}", -1, GREATER),
        (NORM_IGNOREWIDTH, "\u{30BF}", -1, "\u{FF80}", -1, EQUAL),
        (0, "\u{31FB}", -1, "\u{30E9}", -1, LESS),
        (NORM_IGNORENONSPACE, "\u{31FB}", -1, "\u{30E9}", -1, EQUAL),
        (0, "\u{30D3}", -1, "\u{30D4}", -1, LESS),
        (0, "\u{305A} a", -1, "\u{30BA} A", -1, LESS),
        (0, "\u{30B1}\u{30F6}", -1, "\u{FF79}\u{30B1}", -1, LESS),
        (0, "\u{30A6}\u{30A8}", -1, "\u{FF73}\u{3048}", -1, LESS),
        // Symbols and digits
        (NORM_IGNORESYMBOLS, "a-b c.d", -1, "abcd", -1, EQUAL),
        (0, "1230", -1, "321", -1, LESS),
        (SORT_DIGITSASNUMBERS, "1230", -1, "321", -1, GREATER),
        (SORT_DIGITSASNUMBERS, "file2", -1, "file10", -1, LESS),
        (0, "file2", -1, "file10", -1, GREATER),
        (0, "Stra\u{DF}e", -1, "Strasse", -1, EQUAL),
    ];
    const FINDS: &[(u32, &str, &str, i32, i32)] = &[
        (FIND_FROMSTART, "SimpleSimple", "Simple", 0, 6),
        (FIND_FROMEND, "SimpleSimple", "Simp", 6, 4),
        (FIND_STARTSWITH, "SimpleSimple", "Simp", 0, 4),
        (FIND_ENDSWITH, "SimpleSimple", "Simple", 6, 6),
        (FIND_ENDSWITH, "SimpleSimple", "Simp", -1, -2),
        (FIND_FROMSTART, "\u{1E69}ource", "s\u{323}\u{307}ource", 0, 6),
        (FIND_FROMSTART, "abq\u{307}\u{323}uote\n", "q\u{323}\u{307}uote", 2, 7),
        (FIND_STARTSWITH, "--Option", "--", 0, 2),
        (FIND_ENDSWITH, "Option--", "--", 6, 2),
        (FIND_FROMSTART, "----", "--", 0, 2),
        (FIND_FROMEND, "----", "--", 2, 2),
        (FIND_FROMSTART, "opt1--opt2--opt3", "--", 4, 2),
        (FIND_FROMEND, "opt1--opt2--opt3", "--", 10, 2),
        (FIND_FROMSTART, "x-oss-security", "x-oss-", 0, 6),
        (FIND_FROMSTART, "x-oss-security", "-oss", 1, 4),
        (FIND_FROMSTART, "x-oss-security", "-oss--", -1, -2),
        (FIND_FROMEND, "x-oss-oss2", "-oss", 5, 4),
        (FIND_FROMSTART | NORM_IGNORECASE, "Hello World", "WORLD", 6, 5),
        (FIND_FROMSTART | NORM_IGNORENONSPACE, "caf\u{E9} noir", "cafe", 0, 4),
    ];
    /// A length as the program passes it.
    fn len(n: i32) -> u64 {
        n as u32 as u64
    }

    /// How the LCMAP_SORTKEY keys of the texts at A and B order, as
    /// CSTR_*: the guest's key_order.
    fn key_order(x64: bool, ctx: &ApiContext, m: &mut Sparse, flags: u32) -> u64 {
        let key = |m: &mut Sparse, at: u64| {
            let size = call(x64, ctx, m, "LCMapStringEx", &[0, (0x400 | flags) as u64, at, NEG, OUT, 512, 0, 0, 0]);
            m.read_bytes(OUT as u32, size as usize).unwrap()
        };
        let (a, b) = (key(m, A), key(m, B));
        match a.cmp(&b) {
            core::cmp::Ordering::Less => LESS,
            core::cmp::Ordering::Equal => EQUAL,
            core::cmp::Ordering::Greater => GREATER,
        }
    }

    #[test]
    fn collate_guest_pairs_compare_as_on_windows() {
        for x64 in [false, true] {
            for &(flags, a, alen, b, blen, expected) in PAIRS {
                let (ctx, mut m) = process(x64, a, b);
                let what = format!("x64 {x64}: {flags:#x} {a:?} {alen} {b:?} {blen}");
                ctx.shared.borrow_mut().last_error = 0xdead_beef;
                assert_eq!(call(x64, &ctx, &mut m, "CompareStringW", &[0x400, flags as u64, A, len(alen), B, len(blen)]), expected, "CompareStringW {what}");
                assert_eq!(call(x64, &ctx, &mut m, "CompareStringEx", &[0, flags as u64, A, len(alen), B, len(blen), 0, 0, 0]), expected, "CompareStringEx {what}");
                if alen == -1 && blen == -1 {
                    assert_eq!(key_order(x64, &ctx, &mut m, flags), expected, "sort keys {what}");
                }
            }
            // A locale's name: the invariant one (L"") and en-US.
            let (ctx, mut m) = process(x64, "a", "B");
            m.write_bytes(0x4000, &[0, 0]).unwrap();
            assert_eq!(call(x64, &ctx, &mut m, "CompareStringEx", &[0x4000, 0, A, NEG, B, NEG, 0, 0, 0]), LESS, "invariant");
            let name: Vec<u8> = "en-US\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
            m.write_bytes(0x4000, &name).unwrap();
            assert_eq!(call(x64, &ctx, &mut m, "CompareStringEx", &[0x4000, 0, A, NEG, B, NEG, 0, 0, 0]), LESS, "en-US");
            // The keys with NORM_IGNORECASE.
            let (ctx, mut m) = process(x64, "\u{E9}clair", "zebra");
            assert_eq!(key_order(x64, &ctx, &mut m, NORM_IGNORECASE), LESS);
            let (ctx, mut m) = process(x64, "ABC", "abc");
            assert_eq!(key_order(x64, &ctx, &mut m, NORM_IGNORECASE), EQUAL);
            // LCMapStringW(LCMAP_SORTKEY): the size asked for is the size
            // given, the key ends with a 0.
            let need = call(x64, &ctx, &mut m, "LCMapStringW", &[0x400, 0x400, B, NEG, 0, 0]);
            assert_eq!(call(x64, &ctx, &mut m, "LCMapStringW", &[0x400, 0x400, B, NEG, OUT, 64]), need);
            assert!(need > 0 && m.read_bytes(OUT as u32 + need as u32 - 1, 1).unwrap() == [0]);
        }
    }

    #[test]
    fn collate_guest_ansi_ordinal_and_lstrcmp_checks() {
        for x64 in [false, true] {
            let ansi = |flags: u64, a: &str, alen: i32, b: &str, blen: i32| {
                let (ctx, mut m) = process(x64, a, b);
                call(x64, &ctx, &mut m, "CompareStringA", &[0x800, flags, A + 0x800, len(alen), B + 0x800, len(blen)])
            };
            assert_eq!(ansi(0, "a", -1, "B", -1), LESS);
            assert_eq!(ansi(0, "-o", -1, "/m", -1), GREATER);
            assert_eq!(ansi(0, "a", 1, "a\0x", 4), LESS);
            assert_eq!(ansi(0, "ABC\0\u{EE}", 5, "ABC\0\u{FF}", 5), LESS);
            assert_eq!(ansi(0x4000_0000, "NULL", -1, "NULL", -1), EQUAL, "LOCALE_USE_CP_ACP");
            assert_eq!(ansi(1, "\u{C9}clair", -1, "zebra", -1), LESS);

            let lstr = |name: &str, a: Option<&str>, b: Option<&str>| {
                let (ctx, mut m) = process(x64, a.unwrap_or(""), b.unwrap_or(""));
                let narrow = if name.ends_with('A') { 0x800 } else { 0 };
                let at = |text: Option<&str>, at: u64| if text.is_some() { at + narrow } else { 0 };
                call(x64, &ctx, &mut m, name, &[at(a, A), at(b, B)]) as u32 as i32
            };
            for (name, a, b, expected) in [
                ("lstrcmpW", Some("a"), Some("B"), -1),
                ("lstrcmpW", Some("B"), Some("a"), 1),
                ("lstrcmpW", Some("a"), Some("A"), -1),
                ("lstrcmpW", Some("abc"), Some("abc"), 0),
                ("lstrcmpW", Some("co-op"), Some("coop"), 1),
                ("lstrcmpiW", Some("a"), Some("A"), 0),
                ("lstrcmpiW", Some("a"), Some("B"), -1),
                ("lstrcmpiW", Some("_"), Some("a"), -1),
                ("lstrcmpiW", Some("\u{C9}clair"), Some("zebra"), -1),
                ("lstrcmpW", None, None, 0),
                ("lstrcmpW", Some(""), None, 1),
                ("lstrcmpW", None, Some(""), -1),
                ("lstrcmpA", Some("a"), Some("B"), -1),
                ("lstrcmpA", Some(""), Some(""), 0),
                ("lstrcmpA", Some(""), None, 1),
                ("lstrcmpA", None, Some(""), -1),
                ("lstrcmpiA", Some("#"), Some("."), -1),
                ("lstrcmpiA", Some("a"), Some("B"), -1),
                ("lstrcmpiA", Some("_"), Some("a"), -1),
            ] {
                assert_eq!(lstr(name, a, b), expected, "x64 {x64}: {name}({a:?}, {b:?})");
            }

            let ordinal = |a: &str, alen: i32, b: &str, blen: i32, ignore_case: u64| {
                let (ctx, mut m) = process(x64, a, b);
                call(x64, &ctx, &mut m, "CompareStringOrdinal", &[A, len(alen), B, len(blen), ignore_case])
            };
            assert_eq!(ordinal("test", -1, "TeSt", -1, 0), GREATER);
            assert_eq!(ordinal("test", -1, "TeSt", -1, 1), EQUAL);
            assert_eq!(ordinal("test", 3, "TeSt", -1, 1), LESS);
            assert_eq!(ordinal("a\0a", 3, "a\0b", 3, 0), LESS);
            assert_eq!(ordinal("bill's", -1, "bills", -1, 0), LESS);
            assert_eq!(ordinal("coop", -1, "co-op", -1, 0), GREATER);
            assert_eq!(ordinal("a", -1, "B", -1, 0), GREATER);
            assert_eq!(ordinal("_", -1, "a", -1, 1), GREATER);
            assert_eq!(ordinal("\u{102}", -1, "\u{201}", -1, 1), LESS);
        }
    }

    /// strings_sorted of Wine's test_sorting: lstrcmpA, CompareStringA and
    /// the sort keys all give it.
    #[test]
    fn collate_guest_strings_sort_the_same_three_ways() {
        const STRINGS: [&str; 28] =
            ["C", "\"", "9", "'", "}", "-", "7", "+", "`", "1", "a", "5", "\\", "8", "B", "3", "_", "6", "{", "2", "c", "4", "!", "0", "A", ":", "b", "."];
        const SORTED: [&str; 28] =
            ["'", "-", "!", "\"", ".", ":", "\\", "_", "`", "{", "}", "+", "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "a", "A", "b", "B", "c", "C"];
        for x64 in [false, true] {
            for how in ["lstrcmpA", "CompareStringA", "sort keys"] {
                let mut strings = STRINGS;
                strings.sort_by(|a, b| {
                    let (ctx, mut m) = process(x64, a, b);
                    let (a, b) = (A + 0x800, B + 0x800);
                    let order = match how {
                        "lstrcmpA" => call(x64, &ctx, &mut m, "lstrcmpA", &[a, b]) as u32 as i32,
                        "CompareStringA" => call(x64, &ctx, &mut m, "CompareStringA", &[0, 0, a, NEG, b, NEG]) as i32 - 2,
                        _ => {
                            let key = |m: &mut Sparse, at: u64| {
                                let size = call(x64, &ctx, m, "LCMapStringA", &[0, 0x400, at, NEG, OUT, 256]);
                                m.read_bytes(OUT as u32, size as usize).unwrap()
                            };
                            let (ka, kb) = (key(&mut m, a), key(&mut m, b));
                            ka.cmp(&kb) as i32
                        }
                    };
                    order.cmp(&0)
                });
                assert_eq!(strings, SORTED, "x64 {x64}: sorted by {how}");
            }
        }
    }

    #[test]
    fn collate_guest_finds() {
        for x64 in [false, true] {
            for (i, &(flags, source, value, expected, found)) in FINDS.iter().enumerate() {
                let (ctx, mut m) = process(x64, source, value);
                // The length is untouched where nothing is found.
                m.write_u32(OUT as u32, -2i32 as u32).unwrap();
                let at = call(x64, &ctx, &mut m, "FindNLSStringEx", &[0, flags as u64, A, NEG, B, NEG, OUT, 0, 0, 0]);
                assert_eq!(at as u32 as i32, expected, "x64 {x64}: find {i}");
                assert_eq!(m.read_u32(OUT as u32).unwrap() as i32, found, "x64 {x64}: find {i}'s length");
            }
            let (ctx, mut m) = process(x64, "Hello World", "world");
            assert_eq!(call(x64, &ctx, &mut m, "FindNLSString", &[0x400, (FIND_FROMSTART | NORM_IGNORECASE) as u64, A, NEG, B, NEG, OUT]), 6);
            assert_eq!(m.read_u32(OUT as u32), Some(5));
        }
    }

    /// The C runtime in the "C" locale: code units.
    #[test]
    fn collate_guest_c_runtime_collation_is_code_units() {
        let crt = |name: &str, a: &str, b: &str| {
            let (ctx, mut m) = process(true, a, b);
            let narrow = if name.contains("str") { 0x800 } else { 0 };
            let outcome = crate::win32::ucrt::call(&ctx, &mut m, name, &[A + narrow, B + narrow]).unwrap_or_else(|| panic!("{name}"));
            outcome.wide.unwrap_or(outcome.value as u64) as u32 as i32
        };
        assert!(crt("wcscoll", "a", "B") > 0);
        assert!(crt("strcoll", "a", "B") > 0);
        assert!(crt("_wcsicoll", "a", "B") < 0);
        assert!(crt("_stricoll", "_", "a") < 0);
        assert_eq!(crt("_wcsicoll", "ABC", "abc"), 0);
    }
}

/// WCTOMB.EXE and WCTOMB32.EXE's conversions (scripts/guests/wctomb.c;
/// #707, #781, #787, #823, #826) line by line, without the programs:
/// every WideCharToMultiByte, MultiByteToWideChar, CharToOem and OemToChar
/// call the guest makes, as a 32- and a 64-bit program makes it, saying
/// what the guest says. The lines are what Windows prints for the same
/// program (scripts/windows-oracle/guests.py).
#[cfg(test)]
mod wctomb_guest {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
    use crate::win32::{nt6::testing::Sparse, ApiContext, GuestMemory};
    use super::{compose, composed, decomposed, nonspacing, wide_to_multibyte};

    const CP_UTF8: u32 = 65001;
    const WC_DISCARDNS: u32 = 0x10;
    const WC_SEPCHARS: u32 = 0x20;
    const WC_DEFAULTCHAR: u32 = 0x40;
    const WC_ERR_INVALID_CHARS: u32 = 0x80;
    const WC_COMPOSITECHECK: u32 = 0x200;
    const WC_NO_BEST_FIT_CHARS: u32 = 0x400;

    /// The guest's calls, in its order.
    enum Step {
        /// convert(name, code page, flags, text, units, room, default
        /// character, whether lpUsedDefaultChar is asked for).
        Convert(&'static str, u32, u32, &'static [u16], i32, u32, Option<u8>, bool),
        /// composite(name, code page, text, units): WC_COMPOSITECHECK with
        /// each way of treating a pair it cannot compose, without best
        /// fits and with them, the default character '#'.
        Composite(&'static str, u32, &'static [u16], i32),
    }
    use Step::{Composite, Convert};

    const POLISH: &[u16] = &[0x5A, 0x61, 0x17C, 0xF3, 0x142, 0x107, 0];
    const FITS: &[u16] = &[0x105, 0x221E, 0xFF02, 0x440, 0x4E2D, 0];
    const INVERTED: &[u16] = &[0xBF, 0];
    const QUESTION: &[u16] = &[b'?' as u16, 0];
    const UMLAUT: &[u16] = &[0xE4, 0x440, 0];
    const E_ACUTE: &[u16] = &[b'e' as u16, 0x301, 0];
    const Z_DOT: &[u16] = &[b'z' as u16, 0x307, b'x' as u16, 0];
    const LONE: &[u16] = &[b'a' as u16, 0xD800, b'b' as u16, 0];
    const EMOJI: &[u16] = &[0xD83D, 0xDE00, 0];
    const I_BREVE: &[u16] = &[0x438, 0x306, b'x' as u16, 0];
    const Q_ACUTE: &[u16] = &[b'q' as u16, 0x301, b'x' as u16, 0];
    const TWO_MARKS: &[u16] = &[b'e' as u16, 0x301, 0x302, b'x' as u16, 0];
    const LONE_MARK: &[u16] = &[0x301, b'x' as u16, 0];
    const E_ACUTE_X: &[u16] = &[b'e' as u16, 0x301, b'x' as u16, 0];
    const A_TWO: &[u16] = &[b'a' as u16, 0x302, 0x301, b'x' as u16, 0];
    const TWO_LONE: &[u16] = &[0x301, 0x302, b'x' as u16, 0];
    const DIGIT_MARK: &[u16] = &[b'1' as u16, 0x301, 0x301, b'x' as u16, 0];
    const BOX: &[u16] = &[0xE9, 0x2554, 0x2550, 0x2557, 0];
    const O_SLASH: &[u16] = &[0xD8, 0];
    const TURTLE_W: &[u16] = &[0x17B, 0xF3, 0x142, b'w' as u16, 0];
    const HAN: &[u16] = &[0x4E2D, 0];
    const FITS_850: &[u16] = &[0x221E, 0x263A, 0x2018, 0];
    const OEM_W: &[u16] = &[0x17B, 0x20AC, 0x4E2D, b'?' as u16, 0];
    const STEPS: &[Step] = &[
        Convert("acp", 0, 0, POLISH, -1, 64, None, true),
        Convert("1252", 1252, 0, FITS, -1, 64, None, true),
        Convert("1252-nobestfit", 1252, WC_NO_BEST_FIT_CHARS, FITS, -1, 64, None, true),
        Convert("1252-default", 1252, WC_NO_BEST_FIT_CHARS, FITS, -1, 64, Some(b'*'), true),
        Convert("1252-fit-default", 1252, 0, FITS, -1, 64, Some(b'*'), true),
        Convert("1252-fit-only", 1252, 0, POLISH, 6, 64, None, true),
        Convert("1252-question", 1252, 0, QUESTION, 1, 64, None, true),
        Convert("1250", 1250, 0, POLISH, -1, 64, None, true),
        Convert("1250-inverted", 1250, 0, INVERTED, 1, 64, None, true),
        Convert("1250-inverted-default", 1250, 0, INVERTED, 1, 64, Some(b'#'), true),
        Convert("1251", 1251, 0, UMLAUT, 2, 64, None, true),
        Convert("1252-sep", 1252, 0, E_ACUTE, 2, 64, None, true),
        Convert("1252-composite", 1252, WC_COMPOSITECHECK, E_ACUTE, 2, 64, None, true),
        Convert("1252-composite-fit", 1252, WC_COMPOSITECHECK, Z_DOT, 3, 64, None, true),
        Convert("1252-composite-sepchars", 1252, WC_COMPOSITECHECK | WC_NO_BEST_FIT_CHARS | WC_SEPCHARS, Z_DOT, 3, 64, None, true),
        Convert("1252-composite-discardns", 1252, WC_COMPOSITECHECK | WC_NO_BEST_FIT_CHARS | WC_DISCARDNS, Z_DOT, 3, 64, None, true),
        Convert("1252-composite-defaultchar", 1252, WC_COMPOSITECHECK | WC_NO_BEST_FIT_CHARS | WC_DEFAULTCHAR, Z_DOT, 3, 64, Some(b'#'), true),
        Convert("1252-surrogates", 1252, 0, EMOJI, 2, 64, None, true),
        Convert("1252-size", 1252, 0, POLISH, -1, 0, None, true),
        Convert("1252-small", 1252, 0, POLISH, -1, 3, None, true),
        Convert("1252-badflag", 1252, 0x100, POLISH, -1, 64, None, false),
        Convert("1252-errinvalid", 1252, WC_ERR_INVALID_CHARS, POLISH, -1, 64, None, false),
        Convert("utf8", CP_UTF8, 0, POLISH, -1, 64, None, false),
        Convert("utf8-lone", CP_UTF8, 0, LONE, 3, 64, None, false),
        Convert("utf8-lone-err", CP_UTF8, WC_ERR_INVALID_CHARS, LONE, 3, 64, None, false),
        Convert("utf8-nobestfit", CP_UTF8, WC_NO_BEST_FIT_CHARS, POLISH, -1, 64, None, false),
        Convert("utf8-used", CP_UTF8, 0, LONE, 3, 64, None, true),
        Convert("utf8-small", CP_UTF8, 0, POLISH, -1, 3, None, false),
        Composite("eacute", 1252, E_ACUTE_X, 3),
        Composite("zdot", 1252, Z_DOT, 3),
        Composite("ibreve", 1252, I_BREVE, 3),
        Composite("qacute", 1252, Q_ACUTE, 3),
        Composite("two", 1252, TWO_MARKS, 4),
        Composite("lone", 1252, LONE_MARK, 2),
        Composite("ibreve-1251", 1251, I_BREVE, 3),
        Composite("zdot-437", 437, Z_DOT, 3),
        Composite("atwo", 1252, A_TWO, 4),
        Composite("twolone", 1252, TWO_LONE, 3),
        Composite("digit", 1252, DIGIT_MARK, 4),
        Convert("1252-sepchars-alone", 1252, WC_SEPCHARS, Z_DOT, 3, 64, Some(b'#'), true),
        Convert("1252-discardns-alone", 1252, WC_DISCARDNS, Z_DOT, 3, 64, Some(b'#'), true),
        Convert("1252-defaultchar-alone", 1252, WC_DEFAULTCHAR, Z_DOT, 3, 64, Some(b'#'), true),
        Convert("1252-sep-discard", 1252, WC_COMPOSITECHECK | WC_SEPCHARS | WC_DISCARDNS, Z_DOT, 3, 64, Some(b'#'), true),
        Convert("437-errinvalid", 437, WC_ERR_INVALID_CHARS, POLISH, -1, 64, None, false),
        Convert("1250-errinvalid", 1250, WC_ERR_INVALID_CHARS, POLISH, -1, 64, None, false),
        Convert("acp-errinvalid", 0, WC_ERR_INVALID_CHARS, POLISH, -1, 64, None, false),
        Convert("oemcp-errinvalid", 1, WC_ERR_INVALID_CHARS, POLISH, -1, 64, None, false),
        Convert("1252-errinvalid-nobestfit", 1252, WC_ERR_INVALID_CHARS | WC_NO_BEST_FIT_CHARS, POLISH, -1, 64, None, false),
        Convert("utf8-errinvalid", CP_UTF8, WC_ERR_INVALID_CHARS, POLISH, -1, 64, None, false),
        Convert("utf8-composite", CP_UTF8, WC_COMPOSITECHECK, E_ACUTE, 2, 64, None, false),
        Convert("utf8-sepchars", CP_UTF8, WC_SEPCHARS, E_ACUTE, 2, 64, None, false),
        Convert("utf8-discardns", CP_UTF8, WC_DISCARDNS, E_ACUTE, 2, 64, None, false),
        Convert("utf8-defaultchar", CP_UTF8, WC_DEFAULTCHAR, E_ACUTE, 2, 64, None, false),
        Convert("utf8-composite-discardns", CP_UTF8, WC_COMPOSITECHECK | WC_DISCARDNS, E_ACUTE, 2, 64, None, false),
        Convert("utf8-badflag", CP_UTF8, 0x100, POLISH, -1, 64, None, false),
        Convert("utf8-nobestfit-lone", CP_UTF8, WC_NO_BEST_FIT_CHARS, LONE, 3, 64, None, false),
        Convert("utf8-nobestfit-lone-err", CP_UTF8, WC_NO_BEST_FIT_CHARS | WC_ERR_INVALID_CHARS, LONE, 3, 64, None, false),
        Convert("utf8-default", CP_UTF8, 0, LONE, 3, 64, Some(b'#'), true),
        Convert("437", 437, 0, BOX, 4, 64, None, true),
        Convert("oemcp", 1, 0, BOX, 4, 64, None, true),
        Convert("850", 850, 0, O_SLASH, 1, 64, None, true),
        Convert("852", 852, 0, TURTLE_W, 4, 64, None, true),
        Convert("437-missing", 437, 0, HAN, 1, 64, None, true),
        Convert("437-fit", 437, 0, TURTLE_W, 4, 64, None, true),
        Convert("866-fit", 866, 0, TURTLE_W, 4, 64, None, true),
        Convert("850-fit", 850, 0, FITS_850, 3, 64, None, true),
        Convert("437-nobestfit", 437, WC_NO_BEST_FIT_CHARS, TURTLE_W, 4, 64, None, true),
    ];
    const EXPECTED: &[&str] = &[
        "acp ret=7 err=0 used=0 bytes=5a 61 7a f3 6c 63 00",
        "1252 ret=6 err=0 used=1 bytes=61 38 22 3f 3f 00",
        "1252-nobestfit ret=6 err=0 used=1 bytes=3f 3f 3f 3f 3f 00",
        "1252-default ret=6 err=0 used=1 bytes=2a 2a 2a 2a 2a 00",
        "1252-fit-default ret=6 err=0 used=1 bytes=61 38 22 2a 2a 00",
        "1252-fit-only ret=6 err=0 used=0 bytes=5a 61 7a f3 6c 63",
        "1252-question ret=1 err=0 used=0 bytes=3f",
        "1250 ret=7 err=0 used=0 bytes=5a 61 bf f3 b3 e6 00",
        "1250-inverted ret=1 err=0 used=1 bytes=3f",
        "1250-inverted-default ret=1 err=0 used=1 bytes=23",
        "1251 ret=2 err=0 used=0 bytes=61 f0",
        "1252-sep ret=2 err=0 used=0 bytes=65 b4",
        "1252-composite ret=1 err=0 used=0 bytes=e9",
        "1252-composite-fit ret=2 err=0 used=0 bytes=7a 78",
        "1252-composite-sepchars ret=2 err=0 used=1 bytes=3f 78",
        "1252-composite-discardns ret=2 err=0 used=1 bytes=3f 78",
        "1252-composite-defaultchar ret=2 err=0 used=1 bytes=23 78",
        "1252-surrogates ret=2 err=0 used=1 bytes=3f 3f",
        "1252-size ret=7 err=0 used=0 bytes=",
        "1252-small ret=0 err=122 used=0 bytes=5a 61 7a",
        "1252-badflag ret=0 err=1004 used=- bytes=",
        "1252-errinvalid ret=0 err=1004 used=- bytes=",
        "utf8 ret=11 err=0 used=- bytes=5a 61 c5 bc c3 b3 c5 82 c4 87 00",
        "utf8-lone ret=5 err=0 used=- bytes=61 ef bf bd 62",
        "utf8-lone-err ret=0 err=1113 used=- bytes=",
        "utf8-nobestfit ret=11 err=0 used=- bytes=5a 61 c5 bc c3 b3 c5 82 c4 87 00",
        "utf8-used ret=5 err=0 used=1 bytes=61 ef bf bd 62",
        "utf8-small ret=0 err=122 used=- bytes=5a 61 00",
        "cc-eacute-nobestfit ret=2 err=0 used=0 bytes=e9 78",
        "cc-eacute-nobestfit-sepchars ret=2 err=0 used=0 bytes=e9 78",
        "cc-eacute-nobestfit-discardns ret=2 err=0 used=0 bytes=e9 78",
        "cc-eacute-nobestfit-defaultchar ret=2 err=0 used=0 bytes=e9 78",
        "cc-eacute ret=2 err=0 used=0 bytes=e9 78",
        "cc-eacute-sepchars ret=2 err=0 used=0 bytes=e9 78",
        "cc-eacute-discardns ret=2 err=0 used=0 bytes=e9 78",
        "cc-eacute-defaultchar ret=2 err=0 used=0 bytes=e9 78",
        "cc-zdot-nobestfit ret=2 err=0 used=1 bytes=23 78",
        "cc-zdot-nobestfit-sepchars ret=2 err=0 used=1 bytes=23 78",
        "cc-zdot-nobestfit-discardns ret=2 err=0 used=1 bytes=23 78",
        "cc-zdot-nobestfit-defaultchar ret=2 err=0 used=1 bytes=23 78",
        "cc-zdot ret=2 err=0 used=0 bytes=7a 78",
        "cc-zdot-sepchars ret=2 err=0 used=0 bytes=7a 78",
        "cc-zdot-discardns ret=2 err=0 used=0 bytes=7a 78",
        "cc-zdot-defaultchar ret=2 err=0 used=0 bytes=7a 78",
        "cc-ibreve-nobestfit ret=2 err=0 used=1 bytes=23 78",
        "cc-ibreve-nobestfit-sepchars ret=2 err=0 used=1 bytes=23 78",
        "cc-ibreve-nobestfit-discardns ret=2 err=0 used=1 bytes=23 78",
        "cc-ibreve-nobestfit-defaultchar ret=2 err=0 used=1 bytes=23 78",
        "cc-ibreve ret=2 err=0 used=1 bytes=23 78",
        "cc-ibreve-sepchars ret=2 err=0 used=1 bytes=23 78",
        "cc-ibreve-discardns ret=2 err=0 used=1 bytes=23 78",
        "cc-ibreve-defaultchar ret=2 err=0 used=1 bytes=23 78",
        "cc-qacute-nobestfit ret=3 err=0 used=1 bytes=71 23 78",
        "cc-qacute-nobestfit-sepchars ret=3 err=0 used=1 bytes=71 23 78",
        "cc-qacute-nobestfit-discardns ret=2 err=0 used=0 bytes=71 78",
        "cc-qacute-nobestfit-defaultchar ret=2 err=0 used=1 bytes=23 78",
        "cc-qacute ret=3 err=0 used=0 bytes=71 b4 78",
        "cc-qacute-sepchars ret=3 err=0 used=0 bytes=71 b4 78",
        "cc-qacute-discardns ret=2 err=0 used=0 bytes=71 78",
        "cc-qacute-defaultchar ret=2 err=0 used=1 bytes=23 78",
        "cc-two-nobestfit ret=3 err=0 used=1 bytes=e9 23 78",
        "cc-two-nobestfit-sepchars ret=3 err=0 used=1 bytes=e9 23 78",
        "cc-two-nobestfit-discardns ret=2 err=0 used=0 bytes=e9 78",
        "cc-two-nobestfit-defaultchar ret=2 err=0 used=1 bytes=23 78",
        "cc-two ret=3 err=0 used=0 bytes=e9 5e 78",
        "cc-two-sepchars ret=3 err=0 used=0 bytes=e9 5e 78",
        "cc-two-discardns ret=2 err=0 used=0 bytes=e9 78",
        "cc-two-defaultchar ret=2 err=0 used=1 bytes=23 78",
        "cc-lone-nobestfit ret=2 err=0 used=1 bytes=23 78",
        "cc-lone-nobestfit-sepchars ret=2 err=0 used=1 bytes=23 78",
        "cc-lone-nobestfit-discardns ret=1 err=0 used=0 bytes=78",
        "cc-lone-nobestfit-defaultchar ret=2 err=0 used=1 bytes=23 78",
        "cc-lone ret=2 err=0 used=0 bytes=b4 78",
        "cc-lone-sepchars ret=2 err=0 used=0 bytes=b4 78",
        "cc-lone-discardns ret=1 err=0 used=0 bytes=78",
        "cc-lone-defaultchar ret=2 err=0 used=1 bytes=23 78",
        "cc-ibreve-1251-nobestfit ret=2 err=0 used=0 bytes=e9 78",
        "cc-ibreve-1251-nobestfit-sepchars ret=2 err=0 used=0 bytes=e9 78",
        "cc-ibreve-1251-nobestfit-discardns ret=2 err=0 used=0 bytes=e9 78",
        "cc-ibreve-1251-nobestfit-defaultchar ret=2 err=0 used=0 bytes=e9 78",
        "cc-ibreve-1251 ret=2 err=0 used=0 bytes=e9 78",
        "cc-ibreve-1251-sepchars ret=2 err=0 used=0 bytes=e9 78",
        "cc-ibreve-1251-discardns ret=2 err=0 used=0 bytes=e9 78",
        "cc-ibreve-1251-defaultchar ret=2 err=0 used=0 bytes=e9 78",
        "cc-zdot-437-nobestfit ret=2 err=0 used=1 bytes=23 78",
        "cc-zdot-437-nobestfit-sepchars ret=2 err=0 used=1 bytes=23 78",
        "cc-zdot-437-nobestfit-discardns ret=2 err=0 used=1 bytes=23 78",
        "cc-zdot-437-nobestfit-defaultchar ret=2 err=0 used=1 bytes=23 78",
        "cc-zdot-437 ret=2 err=0 used=0 bytes=7a 78",
        "cc-zdot-437-sepchars ret=2 err=0 used=0 bytes=7a 78",
        "cc-zdot-437-discardns ret=2 err=0 used=0 bytes=7a 78",
        "cc-zdot-437-defaultchar ret=2 err=0 used=0 bytes=7a 78",
        "cc-atwo-nobestfit ret=3 err=0 used=1 bytes=e2 23 78",
        "cc-atwo-nobestfit-sepchars ret=3 err=0 used=1 bytes=e2 23 78",
        "cc-atwo-nobestfit-discardns ret=2 err=0 used=0 bytes=e2 78",
        "cc-atwo-nobestfit-defaultchar ret=2 err=0 used=1 bytes=23 78",
        "cc-atwo ret=3 err=0 used=0 bytes=e2 b4 78",
        "cc-atwo-sepchars ret=3 err=0 used=0 bytes=e2 b4 78",
        "cc-atwo-discardns ret=2 err=0 used=0 bytes=e2 78",
        "cc-atwo-defaultchar ret=2 err=0 used=1 bytes=23 78",
        "cc-twolone-nobestfit ret=3 err=0 used=1 bytes=23 23 78",
        "cc-twolone-nobestfit-sepchars ret=3 err=0 used=1 bytes=23 23 78",
        "cc-twolone-nobestfit-discardns ret=1 err=0 used=0 bytes=78",
        "cc-twolone-nobestfit-defaultchar ret=2 err=0 used=1 bytes=23 78",
        "cc-twolone ret=3 err=0 used=0 bytes=b4 5e 78",
        "cc-twolone-sepchars ret=3 err=0 used=0 bytes=b4 5e 78",
        "cc-twolone-discardns ret=1 err=0 used=0 bytes=78",
        "cc-twolone-defaultchar ret=2 err=0 used=1 bytes=23 78",
        "cc-digit-nobestfit ret=4 err=0 used=1 bytes=31 23 23 78",
        "cc-digit-nobestfit-sepchars ret=4 err=0 used=1 bytes=31 23 23 78",
        "cc-digit-nobestfit-discardns ret=2 err=0 used=0 bytes=31 78",
        "cc-digit-nobestfit-defaultchar ret=2 err=0 used=1 bytes=23 78",
        "cc-digit ret=4 err=0 used=0 bytes=31 b4 b4 78",
        "cc-digit-sepchars ret=4 err=0 used=0 bytes=31 b4 b4 78",
        "cc-digit-discardns ret=2 err=0 used=0 bytes=31 78",
        "cc-digit-defaultchar ret=2 err=0 used=1 bytes=23 78",
        "1252-sepchars-alone ret=0 err=1004 used=7 bytes=",
        "1252-discardns-alone ret=0 err=1004 used=7 bytes=",
        "1252-defaultchar-alone ret=0 err=1004 used=7 bytes=",
        "1252-sep-discard ret=2 err=0 used=0 bytes=7a 78",
        "437-errinvalid ret=0 err=1004 used=- bytes=",
        "1250-errinvalid ret=0 err=1004 used=- bytes=",
        "acp-errinvalid ret=0 err=1004 used=- bytes=",
        "oemcp-errinvalid ret=0 err=1004 used=- bytes=",
        "1252-errinvalid-nobestfit ret=0 err=1004 used=- bytes=",
        "utf8-errinvalid ret=11 err=0 used=- bytes=5a 61 c5 bc c3 b3 c5 82 c4 87 00",
        "utf8-composite ret=3 err=0 used=- bytes=65 cc 81",
        "utf8-sepchars ret=3 err=0 used=- bytes=65 cc 81",
        "utf8-discardns ret=3 err=0 used=- bytes=65 cc 81",
        "utf8-defaultchar ret=3 err=0 used=- bytes=65 cc 81",
        "utf8-composite-discardns ret=3 err=0 used=- bytes=65 cc 81",
        "utf8-badflag ret=0 err=1004 used=- bytes=",
        "utf8-nobestfit-lone ret=5 err=0 used=- bytes=61 ef bf bd 62",
        "utf8-nobestfit-lone-err ret=0 err=1113 used=- bytes=",
        "utf8-default ret=5 err=0 used=1 bytes=61 ef bf bd 62",
        "437 ret=4 err=0 used=0 bytes=82 c9 cd bb",
        "oemcp ret=4 err=0 used=0 bytes=82 c9 cd bb",
        "850 ret=1 err=0 used=0 bytes=9d",
        "852 ret=4 err=0 used=0 bytes=bd a2 88 77",
        "437-missing ret=1 err=0 used=1 bytes=3f",
        "437-fit ret=4 err=0 used=0 bytes=5a a2 6c 77",
        "866-fit ret=4 err=0 used=0 bytes=5a 6f 6c 77",
        "850-fit ret=3 err=0 used=0 bytes=38 01 27",
        "437-nobestfit ret=4 err=0 used=1 bytes=3f a2 3f 77",
        "mb-oemcp ret=4 err=0 used=- bytes=e9 00 54 25 50 25 57 25",
        "mb-437 ret=4 err=0 used=- bytes=a5 00 61 25 02 25 88 25",
        "mb-850 ret=4 err=0 used=- bytes=d8 00 c1 00 02 25 88 25",
        "mb-852 ret=3 err=0 used=- bytes=7b 01 f3 00 42 01",
        "mb-866 ret=3 err=0 used=- bytes=1f 04 40 04 38 04",
        "getoemcp ret=437 err=0 used=- bytes=",
        "chartooem ret=4 err=0 used=- bytes=63 61 66 82",
        "oemtochar ret=4 err=0 used=- bytes=63 61 66 e9",
        "chartooem-fit ret=3 err=0 used=- bytes=5f 73 a8",
        "chartooemw ret=4 err=0 used=- bytes=5a 5f 5f 3f",
        "oemtochar-glyphs ret=8 err=0 used=- bytes=01 07 a4 b6 a7 1f 7f c7",
        "oemtocharw-glyphs ret=8 err=0 used=- bytes=3a 26 22 20 3c 26 b6 00 a7 00 bc 25 02 23 c7 00",
        "chartooem-controls ret=8 err=0 used=- bytes=01 07 0f 14 15 1f 7f 5f",
        "mb-437-glyphs ret=7 err=0 used=- bytes=3a 26 22 20 3c 26 b6 00 a7 00 bc 25 02 23",
        "mb-oemcp-glyphs ret=7 err=0 used=- bytes=3a 26 22 20 3c 26 b6 00 a7 00 bc 25 02 23",
        "mb-850-glyphs ret=7 err=0 used=- bytes=3a 26 22 20 3c 26 b6 00 a7 00 bc 25 02 23",
        "mb-1252-glyphs ret=7 err=0 used=- bytes=01 00 07 00 0f 00 14 00 15 00 1f 00 7f 00",
        "mb-437-glyphs-precomposed ret=7 err=0 used=- bytes=3a 26 22 20 3c 26 b6 00 a7 00 bc 25 02 23",
        "mb-437-glyphs-errinvalid ret=7 err=0 used=- bytes=3a 26 22 20 3c 26 b6 00 a7 00 bc 25 02 23",
        "mb-utf8-glyphs ret=7 err=0 used=- bytes=01 00 07 00 0f 00 14 00 15 00 1f 00 7f 00",
        "mb-utf8-precomposed ret=7 err=0 used=- bytes=01 00 07 00 0f 00 14 00 15 00 1f 00 7f 00",
        "mb-utf8-composite ret=7 err=0 used=- bytes=01 00 07 00 0f 00 14 00 15 00 1f 00 7f 00",
        "mb-utf8-both ret=7 err=0 used=- bytes=01 00 07 00 0f 00 14 00 15 00 1f 00 7f 00",
        "mb-utf8-badflag ret=0 err=1004 used=- bytes=",
        "mb-utf8-errinvalid ret=7 err=0 used=- bytes=01 00 07 00 0f 00 14 00 15 00 1f 00 7f 00",
        "mb-1252-precomposed ret=7 err=0 used=- bytes=01 00 07 00 0f 00 14 00 15 00 1f 00 7f 00",
        "mb-1252-composite ret=7 err=0 used=- bytes=01 00 07 00 0f 00 14 00 15 00 1f 00 7f 00",
        "mb-1252-both ret=0 err=1004 used=- bytes=",
        "mb-1252-badflag ret=0 err=1004 used=- bytes=",
        "mb-1252-errinvalid ret=7 err=0 used=- bytes=01 00 07 00 0f 00 14 00 15 00 1f 00 7f 00",
    ];

    const TEXT: u32 = 0x1000;
    const DEFAULT: u32 = 0x1800;
    const USED: u32 = 0x1900;
    const OUT: u32 = 0x2000;

    struct Guest {
        ctx: ApiContext,
        m: Sparse,
        x64: bool,
        lines: Vec<String>,
    }

    impl Guest {
        fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
            let import = ImportName::ByName(name.into());
            let args = if self.x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
            SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
        }

        /// SetLastError(0), a call, GetLastError: as the guest does.
        fn call_clean(&mut self, dll: &str, name: &str, args: &[u32]) -> (u32, u32) {
            self.call("KERNEL32.dll", "SetLastError", &[0]);
            let value = self.call(dll, name, args);
            (value, self.call("KERNEL32.dll", "GetLastError", &[]))
        }

        fn report(&mut self, name: &str, ret: i32, err: u32, used: Option<u32>, bytes: &[u8]) {
            let used = used.map_or("-".to_string(), |used| used.to_string());
            let bytes: Vec<String> = bytes.iter().map(|b| format!("{b:02x}")).collect();
            self.lines.push(format!("{name} ret={ret} err={err} used={used} bytes={}", bytes.join(" ")));
        }

        /// `count` bytes of the output, zeroed first by `clear`.
        fn out(&mut self, count: usize) -> Vec<u8> {
            self.m.read_bytes(OUT, count).unwrap()
        }

        fn clear(&mut self) {
            self.m.write_bytes(OUT, &[0; 64]).unwrap();
        }

        fn convert(&mut self, name: &str, cp: u32, flags: u32, text: &[u16], units: i32, size: u32, default: Option<u8>, ask_used: bool) {
            let wide: Vec<u8> = text.iter().flat_map(|u| u.to_le_bytes()).collect();
            self.m.write_bytes(TEXT, &wide).unwrap();
            self.clear();
            self.m.write_u32(USED, 7).unwrap();
            if let Some(default) = default {
                self.m.write_bytes(DEFAULT, &[default, 0]).unwrap();
            }
            let args = [cp, flags, TEXT, units as u32, if size != 0 { OUT } else { 0 }, size, if default.is_some() { DEFAULT } else { 0 }, if ask_used { USED } else { 0 }];
            let (ret, err) = self.call_clean("KERNEL32.dll", "WideCharToMultiByte", &args);
            let ret = ret as i32;
            let used = ask_used.then(|| self.m.read_u32(USED).unwrap());
            let count = if ret != 0 { if size != 0 { ret as usize } else { 0 } } else if size <= 8 { size as usize } else { 0 };
            let bytes = self.out(count);
            self.report(name, ret, err, used, &bytes);
        }

        fn multi_byte(&mut self, name: &str, cp: u32, flags: u32, bytes: &[u8]) {
            self.m.write_bytes(TEXT, &[bytes, &[0]].concat()).unwrap();
            self.clear();
            let (got, err) = self.call_clean("KERNEL32.dll", "MultiByteToWideChar", &[cp, flags, TEXT, bytes.len() as u32, OUT, 16]);
            let got = got as i32;
            let units = self.out(2 * got as usize);
            self.report(name, got, err, None, &units);
        }

        /// CharToOemA, OemToCharA, CharToOemW or OemToCharW of `source`
        /// (its bytes, a NUL after them): `count` bytes of what it gave.
        fn oem(&mut self, name: &str, function: &str, source: &[u8], ret: i32, count: usize) {
            self.m.write_bytes(TEXT, &[source, &[0, 0]].concat()).unwrap();
            self.clear();
            self.call("USER32.dll", function, &[TEXT, OUT]);
            let bytes = self.out(count);
            self.report(name, ret, 0, None, &bytes);
        }
    }

    #[test]
    fn wctomb_guest_lines_conversions() {
        for x64 in [false, true] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = x64;
            let mut guest = Guest { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64, lines: Vec::new() };
            for step in STEPS {
                match *step {
                    Convert(name, cp, flags, text, units, size, default, ask_used) => guest.convert(name, cp, flags, text, units, size, default, ask_used),
                    Composite(name, cp, text, units) => {
                        for fit in [false, true] {
                            for (mode, way) in [("", 0), ("-sepchars", WC_SEPCHARS), ("-discardns", WC_DISCARDNS), ("-defaultchar", WC_DEFAULTCHAR)] {
                                let name = format!("cc-{name}{}{mode}", if fit { "" } else { "-nobestfit" });
                                let flags = WC_COMPOSITECHECK | way | if fit { 0 } else { WC_NO_BEST_FIT_CHARS };
                                guest.convert(&name, cp, flags, text, units, 64, Some(b'#'), true);
                            }
                        }
                    }
                }
            }
            // é ╔ ═ ╗; ¥ ╡ │ █ in 437, Ø Á │ █ in 850; Żół; При.
            for (name, cp, bytes) in [
                ("mb-oemcp", 1, &b"\x82\xC9\xCD\xBB"[..]),
                ("mb-437", 437, b"\x9D\xB5\xB3\xDB"),
                ("mb-850", 850, b"\x9D\xB5\xB3\xDB"),
                ("mb-852", 852, b"\xBD\xA2\x88"),
                ("mb-866", 866, b"\x8F\xE0\xA8"),
            ] {
                guest.multi_byte(name, cp, 0, bytes);
            }
            let oemcp = guest.call("KERNEL32.dll", "GetOEMCP", &[]) as i32;
            guest.report("getoemcp", oemcp, 0, None, &[]);
            guest.oem("chartooem", "CharToOemA", b"caf\xE9", 4, 4);
            guest.oem("oemtochar", "OemToCharA", b"caf\x82", 4, 4);
            // € š ¿ and Ż € 中 ?: best fits, '_' where none.
            guest.oem("chartooem-fit", "CharToOemA", b"\x80\x9A\xBF", 3, 3);
            let wide: Vec<u8> = OEM_W.iter().flat_map(|u| u.to_le_bytes()).collect();
            guest.oem("chartooemw", "CharToOemW", &wide[..wide.len() - 2], 4, 4);
            // #826: the bytes with glyphs (☺ • ☼ ¶ § ▼ ⌂) and Ç.
            const GLYPHS: &[u8] = b"\x01\x07\x0F\x14\x15\x1F\x7F\x80";
            guest.oem("oemtochar-glyphs", "OemToCharA", GLYPHS, 8, 8);
            guest.oem("oemtocharw-glyphs", "OemToCharW", GLYPHS, 8, 16);
            guest.oem("chartooem-controls", "CharToOemA", GLYPHS, 8, 8);
            for (name, cp, flags) in [
                ("mb-437-glyphs", 437, 4),
                ("mb-oemcp-glyphs", 1, 4),
                ("mb-850-glyphs", 850, 4),
                ("mb-1252-glyphs", 1252, 4),
                ("mb-437-glyphs-precomposed", 437, 5),
                ("mb-437-glyphs-errinvalid", 437, 12),
                ("mb-utf8-glyphs", CP_UTF8, 4),
                // MultiByteToWideChar's other flags, in UTF-8 and in 1252:
                // MB_PRECOMPOSED, MB_COMPOSITE, both, one there is not.
                ("mb-utf8-precomposed", CP_UTF8, 1),
                ("mb-utf8-composite", CP_UTF8, 2),
                ("mb-utf8-both", CP_UTF8, 3),
                ("mb-utf8-badflag", CP_UTF8, 0x10),
                ("mb-utf8-errinvalid", CP_UTF8, 8),
                ("mb-1252-precomposed", 1252, 1),
                ("mb-1252-composite", 1252, 2),
                ("mb-1252-both", 1252, 3),
                ("mb-1252-badflag", 1252, 0x10),
                ("mb-1252-errinvalid", 1252, 8),
            ] {
                guest.multi_byte(name, cp, flags, &GLYPHS[..7]);
            }
            for (got, expected) in guest.lines.iter().zip(EXPECTED) {
                assert_eq!(got, expected, "x64 {x64}");
            }
            assert_eq!(guest.lines.len(), EXPECTED.len(), "x64 {x64}");
        }
    }

    /// #838, #935: what compose.py measured on Windows Server 2025
    /// (10.0.26100.34034, windows-oracle runs 50469959640, 50470889578,
    /// 50471739821 and 50482772179; the file's first lines say which is
    /// kept).
    const COMPOSE_WINDOWS: &str = include_str!("unicode/testdata/compose-windows.txt");
    /// The code pages OTW has, in the order of the file's B lines.
    const MEASURED_PAGES: [u32; 7] = [1250, 1251, 1252, 437, 850, 852, 866];

    fn hex_units(text: &str) -> Vec<u16> {
        text.split_whitespace().map(|unit| u16::from_str_radix(unit, 16).unwrap()).collect()
    }

    fn hex_bytes(text: &str) -> Vec<u8> {
        if text == "-" {
            return Vec::new();
        }
        (0..text.len()).step_by(2).map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap()).collect()
    }

    /// #838: the tables are what Windows answered: its nonspacing marks
    /// (the N lines: every BMP unit), the pairs it composes (the C
    /// lines: every BMP base with every mark) and what it takes apart
    /// (the D lines).
    #[test]
    fn the_composition_tables_are_what_windows_measured() {
        let (mut marks, mut pairs, mut apart) = (0, 0, 0);
        for line in COMPOSE_WINDOWS.lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            match fields.first().copied() {
                Some("N") => {
                    marks += 1;
                    assert!(nonspacing(hex_units(fields[1])[0]), "{line}");
                }
                Some("C") => {
                    pairs += 1;
                    let (base, mark) = (hex_units(fields[1])[0], hex_units(fields[2])[0]);
                    let character = composed(base, mark).unwrap_or_else(|| panic!("{line}"));
                    if fields[3] != "----" {
                        assert_eq!(character, hex_units(fields[3])[0], "{line}");
                    }
                }
                Some("D") => {
                    apart += 1;
                    let units = hex_units(&fields[3..fields.len() - 1].join(" "));
                    assert_eq!(decomposed(hex_units(fields[1])[0]), Some(&units[..]), "{line}");
                }
                _ => {}
            }
        }
        assert_eq!((marks, pairs, apart), (767, 598, 236));
        assert_eq!(compose::NONSPACING.iter().map(|&(first, last)| usize::from(last - first) + 1).sum::<usize>(), marks);
        assert_eq!((compose::COMPOSE.len(), compose::DECOMPOSE.len()), (pairs, apart));
        assert!(compose::NONSPACING.windows(2).all(|pair| pair[0].1 < pair[1].0));
        assert!(compose::COMPOSE.windows(2).all(|pair| (pair[0].0, pair[0].1) < (pair[1].0, pair[1].1)));
        assert!(compose::DECOMPOSE.windows(2).all(|pair| pair[0].0 < pair[1].0));
        // Windows' own, not Unicode's: the marks of other scripts and the
        // variation selectors are nonspacing, later Unicode marks are not.
        for mark in [0x0300, 0x036F, 0x0483, 0x05BC, 0x0653, 0x093C, 0x0E31, 0x20D0, 0x20F0, 0x3099, 0x309A, 0xFE00, 0xFE20] {
            assert!(nonspacing(mark), "U+{mark:04X}");
        }
        for other in [0x41, 0xB4, 0x02C7, 0x0370, 0x1AB0, 0x1DE7, 0x20F1, 0x309B, 0xFF9E, 0xFE27, 0xD800, 0xFFFF] {
            assert!(!nonspacing(other), "U+{other:04X}");
        }
        // o and U+0338 are ø, the tonos is U+030D (not U+0301), か and
        // U+3099 are が; Unicode's ǹ, ȧ and ά (with U+0301) are not there.
        assert_eq!(composed(0x6F, 0x0338), Some(0xF8));
        assert_eq!(composed(0x03B1, 0x030D), Some(0x03AC));
        assert_eq!(composed(0x304B, 0x3099), Some(0x304C));
        assert_eq!((composed(0x6E, 0x0300), composed(0x61, 0x0307), composed(0x03B1, 0x0301)), (None, None, None));
        assert_eq!((compose(0x6E, 0x0300), compose(0x6F, 0x0338)), (Some(0x01F9), None), "Unicode's own pairs stay for shaping");
        // が comes apart with the halfwidth mark, Ơ with the horn.
        assert_eq!(decomposed(0x304C), Some(&[0x304B, 0xFF9E][..]));
        assert_eq!(decomposed(0x01A0), Some(&[0x4F, 0x031B][..]));
        assert_eq!((decomposed(0x41), decomposed(0xB4), decomposed(0x2554)), (None, None, None));
    }

    /// #838: WideCharToMultiByte with WC_COMPOSITECHECK answers as
    /// Windows did: every pair Windows composes in every code page OTW
    /// has, with best fits and without (the B lines: 598 pairs, 7 code
    /// pages), and the texts of the F lines with each combination of
    /// WC_SEPCHARS, WC_DISCARDNS and WC_DEFAULTCHAR (marks of other
    /// scripts, a mark after a surrogate pair, after a control character
    /// and a space, two marks that would compose in turn, a mark that
    /// composes after one that does not).
    #[test]
    fn wide_char_to_multi_byte_composes_every_pair_as_windows_does() {
        let mut texts: std::collections::HashMap<&str, Vec<u16>> = std::collections::HashMap::new();
        let (mut pairs, mut calls) = (0, 0);
        for line in COMPOSE_WINDOWS.lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            match fields.first().copied() {
                Some("T") => {
                    texts.insert(fields[1], hex_units(&fields[3..].join(" ")));
                }
                Some("B") => {
                    pairs += 1;
                    let pair = [hex_units(fields[1])[0], hex_units(fields[2])[0]];
                    for (code_page, got) in MEASURED_PAGES.into_iter().zip(&fields[3..]) {
                        let (fit, exact) = got.split_once('/').unwrap();
                        for (flags, expected) in [(WC_COMPOSITECHECK, fit), (WC_COMPOSITECHECK | WC_NO_BEST_FIT_CHARS, exact)] {
                            let bytes = hex_bytes(expected.trim_end_matches('!'));
                            assert_eq!(wide_to_multibyte(code_page, flags, &pair, Some(b'#')), Ok((bytes, expected.ends_with('!'))), "{line}: code page {code_page}, flags {flags:#x}");
                        }
                    }
                }
                Some("F") if fields[1].starts_with("wc-") => {
                    let code_page: u32 = fields[2].parse().unwrap();
                    if !MEASURED_PAGES.contains(&code_page) && crate::win32::unicode::dbcs(code_page).is_none() {
                        continue;
                    }
                    let name = fields[1].trim_start_matches("wc-");
                    let name = name.strip_suffix("-nobestfit").or(name.strip_suffix("-plain")).unwrap_or(name);
                    let text = texts.get(name).unwrap_or_else(|| panic!("{line}: no text"));
                    let flags = u32::from_str_radix(fields[3], 16).unwrap();
                    let expected = match fields[5].strip_prefix('!') {
                        Some(error) => Err(error.parse().unwrap()),
                        None => Ok((hex_bytes(fields[5]), fields[6] == "used=1")),
                    };
                    assert_eq!(wide_to_multibyte(code_page, flags, text, Some(b'#')), expected, "{line}");
                    calls += 1;
                }
                _ => {}
            }
        }
        assert_eq!(pairs, 598);
        assert!(calls > 600, "{calls}");
        // What the flags do together (the F lines of q and an acute, '#'
        // the default character): WC_DISCARDNS wins, then WC_DEFAULTCHAR.
        let q_acute = [0x71, 0x301, 0x78];
        let got = |flags: u32| wide_to_multibyte(1252, WC_COMPOSITECHECK | WC_NO_BEST_FIT_CHARS | flags, &q_acute, Some(b'#')).unwrap().0;
        assert_eq!(got(WC_DISCARDNS | WC_DEFAULTCHAR), b"qx");
        assert_eq!(got(WC_SEPCHARS | WC_DEFAULTCHAR), b"#x");
        assert_eq!(got(WC_SEPCHARS | WC_DISCARDNS | WC_DEFAULTCHAR), b"qx");
        assert_eq!(got(WC_SEPCHARS), b"q#x");
    }

    /// #838: MultiByteToWideChar with MB_COMPOSITE answers as Windows did
    /// (the F lines' "mb-" calls in the code pages OTW has and UTF-8): a
    /// character taken apart as its letter and marks, with the other
    /// flags too, UTF-8 not at all; the size asked for; through a
    /// terminator; and each buffer too small: ERROR_INSUFFICIENT_BUFFER
    /// with what fits written, but for a buffer that ends among the
    /// units of the text's last character, which is no error.
    #[test]
    fn multi_byte_to_wide_char_decomposes_as_windows_does() {
        let ctx = ApiContext::default();
        let mut guest = Guest { ctx, m: Sparse::new(4), x64: false, lines: Vec::new() };
        let mut texts: std::collections::HashMap<&str, Vec<u8>> = std::collections::HashMap::new();
        let mut sizes: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        let (mut calls, mut small) = (0, 0);
        for line in COMPOSE_WINDOWS.lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            match fields.first().copied() {
                Some("M") => {
                    texts.insert(fields[1], hex_bytes(fields[4]));
                }
                Some("F") if fields[1].starts_with("mb-") => {
                    let code_page: u32 = fields[2].parse().unwrap();
                    if !MEASURED_PAGES.contains(&code_page) && code_page != CP_UTF8 && crate::win32::unicode::dbcs(code_page).is_none() {
                        continue;
                    }
                    let name = fields[1].trim_start_matches("mb-");
                    let (name, kind) = match name.rsplit_once('-') {
                        Some((text, kind)) if kind == "size" || kind == "small" || kind == "nul" || kind.starts_with("room") || kind.starts_with("plainroom") => (text, kind),
                        _ => (name, ""),
                    };
                    let bytes = texts.get(name).unwrap_or_else(|| panic!("{line}: no text")).clone();
                    let flags = u32::from_str_radix(fields[3], 16).unwrap();
                    guest.m.write_bytes(TEXT, &[&bytes[..], &[0]].concat()).unwrap();
                    guest.clear();
                    let rest = &fields[5..];
                    let buffer = |guest: &mut Guest, units: usize| -> Vec<u16> { guest.out(2 * units).chunks_exact(2).map(|u| u16::from_le_bytes([u[0], u[1]])).collect() };
                    match kind {
                        "" => {
                            let (got, error) = guest.call_clean("KERNEL32.dll", "MultiByteToWideChar", &[code_page, flags, TEXT, bytes.len() as u32, OUT, 32]);
                            match rest[0].strip_prefix('!') {
                                Some(expected) => assert_eq!((got, error), (0, expected.parse().unwrap()), "{line}"),
                                None => assert_eq!(buffer(&mut guest, got as usize), hex_units(&rest.join(" ")), "{line}"),
                            }
                        }
                        "size" => {
                            let (got, _) = guest.call_clean("KERNEL32.dll", "MultiByteToWideChar", &[code_page, flags, TEXT, bytes.len() as u32, 0, 0]);
                            assert_eq!(got, rest[0].parse::<u32>().unwrap(), "{line}");
                            sizes.insert(name, got as usize);
                        }
                        "nul" => {
                            let (got, _) = guest.call_clean("KERNEL32.dll", "MultiByteToWideChar", &[code_page, flags, TEXT, u32::MAX, OUT, 32]);
                            assert_eq!(got, rest[0].parse::<u32>().unwrap(), "{line}");
                            assert_eq!(buffer(&mut guest, got as usize), hex_units(&rest[2..].join(" ")), "{line}");
                        }
                        _ if kind.starts_with("plainroom") => {
                            // #935: "ret 0 error 122 : the buffer" (CCCC
                            // before the call), with room for N units,
                            // fewer than the text has, and no
                            // MB_COMPOSITE: what fits is written.
                            let room: usize = kind["plainroom".len()..].parse().unwrap();
                            let expected = hex_units(&rest[5..].join(" "));
                            guest.m.write_bytes(OUT, &vec![0xCC; 2 * expected.len()]).unwrap();
                            let (got, error) = guest.call_clean("KERNEL32.dll", "MultiByteToWideChar", &[code_page, flags, TEXT, bytes.len() as u32, OUT, room as u32]);
                            assert_eq!((got, error), (rest[1].parse().unwrap(), rest[3].parse().unwrap()), "{line}");
                            assert_eq!(buffer(&mut guest, expected.len()), expected, "{line}");
                            small += 1;
                        }
                        _ => {
                            // "ret R error E : the buffer", with room for
                            // one unit less than needed or for N units.
                            let size = sizes[name];
                            let room = kind.strip_prefix("room").map_or(size - 1, |n| n.parse().unwrap());
                            let (got, error) = guest.call_clean("KERNEL32.dll", "MultiByteToWideChar", &[code_page, flags, TEXT, bytes.len() as u32, OUT, room as u32]);
                            assert_eq!((got, error), (rest[1].parse().unwrap(), rest[3].parse().unwrap()), "{line}");
                            assert_eq!(buffer(&mut guest, size), hex_units(&rest[5..].join(" ")), "{line}");
                        }
                    }
                    calls += 1;
                }
                _ => {}
            }
        }
        assert!(calls > 150, "{calls}");
        assert!(small > 40, "{small}");
    }
}
