//! A moniker's IPersistStream::Save and Load (#1623), byte for byte as
//! Windows writes them (`ole1624.c`, the `save=` of the `mkinfo` lines):
//!
//! - item: the delimiter, then the item, each a DWORD count and the ANSI
//!   text with its NUL, followed by the UTF-16 text (no NUL) when ANSI
//!   loses some of it (a NULL one: a count of 0);
//! - file: a WORD count of the `..\` it starts with, a DWORD count and the
//!   rest of the path in ANSI with its NUL, 0xDEADFFFF, 20 zero bytes, and
//!   a DWORD count of what follows: 0, or (when ANSI loses some of it or
//!   it ends in `\`) a DWORD byte count, the WORD 3 and the path in UTF-16;
//! - anti: its DWORD count; class: the CLSID and a DWORD 0 (no data);
//! - new: the CLSID, a DWORD byte count, the name in UTF-16, a DWORD 0;
//! - composite: a DWORD count of parts, each its CLSID and its own Save;
//! - pointer: E_NOTIMPL.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::moniker::*;
use super::typeinfo::call_method;
use crate::win32::{ApiContext, GuestMemory};

const STG_E_READFAULT: u64 = 0x8003_001E;
const ANSI: u32 = 1252;

/// UTF-16 as the ANSI bytes Windows writes (best fit), and whether they
/// say all of it.
fn ansi(text: &[u16]) -> (Vec<u8>, bool) {
    let bytes = crate::win32::unicode::wide_to_cp(ANSI, text);
    let whole = crate::win32::unicode::cp_to_wide(ANSI, &bytes) == text;
    (bytes, whole)
}

fn dword(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

/// An item moniker's text field.
fn item_field(out: &mut Vec<u8>, text: &Option<Vec<u16>>) {
    let Some(text) = text else {
        dword(out, 0);
        return;
    };
    let (mut bytes, whole) = ansi(text);
    bytes.push(0);
    if !whole {
        bytes.extend(text.iter().flat_map(|u| u.to_le_bytes()));
    }
    dword(out, bytes.len() as u32);
    out.extend(bytes);
}

/// The bytes a moniker of OTW's of `kind` saves as (not a composite's or a
/// pointer moniker's).
pub fn bytes_of(kind: &Kind) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    match kind {
        Kind::Item { delim, item } => {
            item_field(&mut out, delim);
            item_field(&mut out, item);
        }
        Kind::Anti(count) => dword(&mut out, *count),
        Kind::Class(clsid) => {
            out.extend_from_slice(clsid);
            dword(&mut out, 0);
        }
        Kind::New { clsid, name } => {
            out.extend_from_slice(clsid);
            dword(&mut out, 2 * name.len() as u32);
            out.extend(name.iter().flat_map(|u| u.to_le_bytes()));
            dword(&mut out, 0);
        }
        Kind::File { path, .. } => {
            let (count, rest) = split_anti(path);
            out.extend_from_slice(&count.to_le_bytes());
            let (mut bytes, whole) = ansi(rest);
            bytes.push(0);
            dword(&mut out, bytes.len() as u32);
            out.extend(bytes);
            dword(&mut out, 0xDEAD_FFFF);
            out.extend_from_slice(&[0; 20]);
            if whole && rest.last() != Some(&u16::from(b'\\')) {
                dword(&mut out, 0);
            } else {
                let wide: Vec<u8> = rest.iter().flat_map(|u| u.to_le_bytes()).collect();
                dword(&mut out, wide.len() as u32 + 6);
                dword(&mut out, wide.len() as u32);
                out.extend_from_slice(&3u16.to_le_bytes());
                out.extend(wide);
            }
        }
        Kind::Pointer(_) | Kind::Composite(_) => return None,
    }
    Some(out)
}

/// IStream::Write of `bytes`.
fn write(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64, bytes: &[u8]) -> u64 {
    let at = guest_bytes(ctx, memory, bytes);
    if at == 0 {
        return E_OUTOFMEMORY;
    }
    let hr = call_method(memory, stream, 4, &[at, bytes.len() as u64, 0]).map_or(E_NOTIMPL, |hr| hr & 0xFFFF_FFFF);
    free(ctx, at);
    hr
}

/// IMoniker::Save(stream, clear dirty).
pub(super) fn save(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, stream: u64, clear: bool) -> u64 {
    if stream == 0 {
        return E_INVALIDARG;
    }
    let Some(kind) = kind_of(ctx, this) else { return E_UNEXPECTED };
    match kind {
        Kind::Pointer(_) => E_NOTIMPL,
        Kind::Composite(parts) => {
            let hr = write(ctx, memory, stream, &(parts.len() as u32).to_le_bytes());
            if hr != S_OK {
                return hr;
            }
            for part in parts {
                let hr = save_part(ctx, memory, part, stream, clear);
                if hr != S_OK {
                    return hr;
                }
            }
            S_OK
        }
        kind => {
            let Some(bytes) = bytes_of(&kind) else { return E_NOTIMPL };
            let hr = write(ctx, memory, stream, &bytes);
            if let (S_OK, Kind::File { path, .. }) = (hr, kind) {
                set_kind(ctx, this, Kind::File { path, saved: Some(bytes.len() as u32) });
            }
            hr
        }
    }
}

/// A composite's part: its CLSID (GetClassID) and its Save.
fn save_part(ctx: &ApiContext, memory: &mut dyn GuestMemory, part: u64, stream: u64, clear: bool) -> u64 {
    let Some(at) = ctx.shared.borrow_mut().heap.alloc(16) else { return E_OUTOFMEMORY };
    let at = u64::from(at);
    let hr = method_or_ours(ctx, memory, part, 3, &[at]);
    let clsid = guid_at(memory, at);
    free(ctx, at);
    if hr != S_OK {
        return hr;
    }
    let hr = write(ctx, memory, stream, &clsid);
    if hr != S_OK {
        return hr;
    }
    method_or_ours(ctx, memory, part, 6, &[stream, u64::from(clear)])
}

/// IStream::Read of `count` bytes (STG_E_READFAULT short of them).
pub(super) fn read(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64, count: usize) -> Result<Vec<u8>, u64> {
    if count == 0 {
        return Ok(Vec::new());
    }
    let Some(at) = ctx.shared.borrow_mut().heap.alloc(count as u32 + 4) else { return Err(E_OUTOFMEMORY) };
    let at = u64::from(at);
    let _ = memory.write_bytes_at(at + count as u64, &[0; 4]);
    let hr = call_method(memory, stream, 3, &[at, count as u64, at + count as u64]).map_or(E_NOTIMPL, |hr| hr & 0xFFFF_FFFF);
    let got = memory.read_bytes_at(at + count as u64, 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])) as usize;
    let bytes = memory.read_bytes_at(at, count.min(got)).unwrap_or_default();
    free(ctx, at);
    if hr != S_OK && hr != S_FALSE {
        return Err(hr);
    }
    if got < count {
        return Err(STG_E_READFAULT);
    }
    Ok(bytes)
}

fn read_dword(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64) -> Result<u32, u64> {
    let b = read(ctx, memory, stream, 4)?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// An item moniker's text field: the ANSI text, or the UTF-16 after it.
fn read_item_field(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64) -> Result<Option<Vec<u16>>, u64> {
    let count = read_dword(ctx, memory, stream)? as usize;
    if count == 0 {
        return Ok(None);
    }
    let bytes = read(ctx, memory, stream, count)?;
    let nul = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let tail = &bytes[(nul + 1).min(bytes.len())..];
    Ok(Some(if tail.len() >= 2 {
        tail.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
    } else {
        crate::win32::unicode::cp_to_wide(ANSI, &bytes[..nul])
    }))
}

/// What a moniker of the system class `clsid` loads from the stream.
fn read_kind(ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid: &[u8; 16], stream: u64) -> Result<Kind, u64> {
    Ok(match Kind::empty_of(clsid).ok_or(E_UNEXPECTED)? {
        Kind::Item { .. } => {
            let delim = read_item_field(ctx, memory, stream)?;
            let item = read_item_field(ctx, memory, stream)?;
            Kind::Item { delim, item }
        }
        Kind::Anti(_) => Kind::Anti(read_dword(ctx, memory, stream)?),
        Kind::Class(_) => {
            let clsid = read(ctx, memory, stream, 16)?;
            let extra = read_dword(ctx, memory, stream)? as usize;
            read(ctx, memory, stream, extra)?;
            Kind::Class(clsid.try_into().unwrap_or([0; 16]))
        }
        Kind::New { .. } => {
            let clsid = read(ctx, memory, stream, 16)?;
            let count = read_dword(ctx, memory, stream)? as usize;
            let name = read(ctx, memory, stream, count)?;
            read_dword(ctx, memory, stream)?;
            Kind::New { clsid: clsid.try_into().unwrap_or([0; 16]), name: name.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect() }
        }
        Kind::File { .. } => {
            let anti = read(ctx, memory, stream, 2)?;
            let anti = u16::from_le_bytes([anti[0], anti[1]]);
            let count = read_dword(ctx, memory, stream)? as usize;
            let bytes = read(ctx, memory, stream, count)?;
            let nul = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
            let mut rest = crate::win32::unicode::cp_to_wide(ANSI, &bytes[..nul]);
            read(ctx, memory, stream, 24)?;
            let extra = read_dword(ctx, memory, stream)? as usize;
            if extra >= 6 {
                let wide = read(ctx, memory, stream, extra)?;
                rest = wide[6..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            }
            let mut path: Vec<u16> = "..\\".repeat(anti as usize).encode_utf16().collect();
            path.extend(rest);
            Kind::File { path, saved: None }
        }
        Kind::Composite(_) => {
            let count = read_dword(ctx, memory, stream)?;
            let mut parts = Vec::new();
            for _ in 0..count.min(1024) {
                match load_part(ctx, memory, stream) {
                    Ok(part) => parts.push(part),
                    Err(hr) => {
                        for part in parts {
                            release(ctx, memory, part);
                        }
                        return Err(hr);
                    }
                }
            }
            Kind::Composite(parts)
        }
        Kind::Pointer(_) => return Err(E_NOTIMPL),
    })
}

/// A composite's part: its CLSID, then a moniker of that class loaded (a
/// system moniker of OTW's; another class's made with CoCreateInstance
/// and loaded through its IPersistStream).
fn load_part(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64) -> Result<u64, u64> {
    let clsid: [u8; 16] = read(ctx, memory, stream, 16)?.try_into().unwrap_or([0; 16]);
    if Kind::empty_of(&clsid).is_some() {
        let kind = read_kind(ctx, memory, &clsid, stream)?;
        let moniker = new(ctx, memory, kind);
        return if moniker == 0 { Err(E_OUTOFMEMORY) } else { Ok(moniker) };
    }
    const IID_IMONIKER: [u8; 16] = [0x0F, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
    let Some(at) = ctx.shared.borrow_mut().heap.alloc(24) else { return Err(E_OUTOFMEMORY) };
    let at = u64::from(at);
    let _ = memory.write_bytes_at(at, &IID_IMONIKER);
    super::typeinfo::write_ptr(memory, at + 16, 0);
    let hr = u64::from(crate::win32::com::create_instance(ctx, memory, &clsid, 0, at, at + 16));
    let moniker = super::typeinfo::read_ptr(memory, at + 16);
    free(ctx, at);
    if hr != S_OK || moniker == 0 {
        return Err(if hr == S_OK { E_NOINTERFACE } else { hr });
    }
    let hr = call_method(memory, moniker, 5, &[stream]).map_or(E_NOTIMPL, |hr| hr & 0xFFFF_FFFF);
    if hr != S_OK {
        let _ = call_method(memory, moniker, 2, &[]);
        return Err(hr);
    }
    Ok(moniker)
}

/// IMoniker::Load(stream): this moniker's kind, its contents read.
pub(super) fn load(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, stream: u64) -> u64 {
    if stream == 0 {
        return E_INVALIDARG;
    }
    let Some(kind) = kind_of(ctx, this) else { return E_UNEXPECTED };
    match read_kind(ctx, memory, &kind.clsid(), stream) {
        Ok(loaded) => {
            if let Kind::Composite(old) = kind {
                for part in old {
                    release(ctx, memory, part);
                }
            }
            set_kind(ctx, this, loaded);
            S_OK
        }
        Err(hr) => hr,
    }
}
