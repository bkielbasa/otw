//! NTDLL's character functions (#2489). NTDLL has no locale: whatever
//! `setlocale` a C runtime of the process was given, these answer the
//! same (`ntcrt2489.c`, testdata/ntcrt2489-windows.txt).
//!
//! - `isalpha` and its kin look at the low byte of what they are given,
//!   by the "C" locale's classes (nothing above 7F).
//! - `iswalpha` and its kin know the characters below U+0100, by the
//!   table MSVCRT.DLL has too; `towlower` lowers those alone, `towupper`
//!   raises every character the system does.
//! - `toupper`, `mbstowcs` and `wcstombs` go through the ANSI code page:
//!   a character it lacks is '?'.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{modern::simple_upper, ucrt, unicode, GuestMemory};

pub(super) fn arg_count(name: &str) -> Option<usize> {
    match name {
        "iswctype" => Some(2),
        "mbstowcs" | "wcstombs" => Some(3),
        "__isascii" | "__toascii" | "__iscsym" | "__iscsymf" | "tolower" | "toupper" | "iswascii" | "towlower" | "towupper" => Some(1),
        "isalnum" | "isalpha" | "iscntrl" | "isdigit" | "isgraph" | "islower" | "isprint" | "ispunct" | "isspace" | "isupper"
        | "isxdigit" => Some(1),
        "iswalnum" | "iswalpha" | "iswdigit" | "iswgraph" | "iswlower" | "iswprint" | "iswspace" | "iswxdigit" => Some(1),
        _ => None,
    }
}

const ALPHA: u32 = 0x103;
const DIGIT: u32 = 0x4;
const PUNCT: u32 = 0x10;
const BLANK: u32 = 0x40;

/// The classes `isalpha` (or `iswalpha`) and its kin ask for.
fn mask(class: &str) -> u32 {
    match class {
        "upper" => 0x1,
        "lower" => 0x2,
        "digit" => DIGIT,
        "space" => 0x8,
        "punct" => PUNCT,
        "cntrl" => 0x20,
        "xdigit" => 0x80,
        "alpha" => ALPHA,
        "alnum" => ALPHA | DIGIT,
        "graph" => ALPHA | DIGIT | PUNCT,
        "print" => ALPHA | DIGIT | PUNCT | BLANK,
        _ => 0,
    }
}

/// The classes of a character of the wide table.
fn wide_classes(unit: u16) -> u32 {
    if unit < 0x100 { u32::from(ucrt::crtdata::msvcrt_classes(unit)) } else { 0 }
}

/// The classes of a byte: the "C" locale's, where a letter is upper or
/// lower and no more, and the tab a control character and a space.
fn byte_classes(byte: u8) -> u32 {
    match byte {
        b'\t' => 0x28,
        0..=0x7F => wide_classes(byte.into()) & !0x100,
        _ => 0,
    }
}

/// `toupper`'s: the character raised, if the code page has that one.
fn raised(byte: u8) -> u8 {
    let unit = unicode::cp_to_wide(unicode::ACP, &[byte]).first().copied().unwrap_or(0);
    unicode::cp_byte(unicode::ACP, simple_upper(unit)).unwrap_or(byte)
}

pub(super) fn call(memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let c = arg(0) as u32;
    let (byte, unit) = (c as u8, c as u16);
    let value = match name {
        "__isascii" => u32::from(c < 0x80),
        "__toascii" => c & 0x7F,
        "__iscsym" => u32::from(byte.is_ascii_alphanumeric() || byte == b'_'),
        "__iscsymf" => u32::from(byte.is_ascii_alphabetic() || byte == b'_'),
        // (The rest of what it was given stays: 0x141 gives 0x161.)
        "tolower" => if byte.is_ascii_uppercase() { c.wrapping_add(0x20) } else { c },
        "toupper" => raised(byte).into(),
        "iswascii" => u32::from(unit < 0x80),
        "iswctype" => wide_classes(unit) & arg(1) as u32,
        "towlower" => match unit {
            0x41..=0x5A | 0xC0..=0xD6 | 0xD8..=0xDE => u32::from(unit) + 0x20,
            _ => unit.into(),
        },
        "towupper" => simple_upper(unit).into(),
        "mbstowcs" => return Some(mbstowcs(memory, arg(0), arg(1), arg(2))),
        "wcstombs" => return Some(wcstombs(memory, arg(0), arg(1), arg(2))),
        _ => match name.strip_prefix("isw") {
            Some(class) => wide_classes(unit) & mask(class),
            None => byte_classes(byte) & mask(name.strip_prefix("is")?),
        },
    };
    Some(value.into())
}

/// How many of `length` characters fit, and whether a NUL does too.
fn room(length: usize, most: u64) -> (usize, bool) {
    let most = usize::try_from(most).unwrap_or(usize::MAX);
    (length.min(most), length < most)
}

fn mbstowcs(memory: &mut dyn GuestMemory, to: u64, from: u64, most: u64) -> u64 {
    let bytes = ucrt::cstr(memory, from);
    if to == 0 {
        return bytes.len() as u64;
    }
    let (count, ended) = room(bytes.len(), most);
    let mut units = unicode::cp_to_wide(unicode::ACP, &bytes[..count]);
    if ended {
        units.push(0);
    }
    let _ = memory.write_bytes_at(to, &units.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>());
    count as u64
}

fn wcstombs(memory: &mut dyn GuestMemory, to: u64, from: u64, most: u64) -> u64 {
    let units = ucrt::wstr(memory, from);
    if to == 0 {
        return units.len() as u64;
    }
    let (count, ended) = room(units.len(), most);
    let mut bytes = unicode::wide_to_cp(unicode::ACP, &units[..count]);
    if ended {
        bytes.push(0);
    }
    let _ = memory.write_bytes_at(to, &bytes);
    count as u64
}
