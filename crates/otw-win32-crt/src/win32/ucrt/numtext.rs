//! Floating-point numbers in the decimal point of LC_NUMERIC (#2924), as
//! Windows answered `locale2924n.cpp`: every function of either C runtime
//! that reads or writes one takes the locale's decimal point in place of
//! '.', which is then no part of a number ("1.5" is 1 in German,
//! "0x1,8p1" is 3). Thousands separators are never read or written.
//!
//! The readers know '.' alone: the text is turned into their form first
//! (`as_c`). Until a locale with another decimal point was made
//! (`locale::comma_chosen`) nothing is looked up or copied.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use alloc::borrow::Cow;

/// The decimal point of the locale setlocale chose.
pub(crate) fn point(ctx: &ApiContext, memory: &dyn GuestMemory) -> u8 {
    if !locale::comma_chosen() {
        return b'.';
    }
    crt_numeric(ctx, memory).decimal
}

/// The decimal point of a `_locale_t`; NULL is the current locale.
pub(super) fn point_of(ctx: &ApiContext, memory: &dyn GuestMemory, locale: u64) -> u8 {
    if !locale::comma_chosen() {
        return b'.';
    }
    localedata::numeric_at(ctx, locale).map_or_else(|| crt_numeric(ctx, memory).decimal, |numeric| numeric.decimal)
}

/// What stands for a '.' that is not the decimal point: in no number.
const NO_POINT: u8 = 1;

/// Narrow text with `point` as the decimal point, as a reader of '.'
/// takes it; every character stays where it was.
pub(crate) fn read_as_c(text: &mut [u8], point: u8) {
    if point == b'.' {
        return;
    }
    for c in text {
        if *c == point {
            *c = b'.';
        } else if *c == b'.' {
            *c = NO_POINT;
        }
    }
}

/// `read_as_c` of units, copied only when there is something to turn.
pub(super) fn as_c(text: &[u16], point: u8) -> Cow<'_, [u16]> {
    if point == b'.' {
        return Cow::Borrowed(text);
    }
    let turned = |&unit: &u16| match unit {
        _ if unit == u16::from(point) => u16::from(b'.'),
        0x2E => u16::from(NO_POINT),
        _ => unit,
    };
    Cow::Owned(text.iter().map(turned).collect())
}

/// Written text (its one '.', if any) with `point` as the decimal point.
pub(super) fn pointed(text: &mut [u8], point: u8) {
    if point != b'.' {
        if let Some(dot) = text.iter_mut().find(|c| **c == b'.') {
            *dot = point;
        }
    }
}

/// Which function of the `strtod` family reads.
pub(super) struct Read {
    pub(super) wide: bool,
    /// The result is a `float`.
    pub(super) float: bool,
    /// `atof`'s kind: no end pointer, no ERANGE.
    pub(super) atof: bool,
}

/// `strtod(text, end)` and its kin: the value goes to XMM0.
pub(super) fn read(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Read, text: u64, end: u64, point: u8) {
    let units = strings::units_at(memory, text, kind.wide);
    let (value, used, range) = parse::parse_float_ranged(&as_c(&units, point));
    if range && !kind.atof {
        set_errno(ctx, memory, ERANGE);
    }
    if !kind.atof && end != 0 {
        let _ = memory.write_ptr_at(end, text + used as u64 * if kind.wide { 2 } else { 1 });
    }
    if kind.float {
        memory.set_xmm0((value as f32).to_bits() as u64);
    } else {
        memory.set_xmm0(value.to_bits());
    }
}

/// A hexadecimal number after its `0x` as an 80-bit `long double`.
fn hex_long_double(rest: &[u8], sign: u8) -> ([u8; 10], u32) {
    let at = |k: usize| rest.get(k).copied().unwrap_or(0);
    let (mut quotient, mut sticky, mut exp_lsb, mut digits, mut point, mut j) = (0u128, false, 0i64, 0usize, false, 0usize);
    loop {
        if at(j) == b'.' && !point {
            point = true;
            j += 1;
            continue;
        }
        if !at(j).is_ascii_hexdigit() {
            break;
        }
        let digit = (at(j) as char).to_digit(16).unwrap_or(0);
        if quotient >> 80 == 0 {
            quotient = quotient << 4 | u128::from(digit);
            exp_lsb -= 4 * i64::from(point);
        } else {
            sticky |= digit != 0;
            exp_lsb += 4 * i64::from(!point);
        }
        digits += 1;
        j += 1;
    }
    let mut zero = [0u8; 10];
    zero[9] = sign;
    if digits == 0 {
        return (zero, 0);
    }
    if matches!(at(j), b'p' | b'P') {
        let mut k = j + 1;
        let minus = at(k) == b'-';
        if matches!(at(k), b'+' | b'-') {
            k += 1;
        }
        if at(k).is_ascii_digit() {
            let mut exponent = 0i64;
            while at(k).is_ascii_digit() {
                exponent = (exponent * 10 + i64::from(at(k) - b'0')).min(100_000);
                k += 1;
            }
            exp_lsb += if minus { -exponent } else { exponent };
        }
    }
    if quotient == 0 {
        return (zero, 0);
    }
    let length = 128 - quotient.leading_zeros() as i64;
    if length < 66 {
        quotient <<= 66 - length;
        exp_lsb -= 66 - length;
    }
    bounded::pack_long_double(quotient, -exp_lsb, sticky, sign, 3, 4)
}

/// What `_atoldbl` and `_atoldbl_l` write to `_LDOUBLE` (`text` already
/// in `.`): the ten bytes and 0, 3 (`_OVERFLOW`) or 4 (`_UNDERFLOW`).
fn long_double(text: &[u8]) -> ([u8; 10], u32) {
    let at = |i: usize| text.get(i).copied().unwrap_or(0);
    let mut i = 0;
    while matches!(at(i), b' ' | 9..=13) {
        i += 1;
    }
    let sign = if at(i) == b'-' { 0x80 } else { 0 };
    if matches!(at(i), b'+' | b'-') {
        i += 1;
    }
    let begins = |word: &[u8]| text.get(i..i + word.len()).is_some_and(|s| s.eq_ignore_ascii_case(word));
    // (As `locale2924n.cpp` measured the UCRT's 10-byte `_LDOUBLE`:
    // "inf" has fraction 0, and "nan"'s all-ones mantissa carries into
    // the exponent word.)
    if begins(b"inf") {
        return ([0, 0, 0, 0, 0, 0, 0, 0, 0xFF, sign | 0x7F], 0);
    }
    if begins(b"nan") {
        return ([0, 0, 0, 0, 0, 0, 0, 0x80, 0, sign ^ 0x80], 0);
    }
    if at(i) == b'0' && matches!(at(i + 1), b'x' | b'X') {
        return hex_long_double(&text[i + 2..], sign);
    }
    let (bytes, _, result) = bounded::decimal_long_double(text, false, 0, 3, 4);
    (bytes, result)
}

/// `_atoflt`, `_atodbl`, `_atoldbl` and their `_l` forms (#2956).
pub(super) fn ato(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> u64 {
    let (out, text_at, locale) = (a.first().copied().unwrap_or(0), a.get(1).copied().unwrap_or(0), a.get(2).copied().unwrap_or(0));
    let point = if name.ends_with("_l") { point_of(ctx, memory, locale) } else { point(ctx, memory) };
    if name.starts_with("_atoldbl") {
        let mut text = cstr(memory, text_at);
        read_as_c(&mut text, point);
        let (bytes, result) = long_double(&text);
        let _ = memory.write_bytes_at(out, &bytes);
        return u64::from(result);
    }
    let text: Vec<u16> = cstr(memory, text_at).into_iter().map(u16::from).collect();
    let (value, _, range) = parse::parse_float_ranged(&as_c(&text, point));
    if name.starts_with("_atoflt") {
        let single = value as f32;
        let _ = memory.write_bytes_at(out, &single.to_bits().to_le_bytes());
        let range = range || (single.is_infinite() && !value.is_infinite()) || (single == 0.0 && value != 0.0);
        return match (range, single.is_infinite()) {
            (true, true) => 3,
            (true, false) => 4,
            _ => 0,
        };
    }
    let _ = memory.write_bytes_at(out, &value.to_bits().to_le_bytes());
    match (range, value.is_infinite()) {
        (true, true) => 3,
        (true, false) => 4,
        _ => 0,
    }
}
