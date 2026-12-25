//! KERNEL32's GetCurrencyFormatW, GetCurrencyFormatA and
//! GetCurrencyFormatEx (#2197: VS Code's Code.exe imports the last; ICU
//! and Chromium format money with it).
//!
//! As measured on Windows (`scripts/windows-oracle/vsc2197.c`, section
//! `cur`, Server 2025 and 2022, x86 and x64 alike;
//! `testdata/vsc2197-windows.txt`):
//!
//! - the value is `-`, digits, `.` and digits, each part optional (an
//!   empty string is 0, ".5" and "5." are numbers); anything else (a
//!   sign `+`, a space, a group separator, an exponent, a letter, NULL):
//!   ERROR_INVALID_PARAMETER. Leading zeros go; "-0" is 0, no sign.
//! - it is rounded half up to NumDigits decimals (0.005 to 0.01, 0.995
//!   to 1.00), its whole part grouped by Grouping: the format's number
//!   (3: threes; 32: three, then twos; 30: three, then no more; 321:
//!   three, two, then ones; 0: none) or the locale's LOCALE_SMONGROUPING
//!   ("3;0": threes; "3": three, then no more). A whole part of 0 is
//!   written only with LeadingZero; NumDigits 0 writes no separator.
//! - the sign and symbol where NegativeOrder (0-15) or PositiveOrder
//!   (0-3) put them, as Microsoft's CURRENCYFMT lists them (0: ($1.1), 1:
//!   -$1.1, ..., 8: -1.1 $, ... 15: (1.1 $)). en-US: $1,234.50 and
//!   ($1,234.50); the invariant locale's and a name Windows does not know
//!   use ¤ (U+00A4).
//! - a format with NumDigits past 9, NegativeOrder past 15, PositiveOrder
//!   past 3 or no separator: ERROR_INVALID_PARAMETER; flags with a format,
//!   or any flag but LOCALE_NOUSEROVERRIDE: ERROR_INVALID_FLAGS.
//! - the characters written with the terminating NUL; a size of 0 asks for
//!   that count; a buffer too small (one without room for the NUL too):
//!   ERROR_INSUFFICIENT_BUFFER.
//!
//! The locale's values are OTW's (`modern::lcid_value`: en-US's unless a
//! locale OTW knows more of has its own).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{fail, read_text_at};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INVALID_FLAGS: u32 = 1004;
const LOCALE_NOUSEROVERRIDE: u32 = 0x8000_0000;

pub fn arg_count(name: &str) -> Option<usize> {
    matches!(name, "GetCurrencyFormatW" | "GetCurrencyFormatA" | "GetCurrencyFormatEx").then_some(6)
}

/// A CURRENCYFMT's fields; `grouping` as the format's number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Format {
    pub digits: u32,
    pub leading_zero: bool,
    pub grouping: Vec<u32>,
    pub repeat: bool,
    pub decimal: String,
    pub thousand: String,
    pub negative: u32,
    pub positive: u32,
    pub symbol: String,
}

/// A grouping given as CURRENCYFMT's number (3, 32, 30, 321, 0).
pub fn grouping_of_number(number: u32) -> (Vec<u32>, bool) {
    if number == 0 {
        return (Vec::new(), false);
    }
    let mut digits: Vec<u32> = number.to_string().bytes().map(|b| u32::from(b - b'0')).collect();
    if digits.last() == Some(&0) {
        digits.pop();
        (digits, false)
    } else {
        (digits, true)
    }
}

/// A grouping given as LOCALE_SMONGROUPING's text ("3;0", "3;2;0", "3").
pub fn grouping_of_text(text: &str) -> (Vec<u32>, bool) {
    let mut groups: Vec<u32> = text.split(';').filter_map(|g| g.trim().parse().ok()).collect();
    if groups.last() == Some(&0) {
        groups.pop();
        (groups, true)
    } else {
        (groups, false)
    }
}

/// The value's sign, whole digits and decimal digits; None for text that
/// is no number.
pub fn parse(value: &str) -> Option<(bool, String, String)> {
    let (negative, rest) = match value.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, value),
    };
    let (whole, fraction) = rest.split_once('.').unwrap_or((rest, ""));
    if !whole.bytes().all(|b| b.is_ascii_digit()) || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let whole = whole.trim_start_matches('0').to_string();
    Some((negative, whole, fraction.to_string()))
}

/// Round `whole`.`fraction` half up to `digits` decimals.
fn round(whole: &str, fraction: &str, digits: usize) -> (String, String) {
    let mut kept: Vec<u8> = whole.bytes().chain(fraction.bytes().chain(core::iter::repeat(b'0')).take(digits)).collect();
    let up = fraction.as_bytes().get(digits).is_some_and(|&d| d >= b'5');
    if up {
        let mut i = kept.len();
        loop {
            if i == 0 {
                kept.insert(0, b'1');
                break;
            }
            i -= 1;
            if kept[i] == b'9' {
                kept[i] = b'0';
            } else {
                kept[i] += 1;
                break;
            }
        }
    }
    let split = kept.len() - digits;
    let whole: String = String::from_utf8_lossy(&kept[..split]).trim_start_matches('0').to_string();
    (whole, String::from_utf8_lossy(&kept[split..]).into_owned())
}

/// `whole` with `format`'s separators between its groups.
fn grouped(whole: &str, format: &Format) -> String {
    let digits = whole.as_bytes();
    let mut groups: Vec<&[u8]> = Vec::new();
    let mut end = digits.len();
    let mut sizes = format.grouping.iter();
    let mut last = 0;
    while end > 0 {
        let size = match sizes.next() {
            Some(&size) => {
                last = size;
                size
            }
            None if format.repeat => last,
            None => 0,
        };
        if size == 0 || size as usize >= end {
            groups.push(&digits[..end]);
            break;
        }
        groups.push(&digits[end - size as usize..end]);
        end -= size as usize;
    }
    groups.reverse();
    groups.iter().map(|g| String::from_utf8_lossy(g).into_owned()).collect::<Vec<_>>().join(&format.thousand)
}

/// The text GetCurrencyFormat makes of `value`; None for no number.
pub fn format(value: &str, format: &Format) -> Option<String> {
    let (negative, whole, fraction) = parse(value)?;
    let (whole, fraction) = round(&whole, &fraction, format.digits as usize);
    let negative = negative && (whole.bytes().chain(fraction.bytes()).any(|b| b != b'0'));
    let mut number = if whole.is_empty() {
        if format.leading_zero || format.digits == 0 { "0".to_string() } else { String::new() }
    } else {
        grouped(&whole, format)
    };
    if format.digits > 0 {
        number.push_str(&format.decimal);
        number.push_str(&fraction);
    }
    let s = &format.symbol;
    Some(if negative {
        match format.negative {
            0 => format!("({s}{number})"),
            1 => format!("-{s}{number}"),
            2 => format!("{s}-{number}"),
            3 => format!("{s}{number}-"),
            4 => format!("({number}{s})"),
            5 => format!("-{number}{s}"),
            6 => format!("{number}-{s}"),
            7 => format!("{number}{s}-"),
            8 => format!("-{number} {s}"),
            9 => format!("-{s} {number}"),
            10 => format!("{number} {s}-"),
            11 => format!("{s} {number}-"),
            12 => format!("{s} -{number}"),
            13 => format!("{number}- {s}"),
            14 => format!("({s} {number})"),
            _ => format!("({number} {s})"),
        }
    } else {
        match format.positive {
            0 => format!("{s}{number}"),
            1 => format!("{number}{s}"),
            2 => format!("{s} {number}"),
            _ => format!("{number} {s}"),
        }
    })
}

/// A locale's own format: `value` gives LOCALE_* types' texts.
pub fn locale_format(value: impl Fn(u32) -> Option<String>) -> Format {
    let number = |t: u32, default: u32| value(t).and_then(|v| v.parse().ok()).unwrap_or(default);
    let (grouping, repeat) = grouping_of_text(&value(0x18).unwrap_or_else(|| "3;0".into()));
    Format {
        digits: number(0x19, 2),
        leading_zero: number(0x12, 1) != 0,
        grouping,
        repeat,
        decimal: value(0x16).unwrap_or_else(|| ".".into()),
        thousand: value(0x17).unwrap_or_else(|| ",".into()),
        negative: number(0x1C, 0),
        positive: number(0x1B, 0),
        symbol: value(0x14).unwrap_or_else(|| "$".into()),
    }
}

/// The invariant locale's format (also a locale name Windows does not
/// know): en-US's, its symbol ¤.
pub fn invariant() -> Format {
    Format { symbol: "\u{a4}".into(), ..locale_format(crate::win32::modern::locale_value) }
}

/// A CURRENCYFMTW/A at `at` (wide: its strings in UTF-16).
fn read_format(memory: &mut dyn GuestMemory, at: u64, wide: bool) -> Result<Format, u32> {
    let ptr = u64::from(memory.ptr_size());
    let u = |memory: &mut dyn GuestMemory, offset: u64| memory.read_u32_at(at + offset).ok_or(ERROR_INVALID_PARAMETER);
    let digits = u(memory, 0)?;
    let leading_zero = u(memory, 4)? != 0;
    let grouping = u(memory, 8)?;
    let strings = if ptr == 8 { 16 } else { 12 };
    let decimal_at = memory.read_ptr_at(at + strings).unwrap_or(0);
    let thousand_at = memory.read_ptr_at(at + strings + ptr).unwrap_or(0);
    let negative = u(memory, strings + 2 * ptr)?;
    let positive = u(memory, strings + 2 * ptr + 4)?;
    let symbol_at = memory.read_ptr_at(at + strings + 2 * ptr + 8).unwrap_or(0);
    if digits > 9 || negative > 15 || positive > 3 || decimal_at == 0 || thousand_at == 0 || symbol_at == 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let (grouping, repeat) = grouping_of_number(grouping);
    Ok(Format {
        digits,
        leading_zero,
        grouping,
        repeat,
        decimal: read_text_at(memory, decimal_at, wide),
        thousand: read_text_at(memory, thousand_at, wide),
        negative,
        positive,
        symbol: read_text_at(memory, symbol_at, wide),
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let wide = name != "GetCurrencyFormatA";
    let flags = arg(1) as u32;
    if flags & !LOCALE_NOUSEROVERRIDE != 0 || (flags != 0 && arg(3) != 0) {
        return Some(fail(ctx, ERROR_INVALID_FLAGS));
    }
    if arg(2) == 0 {
        return Some(fail(ctx, ERROR_INVALID_PARAMETER));
    }
    let format = if arg(3) != 0 {
        match read_format(memory, arg(3), wide) {
            Ok(format) => format,
            Err(error) => return Some(fail(ctx, error)),
        }
    } else {
        let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
        if name == "GetCurrencyFormatEx" {
            match locale_of_name(memory, arg(0)) {
                Some(lcid) => locale_format(|t| crate::win32::modern::lcid_value(&hkcu, lcid, t)),
                None => invariant(),
            }
        } else {
            let lcid = arg(0) as u32;
            locale_format(|t| crate::win32::modern::lcid_value(&hkcu, lcid, t))
        }
    };
    let value = read_text_at(memory, arg(2), wide);
    let Some(text) = self::format(&value, &format) else { return Some(fail(ctx, ERROR_INVALID_PARAMETER)) };
    let units = super::text_units(&text, wide) + 1;
    let capacity = arg(5) as u32;
    if capacity == 0 {
        return Some(u64::from(units));
    }
    if capacity < units {
        return Some(fail(ctx, ERROR_INSUFFICIENT_BUFFER));
    }
    super::write_text_at(memory, arg(4), &text, wide);
    Some(u64::from(units))
}

/// The LCID GetCurrencyFormatEx's locale name stands for: the user's for
/// NULL, OTW's locale of that name, en-US's values for another name it
/// knows; None for the invariant locale ("") and a name it does not
/// know.
fn locale_of_name(memory: &mut dyn GuestMemory, name_at: u64) -> Option<u32> {
    if name_at == 0 {
        return Some(crate::win32::modern::LOCALE_USER_DEFAULT);
    }
    let name = read_text_at(memory, name_at, true);
    if name.is_empty() {
        return None;
    }
    // (A locale without an identifier of its own: the user's.)
    let row = super::locales::by_name(&name)?;
    Some(if row.lcid == super::locales::CUSTOM_UNSPECIFIED { 0x0409 } else { row.lcid })
}

#[cfg(test)]
#[path = "currency_tests.rs"]
mod tests;
