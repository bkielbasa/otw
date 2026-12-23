//! Monikers from text and between monikers (OLE32): `MkParseDisplayName`,
//! `MonikerRelativePathTo`, `MonikerCommonPrefixWith` and the file
//! moniker's path relative to another, as measured on Windows
//! (`scripts/windows-oracle/com1607.c`, #1607; `ole1624.c`, #1623).
//!
//! A display name that is an absolute path of something that exists is
//! parsed into a file moniker (`nt6::moniker`), the longest such path
//! before a `!` or the end; `clsid:`, `new:`, `@ProgID` and `ProgID:`
//! names into class, new and the class's own monikers
//! (`moniker_bind::parse_name`). Other names (relative paths, URLs) are
//! MK_E_SYNTAX, as a relative path's is on Windows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory};

const S_OK: u64 = 0;
const E_INVALIDARG: u64 = 0x8007_0057;
const E_OUTOFMEMORY: u64 = 0x8007_000E;
const MK_E_SYNTAX: u64 = 0x8004_01E4;
const MK_E_CANTOPENFILE: u64 = 0x8004_01EA;
const MK_E_UNAVAILABLE: u64 = 0x8004_01E3;
const MK_E_NOPREFIX: u64 = 0x8004_01EE;
const MK_S_HIM: u64 = 0x0004_01E5;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "MonikerCommonPrefixWith" => 3,
        "MkParseDisplayName" | "MkParseDisplayNameEx" | "MonikerRelativePathTo" => 4,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    Some(match name {
        "MkParseDisplayName" | "MkParseDisplayNameEx" => parse(ctx, memory, a[0], a[1], a[2], a[3]),
        // (source, destination, &relative, reserved): the destination
        // itself, MK_S_HIM, whatever the two are; E_INVALIDARG unless
        // `reserved` is TRUE.
        "MonikerRelativePathTo" => {
            if a[2] == 0 {
                return Some(E_INVALIDARG);
            }
            if a[3] as u32 == 0 || a[1] == 0 {
                let _ = put_ptr(memory, a[2], 0);
                return Some(E_INVALIDARG);
            }
            add_ref(ctx, memory, a[1]);
            let _ = put_ptr(memory, a[2], a[1]);
            MK_S_HIM
        }
        // (one, other, &prefix): Windows finds none between file monikers.
        "MonikerCommonPrefixWith" => {
            if a[2] == 0 {
                return Some(E_INVALIDARG);
            }
            let _ = put_ptr(memory, a[2], 0);
            MK_E_NOPREFIX
        }
        _ => return None,
    })
}

fn put_ptr(memory: &mut dyn GuestMemory, at: u64, value: u64) -> Option<()> {
    let size = memory.ptr_size() as usize;
    memory.write_bytes_at(at, &value.to_le_bytes()[..size])
}

fn add_ref(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) {
    super::moniker::add_ref(ctx, memory, object);
}

/// Whether `text` is an absolute path: `X:\` or `\\server`.
fn absolute(text: &[u16]) -> bool {
    let at = |i: usize| text.get(i).copied().unwrap_or(0);
    let letter = char::from_u32(u32::from(at(0))).is_some_and(|c| c.is_ascii_alphabetic());
    (letter && at(1) == u16::from(b':') && at(2) == u16::from(b'\\')) || (at(0) == u16::from(b'\\') && at(1) == u16::from(b'\\'))
}

/// MkParseDisplayName(bind context, name, &eaten, &moniker) (and URLMON's
/// MkParseDisplayNameEx, which answers these names alike).
fn parse(ctx: &ApiContext, memory: &mut dyn GuestMemory, bind: u64, name: u64, eaten: u64, out: u64) -> u64 {
    if bind == 0 || name == 0 || eaten == 0 || out == 0 {
        return E_INVALIDARG;
    }
    let text = super::guidstr::read_wide(memory, name);
    if text.is_empty() {
        return E_INVALIDARG;
    }
    let (hr, used, moniker) = parse_text(ctx, memory, bind, name, &text);
    let _ = memory.write_bytes_at(eaten, &used.to_le_bytes());
    let _ = put_ptr(memory, out, moniker);
    hr
}

/// What a display name parses into: (hr, units eaten, moniker or 0).
pub(super) fn parse_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, bind: u64, name: u64, text: &[u16]) -> (u64, u32, u64) {
    if !absolute(text) {
        // A class, new or ProgID moniker's name (`moniker_bind`).
        return super::moniker_bind::parse_name(ctx, memory, bind, name, text).unwrap_or((MK_E_SYNTAX, 0, 0));
    }
    // The longest part before a '!' or the end that is there.
    let bang = u16::from(b'!');
    let mut ends: Vec<usize> = text.iter().enumerate().filter(|(_, &c)| c == bang).map(|(i, _)| i).collect();
    ends.push(text.len());
    let exists = |end: usize| {
        let path = crate::win32::crt::wide_path(&text[..end]);
        crate::win32::crt::host_path_in(ctx, &path).is_some_and(|host| host.exists())
    };
    let Some(end) = ends.into_iter().rev().find(|&end| exists(end)) else {
        return (MK_E_CANTOPENFILE, 0, 0);
    };
    let moniker = super::moniker::new(ctx, memory, super::moniker::Kind::File { path: text[..end].to_vec(), saved: None });
    if moniker == 0 {
        return (E_OUTOFMEMORY, 0, 0);
    }
    if end == text.len() {
        return (S_OK, end as u32, moniker);
    }
    // The rest is the file's object's to parse: its class first, whose
    // failure (no class, MK_E_INVALIDEXTENSION) Windows returns with the
    // file's moniker; OTW binds no file's object.
    let (result, _) = super::oledata::class_file(ctx, &String::from_utf16_lossy(&text[..end]));
    (if result != S_OK { result } else { MK_E_UNAVAILABLE }, end as u32, moniker)
}

/// The relative path from `from` to `to` (None: nothing shared).
pub fn relative_path(from: &[u16], to: &[u16]) -> Option<Vec<u16>> {
    let from = String::from_utf16_lossy(from);
    let to = String::from_utf16_lossy(to);
    let (a, b): (Vec<&str>, Vec<&str>) = (from.split('\\').collect(), to.split('\\').collect());
    let shared = a.iter().zip(&b).take_while(|(x, y)| x.to_lowercase() == y.to_lowercase()).count();
    if shared == 0 {
        return None;
    }
    let mut parts: Vec<&str> = vec![".."; a.len() - shared];
    parts.extend(&b[shared..]);
    Some(parts.join("\\").encode_utf16().collect())
}

#[cfg(test)]
#[path = "mkparse_tests.rs"]
mod tests;
