//! The run-time library's counted strings, integers as text, GUIDs as
//! text, code page conversions, CRC-32 and random numbers, as Windows
//! answered `conf2255 str`:
//!
//! - RtlCompareString: the difference of the first bytes that differ
//!   (upper-cased when case does not count: ASCII letters only), else the
//!   difference of the lengths. RtlUpperChar and RtlUpperString change
//!   ASCII letters only; RtlUpperString and RtlCopyString copy what fits
//!   the destination's MaximumLength and write no terminator.
//! - RtlAppendAsciizToString / RtlAppendStringToString: what does not
//!   fit is STATUS_BUFFER_TOO_SMALL and nothing changes; no terminator.
//! - RtlCharToInteger: white space, a sign, then with base 0 a prefix
//!   `0x`, `0o` or `0b` (lower case only), digits up to the first that is
//!   none; overflow wraps; a base other than 0, 2, 8, 10 or 16 is
//!   STATUS_INVALID_PARAMETER, no value pointer STATUS_ACCESS_VIOLATION.
//!   RtlUnicodeStringToInteger the same, but an empty string is
//!   STATUS_INVALID_PARAMETER and the value is 0 on every failure.
//! - RtlIntegerToChar: upper-case digits, a terminator only when there is
//!   room; more digits than room is STATUS_BUFFER_OVERFLOW.
//!   RtlIntegerToUnicodeString and RtlInt64ToUnicodeString need room for
//!   the terminator too.
//! - RtlMultiByteToUnicodeN / RtlUnicodeToMultiByteN convert what fits
//!   and report its size; never an error.
//! - RtlGUIDFromString takes exactly `{8-4-4-4-12}` and writes each of
//!   the first three fields as it reads it, the last eight bytes only when
//!   the whole text was right. RtlStringFromGUID writes lower case.
//! - RtlCompareMemoryUlong: the bytes of the leading ULONGs equal to the
//!   pattern. RtlComputeCrc32: the usual CRC-32, continued from `initial`.
//! - RtlUniform: seed * 0x7FFFFFED + 0x7FFFFFC3 modulo 0x7FFFFFFF, the
//!   seed replaced by the result.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::unicode;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "RtlGetNtGlobalFlags" | "RtlGetCurrentPeb" => 0,
        "RtlUpperChar" | "RtlAnsiCharToUnicodeChar" | "RtlUniform" | "RtlRandom" | "RtlNtStatusToDosErrorNoTeb" => 1,
        "RtlInitString" | "RtlInitUnicodeStringEx" | "RtlUpperString" | "RtlCopyString" | "RtlAppendAsciizToString"
        | "RtlAppendStringToString" | "RtlCreateUnicodeString" | "RtlGUIDFromString" | "RtlStringFromGUID"
        | "RtlAreAllAccessesGranted" | "RtlAreAnyAccessesGranted" | "RtlEqualLuid" => 2,
        "RtlCompareString" | "RtlCharToInteger" | "RtlIntegerToUnicodeString" | "RtlInt64ToUnicodeString"
        | "RtlUnicodeStringToInteger" | "RtlCompareMemoryUlong" | "RtlFillMemoryUlong" | "RtlComputeCrc32" => 3,
        "RtlIntegerToChar" => 4,
        "RtlMultiByteToUnicodeN" | "RtlUnicodeToMultiByteN" => 5,
        _ => return None,
    })
}

fn upper(byte: u8) -> u8 {
    byte.to_ascii_uppercase()
}

/// RtlCompareString's result for two strings' bytes.
pub fn compare(a: &[u8], b: &[u8], ignore_case: bool) -> i32 {
    for (&x, &y) in a.iter().zip(b) {
        let (x, y) = if ignore_case { (upper(x), upper(y)) } else { (x, y) };
        if x != y {
            return i32::from(x) - i32::from(y);
        }
    }
    a.len() as i32 - b.len() as i32
}

/// The number `text` starts with (RtlCharToInteger): `None` for a base
/// that is none.
pub fn parse_integer(text: &[u16], base: u32) -> Option<u32> {
    if !matches!(base, 0 | 2 | 8 | 10 | 16) {
        return None;
    }
    let mut rest = text;
    while let Some((&c, tail)) = rest.split_first() {
        if c > 0x20 {
            break;
        }
        rest = tail;
    }
    let mut negative = false;
    if let Some((&c, tail)) = rest.split_first() {
        if c == u16::from(b'+') || c == u16::from(b'-') {
            negative = c == u16::from(b'-');
            rest = tail;
        }
    }
    let mut base = base;
    if base == 0 {
        base = 10;
        if rest.len() >= 2 && rest[0] == u16::from(b'0') {
            let prefixed = match rest[1] {
                c if c == u16::from(b'x') => Some(16),
                c if c == u16::from(b'o') => Some(8),
                c if c == u16::from(b'b') => Some(2),
                _ => None,
            };
            if let Some(prefixed) = prefixed {
                base = prefixed;
                rest = &rest[2..];
            }
        }
    }
    let mut value = 0u32;
    for &c in rest {
        let Some(digit) = char::from_u32(u32::from(c)).and_then(|c| c.to_digit(base)) else { break };
        value = value.wrapping_mul(base).wrapping_add(digit);
    }
    Some(if negative { value.wrapping_neg() } else { value })
}

/// `value`'s digits in `base` (0 is 10), upper case: `None` for a base
/// that is none.
pub fn digits(value: u64, base: u32) -> Option<Vec<u8>> {
    let base = if base == 0 { 10 } else { base };
    if !matches!(base, 2 | 8 | 10 | 16) {
        return None;
    }
    let mut out = Vec::new();
    let mut rest = value;
    loop {
        out.push(b"0123456789ABCDEF"[(rest % u64::from(base)) as usize]);
        rest /= u64::from(base);
        if rest == 0 {
            break;
        }
    }
    out.reverse();
    Some(out)
}

/// The CRC-32 of `bytes`, continued from `initial`.
pub fn crc32(initial: u32, bytes: &[u8]) -> u32 {
    let mut crc = !initial;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// RtlUniform's next number after `seed`.
pub fn uniform(seed: u32) -> u32 {
    ((u64::from(seed) * 0x7FFF_FFED + 0x7FFF_FFC3) % 0x7FFF_FFFF) as u32
}

fn hex(units: &[u16]) -> Option<u64> {
    let mut value = 0u64;
    for &unit in units {
        value = value << 4 | u64::from(char::from_u32(u32::from(unit))?.to_digit(16)?);
    }
    Some(value)
}

/// RtlGUIDFromString: the GUID's fields written as they are read.
fn guid_from_string(memory: &mut dyn GuestMemory, text: &[u16], guid: u64) -> u32 {
    let is = |index: usize, c: u8| text.get(index) == Some(&u16::from(c));
    let field = |from: usize, len: usize| text.get(from..from + len).and_then(hex);
    if !is(0, b'{') {
        return STATUS_INVALID_PARAMETER;
    }
    let Some(data1) = field(1, 8) else { return STATUS_INVALID_PARAMETER };
    let _ = memory.write_bytes_at(guid, &(data1 as u32).to_le_bytes());
    for (dash, from, at) in [(9usize, 10usize, 4u64), (14, 15, 6)] {
        if !is(dash, b'-') {
            return STATUS_INVALID_PARAMETER;
        }
        let Some(data) = field(from, 4) else { return STATUS_INVALID_PARAMETER };
        let _ = memory.write_bytes_at(guid + at, &(data as u16).to_le_bytes());
    }
    if !is(19, b'-') || !is(24, b'-') || !is(37, b'}') || text.len() != 38 {
        return STATUS_INVALID_PARAMETER;
    }
    let mut last = [0u8; 8];
    for (index, byte) in last.iter_mut().enumerate() {
        let from = if index < 2 { 20 + 2 * index } else { 25 + 2 * (index - 2) };
        let Some(value) = field(from, 2) else { return STATUS_INVALID_PARAMETER };
        *byte = value as u8;
    }
    let _ = memory.write_bytes_at(guid + 8, &last);
    STATUS_SUCCESS
}

fn guid_text(bytes: &[u8]) -> String {
    let d1 = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let d2 = u16::from_le_bytes([bytes[4], bytes[5]]);
    let d3 = u16::from_le_bytes([bytes[6], bytes[7]]);
    let tail: String = bytes[10..16].iter().map(|b| format!("{b:02x}")).collect();
    format!("{{{d1:08x}-{d2:04x}-{d3:04x}-{:02x}{:02x}-{tail}}}", bytes[8], bytes[9])
}

/// RtlIntegerToUnicodeString and RtlInt64ToUnicodeString.
fn integer_to_unicode(memory: &mut dyn GuestMemory, value: u64, base: u32, string: u64) -> u32 {
    let Some(text) = digits(value, base) else { return STATUS_INVALID_PARAMETER };
    let (_, maximum, buffer) = counted(memory, string);
    if (text.len() + 1) * 2 > maximum as usize {
        return STATUS_BUFFER_OVERFLOW;
    }
    let mut bytes: Vec<u8> = text.iter().flat_map(|&b| [b, 0]).collect();
    bytes.extend_from_slice(&[0, 0]);
    let _ = memory.write_bytes_at(buffer, &bytes);
    write_u16(memory, string, (text.len() * 2) as u16);
    STATUS_SUCCESS
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let arg = |i: usize| super::arg(a, i);
    let status = |s: u32| Some(u64::from(s));
    match name {
        "RtlGetNtGlobalFlags" => Some(0),
        "RtlGetCurrentPeb" => {
            let teb = u64::from(memory.current_tib());
            let at = if memory.ptr_size() == 8 { 0x60 } else { 0x30 };
            Some(memory.read_ptr_at(teb + at).unwrap_or(0))
        }
        "RtlUpperChar" => Some(u64::from(upper(arg(0) as u8))),
        "RtlNtStatusToDosErrorNoTeb" => Some(u64::from(crate::win32::nt::dos_error(arg(0) as u32))),
        "RtlInitString" => crate::win32::nt::call(ctx, memory, "RtlInitAnsiString", a).map(|_| 0),
        "RtlInitUnicodeStringEx" => {
            if arg(1) != 0 && unicode::read_wstr_at(memory, arg(1)).len() * 2 > 0xFFFC {
                return status(STATUS_NAME_TOO_LONG);
            }
            crate::win32::nt::call(ctx, memory, "RtlInitUnicodeString", a).map(|_| 0)
        }
        "RtlCompareString" => {
            let (first, second) = (counted_bytes(memory, arg(0)), counted_bytes(memory, arg(1)));
            Some(compare(&first, &second, arg(2) as u8 != 0) as i64 as u64)
        }
        "RtlUpperString" | "RtlCopyString" => {
            let (_, maximum, buffer) = counted(memory, arg(0));
            let mut bytes = if arg(1) == 0 { Vec::new() } else { counted_bytes(memory, arg(1)) };
            bytes.truncate(maximum as usize);
            if name == "RtlUpperString" {
                bytes.iter_mut().for_each(|b| *b = upper(*b));
            }
            let _ = memory.write_bytes_at(buffer, &bytes);
            write_u16(memory, arg(0), bytes.len() as u16);
            Some(0)
        }
        "RtlAppendAsciizToString" | "RtlAppendStringToString" => {
            if arg(1) == 0 {
                return status(STATUS_SUCCESS);
            }
            let more = if name == "RtlAppendAsciizToString" { crate::win32::read_cstr_at(memory, arg(1)) } else { counted_bytes(memory, arg(1)) };
            let (length, maximum, buffer) = counted(memory, arg(0));
            if length as usize + more.len() > maximum as usize {
                return status(STATUS_BUFFER_TOO_SMALL);
            }
            let _ = memory.write_bytes_at(buffer + u64::from(length), &more);
            write_u16(memory, arg(0), length + more.len() as u16);
            status(STATUS_SUCCESS)
        }
        "RtlCreateUnicodeString" => {
            let text = unicode::read_wstr_at(memory, arg(1));
            if text.len() * 2 + 2 > 0xFFFF {
                return Some(0);
            }
            let buffer = alloc_wide(ctx, memory, &text);
            if buffer == 0 {
                return Some(0);
            }
            set_counted(memory, arg(0), (text.len() * 2) as u16, (text.len() * 2 + 2) as u16, u64::from(buffer));
            Some(1)
        }
        "RtlCharToInteger" | "RtlUnicodeStringToInteger" => {
            let wide = name == "RtlUnicodeStringToInteger";
            let text: Vec<u16> = if wide { counted_wide(memory, arg(0)) } else { crate::win32::read_cstr_at(memory, arg(0)).iter().map(|&b| u16::from(b)).collect() };
            if arg(2) == 0 {
                return status(STATUS_ACCESS_VIOLATION);
            }
            match parse_integer(&text, arg(1) as u32).filter(|_| !wide || !text.is_empty()) {
                Some(value) => {
                    let _ = memory.write_u32_at(arg(2), value);
                    status(STATUS_SUCCESS)
                }
                None => {
                    if wide {
                        let _ = memory.write_u32_at(arg(2), 0);
                    }
                    status(STATUS_INVALID_PARAMETER)
                }
            }
        }
        "RtlIntegerToChar" => {
            let Some(text) = digits(u64::from(arg(0) as u32), arg(1) as u32) else { return status(STATUS_INVALID_PARAMETER) };
            let room = (arg(2) as i32).max(0) as usize;
            if text.len() > room {
                return status(STATUS_BUFFER_OVERFLOW);
            }
            if arg(3) == 0 {
                return status(STATUS_ACCESS_VIOLATION);
            }
            let mut bytes = text;
            if bytes.len() < room {
                bytes.push(0);
            }
            let _ = memory.write_bytes_at(arg(3), &bytes);
            status(STATUS_SUCCESS)
        }
        "RtlIntegerToUnicodeString" => status(integer_to_unicode(memory, u64::from(arg(0) as u32), arg(1) as u32, arg(2))),
        "RtlInt64ToUnicodeString" => status(integer_to_unicode(memory, arg(0), arg(1) as u32, arg(2))),
        // (destination, its bytes, &written, source, its bytes)
        "RtlMultiByteToUnicodeN" => {
            let count = (arg(4) as u32).min(arg(1) as u32 / 2) as usize;
            let source = memory.read_bytes_at(arg(3), count).unwrap_or_default();
            let wide: Vec<u16> = source.iter().map(|&b| unicode::cp_unit(unicode::ACP, b)).collect();
            let _ = memory.write_bytes_at(arg(0), &wide_bytes(&wide));
            if arg(2) != 0 {
                let _ = memory.write_u32_at(arg(2), (wide.len() * 2) as u32);
            }
            status(STATUS_SUCCESS)
        }
        "RtlUnicodeToMultiByteN" => {
            let count = (arg(4) as u32 / 2).min(arg(1) as u32) as usize;
            let source = memory.read_bytes_at(arg(3), count * 2).unwrap_or_default();
            let wide: Vec<u16> = source.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let mut narrow = unicode::wide_to_cp(unicode::ACP, &wide);
            narrow.truncate(count);
            let _ = memory.write_bytes_at(arg(0), &narrow);
            if arg(2) != 0 {
                let _ = memory.write_u32_at(arg(2), narrow.len() as u32);
            }
            status(STATUS_SUCCESS)
        }
        "RtlAnsiCharToUnicodeChar" => {
            let at = memory.read_ptr_at(arg(0)).unwrap_or(0);
            let byte = memory.read_bytes_at(at, 1).map_or(0, |b| b[0]);
            let _ = memory.write_ptr_at(arg(0), at + 1);
            Some(u64::from(unicode::cp_unit(unicode::ACP, byte)))
        }
        "RtlGUIDFromString" => {
            let text = counted_wide(memory, arg(0));
            status(guid_from_string(memory, &text, arg(1)))
        }
        "RtlStringFromGUID" => {
            let Some(bytes) = memory.read_bytes_at(arg(0), 16) else { return status(STATUS_ACCESS_VIOLATION) };
            let text: Vec<u16> = guid_text(&bytes).encode_utf16().collect();
            let buffer = alloc_wide(ctx, memory, &text);
            if buffer == 0 {
                return status(STATUS_NO_MEMORY);
            }
            set_counted(memory, arg(1), (text.len() * 2) as u16, (text.len() * 2 + 2) as u16, u64::from(buffer));
            status(STATUS_SUCCESS)
        }
        "RtlCompareMemoryUlong" => {
            let words = (arg(1) / 4).min(0x1000_0000) as usize;
            let pattern = (arg(2) as u32).to_le_bytes();
            let mut same = 0u64;
            for index in 0..words {
                match memory.read_bytes_at(arg(0) + 4 * index as u64, 4) {
                    Some(bytes) if bytes == pattern => same += 4,
                    _ => break,
                }
            }
            Some(same)
        }
        "RtlFillMemoryUlong" => {
            let words = (arg(1) / 4).min(0x1000_0000) as usize;
            let bytes: Vec<u8> = (0..words).flat_map(|_| (arg(2) as u32).to_le_bytes()).collect();
            let _ = memory.write_bytes_at(arg(0), &bytes);
            Some(0)
        }
        "RtlComputeCrc32" => {
            let bytes = memory.read_bytes_at(arg(1), arg(2) as u32 as usize).unwrap_or_default();
            Some(u64::from(crc32(arg(0) as u32, &bytes)))
        }
        "RtlUniform" | "RtlRandom" => {
            let seed = memory.read_u32_at(arg(0)).unwrap_or(0);
            // (RtlRandom keeps a table of earlier numbers Windows does
            // not document; here it is two steps of RtlUniform.)
            let next = if name == "RtlRandom" { uniform(uniform(seed)) } else { uniform(seed) };
            let _ = memory.write_u32_at(arg(0), next);
            Some(u64::from(next))
        }
        "RtlAreAllAccessesGranted" => Some(u64::from(arg(0) as u32 & arg(1) as u32 == arg(1) as u32)),
        "RtlAreAnyAccessesGranted" => Some(u64::from(arg(0) as u32 & arg(1) as u32 != 0)),
        "RtlEqualLuid" => Some(u64::from(memory.read_bytes_at(arg(0), 8).is_some_and(|first| Some(first) == memory.read_bytes_at(arg(1), 8)))),
        _ => None,
    }
}

#[cfg(test)]
#[path = "strings_tests.rs"]
mod tests;
