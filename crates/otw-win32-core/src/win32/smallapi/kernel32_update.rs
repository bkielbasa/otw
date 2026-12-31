//! BeginUpdateResource, UpdateResource and EndUpdateResource: icons,
//! versions and other resources written into a program's file, as
//! installers and build tools do (#2260). What the file becomes is
//! [`super::peresources`]' work; here is what the calls take and refuse,
//! as Windows did in `kern2260.c` (section `upd`) and `conf2255.c`:
//!
//! - Begin looks at the file: no such file ERROR_FILE_NOT_FOUND, a folder
//!   or a read-only one ERROR_WRITE_PROTECT, one open that shares nothing
//!   ERROR_SHARING_VIOLATION, an empty one ERROR_FILE_INVALID, one that is
//!   no PE file ERROR_BAD_EXE_FORMAT. The resources it has then are what
//!   the update starts from: of two at once the one that ends last wins.
//! - Update's data with no size or a size with no data is
//!   ERROR_INVALID_PARAMETER; neither takes the resource out. Taking out
//!   one that is not there fails so too, and the update is lost: every
//!   later Update and End is ERROR_INTERNAL_ERROR and the file stays.
//! - End writes the file, also after no Update at all. A file another
//!   program holds open against writing is ERROR_OPEN_FAILED, one that is
//!   gone ERROR_FILE_NOT_FOUND.
//! - A satellite (`.mui`) has its resources for its main file: every
//!   Update is ERROR_NOT_SUPPORTED, and End does nothing
//!   (`resenum2450.c`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use super::peresources::{self, Id, Resources};
use super::{api, is_wide, read_text_at, release, scratch, scratch_wide, set_error, whole, whole_all};
use crate::win32::{ApiContext, GuestMemory};

const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_WRITE_PROTECT: u32 = 19;
const ERROR_SHARING_VIOLATION: u32 = 32;
const ERROR_NOT_SUPPORTED: u32 = 50;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_OPEN_FAILED: u32 = 110;
const ERROR_BAD_EXE_FORMAT: u32 = 193;
const ERROR_EXE_MARKED_INVALID: u32 = 192;
const ERROR_NOACCESS: u32 = 998;
const ERROR_FILE_INVALID: u32 = 1006;
const ERROR_INTERNAL_ERROR: u32 = 1359;

const K32: &str = "KERNEL32.dll";
const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const FILE_SHARE_READ: u32 = 1;
const OPEN_EXISTING: u32 = 3;
const FOLDER_OR_READ_ONLY: u32 = 0x10 | 0x1;
/// The bytes one ReadFile or WriteFile moves.
const PIECE: usize = 0x1_0000;

const MUI_SIGNATURE: u32 = 0xFECD_FECD;
/// The "MUI" resource's file type (its fifth number): a satellite's bit.
const MUI_SATELLITE: u32 = 0x2;

#[derive(Debug)]
struct Update {
    path: Vec<u16>,
    resources: Resources,
    satellite: bool,
    lost: bool,
}

/// The updates under way, by handle.
#[derive(Debug, Default)]
struct Updates(BTreeMap<u32, Update>);

fn state<R>(ctx: &ApiContext, f: impl FnOnce(&mut Updates) -> R) -> R {
    f(ctx.shared.borrow_mut().ext.get_mut::<Updates>())
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "BeginUpdateResourceA" | "BeginUpdateResourceW" | "EndUpdateResourceA" | "EndUpdateResourceW" => 2,
        "UpdateResourceA" | "UpdateResourceW" => 6,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    let done = match name {
        "BeginUpdateResourceA" | "BeginUpdateResourceW" => begin(ctx, memory, whole(ctx, args, 0), args[1] != 0, is_wide(name)),
        "UpdateResourceA" | "UpdateResourceW" => update(ctx, memory, &whole_all(ctx, args), is_wide(name)).map(|()| 1),
        "EndUpdateResourceA" | "EndUpdateResourceW" => end(ctx, memory, args[0], args[1] != 0).map(|()| 1),
        _ => return None,
    };
    let (value, error) = match done {
        Ok(value) => (value, 0),
        Err(error) => (0, error),
    };
    set_error(ctx, error);
    Some(value)
}

fn last_error(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().last_error
}

/// The file at `path` open, or why not.
fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &[u16], access: u32) -> Result<u32, u32> {
    let name = scratch_wide(ctx, memory, path, 0);
    let file = api(ctx, memory, K32, "CreateFileW", &[name, access, FILE_SHARE_READ, 0, OPEN_EXISTING, 0, 0]);
    let error = last_error(ctx);
    release(ctx, name);
    if file == u32::MAX { Err(error) } else { Ok(file) }
}

fn close(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u32) {
    api(ctx, memory, K32, "CloseHandle", &[file]);
}

/// All of an open file, from its start.
fn contents(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u32) -> Result<Vec<u8>, u32> {
    let buffer = scratch(ctx, memory, PIECE + 8);
    let count = buffer + PIECE as u32;
    let mut bytes = Vec::new();
    let done = loop {
        if api(ctx, memory, K32, "ReadFile", &[file, buffer, PIECE as u32, count, 0]) == 0 {
            break Err(last_error(ctx));
        }
        let got = memory.read_u32(count).unwrap_or(0) as usize;
        if got == 0 {
            break Ok(());
        }
        let Some(piece) = memory.read_bytes(buffer, got) else { break Err(ERROR_NOACCESS) };
        bytes.extend_from_slice(&piece);
    };
    release(ctx, buffer);
    done.map(|()| bytes)
}

/// The end of the file put at `size`, and the file's position at `then`.
fn resize(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u32, size: u32, then: u32) -> Result<(), u32> {
    let high = scratch(ctx, memory, 8);
    let to = |memory: &mut dyn GuestMemory, at: u32| {
        let _ = memory.write_u32(high, 0);
        set_error(ctx, 0);
        api(ctx, memory, K32, "SetFilePointer", &[file, at, high, 0]) != u32::MAX || last_error(ctx) == 0
    };
    let done = to(memory, size) && api(ctx, memory, K32, "SetEndOfFile", &[file]) != 0 && to(memory, then);
    let error = last_error(ctx);
    release(ctx, high);
    if done { Ok(()) } else { Err(error) }
}

/// `bytes` in the open file in the place of all it has.
fn replace(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u32, bytes: &[u8]) -> Result<(), u32> {
    // (The new size first: a full disk is found before a byte is changed.)
    let size = u32::try_from(bytes.len()).map_err(|_| ERROR_BAD_EXE_FORMAT)?;
    resize(ctx, memory, file, size, 0)?;
    let buffer = scratch(ctx, memory, PIECE + 8);
    let count = buffer + PIECE as u32;
    let mut done = Ok(());
    for piece in bytes.chunks(PIECE) {
        let there = memory.write_bytes(buffer, piece).is_some();
        if !there || api(ctx, memory, K32, "WriteFile", &[file, buffer, piece.len() as u32, count, 0]) == 0 {
            done = Err(if there { last_error(ctx) } else { ERROR_NOACCESS });
            break;
        }
    }
    release(ctx, buffer);
    done
}

/// Whether the file is a satellite: its "MUI" resource says so.
fn is_satellite(resources: &Resources) -> bool {
    let kind = Id::Name("MUI".encode_utf16().collect());
    resources.languages(&kind, &Id::Number(1)).any(|data| {
        let number = |at: usize| data.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        number(0) == Some(MUI_SIGNATURE) && number(16).is_some_and(|kind| kind & MUI_SATELLITE != 0)
    })
}

/// (file, delete the resources it has) -> the update's handle.
fn begin(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: u64, delete: bool, wide: bool) -> Result<u32, u32> {
    if path == 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let path = read_text_at(memory, path, wide);
    let name = scratch_wide(ctx, memory, &path, 0);
    let attributes = api(ctx, memory, K32, "GetFileAttributesW", &[name]);
    let error = last_error(ctx);
    release(ctx, name);
    if attributes == u32::MAX {
        return Err(error);
    }
    if attributes & FOLDER_OR_READ_ONLY != 0 {
        return Err(ERROR_WRITE_PROTECT);
    }
    let file = open(ctx, memory, &path, GENERIC_READ)?;
    let bytes = contents(ctx, memory, file);
    close(ctx, memory, file);
    let bytes = bytes?;
    if bytes.is_empty() {
        return Err(ERROR_FILE_INVALID);
    }
    if !peresources::is_image(&bytes) {
        return Err(ERROR_BAD_EXE_FORMAT);
    }
    let resources = peresources::read(&bytes)?;
    let satellite = is_satellite(&resources);
    // (The whole path: the program may change its folder meanwhile.)
    let path = full_path(ctx, memory, &path);
    let update = Update { path, resources: if delete { Resources::default() } else { resources }, satellite, lost: false };
    let handle = scratch(ctx, memory, 8);
    if handle == 0 {
        return Err(crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES);
    }
    state(ctx, |s| s.0.insert(handle, update));
    Ok(handle)
}

fn full_path(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &[u16]) -> Vec<u16> {
    const ROOM: usize = 0x8000;
    let name = scratch_wide(ctx, memory, path, 0);
    let out = scratch(ctx, memory, ROOM * 2);
    let length = api(ctx, memory, K32, "GetFullPathNameW", &[name, ROOM as u32, out, 0]) as usize;
    let full = if length == 0 || length >= ROOM { path.to_vec() } else { read_text_at(memory, out.into(), true) };
    release(ctx, out);
    release(ctx, name);
    full
}

/// A type or a name: a number below 0x10000, else a string, kept in upper
/// case ("#12" too is a string).
fn id(memory: &mut dyn GuestMemory, value: u64, wide: bool) -> Id {
    match u16::try_from(value) {
        Ok(number) => Id::Number(number),
        Err(_) => Id::Name(read_text_at(memory, value, wide).into_iter().map(crate::win32::crt_base::upper_unit).collect()),
    }
}

/// (update, type, name, language, data, size)
fn update(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u64], wide: bool) -> Result<(), u32> {
    let (handle, data, size) = (args[0] as u32, args[4], args[5] as u32);
    let (satellite, lost) = state(ctx, |s| s.0.get(&handle).map(|u| (u.satellite, u.lost))).ok_or(ERROR_INVALID_PARAMETER)?;
    if satellite {
        return Err(ERROR_NOT_SUPPORTED);
    }
    if lost {
        return Err(ERROR_INTERNAL_ERROR);
    }
    if (data == 0) != (size == 0) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let (kind, name, language) = (id(memory, args[1], wide), id(memory, args[2], wide), args[3] as u16);
    let bytes = match data {
        0 => None,
        _ => Some(memory.read_bytes_at(data, size as usize).ok_or(ERROR_NOACCESS)?),
    };
    state(ctx, |s| {
        let update = s.0.get_mut(&handle).ok_or(ERROR_INVALID_PARAMETER)?;
        match bytes {
            Some(bytes) => update.resources.set(kind, name, language, bytes),
            None if update.resources.remove(&kind, &name, language) => {}
            None => {
                update.lost = true;
                return Err(ERROR_INVALID_PARAMETER);
            }
        }
        Ok(())
    })
}

/// (update, discard it)
fn end(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, discard: bool) -> Result<(), u32> {
    let update = state(ctx, |s| s.0.remove(&handle)).ok_or(ERROR_INVALID_PARAMETER)?;
    release(ctx, handle);
    if discard {
        return Ok(());
    }
    if update.lost {
        return Err(ERROR_INTERNAL_ERROR);
    }
    if update.satellite {
        return Ok(());
    }
    let file = open(ctx, memory, &update.path, GENERIC_READ | GENERIC_WRITE).map_err(|error| match error {
        ERROR_FILE_NOT_FOUND => error,
        ERROR_SHARING_VIOLATION => ERROR_OPEN_FAILED,
        other => other,
    })?;
    let done = contents(ctx, memory, file)
        .and_then(|bytes| {
            // (A file whose headers name no section, as the probe's `emptype`.)
            peresources::write(&bytes, &update.resources).map_err(|_| ERROR_EXE_MARKED_INVALID)
        })
        .and_then(|bytes| replace(ctx, memory, file, &bytes));
    close(ctx, memory, file);
    done
}

#[cfg(test)]
#[path = "kernel32_update_tests.rs"]
mod tests;
