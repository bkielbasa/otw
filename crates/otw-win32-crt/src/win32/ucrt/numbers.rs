//! Integers as text and wide text as numbers (#2480, #2479), as Windows
//! answered `inv2424.c` and `crt2480.c` (testdata/inv2424-windows.txt,
//! crt2480-windows.txt):
//!
//! - `_itoa_s(value, buffer, size, radix)` and its kin (`_ltoa_s`,
//!   `_ultoa_s`, `_i64toa_s`, `_ui64toa_s` and the wide `_itow_s`,
//!   `_ltow_s`, `_ultow_s`, `_i64tow_s`, `_ui64tow_s`): the digits in
//!   radix 2 to 36, a-z above 9; a sign only in radix 10 (another radix
//!   shows a negative value's bits). A NULL buffer or a size of 0 is
//!   EINVAL; then the buffer is emptied, and a size with no room for one
//!   digit, its sign and the NUL is ERANGE, a radix that is none EINVAL.
//!   The digits are written from the last one on, from the buffer's
//!   start: when they do not fit, those written stay behind the emptied
//!   first unit (`_itoa_s(12345, buffer, 3, 10)` leaves NUL, '4', '3')
//!   and the answer is ERANGE. Each of these goes through the
//!   invalid-parameter handler.
//! - `_itoa(value, buffer, radix)`, `_itow` and the other widths' forms
//!   (#2256) are those with a buffer taken to be large enough, answering
//!   the buffer.
//! - `_wtol` and `_wtoi64` are `wcstol` and `_wcstoi64` in base 10 with
//!   no end asked for: white space, a sign, digits, the nearest value and
//!   ERANGE for what does not fit. `_wtof` reads a floating-point number
//!   so, and sets no errno for one out of range (infinity). A NULL string
//!   is EINVAL through the handler and 0.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_wtol" | "_wtoi64" | "_wtof" => 1,
        "_itoa" | "_itow" | "_ltoa" | "_ultoa" | "_ltow" | "_ultow" | "_i64tow" | "_ui64tow" => 3,
        "_itoa_s" | "_ltoa_s" | "_ultoa_s" | "_i64toa_s" | "_ui64toa_s" | "_itow_s" | "_ltow_s" | "_ultow_s" | "_i64tow_s"
        | "_ui64tow_s" => 4,
        _ => return None,
    })
}

/// The value of an integer-to-text function's first argument as what it
/// writes: the magnitude, and whether a '-' goes before it.
fn magnitude(name: &str, raw: u64, radix: u32) -> (u64, bool) {
    let full = name.contains("64");
    let unsigned = name.starts_with("_u");
    let value = if full { raw as i64 } else { i64::from(raw as u32 as i32) };
    if !unsigned && radix == 10 && value < 0 {
        (value.unsigned_abs(), true)
    } else if full {
        (raw, false)
    } else {
        (u64::from(raw as u32), false)
    }
}

/// The units of `magnitude` in `radix`, last digit first.
fn digits_backwards(mut magnitude: u64, radix: u32) -> Vec<u16> {
    let mut digits = Vec::new();
    loop {
        let digit = (magnitude % u64::from(radix)) as u32;
        digits.push(u16::from(std::char::from_digit(digit, radix).map_or(b'0', |c| c as u8)));
        magnitude /= u64::from(radix);
        if magnitude == 0 {
            return digits;
        }
    }
}

/// `_itoa_s` and its kin: 0, EINVAL or ERANGE, and the buffer as
/// Windows leaves it.
fn to_text(memory: &mut dyn GuestMemory, magnitude: u64, negative: bool, buffer: u64, size: u64, radix: u32, wide: bool) -> u32 {
    if buffer == 0 || size == 0 {
        return EINVAL;
    }
    write_units(memory, buffer, &[], wide, true);
    if size <= if negative { 2 } else { 1 } {
        return ERANGE;
    }
    if !(2..=36).contains(&radix) {
        return EINVAL;
    }
    let mut written: Vec<u16> = if negative { vec![u16::from(b'-')] } else { Vec::new() };
    let digits = digits_backwards(magnitude, radix);
    let room = (size as usize).saturating_sub(written.len());
    if digits.len() >= room {
        // (What fitted, as it was written: backwards, behind an emptied
        // first unit.)
        written.extend(digits.iter().take(room));
        written[0] = 0;
        write_units(memory, buffer, &written, wide, false);
        return ERANGE;
    }
    written.extend(digits.iter().rev());
    write_units(memory, buffer, &written, wide, true);
    0
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let value = match name {
        "_wtol" | "_wtoi64" | "_wtof" if arg(0) == 0 => {
            invalid::parameter(ctx, memory, EINVAL);
            memory.set_xmm0(0);
            0
        }
        "_wtol" => answer(ctx, memory, "wcstol", &[arg(0), 0, 10]),
        "_wtoi64" => answer(ctx, memory, "wcstoll", &[arg(0), 0, 10]),
        "_wtof" => {
            // (A value out of range is infinity or 0 with no errno.)
            let point = numtext::point(ctx, memory);
            let (value, _) = parse_float(&numtext::as_c(&wstr(memory, arg(0)), point));
            memory.set_xmm0(value.to_bits());
            0
        }
        "_itoa" | "_itow" | "_ltoa" | "_ultoa" | "_ltow" | "_ultow" | "_i64tow" | "_ui64tow" => {
            let radix = arg(2) as u32;
            if arg(1) != 0 && (2..=36).contains(&radix) {
                let (magnitude, negative) = magnitude(name, arg(0), radix);
                to_text(memory, magnitude, negative, arg(1), u64::MAX, radix, name.contains("tow"));
            }
            arg(1)
        }
        _ => {
            let radix = arg(3) as u32;
            let (magnitude, negative) = magnitude(name, arg(0), radix);
            let answer = to_text(memory, magnitude, negative, arg(1), arg(2), radix, name.contains("tow"));
            if answer != 0 {
                invalid::parameter(ctx, memory, answer);
            }
            u64::from(answer)
        }
    };
    Some(ApiOutcome::wide(value, count))
}
