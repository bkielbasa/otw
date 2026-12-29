//! `SHGetIDListFromObject` (#2588): the ID list of what a shell object
//! stands for, from the desktop down.
//!
//! As measured (nana2588.cpp `shell`, Server 2025 and 2022, x64 and x86):
//! a shell item, a folder and a data object of one file have one; an
//! array, a shell link, an object of the program's that is none of these
//! and NULL do not: E_NOINTERFACE, the list NULL. An object is asked for
//! IPersistIDList, IPersistFolder2 and IDataObject in that order, then for
//! IParentAndItem and IFolderView, which OTW does not ask for: an object
//! of the program's own that has only those gets E_NOINTERFACE here.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::nt6::typeinfo::{call_method, read_ptr, write_ptr};
use crate::win32::{clipboard, dragdrop, filedialog, shellfolder, ApiContext, GuestMemory};

const E_NOINTERFACE: u32 = 0x8000_4002;
const E_OUTOFMEMORY: u32 = 0x8007_000E;

/// {1079acfc-29bd-11d3-8e0d-00c04f6837d5}, {1ac3d9f0-175c-11d1-95be-00609797ea4f}
/// and {0000010e-0000-0000-c000-000000000046}.
const IID_PERSIST_ID_LIST: [u8; 16] = [0xFC, 0xAC, 0x79, 0x10, 0xBD, 0x29, 0xD3, 0x11, 0x8E, 0x0D, 0x00, 0xC0, 0x4F, 0x68, 0x37, 0xD5];
const IID_PERSIST_FOLDER2: [u8; 16] = [0xF0, 0xD9, 0xC3, 0x1A, 0x5C, 0x17, 0xD1, 0x11, 0x95, 0xBE, 0x00, 0x60, 0x97, 0x97, 0xEA, 0x4F];
const IID_DATA_OBJECT: [u8; 16] = [0x0E, 0x01, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

/// A new ID list of `path` (empty: the desktop).
fn list_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &str) -> Option<u64> {
    let items = if path.is_empty() { Vec::new() } else { shellfolder::path_items("", path)? };
    Some(shellfolder::alloc_list(ctx, memory, &items).into())
}

/// The program's `object` by its interface `iid`, asked with `scratch`.
fn interface(memory: &mut dyn GuestMemory, object: u64, iid: &[u8; 16], scratch: u32) -> Option<u64> {
    let _ = memory.write_bytes(scratch, iid);
    let _ = memory.write_ptr(scratch + 16, 0);
    let hr = call_method(memory, object, 0, &[scratch.into(), u64::from(scratch) + 16])?;
    let found = read_ptr(memory, u64::from(scratch) + 16);
    (hr as u32 & 0x8000_0000 == 0 && found != 0).then_some(found)
}

/// The list an object of the program's own gives.
fn asked(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, scratch: u32) -> Option<u64> {
    // (GetIDList and GetCurFolder: both slot 5, a list to be freed.)
    for iid in [&IID_PERSIST_ID_LIST, &IID_PERSIST_FOLDER2] {
        let Some(found) = interface(memory, object, iid, scratch) else { continue };
        let _ = memory.write_ptr(scratch + 16, 0);
        let hr = call_method(memory, found, 5, &[u64::from(scratch) + 16]).map(|hr| hr as u32);
        let list = read_ptr(memory, u64::from(scratch) + 16);
        call_method(memory, found, 2, &[]);
        if hr == Some(0) && list != 0 {
            return Some(list);
        }
    }
    let data = interface(memory, object, &IID_DATA_OBJECT, scratch)?;
    let files = dragdrop::files_of(&clipboard::read_object(ctx, memory, data));
    call_method(memory, data, 2, &[]);
    let [file] = &files[..] else { return None };
    list_of(ctx, memory, file)
}

/// SHGetIDListFromObject(object, &list).
pub fn from_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, out: u64) -> u32 {
    write_ptr(memory, out, 0);
    if object == 0 {
        return E_NOINTERFACE;
    }
    // OTW's own items and folders by what they stand for.
    let own = u32::try_from(object).ok().and_then(|object| {
        filedialog::item_path(ctx, object).or_else(|| ctx.shared.borrow().shell_folders.get(&object).map(|folder| folder.path().to_owned()))
    });
    let list = match own {
        Some(path) => list_of(ctx, memory, &path),
        None => {
            let scratch = ctx.shared.borrow_mut().heap.alloc(32);
            let Some(scratch) = scratch else { return E_OUTOFMEMORY };
            let list = asked(ctx, memory, object, scratch);
            ctx.shared.borrow_mut().heap.free(scratch);
            list
        }
    };
    match list {
        Some(0) => E_OUTOFMEMORY,
        Some(list) => {
            write_ptr(memory, out, list);
            0
        }
        None => E_NOINTERFACE,
    }
}

#[cfg(test)]
#[path = "itemlist_tests.rs"]
mod tests;
