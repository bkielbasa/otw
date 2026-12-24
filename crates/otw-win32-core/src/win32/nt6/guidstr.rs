//! GUIDs read from text (OLE32): `CLSIDFromString`, `IIDFromString`,
//! `CLSIDFromProgID` and `CLSIDFromProgIDEx`, as measured on Windows
//! (`scripts/windows-oracle/com1607.c`, #1607).
//!
//! A string that starts with `{` is read as a GUID field by field, each
//! field written to the caller's GUID once it is whole: Data1 as far as
//! its hex digits go (even none), Data2 and Data3 with the dash after
//! them, Data4's bytes one by one (the second with its dash), then the
//! closing brace and the end are checked. What was read before a mistake
//! stays written. `CLSIDFromString` takes any other text as a ProgID
//! (CLSID_NULL and CO_E_CLASSSTRING when there is none); `IIDFromString`
//! wants exactly 38 characters (E_INVALIDARG, nothing written) and a
//! brace first (CO_E_IIDSTRING). A NULL string is CLSID_NULL for both.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory};

const S_OK: u64 = 0;
const E_INVALIDARG: u64 = 0x8007_0057;
const CO_E_CLASSSTRING: u64 = 0x8004_01F3;
const CO_E_IIDSTRING: u64 = 0x8004_01F4;

pub fn arg_count(name: &str) -> Option<usize> {
    matches!(name, "CLSIDFromString" | "IIDFromString" | "CLSIDFromProgID" | "CLSIDFromProgIDEx" | "IsEqualGUID").then_some(2)
}

pub fn call(_ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    // (guid, guid): whether their 16 bytes are the same. OLE32 exports
    // it beside the header's inline form; Free Pascal (Double Commander)
    // calls the export (#1874).
    if name == "IsEqualGUID" {
        let (x, y) = (memory.read_bytes_at(a[0], 16), memory.read_bytes_at(a[1], 16));
        return Some(u64::from(x.is_some() && x == y));
    }
    let (text, out) = (a[0], a[1]);
    if out == 0 {
        return Some(E_INVALIDARG);
    }
    let text = (text != 0).then(|| read_wide(memory, text));
    let mut write = |at: usize, bytes: &[u8]| {
        let _ = memory.write_bytes_at(out + at as u64, bytes);
    };
    Some(match name {
        "CLSIDFromString" => clsid_from_string(text.as_deref(), &mut write),
        "IIDFromString" => iid_from_string(text.as_deref(), &mut write),
        _ => clsid_from_progid(text.as_deref(), &mut write),
    })
}

/// `CLSIDFromString` of `text` (None: a NULL pointer); `write(offset,
/// bytes)` puts bytes in the caller's GUID.
pub fn clsid_from_string(text: Option<&[u16]>, write: &mut dyn FnMut(usize, &[u8])) -> u64 {
    let Some(text) = text else {
        write(0, &[0; 16]);
        return S_OK;
    };
    match text.first() {
        None => CO_E_CLASSSTRING,
        Some(&brace) if brace == u16::from(b'{') => {
            if parse(text, write) {
                S_OK
            } else {
                CO_E_CLASSSTRING
            }
        }
        Some(_) => match progid(text) {
            Some(guid) => {
                write(0, &guid);
                S_OK
            }
            None => {
                write(0, &[0; 16]);
                CO_E_CLASSSTRING
            }
        },
    }
}

/// `IIDFromString` of `text`, as [`clsid_from_string`].
pub fn iid_from_string(text: Option<&[u16]>, write: &mut dyn FnMut(usize, &[u8])) -> u64 {
    let Some(text) = text else {
        write(0, &[0; 16]);
        return S_OK;
    };
    if text.len() != 38 {
        return E_INVALIDARG;
    }
    if text[0] != u16::from(b'{') {
        return CO_E_IIDSTRING;
    }
    if parse(text, write) {
        S_OK
    } else {
        CO_E_IIDSTRING
    }
}

/// `CLSIDFromProgID` and `CLSIDFromProgIDEx`: the registered class only
/// (a GUID's text is no ProgID); NULL is E_INVALIDARG.
fn clsid_from_progid(text: Option<&[u16]>, write: &mut dyn FnMut(usize, &[u8])) -> u64 {
    let Some(text) = text else {
        return E_INVALIDARG;
    };
    match progid(text) {
        Some(guid) => {
            write(0, &guid);
            S_OK
        }
        None => {
            write(0, &[0; 16]);
            CO_E_CLASSSTRING
        }
    }
}

/// The class a ProgID names: `HKCR\ProgID\CLSID`, or one of the leaves'
/// built-in classes (MSXML's documents).
fn progid(text: &[u16]) -> Option<[u8; 16]> {
    if text.is_empty() {
        return None;
    }
    crate::win32::com::class_of_progid(&String::from_utf16_lossy(text))
}

fn hex(unit: u16) -> Option<u32> {
    char::from_u32(u32::from(unit)).filter(char::is_ascii_hexdigit).and_then(|c| c.to_digit(16))
}

/// Read the GUID in `text` (which starts with a brace), writing each
/// field once whole; whether all of it was right.
fn parse(text: &[u16], write: &mut dyn FnMut(usize, &[u8])) -> bool {
    let at = |i: usize| text.get(i).copied().unwrap_or(0);
    let dash = |i: usize| at(i) == u16::from(b'-');
    // A run of hex digits from `from`: its value and whether all `n` were.
    let digits = |from: usize, n: usize| {
        let mut value = 0u32;
        for i in 0..n {
            match hex(at(from + i)) {
                Some(d) => value = value << 4 | d,
                None => return (value, false),
            }
        }
        (value, true)
    };
    // Data1: written as far as it went.
    let (data1, whole) = digits(1, 8);
    write(0, &data1.to_le_bytes());
    if !whole || !dash(9) {
        return false;
    }
    let (data2, whole) = digits(10, 4);
    if !whole || !dash(14) {
        return false;
    }
    write(4, &(data2 as u16).to_le_bytes());
    let (data3, whole) = digits(15, 4);
    if !whole || !dash(19) {
        return false;
    }
    write(6, &(data3 as u16).to_le_bytes());
    // Data4: two bytes, a dash after the second, then six.
    let starts = [20, 22, 25, 27, 29, 31, 33, 35];
    for (index, &start) in starts.iter().enumerate() {
        let (byte, whole) = digits(start, 2);
        if !whole || (index == 1 && !dash(24)) {
            return false;
        }
        write(8 + index, &[byte as u8]);
    }
    at(37) == u16::from(b'}') && text.len() == 38
}

/// The UTF-16 text at `va` (a 64-bit address), without its terminator.
pub fn read_wide(memory: &mut dyn GuestMemory, va: u64) -> Vec<u16> {
    let mut units = Vec::new();
    while units.len() < 1 << 16 {
        let Some(bytes) = memory.read_bytes_at(va + 2 * units.len() as u64, 2) else {
            break;
        };
        let unit = u16::from_le_bytes([bytes[0], bytes[1]]);
        if unit == 0 {
            break;
        }
        units.push(unit);
    }
    units
}

#[cfg(test)]
#[path = "guidstr_tests.rs"]
mod tests;
