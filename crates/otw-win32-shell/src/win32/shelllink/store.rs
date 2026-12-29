//! The shell link's IPropertyStore (#2868): Inno Setup gives a shortcut its
//! AppUserModelID, toast activator and pinning flags through it, then saves
//! the link. As Windows answered (scripts/windows-oracle/lnk2868.c,
//! testdata lnk2868-windows-x64.txt): a value keeps the type it was set
//! with; a missing one is VT_EMPTY; an index past the count is
//! E_INVALIDARG; a link loaded without write access (STGM_READ) refuses
//! SetValue and Commit; saving writes the values, Commit or not.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::ShellLinks;
use crate::win32::lnk::props::{self, Property};
use crate::win32::nt6::typeinfo::{read_ptr, wide_at, write_ptr};
use crate::win32::{unicode, ApiContext, GuestMemory};

const S_OK: u32 = 0;
const E_INVALIDARG: u32 = 0x8007_0057;
const E_POINTER: u32 = 0x8000_4003;
const E_OUTOFMEMORY: u32 = 0x8007_000E;
const STG_E_ACCESSDENIED: u32 = 0x8003_0005;

/// The methods after IUnknown's.
pub(super) fn arg_count(method: &str) -> Option<usize> {
    Some(match method {
        "Commit" => 1,
        "GetCount" => 2,
        "GetAt" | "GetValue" | "SetValue" => 3,
        _ => return None,
    })
}

/// PROPERTYKEY { fmtid; pid }.
fn key_at(memory: &mut dyn GuestMemory, va: u64) -> Option<([u8; 16], u32)> {
    let bytes = memory.read_bytes_at(va, 20)?;
    Some((bytes[..16].try_into().ok()?, u32::from_le_bytes(bytes[16..20].try_into().ok()?)))
}

/// The bytes of a PROPVARIANT: its union at 8, two pointers wide at most.
fn variant_size(memory: &dyn GuestMemory) -> usize {
    8 + 2 * memory.ptr_size() as usize
}

/// A PROPVARIANT's value as the file holds it; None for a type not kept (a
/// vector, a blob, an interface).
fn read_variant(memory: &mut dyn GuestMemory, va: u64) -> Option<(u16, Vec<u8>)> {
    let head = memory.read_bytes_at(va, 2)?;
    let vt = u16::from_le_bytes([head[0], head[1]]);
    if let Some(size) = props::scalar_size(vt).filter(|_| vt != props::VT_CLSID) {
        return Some((vt, memory.read_bytes_at(va + 8, size).unwrap_or_default()));
    }
    let pointer = read_ptr(memory, va + 8);
    let payload = match vt {
        props::VT_CLSID => memory.read_bytes_at(pointer, 16)?,
        props::VT_LPWSTR | props::VT_BSTR => {
            let text = if pointer == 0 { String::new() } else { wide_at(memory, pointer) };
            let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
            props::string_payload(vt, &bytes)
        }
        props::VT_LPSTR => {
            let text = super::string(memory, pointer, false);
            props::string_payload(vt, &[unicode::string_to_cp(&text), vec![0]].concat())
        }
        _ => return None,
    };
    Some((vt, payload))
}

/// Write `value` (None: VT_EMPTY) as a PROPVARIANT the caller clears: a
/// string or CLSID in memory of its own.
fn write_variant(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64, value: Option<&Property>) -> u32 {
    let size = variant_size(memory);
    let _ = memory.write_bytes_at(va, &vec![0; size]);
    let Some(value) = value else { return S_OK };
    let pointer = match value.vt {
        props::VT_BSTR => {
            let bstr = crate::win32::ole::bstr_from(ctx, memory, &value.text().unwrap_or_default());
            if bstr == 0 {
                return E_OUTOFMEMORY;
            }
            Some(bstr)
        }
        props::VT_LPWSTR | props::VT_LPSTR | props::VT_CLSID => {
            let bytes = if value.vt == props::VT_CLSID { &value.payload[..] } else { props::string_bytes(value.vt, &value.payload).unwrap_or(&[0, 0]) };
            let Some(block) = ctx.shared.borrow_mut().heap.alloc(bytes.len().max(2) as u32) else { return E_OUTOFMEMORY };
            let _ = memory.write_bytes(block, bytes);
            Some(block)
        }
        _ => None,
    };
    let _ = memory.write_bytes_at(va, &value.vt.to_le_bytes());
    match pointer {
        Some(block) => write_ptr(memory, va + 8, u64::from(block)),
        // (A type not decoded is read back as it is, what fits.)
        None => {
            let _ = memory.write_bytes_at(va + 8, &value.payload[..value.payload.len().min(size - 8)]);
        }
    }
    S_OK
}

/// A method of the link `object`'s store; `w` the call's arguments whole.
pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, method: &str, w: &[u64]) -> Option<u32> {
    let (properties, read_only) = {
        let shared = ctx.shared.borrow();
        let entry = shared.ext.get::<ShellLinks>().get(&object)?;
        (entry.link.properties.clone(), entry.read_only)
    };
    Some(match method {
        "GetCount" => {
            if w[1] == 0 {
                return Some(E_POINTER);
            }
            let _ = memory.write_bytes_at(w[1], &(properties.len() as u32).to_le_bytes());
            S_OK
        }
        "GetAt" => {
            if w[2] == 0 {
                return Some(E_POINTER);
            }
            let property = properties.get(w[1] as u32 as usize);
            let mut key = [0u8; 20];
            if let Some(p) = property {
                key[..16].copy_from_slice(&p.fmtid);
                key[16..].copy_from_slice(&p.pid.to_le_bytes());
            }
            let _ = memory.write_bytes_at(w[2], &key);
            if property.is_some() { S_OK } else { E_INVALIDARG }
        }
        "GetValue" => {
            let key = key_at(memory, w[1]);
            let Some((fmtid, pid)) = key.filter(|_| w[2] != 0) else { return Some(E_POINTER) };
            write_variant(ctx, memory, w[2], properties.iter().find(|p| p.fmtid == fmtid && p.pid == pid))
        }
        "SetValue" => {
            let key = key_at(memory, w[1]);
            let Some((fmtid, pid)) = key.filter(|_| w[2] != 0) else { return Some(E_POINTER) };
            if read_only {
                return Some(STG_E_ACCESSDENIED);
            }
            let Some((vt, payload)) = read_variant(memory, w[2]) else { return Some(E_INVALIDARG) };
            let property = Property { fmtid, pid, vt, payload };
            let mut shared = ctx.shared.borrow_mut();
            let entry = shared.ext.get_mut::<ShellLinks>().get_mut(&object)?;
            match entry.link.properties.iter_mut().find(|p| p.fmtid == fmtid && p.pid == pid) {
                Some(old) => *old = property,
                None => entry.link.properties.push(property),
            }
            entry.dirty = true;
            S_OK
        }
        "Commit" if read_only => STG_E_ACCESSDENIED,
        "Commit" => S_OK,
        _ => return None,
    })
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
