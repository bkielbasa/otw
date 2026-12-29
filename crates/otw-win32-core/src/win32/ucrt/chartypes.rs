//! More of the character classes (#2256, #2257), as Windows answered
//! `crt2256.c` for every character (testdata/crt2256-windows.txt, the
//! `class` lines):
//!
//! - `_isalpha_l(c, locale)` and its kin answer the bits of the class
//!   that `c` has in the locale's table of character types: in code page
//!   1252 "é" is a letter, "²" a digit. NULL is the current locale.
//!   `_tolower_l` and `_toupper_l` change the letters of its code page.
//! - `isalpha(c)` and its kin and `_isctype(c, mask)` answer the same of
//!   the locale setlocale chose (#2593, `loc2390.c`), so a tab prints in
//!   a named locale (0x40) and not in "C". Only `isblank` of a tab is
//!   0x40 in "C" too, whose table does not say so.
//! - `iswcntrl`, `iswgraph`, `iswprint`, `iswpunct`, `iswxdigit` and the
//!   `_isw*_l` forms answer the bits of the wide table, the same in every
//!   locale but not the same in MSVCRT.DLL and the UCRT
//!   (`crtdata::msvcrt_classes`).
//! - `isleadbyte`, `_isleadbyte_l`: 0x8000 for a lead byte of the
//!   locale's code page.
//! - `__isascii`, `__toascii`, `__iscsym` (a letter, a digit or '_' of
//!   ASCII), `__iscsymf` (no digit): 1 or 0; `__iswcsym`, `__iswcsymf`
//!   the wide ones.
//! - `wctob(c)`: the byte `c` is in the locale, -1 with EILSEQ when it is
//!   none, and -1 alone for WEOF. `wctrans("toupper")` is 1 and
//!   `wctrans("tolower")` 2, another name 0; `towctrans(c, 1)` upper-cases
//!   and any other mapping lower-cases.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const LEAD: u16 = 0x8000;
const WEOF: u16 = 0xFFFF;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "iswcntrl" | "iswgraph" | "iswprint" | "iswpunct" | "iswxdigit" | "isleadbyte" | "__isascii" | "__toascii"
        | "__iscsym" | "__iscsymf" | "__iswcsym" | "__iswcsymf" | "wctob" | "wctrans" => 1,
        "_isalnum_l" | "_isalpha_l" | "_iscntrl_l" | "_isdigit_l" | "_isgraph_l" | "_islower_l" | "_isprint_l" | "_ispunct_l"
        | "_isspace_l" | "_isupper_l" | "_isxdigit_l" | "_isleadbyte_l" => 2,
        "_iswalnum_l" | "_iswalpha_l" | "_iswcntrl_l" | "_iswdigit_l" | "_iswgraph_l" | "_iswlower_l" | "_iswprint_l"
        | "_iswpunct_l" | "_iswspace_l" | "_iswupper_l" | "_iswxdigit_l" | "_iswcsym_l" | "_iswcsymf_l" => 2,
        "towctrans" => 2,
        "_isctype_l" => 3,
        _ => return None,
    })
}

/// The code page the locale at `at` converts in: 0 for "C".
fn page_of(ctx: &ApiContext, memory: &dyn GuestMemory, at: u64) -> u32 {
    crtdata::page(ctype_of(ctx, memory, at))
}

/// The entry of character `c` (0 to 255, else none) in the table of
/// character types of the locale at `at`.
pub(super) fn types(ctx: &ApiContext, memory: &dyn GuestMemory, c: u32, at: u64) -> u16 {
    let Ok(byte) = u8::try_from(c) else { return 0 };
    match page_of(ctx, memory, at) {
        0 => chars::isctype(c, 0xFFFF) as u16,
        page => locinfo::type_of(page, byte),
    }
}

/// `isalpha(c)` and its kin, `isblank` among them, in the locale
/// setlocale chose; None: `name` is none of them.
pub(crate) fn narrow(ctx: &ApiContext, memory: &dyn GuestMemory, name: &str, c: u32) -> Option<u32> {
    let mask = narrow_mask(name)?;
    Some(blank_tab(name, c) | u32::from(types(ctx, memory, c, 0) & mask))
}

/// The same in the "C" locale, whatever setlocale chose.
#[cfg(test)]
pub(crate) fn narrow_in_c(name: &str, c: u32) -> Option<u32> {
    let mask = narrow_mask(name)?;
    Some(blank_tab(name, c) | chars::isctype(c, mask.into()))
}

fn narrow_mask(name: &str) -> Option<u16> {
    let is_one = matches!(
        name,
        "isalnum" | "isalpha" | "isblank" | "iscntrl" | "isdigit" | "isgraph" | "islower" | "isprint" | "ispunct" | "isspace" | "isupper"
            | "isxdigit"
    );
    is_one.then(|| class(name))
}

fn blank_tab(name: &str, c: u32) -> u32 {
    if name == "isblank" && c == 9 { wctype::BLANK.into() } else { 0 }
}

/// `tolower(c)` and `toupper(c)` in the locale setlocale chose (#2603):
/// the characters 0 to 255 as `_tolower_l` changes them, any other as it
/// is. MSVCRT.DLL alone gives -1 the other case of byte 0xFF, where a
/// single-byte code page has a character there (not 1253).
pub(crate) fn changed_case(ctx: &ApiContext, memory: &dyn GuestMemory, c: u32, lower: bool) -> u32 {
    if c == u32::MAX && invalid::is_msvcrt(ctx, memory) && locinfo::has_top_character(page_of(ctx, memory, 0)) {
        return cased(ctx, memory, 0xFF, 0, lower);
    }
    cased(ctx, memory, c, 0, lower)
}

/// `_tolower_l(c, locale)` and `_toupper_l`.
pub(super) fn cased(ctx: &ApiContext, memory: &dyn GuestMemory, c: u32, at: u64, lower: bool) -> u32 {
    let Ok(byte) = u8::try_from(c) else { return c };
    let page = page_of(ctx, memory, at);
    // (The maps have a space for it.)
    if mbcs::lead(page, byte) {
        return c;
    }
    let (small, large) = locinfo::case_of(page, byte);
    u32::from(if lower { small } else { large })
}

/// The class a function's name asks for: `_isalpha_l`, `iswpunct`.
fn class(name: &str) -> u16 {
    let name = name.trim_start_matches('_').strip_prefix("is").unwrap_or("");
    let name = name.strip_suffix("_l").unwrap_or(name);
    let name = name.strip_prefix('w').unwrap_or(name);
    wctype::wctype(name.as_bytes())
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let c = arg(0) as u32;
    let byte = u8::try_from(c).unwrap_or(0xFF);
    let wide = c as u16;
    let classes = |unit: u16| if invalid::is_msvcrt(ctx, memory) { crtdata::msvcrt_classes(unit) } else { wctype::classes(unit) };
    let value: u64 = match name {
        "__isascii" => u64::from(c < 0x80),
        "__toascii" => u64::from(c & 0x7F),
        "__iscsym" => u64::from(byte.is_ascii_alphanumeric() || byte == b'_'),
        "__iscsymf" => u64::from(byte.is_ascii_alphabetic() || byte == b'_'),
        "__iswcsym" | "_iswcsym_l" => match classes(wide) & (wctype::ALPHA | wctype::DIGIT | wctype::UPPER | wctype::LOWER) {
            0 => u64::from(wide == u16::from(b'_')),
            bits => bits.into(),
        },
        "__iswcsymf" | "_iswcsymf_l" => match classes(wide) & (wctype::ALPHA | wctype::UPPER | wctype::LOWER) {
            0 => u64::from(wide == u16::from(b'_')),
            bits => bits.into(),
        },
        "isleadbyte" => u64::from(types(ctx, memory, c, 0) & LEAD),
        "_isleadbyte_l" => u64::from(types(ctx, memory, c, arg(1)) & LEAD),
        "_isctype_l" => u64::from(types(ctx, memory, c, arg(2)) & arg(1) as u16),
        "wctob" => {
            let made = crt_ctype(ctx, memory).narrowed(&[wide], usize::MAX);
            match made.bytes[..] {
                _ if wide == WEOF => u64::from(u32::MAX),
                // (The byte as a signed `char`: 233 is -23; #2489.)
                [byte] if !made.failed => u64::from(byte as i8 as i32 as u32),
                // (More than one byte: no error of MSVCRT's.)
                [_, _, ..] if !made.failed && invalid::is_msvcrt(ctx, memory) => u64::from(u32::MAX),
                _ => {
                    set_errno(ctx, memory, EILSEQ);
                    u64::from(u32::MAX)
                }
            }
        }
        "wctrans" => match &cstr(memory, arg(0))[..] {
            b"toupper" => 1,
            b"tolower" => 2,
            _ => 0,
        },
        // (MSVCP60's knows the letters A to Z alone in the "C" locale,
        // #2489.)
        "towctrans" if wide >= 0x80 && invalid::is_msvcrt(ctx, memory) && crt_ctype(ctx, memory) == locale::Ctype::C => wide.into(),
        "towctrans" => u64::from(if arg(1) as u16 == 1 { upper_unit(wide) } else { lower_unit(wide) }),
        _ if name.trim_start_matches('_').starts_with("isw") => u64::from(classes(wide) & class(name)),
        _ => u64::from(types(ctx, memory, c, arg(1)) & class(name)),
    };
    Some(ApiOutcome::wide(value, count))
}
