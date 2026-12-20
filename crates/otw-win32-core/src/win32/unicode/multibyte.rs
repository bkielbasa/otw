//! WideCharToMultiByte: its flags, composed and decomposed characters and the default character.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// WideCharToMultiByte's flags.
pub const WC_DISCARDNS: u32 = 0x10;
pub const WC_SEPCHARS: u32 = 0x20;
pub const WC_DEFAULTCHAR: u32 = 0x40;
pub const WC_ERR_INVALID_CHARS: u32 = 0x80;
pub const WC_COMPOSITECHECK: u32 = 0x200;
pub const WC_NO_BEST_FIT_CHARS: u32 = 0x400;
/// ERROR_NO_UNICODE_TRANSLATION (ERROR_INVALID_FLAGS is CompareString's, #700).
pub(super) const ERROR_NO_UNICODE_TRANSLATION: u32 = 1113;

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
pub(super) fn composed(base: u16, mark: u16) -> Option<u16> {
    compose::COMPOSE.binary_search_by_key(&(base, mark), |&(b, m, _)| (b, m)).ok().map(|index| compose::COMPOSE[index].2)
}

/// Whether WC_COMPOSITECHECK takes `unit` for a nonspacing mark
/// (`compose::NONSPACING`: every BMP unit as measured on Windows, #838:
/// the combining marks of many scripts, the kana's voicing marks, the
/// variation selectors; not the Unicode marks Windows' table is older
/// than).
pub(super) fn nonspacing(unit: u16) -> bool {
    compose::NONSPACING
        .binary_search_by(|&(first, last)| if unit < first { core::cmp::Ordering::Greater } else if unit > last { core::cmp::Ordering::Less } else { core::cmp::Ordering::Equal })
        .is_ok()
}

/// What MultiByteToWideChar's MB_COMPOSITE takes the character `unit`
/// apart into, if anything: its letter and marks (é as e and U+0301, ø
/// as o and U+0338, Ậ's â as a, U+0302 and U+0323 stay two characters'
/// worth), as measured on Windows for every character of 38 code pages
/// (`compose::DECOMPOSE`, #838).
pub(super) fn decomposed(unit: u16) -> Option<&'static [u16]> {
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
