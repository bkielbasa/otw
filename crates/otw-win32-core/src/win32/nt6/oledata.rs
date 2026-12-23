//! OLE32's `OleDuplicateData` and `GetClassFile`, as measured on Windows
//! (`scripts/windows-oracle/com1607.c`, #1607).
//!
//! OleDuplicateData copies what a clipboard format holds: a bitmap, a
//! palette, an enhanced metafile, a METAFILEPICT with its metafile, and
//! any other format as global memory, moveable unless the caller asks for
//! other flags. GetClassFile names a file's class: a compound file's root
//! class, else the class of its extension's ProgID.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::win32;
use crate::win32::{ApiContext, GuestMemory};

const S_OK: u64 = 0;
const E_INVALIDARG: u64 = 0x8007_0057;
const MK_E_CANTOPENFILE: u64 = 0x8004_01EA;
const MK_E_INVALIDEXTENSION: u64 = 0x8004_01E6;

const CF_BITMAP: u32 = 2;
const CF_METAFILEPICT: u32 = 3;
const CF_PALETTE: u32 = 9;
const CF_ENHMETAFILE: u32 = 14;
const GMEM_MOVEABLE: u32 = 2;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetClassFile" => 2,
        "OleDuplicateData" => 3,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    Some(match name {
        "OleDuplicateData" => u64::from(duplicate(ctx, memory, a[0] as u32, a[1] as u16 as u32, a[2] as u32)),
        "GetClassFile" => {
            if a[1] == 0 {
                return Some(E_INVALIDARG);
            }
            let path = (a[0] != 0).then(|| super::guidstr::read_wide(memory, a[0])).unwrap_or_default();
            let (result, clsid) = class_file(ctx, &String::from_utf16_lossy(&path));
            let _ = memory.write_bytes_at(a[1], &clsid);
            result
        }
        _ => return None,
    })
}

/// Guest memory for a call's buffers, freed when dropped.
struct Scratch<'a>(&'a ApiContext, u32);

impl<'a> Scratch<'a> {
    fn new(ctx: &'a ApiContext, size: u32) -> Option<Self> {
        Some(Self(ctx, ctx.shared.borrow_mut().heap.alloc(size.max(16))?))
    }
}

impl Drop for Scratch<'_> {
    fn drop(&mut self) {
        self.0.shared.borrow_mut().heap.free(self.1);
    }
}

/// OleDuplicateData(handle, format, flags): the copy, or 0.
pub fn duplicate(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, format: u32, flags: u32) -> u32 {
    if handle == 0 {
        return 0;
    }
    match format {
        CF_BITMAP => copy_bitmap(ctx, memory, handle),
        CF_PALETTE => copy_palette(ctx, memory, handle),
        CF_ENHMETAFILE => win32(ctx, memory, "GDI32.dll", "CopyEnhMetaFileW", &[handle, 0]),
        CF_METAFILEPICT => {
            let copy = copy_global(ctx, memory, handle, flags);
            // The METAFILEPICT's metafile (after mm, xExt, yExt; at a
            // pointer's alignment) copied too.
            let at = if memory.ptr_size() == 8 { 16 } else { 12 };
            let data = win32(ctx, memory, "KERNEL32.dll", "GlobalLock", &[copy]);
            if data != 0 {
                let metafile = memory.read_u32(data + at).unwrap_or(0);
                let new = if metafile == 0 { 0 } else { win32(ctx, memory, "GDI32.dll", "CopyMetaFileW", &[metafile, 0]) };
                let _ = memory.write_ptr(data + at, u64::from(new));
                win32(ctx, memory, "KERNEL32.dll", "GlobalUnlock", &[copy]);
            }
            copy
        }
        _ => copy_global(ctx, memory, handle, flags),
    }
}

/// A copy of global memory: moveable for flags 0, else with the flags.
fn copy_global(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, flags: u32) -> u32 {
    let size = win32(ctx, memory, "KERNEL32.dll", "GlobalSize", &[handle]);
    let flags = if flags == 0 { GMEM_MOVEABLE } else { flags };
    let copy = win32(ctx, memory, "KERNEL32.dll", "GlobalAlloc", &[flags, size]);
    if copy == 0 {
        return 0;
    }
    let from = win32(ctx, memory, "KERNEL32.dll", "GlobalLock", &[handle]);
    let to = win32(ctx, memory, "KERNEL32.dll", "GlobalLock", &[copy]);
    if from != 0 && to != 0 {
        if let Some(bytes) = memory.read_bytes(from, size as usize) {
            let _ = memory.write_bytes(to, &bytes);
        }
    }
    win32(ctx, memory, "KERNEL32.dll", "GlobalUnlock", &[handle]);
    win32(ctx, memory, "KERNEL32.dll", "GlobalUnlock", &[copy]);
    copy
}

/// A bitmap of the same size, colours and bits.
fn copy_bitmap(ctx: &ApiContext, memory: &mut dyn GuestMemory, bitmap: u32) -> u32 {
    let Some(info) = Scratch::new(ctx, 32) else {
        return 0;
    };
    if win32(ctx, memory, "GDI32.dll", "GetObjectW", &[bitmap, 32, info.1]) == 0 {
        return 0;
    }
    let field = |memory: &mut dyn GuestMemory, at: u32| memory.read_u32(info.1 + at).unwrap_or(0);
    let (width, height, row) = (field(memory, 4), field(memory, 8), field(memory, 12));
    let planes_bits = field(memory, 16);
    let (planes, bits) = (planes_bits & 0xFFFF, planes_bits >> 16);
    let size = row.saturating_mul(height).saturating_mul(planes.max(1));
    let Some(buffer) = Scratch::new(ctx, size) else {
        return 0;
    };
    win32(ctx, memory, "GDI32.dll", "GetBitmapBits", &[bitmap, size, buffer.1]);
    win32(ctx, memory, "GDI32.dll", "CreateBitmap", &[width, height, planes, bits, buffer.1])
}

/// A palette of the same entries.
fn copy_palette(ctx: &ApiContext, memory: &mut dyn GuestMemory, palette: u32) -> u32 {
    let Some(count_at) = Scratch::new(ctx, 4) else {
        return 0;
    };
    let _ = memory.write_u32(count_at.1, 0);
    if win32(ctx, memory, "GDI32.dll", "GetObjectW", &[palette, 2, count_at.1]) == 0 {
        return 0;
    }
    let count = memory.read_u32(count_at.1).unwrap_or(0) & 0xFFFF;
    // LOGPALETTE: version, count, the entries.
    let Some(logical) = Scratch::new(ctx, 4 + 4 * count) else {
        return 0;
    };
    let _ = memory.write_u32(logical.1, 0x300 | count << 16);
    win32(ctx, memory, "GDI32.dll", "GetPaletteEntries", &[palette, 0, count, logical.1 + 4]);
    win32(ctx, memory, "GDI32.dll", "CreatePalette", &[logical.1])
}

/// GetClassFile of `path`: its HRESULT and the class (CLSID_NULL when
/// none).
pub fn class_file(ctx: &ApiContext, path: &str) -> (u64, [u8; 16]) {
    let host = (!path.is_empty()).then(|| crate::win32::crt::host_path_in(ctx, path.as_bytes())).flatten();
    let Some(host) = host.filter(|h| h.is_file()) else {
        return (MK_E_CANTOPENFILE, [0; 16]);
    };
    if let Some(clsid) = compound_class(&host).filter(|c| *c != [0; 16]) {
        return (S_OK, clsid);
    }
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    let class = name.rfind('.').and_then(|dot| extension_class(&name[dot..]));
    match class {
        Some(clsid) => (S_OK, clsid),
        None => (MK_E_INVALIDEXTENSION, [0; 16]),
    }
}

/// The class of an extension (`.bmp`): `HKCR\.ext`'s ProgID's CLSID.
fn extension_class(extension: &str) -> Option<[u8; 16]> {
    let (_, progid) = crate::win32::registry::query(&format!("HKEY_CLASSES_ROOT\\{extension}"), "")?;
    let progid = String::from_utf8_lossy(&progid).trim_end_matches('\0').trim().to_owned();
    if progid.is_empty() {
        return None;
    }
    let (_, text) = crate::win32::registry::query(&format!("HKEY_CLASSES_ROOT\\{progid}\\CLSID"), "")?;
    crate::win32::shell::parse_guid(String::from_utf8_lossy(&text).trim_end_matches('\0'))
}

/// A compound file's root storage class: at 0x50 in the first entry of
/// its directory.
fn compound_class(host: &std::path::Path) -> Option<[u8; 16]> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(host).ok()?;
    let mut header = [0u8; 0x34];
    file.read_exact(&mut header).ok()?;
    if header[..8] != [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1] {
        return None;
    }
    let shift = u16::from_le_bytes([header[0x1E], header[0x1F]]);
    let directory = u32::from_le_bytes([header[0x30], header[0x31], header[0x32], header[0x33]]);
    if !(7..=16).contains(&shift) {
        return None;
    }
    file.seek(SeekFrom::Start(((u64::from(directory) + 1) << shift) + 0x50)).ok()?;
    let mut clsid = [0u8; 16];
    file.read_exact(&mut clsid).ok()?;
    Some(clsid)
}

#[cfg(test)]
#[path = "oledata_tests.rs"]
mod tests;
