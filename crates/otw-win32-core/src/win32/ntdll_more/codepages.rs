//! The run-time library's UTF-8, OEM and size conversions and its other
//! counted-string functions, as Windows answered `ntdll2255 str` where
//! the documentation leaves something open:
//!
//! - RtlUTF8ToUnicodeN / RtlUnicodeToUTF8N: with no destination the size
//!   alone. What is no character is U+FFFD and the call's status then
//!   STATUS_SOME_NOT_MAPPED; what does not fit is
//!   STATUS_BUFFER_TOO_SMALL with what does written (half a surrogate
//!   pair too, but no part of a character's UTF-8).
//! - RtlUnicodeToOemN and RtlOemToUnicodeN say STATUS_BUFFER_OVERFLOW
//!   when not all fits, RtlMultiByteToUnicodeN and its like say nothing.
//! - RtlUnicodeToOemN and RtlUnicodeStringTo(Counted)OemString gave the
//!   ANSI code page's bytes (é is 0xE9), on Server 2022 and 2025 alike;
//!   the upper-casing ones and RtlOemToUnicodeN (Server 2025) the OEM
//!   code page's.
//! - The ...ToOemString functions want room for a terminator, the
//!   ...ToCountedOemString ones neither want nor write one; the counted
//!   and the upper-casing OEM ones refuse a character the code page
//!   lacks (STATUS_UNMAPPABLE_CHARACTER). Too little room is
//!   STATUS_BUFFER_OVERFLOW and nothing changes; of
//!   RtlUnicodeStringToUTF8String STATUS_BUFFER_TOO_SMALL, the buffer
//!   holding what fitted.
//! - RtlHashUnicodeString knows algorithm 0 (the default) and 1 (x65599),
//!   the same; another is STATUS_INVALID_PARAMETER and a hash of 0.
//! - RtlIsNameLegalDOS8Dot3 upper-cases the name first (lower case is
//!   legal), gives its OEM form even when it is not legal, and says
//!   whether it has spaces only when it is.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::modern::simple_upper;
use crate::win32::unicode;

const STATUS_SOME_NOT_MAPPED: u32 = 0x107;
const STATUS_INVALID_PARAMETER_2: u32 = 0xC000_00F0;
const STATUS_INVALID_PARAMETER_4: u32 = 0xC000_00F2;
const STATUS_INVALID_PARAMETER_5: u32 = 0xC000_00F3;
const STATUS_UNMAPPABLE_CHARACTER: u32 = 0xC000_0162;
const STATUS_NOT_FOUND: u32 = 0xC000_0225;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "RtlFreeOemString" | "RtlFreeUTF8String" | "RtlDowncaseUnicodeChar" | "RtlxAnsiStringToUnicodeSize"
        | "RtlAnsiStringToUnicodeSize" | "RtlxOemStringToUnicodeSize" | "RtlOemStringToUnicodeSize"
        | "RtlxUnicodeStringToAnsiSize" | "RtlUnicodeStringToAnsiSize" | "RtlxUnicodeStringToOemSize"
        | "RtlUnicodeStringToOemSize" => 1,
        "RtlInitStringEx" | "RtlInitAnsiStringEx" | "RtlInitUTF8String" | "RtlInitUTF8StringEx" | "RtlValidateUnicodeString" => 2,
        "RtlEqualString" | "RtlPrefixString" | "RtlMultiByteToUnicodeSize" | "RtlUnicodeToMultiByteSize"
        | "RtlOemStringToUnicodeString" | "RtlUTF8StringToUnicodeString" | "RtlUnicodeStringToOemString"
        | "RtlUpcaseUnicodeStringToOemString" | "RtlUpcaseUnicodeStringToAnsiString" | "RtlUnicodeStringToCountedOemString"
        | "RtlUpcaseUnicodeStringToCountedOemString" | "RtlUnicodeStringToUTF8String" | "RtlIsNameLegalDOS8Dot3"
        | "RtlIsTextUnicode" => 3,
        "RtlHashUnicodeString" | "RtlFindCharInUnicodeString" => 4,
        "RtlUTF8ToUnicodeN" | "RtlUnicodeToUTF8N" | "RtlUpcaseUnicodeToMultiByteN" | "RtlOemToUnicodeN" | "RtlUnicodeToOemN"
        | "RtlUpcaseUnicodeToOemN" | "RtlCompareUnicodeStrings" => 5,
        _ => return None,
    })
}

/// `bytes` of UTF-8 as UTF-16, and whether all of it was. One U+FFFD for
/// a byte that starts nothing and for a character cut short; a surrogate
/// (measured) and an overlong or too large character (taken to be the
/// same) are one for their first two bytes.
pub fn utf8_to_wide(bytes: &[u8]) -> (Vec<u16>, bool) {
    let mut out = Vec::with_capacity(bytes.len());
    let mut whole = true;
    let mut at = 0;
    while let Some(&lead) = bytes.get(at) {
        let count = match lead {
            0..=0x7F => 1,
            0xC2..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF4 => 4,
            _ => 0,
        };
        let rest = &bytes[at..];
        let good = 1 + rest.iter().skip(1).take(count.max(1) - 1).take_while(|&&b| b & 0xC0 == 0x80).count();
        if let (true, Some(c)) = (good == count, rest.get(..count).and_then(|b| core::str::from_utf8(b).ok()).and_then(|t| t.chars().next())) {
            out.extend_from_slice(c.encode_utf16(&mut [0; 2]));
            at += count;
            continue;
        }
        whole = false;
        out.push(0xFFFD);
        let refused = matches!((lead, rest.get(1)), (0xE0, Some(0x80..=0x9F)) | (0xED, Some(0xA0..=0xBF)) | (0xF0, Some(0x80..=0x8F)) | (0xF4, Some(0x90..=0xBF)));
        at += if refused { 2 } else { good };
    }
    (out, whole)
}

/// `units` as UTF-8, of which at most `room` bytes: the bytes, the bytes
/// all of them take, and whether each was a character.
pub fn wide_to_utf8(units: &[u16], room: usize) -> (Vec<u8>, usize, bool) {
    let (mut out, mut needed, mut whole, mut full) = (Vec::new(), 0, true, false);
    for c in char::decode_utf16(units.iter().copied()) {
        let c = c.unwrap_or_else(|_| {
            whole = false;
            '\u{FFFD}'
        });
        needed += c.len_utf8();
        full |= needed > room;
        if !full {
            out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
        }
    }
    (out, needed, whole)
}

/// RtlHashUnicodeString's x65599.
pub fn x65599(units: &[u16], ignore_case: bool) -> u32 {
    units.iter().fold(0, |hash: u32, &unit| hash.wrapping_mul(65599).wrapping_add(u32::from(if ignore_case { simple_upper(unit) } else { unit })))
}

/// Whether `name` (upper-cased, OEM) is a short name: `None`, or
/// whether it has spaces.
pub fn short_name(name: &[u8]) -> Option<bool> {
    if matches!(name, b"" | b"." | b"..") {
        return Some(false);
    }
    if name.len() > 12 || name.iter().any(|b| *b < 0x20 || b"\"*+,/:;<=>?[\\]|".contains(b)) {
        return None;
    }
    let mut parts = name.split(|&b| b == b'.');
    let base = parts.next().unwrap_or(name);
    let extension = parts.next();
    if parts.next().is_some() || !(1..=8).contains(&base.len()) || extension.is_some_and(|e| !(1..=3).contains(&e.len())) {
        return None;
    }
    Some(name.contains(&b' '))
}

fn units_of(bytes: &[u8]) -> Vec<u16> {
    bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

fn upcase(units: &mut [u16]) {
    units.iter_mut().for_each(|u| *u = simple_upper(*u));
}

/// The bytes of a string function's own code page: OEM for those that
/// upper-case, ANSI for the others (as measured).
fn oem_bytes(units: &[u16], upper: bool) -> Vec<u8> {
    unicode::wide_to_cp(if upper { unicode::OEMCP } else { unicode::ACP }, units)
}

/// RtlUnicodeStringToOemString and its like.
fn string_to_bytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, target: u64, source: u64, allocate: bool) -> u32 {
    let mut units = counted_wide(memory, source);
    let upper = name.starts_with("RtlUpcase");
    if upper {
        upcase(&mut units);
    }
    let utf8 = name == "RtlUnicodeStringToUTF8String";
    let counted_only = name.contains("Counted");
    let checked = counted_only || name == "RtlUpcaseUnicodeStringToOemString";
    let bytes = match name {
        "RtlUnicodeStringToUTF8String" => wide_to_utf8(&units, usize::MAX).0,
        "RtlUpcaseUnicodeStringToAnsiString" => unicode::wide_to_cp(unicode::ACP, &units),
        _ => oem_bytes(&units, upper),
    };
    let size = bytes.len() + usize::from(!counted_only);
    if size > 0xFFFF {
        return STATUS_INVALID_PARAMETER_2;
    }
    let unmapped = checked && units.iter().zip(&bytes).any(|(&unit, &byte)| byte == b'?' && unit != u16::from(b'?'));
    if allocate {
        if unmapped || size == 0 {
            set_counted(memory, target, bytes.len() as u16, 0, 0);
            return if unmapped { STATUS_UNMAPPABLE_CHARACTER } else { STATUS_SUCCESS };
        }
        let buffer = alloc(ctx, size);
        if buffer == 0 {
            return STATUS_NO_MEMORY;
        }
        set_counted(memory, target, bytes.len() as u16, size as u16, u64::from(buffer));
    }
    let (_, maximum, buffer) = counted(memory, target);
    if size > usize::from(maximum) {
        if utf8 {
            let (some, ..) = wide_to_utf8(&units, usize::from(maximum).saturating_sub(1));
            let _ = memory.write_bytes_at(buffer, &some);
            return STATUS_BUFFER_TOO_SMALL;
        }
        return STATUS_BUFFER_OVERFLOW;
    }
    if unmapped {
        return STATUS_UNMAPPABLE_CHARACTER;
    }
    let mut written = bytes;
    write_u16(memory, target, written.len() as u16);
    if !counted_only {
        written.push(0);
    }
    let _ = memory.write_bytes_at(buffer, &written);
    STATUS_SUCCESS
}

/// RtlOemStringToUnicodeString and RtlUTF8StringToUnicodeString.
fn string_to_wide(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u64, units: &[u16], allocate: bool) -> u32 {
    let size = units.len() * 2 + 2;
    if size > 0xFFFF {
        return STATUS_INVALID_PARAMETER_2;
    }
    if allocate {
        let buffer = alloc_wide(ctx, memory, units);
        if buffer == 0 {
            return STATUS_NO_MEMORY;
        }
        set_counted(memory, target, size as u16 - 2, size as u16, u64::from(buffer));
        return STATUS_SUCCESS;
    }
    let (_, maximum, buffer) = counted(memory, target);
    if size > usize::from(maximum) {
        return STATUS_BUFFER_OVERFLOW;
    }
    let mut bytes = wide_bytes(units);
    bytes.extend_from_slice(&[0, 0]);
    let _ = memory.write_bytes_at(buffer, &bytes);
    write_u16(memory, target, size as u16 - 2);
    STATUS_SUCCESS
}

/// The bytes before the terminator, 0xFFFF at most. (A page at a time:
/// what follows the text may not be there.)
fn length_of(memory: &mut dyn GuestMemory, text: u64) -> usize {
    let mut length = 0;
    while length < 0xFFFF {
        let piece = 0x1000 - ((text + length as u64) & 0xFFF) as usize;
        let Some(bytes) = memory.read_bytes_at(text + length as u64, piece) else { break };
        if let Some(end) = bytes.iter().position(|&byte| byte == 0) {
            return (length + end).min(0xFFFF);
        }
        length += piece;
    }
    length.min(0xFFFF)
}

/// The ...N functions' end: `bytes` (what fits) to `target`, their count
/// to `written` (either may be NULL).
fn give(memory: &mut dyn GuestMemory, target: u64, written: u64, bytes: &[u8]) {
    let _ = memory.write_bytes_at(target, bytes);
    if written != 0 {
        let _ = memory.write_u32_at(written, bytes.len() as u32);
    }
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let arg = |i: usize| super::arg(a, i);
    let status = |s: u32| Some(u64::from(s));
    match name {
        "RtlFreeOemString" | "RtlFreeUTF8String" => crate::win32::nt::call(ctx, memory, "RtlFreeAnsiString", a).map(|_| 0),
        "RtlDowncaseUnicodeChar" => {
            let unit = arg(0) as u16;
            let mut lower = char::from_u32(u32::from(unit)).into_iter().flat_map(char::to_lowercase);
            Some(u64::from(match (lower.next(), lower.next()) {
                (Some(c), None) => u16::try_from(u32::from(c)).unwrap_or(unit),
                _ => unit,
            }))
        }
        // (Single-byte code pages: a character a byte, and the terminator.)
        "RtlxAnsiStringToUnicodeSize" | "RtlAnsiStringToUnicodeSize" | "RtlxOemStringToUnicodeSize" | "RtlOemStringToUnicodeSize" => {
            Some(2 * u64::from(read_u16(memory, arg(0))) + 2)
        }
        "RtlxUnicodeStringToAnsiSize" | "RtlUnicodeStringToAnsiSize" | "RtlxUnicodeStringToOemSize" | "RtlUnicodeStringToOemSize" => {
            Some(u64::from(read_u16(memory, arg(0)) / 2) + 1)
        }
        // (&size, source, its bytes)
        "RtlMultiByteToUnicodeSize" | "RtlUnicodeToMultiByteSize" => {
            let bytes = arg(2) as u32;
            let _ = memory.write_u32_at(arg(0), if name == "RtlMultiByteToUnicodeSize" { bytes.wrapping_mul(2) } else { bytes / 2 });
            status(STATUS_SUCCESS)
        }
        // (A longer text is cut by the function that cannot say so.)
        "RtlInitUTF8String" | "RtlInitStringEx" | "RtlInitAnsiStringEx" | "RtlInitUTF8StringEx" => {
            let length = if arg(1) == 0 { 0 } else { length_of(memory, arg(1)) };
            if length >= 0xFFFF && name.ends_with("Ex") {
                return status(STATUS_NAME_TOO_LONG);
            }
            let length = length.min(0xFFFE) as u16;
            set_counted(memory, arg(0), length, if arg(1) == 0 { 0 } else { length + 1 }, arg(1));
            Some(0)
        }
        "RtlValidateUnicodeString" => {
            let (length, maximum, buffer) = if arg(1) == 0 { (0, 0, 0) } else { counted(memory, arg(1)) };
            let good = arg(0) as u32 == 0 && length % 2 == 0 && maximum % 2 == 0 && length <= maximum && (buffer != 0 || maximum == 0);
            status(if good { STATUS_SUCCESS } else { STATUS_INVALID_PARAMETER })
        }
        "RtlEqualString" => {
            let (first, second) = (counted_bytes(memory, arg(0)), counted_bytes(memory, arg(1)));
            Some(u64::from(super::strings::compare(&first, &second, arg(2) as u8 != 0) == 0))
        }
        "RtlPrefixString" => {
            let (prefix, text) = (counted_bytes(memory, arg(0)), counted_bytes(memory, arg(1)));
            Some(u64::from(text.get(..prefix.len()).is_some_and(|start| super::strings::compare(&prefix, start, arg(2) as u8 != 0) == 0)))
        }
        // (first, its characters, second, its characters, ignore case)
        "RtlCompareUnicodeStrings" => {
            let mut read = |at: u64, count: u64| units_of(&memory.read_bytes_at(at, 2 * count.min(0x1000_0000) as usize).unwrap_or_default());
            let (mut first, mut second) = (read(arg(0), arg(1)), read(arg(2), arg(3)));
            if arg(4) as u8 != 0 {
                upcase(&mut first);
                upcase(&mut second);
            }
            let differ = first.iter().zip(&second).find(|(x, y)| x != y).map(|(&x, &y)| i32::from(x) - i32::from(y));
            Some(differ.unwrap_or(first.len() as i32 - second.len() as i32) as i64 as u64)
        }
        // (string, ignore case, algorithm, &hash)
        "RtlHashUnicodeString" => {
            if arg(0) == 0 || arg(3) == 0 {
                return status(STATUS_INVALID_PARAMETER);
            }
            let known = arg(2) as u32 <= 1;
            let hash = if known { x65599(&counted_wide(memory, arg(0)), arg(1) as u8 != 0) } else { 0 };
            let _ = memory.write_u32_at(arg(3), hash);
            status(if known { STATUS_SUCCESS } else { STATUS_INVALID_PARAMETER })
        }
        // (flags, string, characters, &position): 1 from the end, 2 what
        // is none of the characters, 4 in any case. The position is after
        // the character, from the end before it, in bytes.
        "RtlFindCharInUnicodeString" => {
            let flags = arg(0) as u32;
            let (mut text, mut set) = (counted_wide(memory, arg(1)), counted_wide(memory, arg(2)));
            if flags & 4 != 0 {
                upcase(&mut text);
                upcase(&mut set);
            }
            let mut wanted = |unit: &u16| set.contains(unit) != (flags & 2 != 0);
            let found = if flags & 1 != 0 { text.iter().rposition(&mut wanted) } else { text.iter().position(&mut wanted).map(|at| at + 1) };
            write_u16(memory, arg(3), (found.unwrap_or(0) * 2) as u16);
            status(if found.is_some() { STATUS_SUCCESS } else { STATUS_NOT_FOUND })
        }
        // (name, OEM string or NULL, &has spaces or NULL)
        "RtlIsNameLegalDOS8Dot3" => {
            let mut units = counted_wide(memory, arg(0));
            upcase(&mut units);
            let bytes = oem_bytes(&units, true);
            if bytes.len() > 12 {
                return Some(0);
            }
            if arg(1) != 0 {
                let (_, maximum, buffer) = counted(memory, arg(1));
                if bytes.len() > usize::from(maximum) {
                    return Some(0);
                }
                let _ = memory.write_bytes_at(buffer, &bytes);
                write_u16(memory, arg(1), bytes.len() as u16);
            }
            let Some(spaces) = short_name(&bytes) else { return Some(0) };
            if arg(2) != 0 {
                let _ = memory.write_bytes_at(arg(2), &[u8::from(spaces)]);
            }
            Some(1)
        }
        "RtlIsTextUnicode" => Some(u64::from(win32(ctx, memory, "ADVAPI32.dll", "IsTextUnicode", a) as u32 != 0)),
        "RtlOemStringToUnicodeString" => {
            let units = unicode::cp_to_wide(unicode::OEMCP, &counted_bytes(memory, arg(1)));
            status(string_to_wide(ctx, memory, arg(0), &units, arg(2) as u8 != 0))
        }
        "RtlUTF8StringToUnicodeString" => {
            let units = utf8_to_wide(&counted_bytes(memory, arg(1))).0;
            status(string_to_wide(ctx, memory, arg(0), &units, arg(2) as u8 != 0))
        }
        "RtlUnicodeStringToOemString" | "RtlUpcaseUnicodeStringToOemString" | "RtlUpcaseUnicodeStringToAnsiString"
        | "RtlUnicodeStringToCountedOemString" | "RtlUpcaseUnicodeStringToCountedOemString" | "RtlUnicodeStringToUTF8String" => {
            status(string_to_bytes(ctx, memory, name, arg(0), arg(1), arg(2) as u8 != 0))
        }
        // (destination or NULL, its bytes, &written, source, its bytes)
        "RtlUTF8ToUnicodeN" | "RtlUnicodeToUTF8N" => {
            if arg(3) == 0 {
                return status(STATUS_INVALID_PARAMETER_4);
            }
            if arg(0) == 0 && arg(2) == 0 {
                return status(STATUS_INVALID_PARAMETER);
            }
            let source = memory.read_bytes_at(arg(3), arg(4) as u32 as usize).unwrap_or_default();
            let room = if arg(0) == 0 { usize::MAX } else { arg(1) as u32 as usize };
            let (bytes, needed, whole) = if name == "RtlUTF8ToUnicodeN" {
                let (mut units, whole) = utf8_to_wide(&source);
                let needed = units.len() * 2;
                units.truncate(room / 2);
                (wide_bytes(&units), needed, whole)
            } else {
                if arg(0) != 0 && source.len() % 2 != 0 {
                    return status(STATUS_INVALID_PARAMETER_5);
                }
                wide_to_utf8(&units_of(&source), room)
            };
            if arg(0) != 0 {
                give(memory, arg(0), arg(2), &bytes);
            } else {
                let _ = memory.write_u32_at(arg(2), needed as u32);
            }
            status(match (bytes.len() < needed, whole) {
                (true, _) => STATUS_BUFFER_TOO_SMALL,
                (false, false) => STATUS_SOME_NOT_MAPPED,
                (false, true) => STATUS_SUCCESS,
            })
        }
        "RtlOemToUnicodeN" => {
            let source = memory.read_bytes_at(arg(3), arg(4) as u32 as usize).unwrap_or_default();
            let mut units = unicode::cp_to_wide(unicode::OEMCP, &source);
            units.truncate(arg(1) as u32 as usize / 2);
            give(memory, arg(0), arg(2), &wide_bytes(&units));
            status(if units.len() < source.len() { STATUS_BUFFER_OVERFLOW } else { STATUS_SUCCESS })
        }
        "RtlUpcaseUnicodeToMultiByteN" | "RtlUnicodeToOemN" | "RtlUpcaseUnicodeToOemN" => {
            let mut units = units_of(&memory.read_bytes_at(arg(3), arg(4) as u32 as usize).unwrap_or_default());
            let ansi = name == "RtlUpcaseUnicodeToMultiByteN";
            let upper = name != "RtlUnicodeToOemN";
            if upper {
                upcase(&mut units);
            }
            let mut bytes = oem_bytes(&units, upper && !ansi);
            bytes.truncate(arg(1) as u32 as usize);
            give(memory, arg(0), arg(2), &bytes);
            status(if !ansi && bytes.len() < units.len() { STATUS_BUFFER_OVERFLOW } else { STATUS_SUCCESS })
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "codepages_tests.rs"]
mod tests;
