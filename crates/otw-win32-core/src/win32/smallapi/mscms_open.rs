//! MSCMS's profile handles (#2955), which GIMP 3 opens for the display's
//! profile, as Windows answered `mscms2955.c`
//! (testdata/mscms2955-windows.txt):
//!
//! - OpenColorProfileW/A: a file (PROFILE_FILENAME; a name alone is looked
//!   for in the colour folder) or a buffer (PROFILE_MEMBUFFER). A success
//!   leaves ERROR_TAG_NOT_FOUND. What is no profile:
//!   ERROR_INVALID_PROFILE; no structure, another type, no data or name,
//!   an access that is not PROFILE_READ or PROFILE_READWRITE:
//!   ERROR_INVALID_PARAMETER; a file's creation mode and failures are
//!   CreateFile's.
//! - GetColorProfileFromHandle: the profile, as long as its header says;
//!   no buffer or one too short: ERROR_INSUFFICIENT_BUFFER and that size;
//!   no size pointer or no such profile: ERROR_INVALID_PARAMETER (Windows
//!   faults on a handle it never gave; OTW does not).
//! - CloseColorProfile: TRUE once for each handle.
//!
//! What OTW takes for a profile (132 zero bytes and a cut-off header were
//! refused): the `acsp` signature and a header's size that the data holds.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{unicode, ApiContext, GuestMemory};

use super::{api, api_whole, gdi32_icm::srgb_file, is_wide, read_text_at, set_error};

const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_PATH_NOT_FOUND: u32 = 3;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_INVALID_PROFILE: u32 = 2011;
const ERROR_TAG_NOT_FOUND: u32 = 2012;
const PROFILE_FILENAME: u32 = 1;
const PROFILE_MEMBUFFER: u32 = 2;
const GENERIC_READ: u32 = 0x8000_0000;
const INVALID_HANDLE: u32 = u32::MAX;
/// The header of an ICC profile, which its tag table follows.
const HEADER: usize = 128;
/// No profile is this long: what is read of a file or buffer at most.
const MOST: u32 = 1 << 24;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "OpenColorProfileA" | "OpenColorProfileW" => 4,
        "GetColorProfileFromHandle" => 3,
        "CloseColorProfile" => 1,
        _ => return None,
    })
}

/// How long the profile in `data` says it is, if it is one.
fn profile_length(data: &[u8]) -> Option<usize> {
    if data.len() < HEADER || &data[36..40] != b"acsp" {
        return None;
    }
    let length = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as usize;
    (HEADER..=data.len()).contains(&length).then_some(length)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], whole: &[u64]) -> Option<u32> {
    arg_count(name)?;
    Some(match name {
        // (PROFILE, access, share mode, creation mode)
        "OpenColorProfileA" | "OpenColorProfileW" => match read_profile(ctx, memory, whole[0], is_wide(name), args) {
            Ok(data) => {
                let mut shared = ctx.shared.borrow_mut();
                let handle = shared.gdi.insert_profile(data);
                shared.last_error = ERROR_TAG_NOT_FOUND;
                handle
            }
            Err(error) => {
                if error != 0 {
                    set_error(ctx, error);
                }
                0
            }
        },
        // (profile, buffer, its bytes in and out)
        "GetColorProfileFromHandle" => {
            let data = ctx.shared.borrow().gdi.more.profiles.get(&args[0]).cloned();
            let (Some(data), true) = (data, whole[2] != 0) else {
                set_error(ctx, ERROR_INVALID_PARAMETER);
                return Some(0);
            };
            let room = memory.read_bytes_at(whole[2], 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            let _ = memory.write_bytes_at(whole[2], &(data.len() as u32).to_le_bytes());
            if whole[1] == 0 || (room as usize) < data.len() {
                set_error(ctx, ERROR_INSUFFICIENT_BUFFER);
                return Some(0);
            }
            u32::from(memory.write_bytes_at(whole[1], &data).is_some())
        }
        _ => {
            let there = ctx.shared.borrow_mut().gdi.more.profiles.remove(&args[0]).is_some();
            if !there {
                set_error(ctx, ERROR_INVALID_PARAMETER);
            }
            u32::from(there)
        }
    })
}

/// The profile PROFILE at `va` names, or the last error to set (0: the one
/// CreateFile left).
fn read_profile(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64, wide: bool, args: &[u32]) -> Result<Vec<u8>, u32> {
    let pointer = u64::from(memory.ptr_size());
    let (access, share, mode) = (args[1], args[2], args[3]);
    if va == 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let word = |memory: &mut dyn GuestMemory, at: u64| {
        memory.read_bytes_at(at, 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let kind = word(memory, va).ok_or(ERROR_INVALID_PARAMETER)?;
    let low = word(memory, va + pointer).ok_or(ERROR_INVALID_PARAMETER)?;
    let high = if pointer == 8 { word(memory, va + pointer + 4).ok_or(ERROR_INVALID_PARAMETER)? } else { 0 };
    let data = u64::from(high) << 32 | u64::from(low);
    let bytes = word(memory, va + 2 * pointer).ok_or(ERROR_INVALID_PARAMETER)?.min(MOST);
    if data == 0 || !matches!(access, 1 | 2) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    match kind {
        PROFILE_MEMBUFFER => {
            // (Windows takes an empty buffer.)
            if bytes == 0 {
                return Ok(Vec::new());
            }
            let held = memory.read_bytes_at(data, bytes as usize).ok_or(ERROR_INVALID_PARAMETER)?;
            let length = profile_length(&held).ok_or(ERROR_INVALID_PROFILE)?;
            Ok(held[..length].to_vec())
        }
        PROFILE_FILENAME => {
            if bytes == 0 || !(1..=5).contains(&mode) {
                return Err(ERROR_INVALID_PARAMETER);
            }
            // The name, no further than the structure says.
            let mut name = read_text_at(memory, data, wide);
            name.truncate((bytes / if wide { 2 } else { 1 }) as usize);
            let bare = !name.iter().any(|&u| u == u16::from(b'\\') || u == u16::from(b'/') || u == u16::from(b':'));
            if bare {
                let mut full = srgb_file(ctx, memory);
                full.truncate(full.iter().rposition(|&u| u == u16::from(b'\\')).map_or(0, |at| at + 1));
                full.extend(name);
                name = full;
            }
            let read = read_file(ctx, memory, &name, share, mode);
            // The colour folder is always there on Windows: a name not
            // found in it is a file not found, on a drive without it too.
            if bare && read == Err(0) && ctx.shared.borrow().last_error == ERROR_PATH_NOT_FOUND {
                return Err(ERROR_FILE_NOT_FOUND);
            }
            read
        }
        _ => Err(ERROR_INVALID_PARAMETER),
    }
}

/// The profile in the file `name`.
fn read_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &[u16], share: u32, mode: u32) -> Result<Vec<u8>, u32> {
    let path = crate::win32::user::scratch(ctx, (name.len() as u32 + 1) * 2);
    if path == 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    unicode::write_wide_at(memory, u64::from(path), name, true);
    let file = api(ctx, memory, "KERNEL32.dll", "CreateFileW", &[path, GENERIC_READ, share, 0, mode, 0, 0]);
    crate::win32::user::free_scratch(ctx, path);
    if file == INVALID_HANDLE {
        return Err(0);
    }
    let size = api(ctx, memory, "KERNEL32.dll", "GetFileSize", &[file, 0]);
    let mut held = Vec::new();
    if size != INVALID_HANDLE && size != 0 && size <= MOST {
        // The count read, then the bytes.
        let buffer = crate::win32::user::scratch(ctx, size + 4);
        if buffer != 0 {
            let own = [u64::from(file), u64::from(buffer + 4), u64::from(size), u64::from(buffer), 0];
            if api_whole(ctx, memory, "KERNEL32.dll", "ReadFile", &own) != 0 {
                held = memory.read_bytes_at(u64::from(buffer + 4), size as usize).unwrap_or_default();
            }
            crate::win32::user::free_scratch(ctx, buffer);
        }
    }
    api(ctx, memory, "KERNEL32.dll", "CloseHandle", &[file]);
    let length = profile_length(&held).ok_or(ERROR_INVALID_PROFILE)?;
    held.truncate(length);
    Ok(held)
}

#[cfg(test)]
#[path = "mscms_open_tests.rs"]
mod tests;
