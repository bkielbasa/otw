//! SHLWAPI's `StrRetToBufW`: the text of a `STRRET` (what a shell
//! folder's GetDisplayNameOf gives), as measured on Windows Server 2025
//! (`scripts/windows-oracle/dc1913.c`, run 51602372777, x86 and x64 alike;
//! Double Commander, #1913):
//!
//! - `STRRET_WSTR`: the string, which is then freed (CoTaskMemFree); one
//!   that does not fit is E_NOT_SUFFICIENT_BUFFER and an empty buffer.
//! - `STRRET_CSTR` (the ANSI text in the structure) and `STRRET_OFFSET`
//!   (ANSI text that far into the item ID list): as much as fits, S_OK.
//! - Another kind: E_FAIL, an empty buffer. A size of 0: E_INVALIDARG and
//!   the buffer untouched.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::{ApiContext, GuestMemory};

const S_OK: u32 = 0;
const E_FAIL: u32 = 0x8000_4005;
const E_INVALIDARG: u32 = 0x8007_0057;
const E_OUTOFMEMORY: u32 = 0x8007_000E;
/// HRESULT_FROM_WIN32(ERROR_INSUFFICIENT_BUFFER).
const E_NOT_SUFFICIENT_BUFFER: u32 = 0x8007_007A;
const STRRET_WSTR: u32 = 0;
const STRRET_OFFSET: u32 = 1;
const STRRET_CSTR: u32 = 2;

/// An ANSI string at a whole address.
fn ansi_at(memory: &mut dyn GuestMemory, va: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while out.len() < 0x1_0000 {
        let Some(chunk) = memory.read_bytes_at(va + out.len() as u64, 64) else { break };
        match chunk.iter().position(|&b| b == 0) {
            Some(end) => {
                out.extend_from_slice(&chunk[..end]);
                return out;
            }
            None => out.extend_from_slice(&chunk),
        }
    }
    out
}

fn write_text(memory: &mut dyn GuestMemory, buffer: u64, units: &[u16]) {
    let bytes: Vec<u8> = units.iter().chain([&0]).flat_map(|u| u.to_le_bytes()).collect();
    let _ = memory.write_bytes_at(buffer, &bytes);
}

/// StrRetToBufW(strret, item, buffer, size in characters).
pub fn to_buf_w(ctx: &ApiContext, memory: &mut dyn GuestMemory, strret: u64, item: u64, buffer: u64, size: u32) -> u32 {
    if size == 0 || buffer == 0 || strret == 0 {
        return E_INVALIDARG;
    }
    // (The union after the kind is aligned as the pointer it may hold.)
    let union = strret + u64::from(memory.ptr_size());
    let kind = memory.read_bytes_at(strret, 4).map_or(u32::MAX, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let ansi = |memory: &mut dyn GuestMemory, text: Vec<u8>| {
        let mut units: Vec<u16> = crate::win32::unicode::ansi_to_string(&text).encode_utf16().collect();
        units.truncate(size as usize - 1);
        write_text(memory, buffer, &units);
    };
    match kind {
        STRRET_WSTR => {
            let text = memory.read_bytes_at(union, memory.ptr_size() as usize).map_or(0, |b| b.iter().rev().fold(0u64, |v, &x| v << 8 | u64::from(x)));
            let units: Vec<u16> = crate::win32::nt6::typeinfo::wide_at(memory, text).encode_utf16().collect();
            let fits = units.len() < size as usize;
            write_text(memory, buffer, if fits { &units } else { &[] });
            if let Ok(low) = u32::try_from(text) {
                if low != 0 {
                    let _ = crate::win32::dispatch_with_memory(ctx, memory, "OLE32.dll", &ImportName::ByName("CoTaskMemFree".into()), &[low], 0);
                }
            }
            if fits {
                S_OK
            } else {
                E_NOT_SUFFICIENT_BUFFER
            }
        }
        STRRET_CSTR => {
            let text = ansi_at(memory, union);
            ansi(memory, text);
            S_OK
        }
        STRRET_OFFSET => {
            let offset = memory.read_bytes_at(union, 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            let text = ansi_at(memory, item + u64::from(offset));
            ansi(memory, text);
            S_OK
        }
        _ => {
            write_text(memory, buffer, &[]);
            E_FAIL
        }
    }
}

/// StrRetToStrW(strret, item, &text): the STRRET's text in a string
/// CoTaskMemAlloc makes, as Microsoft documents it (a STRRET_WSTR's own
/// string freed, as StrRetToBufW frees it), S_OK. GIO/GTK (GIMP 3,
/// #2083) turns it into UTF-8 straight away: OTW's stub answered S_OK
/// and left the pointer unwritten. Not measured: a kind it does not know
/// (E_FAIL and NULL, as StrRetToBufW's E_FAIL and empty text) and NULL
/// arguments (E_INVALIDARG).
pub fn to_str_w(ctx: &ApiContext, memory: &mut dyn GuestMemory, strret: u64, item: u64, out: u64) -> u32 {
    if strret == 0 || out == 0 {
        return E_INVALIDARG;
    }
    let width = memory.ptr_size() as usize;
    let union = strret + width as u64;
    let kind = memory.read_bytes_at(strret, 4).map_or(u32::MAX, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let units: Vec<u16> = match kind {
        STRRET_WSTR => {
            let text = memory.read_bytes_at(union, width).map_or(0, |b| b.iter().rev().fold(0u64, |v, &x| v << 8 | u64::from(x)));
            let units = crate::win32::nt6::typeinfo::wide_at(memory, text).encode_utf16().collect();
            if let Ok(low) = u32::try_from(text) {
                if low != 0 {
                    let _ = crate::win32::dispatch_with_memory(ctx, memory, "OLE32.dll", &ImportName::ByName("CoTaskMemFree".into()), &[low], 0);
                }
            }
            units
        }
        STRRET_CSTR => crate::win32::unicode::ansi_to_string(&ansi_at(memory, union)).encode_utf16().collect(),
        STRRET_OFFSET => {
            let offset = memory.read_bytes_at(union, 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            crate::win32::unicode::ansi_to_string(&ansi_at(memory, item + u64::from(offset))).encode_utf16().collect()
        }
        _ => {
            let _ = memory.write_bytes_at(out, &vec![0; width]);
            return E_FAIL;
        }
    };
    let size = (units.len() as u32 + 1) * 2;
    let text = crate::win32::dispatch_with_memory(ctx, memory, "OLE32.dll", &ImportName::ByName("CoTaskMemAlloc".into()), &[size], 0).map_or(0, |o| o.value);
    if text == 0 {
        let _ = memory.write_bytes_at(out, &vec![0; width]);
        return E_OUTOFMEMORY;
    }
    write_text(memory, u64::from(text), &units);
    let _ = memory.write_bytes_at(out, &u64::from(text).to_le_bytes()[..width]);
    S_OK
}

#[cfg(test)]
#[path = "strret_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "strret_str_tests.rs"]
mod str_tests;
