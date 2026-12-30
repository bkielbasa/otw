//! Value types and their data: as `reg add` takes them and `query` and
//! `compare` print them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const NONE: u32 = 0;
const BINARY: u32 = 3;
const DWORD_BIG_ENDIAN: u32 = 5;

/// The types' names, by number.
const TYPES: [&str; 12] = [
    "REG_NONE",
    "REG_SZ",
    "REG_EXPAND_SZ",
    "REG_BINARY",
    "REG_DWORD",
    "REG_DWORD_BIG_ENDIAN",
    "REG_LINK",
    "REG_MULTI_SZ",
    "REG_RESOURCE_LIST",
    "REG_FULL_RESOURCE_DESCRIPTOR",
    "REG_RESOURCE_REQUIREMENTS_LIST",
    "REG_QWORD",
];

/// A type's name (a number without one: `REG_NONE`).
pub(super) fn type_name(kind: u32) -> &'static str {
    TYPES.get(kind as usize).copied().unwrap_or(TYPES[0])
}

/// The type `/t` names: one of those `reg` writes and reads, or a number.
pub(super) fn type_named(text: &str) -> Option<u32> {
    if let Ok(number) = text.parse::<u32>() {
        return Some(number);
    }
    Some(match text.to_ascii_uppercase().as_str() {
        "REG_NONE" => NONE,
        "REG_SZ" => REG_SZ,
        "REG_EXPAND_SZ" => REG_EXPAND_SZ,
        "REG_BINARY" => BINARY,
        "REG_DWORD" | "REG_DWORD_LITTLE_ENDIAN" => REG_DWORD,
        "REG_DWORD_BIG_ENDIAN" => DWORD_BIG_ENDIAN,
        "REG_MULTI_SZ" => REG_MULTI_SZ,
        "REG_QWORD" => REG_QWORD,
        _ => return None,
    })
}

const BAD_NUMBER: &str = "The data of /d is not a valid number.";
const BAD_HEX: &str = "The data of /d is not valid hexadecimal.";
const BAD_STRINGS: &str = "The data of /d has an empty string.";

/// A number of `/d`: decimal, or hexadecimal after `0x`; no sign.
fn number(text: &str) -> Option<u64> {
    let (digits, radix) = match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => (hex, 16),
        None => (text, 10),
    };
    if !digits.bytes().all(|b| (b as char).is_digit(radix)) {
        return None;
    }
    u64::from_str_radix(digits, radix).ok()
}

/// The bytes of hexadecimal digits (an odd count: a 0 before them all).
fn hex_bytes(text: &str) -> Option<Vec<u8>> {
    let mut digits: Vec<u8> = text.chars().map(|c| c.to_digit(16).map(|d| d as u8)).collect::<Option<_>>()?;
    if digits.len() % 2 == 1 {
        digits.insert(0, 0);
    }
    Some(digits.chunks(2).map(|d| d[0] << 4 | d[1]).collect())
}

/// The data `/d` gives a value of type `kind`, as the registry keeps it
/// (strings in UTF-8 with their ends). `separator` divides the strings of
/// a REG_MULTI_SZ (`\0`, two characters, unless `/s` says otherwise).
pub(super) fn parse(kind: u32, text: &str, separator: &str) -> Result<Vec<u8>, &'static str> {
    Ok(match kind {
        REG_SZ | REG_EXPAND_SZ => sz(text.as_bytes()),
        REG_DWORD | DWORD_BIG_ENDIAN => number(text).and_then(|n| u32::try_from(n).ok()).ok_or(BAD_NUMBER)?.to_le_bytes().to_vec(),
        REG_QWORD => number(text).ok_or(BAD_NUMBER)?.to_le_bytes().to_vec(),
        BINARY => hex_bytes(text).ok_or(BAD_HEX)?,
        REG_MULTI_SZ => {
            let mut strings: Vec<&str> = text.split(separator).collect();
            if strings.last() == Some(&"") {
                strings.pop();
            }
            if strings.iter().any(|s| s.is_empty()) {
                return Err(BAD_STRINGS);
            }
            let mut data = Vec::new();
            for string in strings {
                data.extend(sz(string.as_bytes()));
            }
            data.push(0);
            data
        }
        // REG_NONE and types without a form of their own: the text in
        // UTF-16, ended.
        _ => text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect(),
    })
}

/// A string value's text, up to its first end.
pub(super) fn text_of(data: &[u8]) -> String {
    String::from_utf8_lossy(data.split(|&b| b == 0).next().unwrap_or_default()).into_owned()
}

/// A REG_MULTI_SZ's strings.
pub(super) fn strings_of(data: &[u8]) -> Vec<String> {
    let mut strings: Vec<String> = data.split(|&b| b == 0).map(|s| String::from_utf8_lossy(s).into_owned()).collect();
    while strings.last().is_some_and(String::is_empty) {
        strings.pop();
    }
    strings
}

fn hex_text(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02X}")).collect()
}

fn integer(kind: u32, data: &[u8]) -> Option<u64> {
    match (kind, data.len()) {
        (REG_DWORD | DWORD_BIG_ENDIAN, 4) | (REG_QWORD, 8) => {
            let mut bytes = [0; 8];
            bytes[..data.len()].copy_from_slice(data);
            Some(u64::from_le_bytes(bytes))
        }
        _ => None,
    }
}

/// A value's data as `query` and `compare` print it.
pub(super) fn show(value: &Value, separator: &str) -> String {
    if let Some(n) = integer(value.kind, &value.data) {
        return format!("0x{n:x}");
    }
    match value.kind {
        REG_SZ | REG_EXPAND_SZ => text_of(&value.data),
        REG_MULTI_SZ => strings_of(&value.data).join(separator),
        _ => hex_text(&value.data),
    }
}

/// What `query /f ... /d` looks at: a number, in decimal, is matched whole
/// (`/f 42` finds 42, not 4294967295); anything else is the text as it is
/// printed (a REG_MULTI_SZ with `\0` between its strings), matched in part.
pub(super) fn searched(value: &Value) -> (String, bool) {
    match integer(value.kind, &value.data) {
        Some(n) => (n.to_string(), true),
        None => (show(value, "\\0"), false),
    }
}

/// A value's name as printed.
pub(super) fn shown_name(name: &str) -> &str {
    if name.is_empty() {
        "(Default)"
    } else {
        name
    }
}
