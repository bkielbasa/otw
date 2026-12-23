//! Monikers from text and between monikers (OLE32): `MkParseDisplayName`,
//! `MonikerRelativePathTo`, `MonikerCommonPrefixWith` and the file
//! moniker's `RelativePathTo`, as measured on Windows
//! (`scripts/windows-oracle/com1607.c`, #1607).
//!
//! OTW's monikers are file monikers (`ole::CreateFileMoniker`): a display
//! name that is an absolute path of something that exists is parsed into
//! one, the longest such path before a `!` or the end. Windows' other
//! kinds (class monikers of `clsid:`, `@ProgID`, URLs) are not made here:
//! their names are MK_E_SYNTAX, as a relative path's are on Windows.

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
        "MonikerCommonPrefixWith" | "Moniker_RelativePathTo" => 3,
        "MkParseDisplayName" | "MonikerRelativePathTo" => 4,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    Some(match name {
        "MkParseDisplayName" => parse(ctx, memory, a[0], a[1], a[2], a[3]),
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
            add_ref(memory, a[1]);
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
        "Moniker_RelativePathTo" => relative_path_to(ctx, memory, a[0], a[1], a[2]),
        _ => return None,
    })
}

fn put_ptr(memory: &mut dyn GuestMemory, at: u64, value: u64) -> Option<()> {
    let size = memory.ptr_size() as usize;
    memory.write_bytes_at(at, &value.to_le_bytes()[..size])
}

fn ptr(memory: &mut dyn GuestMemory, at: u64) -> u64 {
    let size = memory.ptr_size() as usize;
    let mut bytes = [0u8; 8];
    if let Some(read) = memory.read_bytes_at(at, size) {
        bytes[..size].copy_from_slice(&read);
    }
    u64::from_le_bytes(bytes)
}

fn add_ref(memory: &mut dyn GuestMemory, object: u64) {
    let size = u64::from(memory.ptr_size());
    let vtable = ptr(memory, object);
    let function = ptr(memory, vtable + size);
    let _ = memory.call_guest_at(function, &[object]);
}

/// A new file moniker of `path` (CreateFileMoniker): the object, or 0.
fn file_moniker(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &[u16]) -> u32 {
    let size = path.len() as u32 * 2 + 2;
    let Some(at) = ctx.shared.borrow_mut().heap.alloc(size + 8) else {
        return 0;
    };
    let wide: Vec<u8> = path.iter().copied().chain([0]).flat_map(u16::to_le_bytes).collect();
    let _ = memory.write_bytes(at, &wide);
    let _ = memory.write_ptr(at + size, 0);
    super::win32(ctx, memory, "ole32.dll", "CreateFileMoniker", &[at, at + size]);
    let moniker = memory.read_ptr(at + size).unwrap_or(0) as u32;
    ctx.shared.borrow_mut().heap.free(at);
    moniker
}

/// The path a file moniker holds (after its vtable pointer).
pub fn moniker_path(memory: &mut dyn GuestMemory, moniker: u64) -> Vec<u16> {
    let path = memory.read_u32((moniker + u64::from(memory.ptr_size())) as u32).unwrap_or(0);
    if path == 0 {
        return Vec::new();
    }
    super::guidstr::read_wide(memory, u64::from(path))
}

/// Whether `text` is an absolute path: `X:\` or `\\server`.
fn absolute(text: &[u16]) -> bool {
    let at = |i: usize| text.get(i).copied().unwrap_or(0);
    let letter = char::from_u32(u32::from(at(0))).is_some_and(|c| c.is_ascii_alphabetic());
    (letter && at(1) == u16::from(b':') && at(2) == u16::from(b'\\')) || (at(0) == u16::from(b'\\') && at(1) == u16::from(b'\\'))
}

/// MkParseDisplayName(bind context, name, &eaten, &moniker).
fn parse(ctx: &ApiContext, memory: &mut dyn GuestMemory, bind: u64, name: u64, eaten: u64, out: u64) -> u64 {
    if bind == 0 || name == 0 || eaten == 0 || out == 0 {
        return E_INVALIDARG;
    }
    let text = super::guidstr::read_wide(memory, name);
    if text.is_empty() {
        return E_INVALIDARG;
    }
    let _ = memory.write_bytes_at(eaten, &[0; 4]);
    let _ = put_ptr(memory, out, 0);
    if !absolute(&text) {
        return MK_E_SYNTAX;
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
        return MK_E_CANTOPENFILE;
    };
    let moniker = file_moniker(ctx, memory, &text[..end]);
    if moniker == 0 {
        return E_OUTOFMEMORY;
    }
    let _ = memory.write_bytes_at(eaten, &(end as u32).to_le_bytes());
    let _ = put_ptr(memory, out, u64::from(moniker));
    if end == text.len() {
        return S_OK;
    }
    // The rest is the file's object's to parse: its class first, whose
    // failure (no class, MK_E_INVALIDEXTENSION) Windows returns with the
    // file's moniker; OTW binds no file's object.
    let (result, _) = super::oledata::class_file(ctx, &String::from_utf16_lossy(&text[..end]));
    if result != S_OK {
        result
    } else {
        MK_E_UNAVAILABLE
    }
}

/// IMoniker::RelativePathTo of a file moniker (this, other, &relative):
/// the path from this one's to the other's, `..\` for each of this one's
/// components (its file's too) past what the two share; the other itself
/// (MK_S_HIM) when they share nothing or it is no file moniker.
fn relative_path_to(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, other: u64, out: u64) -> u64 {
    if out == 0 || other == 0 {
        return E_INVALIDARG;
    }
    let _ = put_ptr(memory, out, 0);
    let him = |memory: &mut dyn GuestMemory| {
        add_ref(memory, other);
        let _ = put_ptr(memory, out, other);
        MK_S_HIM
    };
    // A file moniker of OTW's own (`ole::com_object`): its vtable right
    // after its path, the same methods as this one's.
    let size = u64::from(memory.ptr_size());
    let ours = |memory: &mut dyn GuestMemory, object: u64| ptr(memory, object) == object + size + 4;
    let methods = |memory: &mut dyn GuestMemory, object: u64| {
        let vtable = ptr(memory, object);
        (0..4).map(|slot| ptr(memory, vtable + slot * size)).collect::<Vec<u64>>()
    };
    if !ours(memory, other) || !ours(memory, this) || methods(memory, this) != methods(memory, other) {
        return him(memory);
    }
    let (from, to) = (moniker_path(memory, this), moniker_path(memory, other));
    match relative_path(&from, &to) {
        Some(path) => {
            let moniker = file_moniker(ctx, memory, &path);
            if moniker == 0 {
                return E_OUTOFMEMORY;
            }
            let _ = put_ptr(memory, out, u64::from(moniker));
            S_OK
        }
        None => him(memory),
    }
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
