//! SHLWAPI's string functions (#1941; KernelBase has most of them too):
//! copying, appending, comparing, spans, trimming, the bounded printf and
//! the conversions between code page and UTF-16. As Windows answered
//! `api1941.c` (testdata/api1941-windows.txt):
//!
//! - StrCmpC, StrCmpIC and their N forms give the difference of the first
//!   units that differ (the terminator taking part), the I forms with
//!   A-Z made lower case first and nothing else; ChrCmpI gives -1, 0 or 1,
//!   case folded as Unicode folds it (é and É are equal).
//! - StrNCat appends `count - 1` characters at most; StrCatBuff fills the
//!   buffer of `size` characters; StrCpyN copies `count - 1` and a NUL
//!   (nothing for 0). Each gives the destination.
//! - StrTrim writes a NUL after the last character kept, then moves what
//!   is left to the front (the rest of the buffer stays as it was).
//! - wnsprintf and wvnsprintf: the length, or with too little room what
//!   fits and a NUL, and -1 (0: nothing written, -1).
//! - SHAnsiToUnicode and SHUnicodeToAnsi: the characters written with the
//!   NUL; cut to the buffer: the buffer's size and
//!   ERROR_INSUFFICIENT_BUFFER. SHAnsiToAnsi and SHUnicodeToUnicode: cut,
//!   0 and no error. A buffer of 0: 0, nothing written.
//! - IsCharSpace: tab to carriage return, the space separators and
//!   U+200B, not U+0085 or U+2028.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{unicode, ApiContext, GuestMemory};

use super::{api, is_wide, read_text_at, release, scratch_wide, set_error, unit, write_text, write_text_at};

const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

/// How many stack slots the variadic ones read (the C convention: the
/// caller takes them off).
const VARIADIC: usize = 16;

pub fn is_cdecl(name: &str) -> bool {
    matches!(name, "wnsprintfA" | "wnsprintfW")
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "StrDupA" | "StrDupW" | "IsCharSpaceA" | "IsCharSpaceW" => 1,
        "StrCpyW" | "StrCatW" | "StrCmpCA" | "StrCmpCW" | "StrCmpICA" | "StrCmpICW" | "StrSpnA" | "StrSpnW" | "StrCSpnA"
        | "StrCSpnW" | "StrCSpnIA" | "StrCSpnIW" | "StrTrimA" | "StrTrimW" | "ChrCmpIA" | "ChrCmpIW" => 2,
        "StrCpyNW" | "StrNCatA" | "StrNCatW" | "StrCatBuffA" | "StrCatBuffW" | "StrCmpNA" | "StrCmpNIA" | "StrCmpNCA"
        | "StrCmpNCW" | "StrCmpNICA" | "StrCmpNICW" | "SHAnsiToUnicode" | "SHUnicodeToAnsi" | "SHAnsiToAnsi"
        | "SHUnicodeToUnicode" => 3,
        "wvnsprintfA" | "wvnsprintfW" => 4,
        "wnsprintfA" | "wnsprintfW" => 3 + VARIADIC,
        _ => return None,
    })
}

/// IsCharSpace's characters (CT_CTYPE1's C1_SPACE as Windows has it).
fn is_space(unit: u16) -> bool {
    matches!(unit, 0x09..=0x0D | 0x20 | 0xA0 | 0x1680 | 0x2000..=0x200B | 0x202F | 0x205F | 0x3000)
}

/// A unit as StrCmpIC folds it: A-Z lower case.
fn ascii_lower(unit: u16) -> u16 {
    if (u16::from(b'A')..=u16::from(b'Z')).contains(&unit) {
        unit + 32
    } else {
        unit
    }
}

/// A unit as ChrCmpI and StrCSpnI fold it (one unit for one).
fn fold(unit: u16) -> u16 {
    let Some(c) = char::from_u32(u32::from(unit)) else { return unit };
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) if (l as u32) < 0x10000 => l as u32 as u16,
        _ => unit,
    }
}

/// The text a comparison compares: UTF-16 units, or an A function's bytes
/// as they are.
fn units_of(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Vec<u16> {
    if wide {
        unicode::read_wstr_at(memory, va)
    } else {
        crate::win32::read_cstr_at(memory, va).iter().map(|&b| u16::from(b)).collect()
    }
}

/// StrCmpC and its kin: the difference at the first unit that differs
/// (of at most `limit`), the terminators taking part.
fn compare(a: &[u16], b: &[u16], limit: usize, fold: fn(u16) -> u16) -> i32 {
    for i in 0..limit {
        let (x, y) = (fold(a.get(i).copied().unwrap_or(0)), fold(b.get(i).copied().unwrap_or(0)));
        if x != y || x == 0 {
            return i32::from(x) - i32::from(y);
        }
    }
    0
}

/// %s and %c are wide in a W printf's format, %S and %C narrow: swapped,
/// for the formatter, which takes an A function's format (as wsprintfW's).
fn swap_wide_specs(format: &[u8]) -> Vec<u8> {
    let mut swapped = Vec::with_capacity(format.len());
    let mut in_spec = false;
    for &b in format {
        if in_spec {
            swapped.push(match b {
                b's' => b'S',
                b'S' => b's',
                b'c' => b'C',
                b'C' => b'c',
                _ => b,
            });
            if b.is_ascii_alphabetic() && !b"hlLIwq".contains(&b) || b == b'%' || !b.is_ascii() {
                in_spec = false;
            }
            continue;
        }
        swapped.push(b);
        in_spec = b == b'%';
    }
    swapped
}

/// What a bounded printf formats: `format`'s text with the arguments in
/// `slots` (the stack's) or from `va_list`, as the process's calling
/// convention passes them: a 64-bit program's 8 bytes each, its strings
/// whole (#2080).
fn format(memory: &mut dyn GuestMemory, format: u64, slots: &[u64], va_list: Option<u64>, wide: bool) -> Vec<u16> {
    let x64 = memory.ptr_size() == 8;
    if wide {
        let text: Vec<u8> = String::from_utf16_lossy(&unicode::read_wstr_at(memory, format)).into_bytes();
        let out = crate::win32::controls::format_printf_slots(memory, &swap_wide_specs(&text), slots, va_list, true, x64);
        String::from_utf8_lossy(&out).encode_utf16().collect()
    } else {
        let text = crate::win32::read_cstr_at(memory, format);
        let out = crate::win32::controls::format_printf_slots(memory, &text, slots, va_list, false, x64);
        out.iter().map(|&b| unicode::cp_unit(unicode::ACP, b)).collect()
    }
}

/// `text` given in a buffer of `size` characters: the length, or what
/// fits and -1.
fn bounded(memory: &mut dyn GuestMemory, buffer: u64, size: u32, text: &[u16], wide: bool) -> u32 {
    if size == 0 {
        return u32::MAX;
    }
    if text.len() < size as usize {
        write_text_at(memory, buffer, text, wide, true);
        return text.len() as u32;
    }
    write_text_at(memory, buffer, &text[..size as usize - 1], wide, true);
    u32::MAX
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    let wide = is_wide(name);
    // A 64-bit program's strings and buffers whole (they may be above
    // 4 GiB), and the destination a function gives back whole (#2080).
    let whole = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let give_back = |value: u64| crate::win32::x64::give_back(ctx, value);
    Some(match name {
        // A copy in LocalAlloc's memory (NULL: NULL).
        "StrDupA" | "StrDupW" => {
            if whole(0) == 0 {
                return Some(0);
            }
            let text = read_text_at(memory, whole(0), wide);
            let size = (text.len() as u32 + 1) * unit(wide);
            let copy = api(ctx, memory,"KERNEL32.dll", "LocalAlloc", &[0, size]);
            if copy != 0 {
                write_text(memory, copy, &text, wide, true);
            }
            copy
        }
        "StrCpyW" => {
            let text = read_text_at(memory, whole(1), true);
            write_text_at(memory, whole(0), &text, true, true);
            give_back(whole(0))
        }
        "StrCatW" => {
            let mut text = read_text_at(memory, whole(0), true);
            text.extend(read_text_at(memory, whole(1), true));
            write_text_at(memory, whole(0), &text, true, true);
            give_back(whole(0))
        }
        // (destination, source, count with the NUL)
        "StrCpyNW" => {
            if args[2] as i32 > 0 {
                let text = read_text_at(memory, whole(1), true);
                let kept = text.len().min(args[2] as usize - 1);
                write_text_at(memory, whole(0), &text[..kept], true, true);
            }
            give_back(whole(0))
        }
        // (front, back, count of the back's characters with a NUL)
        "StrNCatA" | "StrNCatW" | "StrCatBuffA" | "StrCatBuffW" => {
            let mut text = read_text_at(memory, whole(0), wide);
            let more = read_text_at(memory, whole(1), wide);
            let limit = args[2] as i32 as i64;
            let room = if name.starts_with("StrNCat") { limit - 1 } else { limit - 1 - text.len() as i64 };
            if room > 0 {
                text.extend(more.iter().take(room as usize));
                write_text_at(memory, whole(0), &text, wide, true);
            }
            give_back(whole(0))
        }
        // The locale's comparisons, of the W functions.
        "StrCmpNA" | "StrCmpNIA" => {
            let (a, b) = (read_text_at(memory, whole(0), false), read_text_at(memory, whole(1), false));
            let (wa, wb) = (scratch_wide(ctx, memory, &a, 0), scratch_wide(ctx, memory, &b, 0));
            let w = if name == "StrCmpNA" { "StrCmpNW" } else { "StrCmpNIW" };
            let value = api(ctx, memory,"SHLWAPI.dll", w, &[wa, wb, args[2]]);
            release(ctx, wa);
            release(ctx, wb);
            value
        }
        "StrCmpCA" | "StrCmpCW" | "StrCmpICA" | "StrCmpICW" | "StrCmpNCA" | "StrCmpNCW" | "StrCmpNICA" | "StrCmpNICW" => {
            let (a, b) = (units_of(memory, whole(0), wide), units_of(memory, whole(1), wide));
            let limit = if name.starts_with("StrCmpN") { (args[2] as i32).max(0) as usize } else { usize::MAX };
            let folding: fn(u16) -> u16 = if name.contains("IC") { ascii_lower } else { |u| u };
            compare(&a, &b, limit, folding) as u32
        }
        // (first, second): two characters, a code page's as its bytes.
        "ChrCmpIA" | "ChrCmpIW" => {
            let to_unit = |value: u32| if wide { value as u16 } else { unicode::cp_unit(unicode::ACP, value as u8) };
            let (a, b) = (fold(to_unit(args[0])), fold(to_unit(args[1])));
            a.cmp(&b) as i32 as u32
        }
        "IsCharSpaceA" | "IsCharSpaceW" => {
            let unit = if wide { args[0] as u16 } else { unicode::cp_unit(unicode::ACP, args[0] as u8) };
            u32::from(is_space(unit))
        }
        // (text, set): how many characters from the start are (not) in it.
        "StrSpnA" | "StrSpnW" | "StrCSpnA" | "StrCSpnW" | "StrCSpnIA" | "StrCSpnIW" => {
            let insensitive = name.starts_with("StrCSpnI");
            let key = |u: u16| if insensitive { fold(u) } else { u };
            let text = read_text_at(memory, whole(0), wide);
            let set: Vec<u16> = read_text_at(memory, whole(1), wide).into_iter().map(key).collect();
            let wanted = name.starts_with("StrSpn");
            text.iter().take_while(|&&u| set.contains(&key(u)) == wanted).count() as u32
        }
        // (text, characters to trim)
        "StrTrimA" | "StrTrimW" => {
            let text = read_text_at(memory, whole(0), wide);
            let set = read_text_at(memory, whole(1), wide);
            let start = text.iter().take_while(|u| set.contains(u)).count();
            let end = text.len() - text[start..].iter().rev().take_while(|u| set.contains(u)).count();
            if start == 0 && end == text.len() {
                return Some(0);
            }
            let size = u64::from(unit(wide));
            write_text_at(memory, whole(0) + end as u64 * size, &[], wide, true);
            write_text_at(memory, whole(0), &text[start..end], wide, true);
            1
        }
        // (buffer, size in characters, format, va_list)
        "wvnsprintfA" | "wvnsprintfW" => {
            let text = format(memory, whole(2), &[], Some(whole(3)), wide);
            bounded(memory, whole(0), args[1], &text, wide)
        }
        // (buffer, size in characters, format, ...)
        "wnsprintfA" | "wnsprintfW" => {
            let slots: Vec<u64> = (3..args.len()).map(whole).collect();
            let text = format(memory, whole(2), &slots, None, wide);
            bounded(memory, whole(0), args[1], &text, wide)
        }
        // (source, destination, size of the destination in characters)
        "SHAnsiToUnicode" | "SHUnicodeToAnsi" | "SHAnsiToAnsi" | "SHUnicodeToUnicode" => {
            let wide_in = name.starts_with("SHUnicode");
            let wide_out = name.ends_with("Unicode");
            let text = read_text_at(memory, whole(0), wide_in);
            let size = args[2] as i32;
            if size <= 0 {
                return Some(0);
            }
            if text.len() < size as usize {
                write_text_at(memory, whole(1), &text, wide_out, true);
                return Some(text.len() as u32 + 1);
            }
            write_text_at(memory, whole(1), &text[..size as usize - 1], wide_out, true);
            if wide_in == wide_out {
                0
            } else {
                set_error(ctx, ERROR_INSUFFICIENT_BUFFER);
                size as u32
            }
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "shlwapi_str_tests.rs"]
mod tests;
