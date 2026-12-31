//! What kind of character a multibyte one is (#2256, #2257): `_ismbb*`
//! of one byte and `_ismbc*` of a character of `_setmbcp`'s code page, as
//! Windows answered `crt2256.c` for every character of 932, 936, 949, 950
//! and no multibyte page (testdata/crt2256-windows.txt):
//!
//! - A byte is a letter, a digit or a sign as in ASCII; in 932 also a
//!   kana letter (0xA6-0xDF, `_ismbbkalnum`) or a kana sign (0xA1-0xA5,
//!   `_ismbbkpunct`, which `_ismbbblank` takes for a blank too).
//! - A two-byte character is what its Unicode character is to
//!   `iswctype`; every one the page has that is no control character is
//!   printable. `_ismbcsymbol` is 932's 0x8141-0x81AC.
//! - A character of `_ismbcdigit`, `_ismbclower`, `_ismbcupper` or
//!   `_ismbcspace` below 0x100 is ASCII's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::wctype::{BLANK, CONTROL, PUNCT};
use super::*;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_ismbbalnum" | "_ismbbalpha" | "_ismbbblank" | "_ismbbgraph" | "_ismbbkalnum" | "_ismbbkana" | "_ismbbkprint"
        | "_ismbbkpunct" | "_ismbbprint" | "_ismbbpunct" => 1,
        "_ismbcalnum" | "_ismbcalpha" | "_ismbcblank" | "_ismbcdigit" | "_ismbcgraph" | "_ismbclower" | "_ismbcprint"
        | "_ismbcpunct" | "_ismbcspace" | "_ismbcsymbol" | "_ismbcupper" => 1,
        _ => return None,
    })
}

/// Whether `byte` is of the class (`alnum`, `kana`...) in `page`.
fn byte_is(page: u32, class: &str, byte: u8) -> bool {
    let letter = page == 932 && matches!(byte, 0xA6..=0xDF);
    let sign = page == 932 && matches!(byte, 0xA1..=0xA5);
    match class {
        "alnum" => byte.is_ascii_alphanumeric() || letter,
        "alpha" => byte.is_ascii_alphabetic() || letter,
        "blank" => matches!(byte, b' ' | b'\t') || sign,
        "graph" => byte.is_ascii_graphic() || letter || sign,
        "print" => byte.is_ascii_graphic() || byte == b' ' || letter || sign,
        "punct" => byte.is_ascii_punctuation() || sign,
        "digit" => byte.is_ascii_digit(),
        "lower" => byte.is_ascii_lowercase(),
        "upper" => byte.is_ascii_uppercase(),
        "space" => matches!(byte, b' ' | b'\t'..=b'\r'),
        "kalnum" => letter,
        "kpunct" => sign,
        "kana" | "kprint" => letter || sign,
        _ => false,
    }
}

/// Whether the character `c` is of the class in `page`.
pub(super) fn character_is(page: u32, class: &str, c: u32) -> bool {
    if let Ok(byte) = u8::try_from(c) {
        return byte_is(page, class, byte);
    }
    if class == "symbol" {
        return page == 932 && matches!(c, 0x8141..=0x817E | 0x8180..=0x81AC);
    }
    let [_, _, lead, trail] = c.to_be_bytes();
    if c > 0xFFFF || !mbcs::lead(page, lead) || !mbcs::trail(page, trail) {
        return false;
    }
    let Some(table) = unicode::dbcs(page) else { return false };
    let Some(unit) = table.pair(lead, trail) else { return false };
    let classes = wctype::classes(unit);
    let mask = match class {
        "alnum" => ALPHA | DIGIT,
        "alpha" => ALPHA,
        "blank" => BLANK,
        "digit" => DIGIT,
        "graph" => ALPHA | DIGIT | PUNCT,
        "lower" => LOWER,
        "upper" => UPPER,
        "punct" => PUNCT,
        "space" => SPACE,
        _ => return classes & CONTROL == 0,
    };
    classes & mask != 0
}

pub(super) fn call(ctx: &ApiContext, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let c = a.first().copied().unwrap_or(0) as u32;
    let page = mbcs::current(ctx);
    let is = match name.strip_prefix("_ismbb") {
        Some(class) => byte_is(page, class, c as u8),
        None => character_is(page, &name[6..], c),
    };
    Some(ApiOutcome::wide(u64::from(is), count))
}
