//! SHLWAPI's string to number functions: StrToInt, StrToIntEx and
//! StrToInt64Ex, the W and A forms. The Python installer's bootstrapper
//! (WiX Burn's `PythonBA.dll`) imports StrToIntExW (#1876).
//!
//! What they read, as Windows Server 2025 answers them (run 51528968809,
//! `scripts/windows-oracle/wow1874.c`):
//! - StrToInt: an optional `-` (not `+`, not blanks first) and the decimal
//!   digits after it; 0 for anything else.
//! - The Ex ones: blanks first (space, tab and line feed only), one sign
//!   (`+` or `-`), then decimal digits, or with STIF_SUPPORT_HEX (1; no
//!   other flag counts) `0x` or `0X` and hexadecimal digits, whose value
//!   the sign does not change. At least one digit, else FALSE and 0
//!   written; the digits stop at the first other character. The value is
//!   worked out in 64 bits, wrapping, and StrToIntEx keeps its low 32.
//!   A NULL text is FALSE with 0 written. No last error is set.
//!   Digits other than ASCII ones (Arabic-Indic, full width) are not
//!   digits.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{unicode, ApiContext, GuestMemory};

/// `STIF_SUPPORT_HEX`.
const SUPPORT_HEX: u32 = 1;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "StrToIntW" | "StrToIntA" => 1,
        "StrToIntExW" | "StrToIntExA" | "StrToInt64ExW" | "StrToInt64ExA" => 3,
        _ => return None,
    })
}

pub fn call(_ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    if arg_count(name).is_none() {
        return None;
    }
    let text = a[0] as u32;
    // The text as UTF-16 units (an A text's bytes each as one: only ASCII
    // counts).
    let units = |memory: &mut dyn GuestMemory| -> Option<Vec<u16>> {
        (text != 0).then(|| if name.ends_with('W') { unicode::read_wstr(memory, text) } else { crate::win32::read_cstr(memory, text).into_iter().map(u16::from).collect() })
    };
    Some(match name {
        "StrToIntW" | "StrToIntA" => units(memory).map_or(0, |units| str_to_int(&units)) as i64 as u64,
        _ => {
            let value = units(memory).and_then(|units| str_to_int_ex(&units, a[1] as u32));
            let out = a[2] as u32;
            let written = value.unwrap_or(0);
            if name.starts_with("StrToInt64") {
                let _ = memory.write_bytes(out, &written.to_le_bytes());
            } else {
                let _ = memory.write_u32(out, written as u32);
            }
            u64::from(value.is_some())
        }
    })
}

/// `StrToInt`: an optional `-` and the decimal digits that follow it.
pub fn str_to_int(text: &[u16]) -> i32 {
    let (negative, digits) = match text.first() {
        Some(&c) if c == u16::from(b'-') => (true, &text[1..]),
        _ => (false, text),
    };
    let value = digits
        .iter()
        .take_while(|&&c| (u16::from(b'0')..=u16::from(b'9')).contains(&c))
        .fold(0i32, |n, &d| n.wrapping_mul(10).wrapping_add(i32::from(d - u16::from(b'0'))));
    if negative {
        value.wrapping_neg()
    } else {
        value
    }
}

/// `StrToInt64Ex`'s reading of `text` with `flags`: None where it fails.
pub fn str_to_int_ex(text: &[u16], flags: u32) -> Option<i64> {
    let is = |c: u16, b: u8| c == u16::from(b);
    let mut rest = text;
    while let Some((&c, tail)) = rest.split_first() {
        if !(is(c, b' ') || is(c, b'\t') || is(c, b'\n')) {
            break;
        }
        rest = tail;
    }
    let mut negative = false;
    if let Some((&c, tail)) = rest.split_first() {
        if is(c, b'-') || is(c, b'+') {
            negative = is(c, b'-');
            rest = tail;
        }
    }
    let digit = |c: u16, radix: u32| char::from_u32(u32::from(c)).filter(char::is_ascii).and_then(|c| c.to_digit(radix));
    if flags & SUPPORT_HEX != 0 && rest.len() >= 2 && is(rest[0], b'0') && (is(rest[1], b'x') || is(rest[1], b'X')) {
        let digits: Vec<u32> = rest[2..].iter().map_while(|&c| digit(c, 16)).collect();
        if digits.is_empty() {
            return None;
        }
        return Some(digits.iter().fold(0i64, |n, &d| (n << 4) | i64::from(d)));
    }
    let digits: Vec<u32> = rest.iter().map_while(|&c| digit(c, 10)).collect();
    if digits.is_empty() {
        return None;
    }
    let value = digits.iter().fold(0i64, |n, &d| n.wrapping_mul(10).wrapping_add(i64::from(d)));
    Some(if negative { value.wrapping_neg() } else { value })
}

#[cfg(test)]
#[path = "strtoint_tests.rs"]
mod tests;
