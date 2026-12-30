//! `_ecvt`, `_fcvt`, `_atodbl` and the floating-point control word
//! (#2256, #2257), MSVCRT's and the UCRT's alike, as Windows answered
//! `conf2256.c` (testdata/conf2256-windows-x64.txt and -x86, `cvt` and
//! `fp`):
//!
//! - `_ecvt(value, digits, &decimal, &sign)`: that many significant
//!   digits of the value, rounded half up (2.5 to one digit is "3"), with
//!   no point or sign; `decimal` is where the point belongs and `sign` 1
//!   for a negative value (-0.0 too). A carry out of the top digit moves
//!   the point ("100", 3 for 99.999 to three digits). No digits: an empty
//!   string, the point where rounding to none left it (1 for 0.5); a
//!   negative count: an empty string and the value's own point. Zero is
//!   that many '0's, point 0.
//! - `_fcvt(value, digits, ...)`: `digits` after the decimal point (a
//!   negative count drops digits before it): the point's place plus
//!   `digits` in all, an empty string when that is below zero; a carry
//!   adds a digit ("10", 3 for 99.999 with -1; "1", 0 for 0.05 with 1).
//!   (The UCRT's digits are exact; MSVCRT gives 17 and then zeros.)
//! - `_atodbl(&value, text)`: the number at the start of the text (0 for
//!   none); 3 (_OVERFLOW) for one too large, with infinity written, 4
//!   (_UNDERFLOW) for one too small, with 0, else 0.
//!
//! (The control word's functions, `_controlfp` and the others, are
//! `fpenv`'s, #2385.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::parse::parse_float_ranged;
use super::*;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_atodbl" => 2,
        "_ecvt" | "_fcvt" => 4,
        _ => return None,
    })
}

/// The significant digits of `value` (not zero, finite) and where its
/// decimal point belongs.
fn expansion(value: f64) -> (Vec<u8>, i32) {
    let text = format!("{:.60e}", value.abs());
    let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let digits: Vec<u8> = mantissa.bytes().filter(u8::is_ascii_digit).collect();
    (digits, exponent.parse::<i32>().unwrap_or(0) + 1)
}

/// The first `count` of `digits` rounded half up, and whether the
/// rounding carried out of the first digit (the result is then a '1' and
/// zeros, one digit more for `grow`).
fn rounded(digits: &[u8], count: usize, grow: bool) -> (String, bool) {
    let mut out: Vec<u8> = digits.iter().copied().chain(core::iter::repeat(b'0')).take(count).collect();
    let up = digits.get(count).is_some_and(|&d| d >= b'5');
    if !up {
        return (String::from_utf8_lossy(&out).into_owned(), false);
    }
    for digit in out.iter_mut().rev() {
        if *digit == b'9' {
            *digit = b'0';
        } else {
            *digit += 1;
            return (String::from_utf8_lossy(&out).into_owned(), false);
        }
    }
    // Every digit was a 9 (or there was none).
    let length = if grow { count + 1 } else { count };
    let mut carried = vec![b'0'; length];
    if let Some(first) = carried.first_mut() {
        *first = b'1';
    }
    (String::from_utf8_lossy(&carried).into_owned(), true)
}

/// `_ecvt`: the digits and the decimal point's place.
pub(super) fn ecvt(value: f64, count: i32) -> (String, i32) {
    if value == 0.0 || !value.is_finite() {
        return ("0".repeat(count.max(0) as usize), 0);
    }
    let (digits, point) = expansion(value);
    if count < 0 {
        return (String::new(), point);
    }
    let (text, carried) = rounded(&digits, count as usize, false);
    (text, point + i32::from(carried))
}

/// `_fcvt`: the digits and the decimal point's place.
pub(super) fn fcvt(value: f64, count: i32) -> (String, i32) {
    if value == 0.0 || !value.is_finite() {
        return ("0".repeat(count.max(0) as usize), 0);
    }
    let (digits, point) = expansion(value);
    let total = point.saturating_add(count);
    if total < 0 {
        return (String::new(), point);
    }
    let (text, carried) = rounded(&digits, total as usize, true);
    (text, point + i32::from(carried))
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let value: u64 = match name {
        "_ecvt" | "_fcvt" => {
            let value = f64_arg(memory, 0);
            let digits = arg(1) as u32 as i32;
            let (text, point) = if name == "_ecvt" { ecvt(value, digits) } else { fcvt(value, digits) };
            if arg(2) != 0 {
                let _ = memory.write_u32_at(arg(2), point as u32);
            }
            if arg(3) != 0 {
                let _ = memory.write_u32_at(arg(3), u32::from(value.is_sign_negative()));
            }
            let block = static_block(ctx, memory, "ecvt", 400);
            put_c(memory, block, &text.as_bytes()[..text.len().min(398)]);
            u64::from(block)
        }
        "_atodbl" => {
            let text: Vec<u16> = cstr(memory, arg(1)).into_iter().map(u16::from).collect();
            let point = numtext::point(ctx, memory);
            let (value, _, out_of_range) = parse_float_ranged(&numtext::as_c(&text, point));
            let _ = memory.write_bytes_at(arg(0), &value.to_bits().to_le_bytes());
            match (out_of_range, value.is_infinite()) {
                (true, true) => 3,
                (true, false) => 4,
                _ => 0,
            }
        }
        _ => return None,
    };
    Some(ApiOutcome::wide(value, count))
}
