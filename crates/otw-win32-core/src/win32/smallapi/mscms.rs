//! MSCMS's questions about a display's colour profile (#2310), which
//! GIMP 3 asks as it starts, as Windows answered `mscms2310.c`
//! (testdata/mscms2310-windows.txt) on a display with no profile of its
//! own, as OTW's is:
//!
//! - WcsGetUsePerUserProfiles: FALSE is written for any device of a class
//!   there is; no name, no out pointer or another class:
//!   ERROR_INVALID_PARAMETER.
//! - WcsGetDefaultColorProfileSize, WcsGetDefaultColorProfile: no device
//!   has a profile: ERROR_FILE_NOT_FOUND, nothing written.
//! - GetStandardColorSpaceProfile: the sRGB profile's path for LCS_sRGB
//!   and the Windows colour space, ERROR_FILE_NOT_FOUND for another.
//! - GetColorDirectory: the folder the profiles are in.
//!
//! The sizes of the last two are in bytes, the terminator included; a
//! buffer too short (or none) gets the size needed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{
    gdi::more::{LCS_SRGB, LCS_WINDOWS},
    ApiContext, GuestMemory,
};

use super::{gdi32_icm::srgb_file, is_wide, set_error, unit, whole_all, write_text_at};

const ERROR_SUCCESS: u32 = 0;
const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_NOT_SUPPORTED: u32 = 50;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
/// CLASS_SCANNER, CLASS_MONITOR and CLASS_PRINTER ('scnr', 'mntr', 'prtr').
const CLASSES: [u32; 3] = [0x7363_6E72, 0x6D6E_7472, 0x7072_7472];
/// CPT_GMMP, the last COLORPROFILETYPE.
const CPT_LAST: u32 = 3;
/// CPST_RGB_WORKING_SPACE: it and CPST_CUSTOM_WORKING_SPACE after it are
/// no device's.
const CPST_RGB_WORKING_SPACE: u32 = 5;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "WcsGetUsePerUserProfiles" | "GetColorDirectoryA" | "GetColorDirectoryW" => 3,
        "GetStandardColorSpaceProfileA" | "GetStandardColorSpaceProfileW" => 4,
        "WcsGetDefaultColorProfileSize" => 6,
        "WcsGetDefaultColorProfile" => 7,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    let a = whole_all(ctx, args);
    let wide = is_wide(name);
    let error = match name {
        // (device, its class, BOOL out)
        "WcsGetUsePerUserProfiles" => {
            if a[0] == 0 || a[2] == 0 || !CLASSES.contains(&args[1]) {
                ERROR_INVALID_PARAMETER
            } else {
                let _ = memory.write_bytes_at(a[2], &0u32.to_le_bytes());
                set_error(ctx, ERROR_FILE_NOT_FOUND);
                ERROR_SUCCESS
            }
        }
        // (scope, device, type, subtype, id, DWORD out)
        "WcsGetDefaultColorProfileSize" => no_profile(a[1], args[2], args[3], a[5]),
        // (scope, device, type, subtype, id, the buffer's bytes, buffer)
        "WcsGetDefaultColorProfile" => no_profile(a[1], args[2], args[3], a[6]),
        // (machine, colour space, buffer, bytes in and out)
        "GetStandardColorSpaceProfileA" | "GetStandardColorSpaceProfileW" => {
            if a[3] == 0 {
                ERROR_INVALID_PARAMETER
            } else if a[0] != 0 {
                ERROR_NOT_SUPPORTED
            } else if !matches!(args[1], LCS_SRGB | LCS_WINDOWS) {
                ERROR_FILE_NOT_FOUND
            } else {
                let path = srgb_file(ctx, memory);
                give(memory, &path, wide, a[2], a[3])
            }
        }
        // (machine, buffer, bytes in and out)
        _ => {
            if a[2] == 0 {
                ERROR_INVALID_PARAMETER
            } else {
                let mut path = srgb_file(ctx, memory);
                path.truncate(path.iter().rposition(|&u| u == u16::from(b'\\')).unwrap_or(0));
                give(memory, &path, wide, a[1], a[2])
            }
        }
    };
    if error != ERROR_SUCCESS {
        set_error(ctx, error);
    }
    Some(u32::from(error == ERROR_SUCCESS))
}

/// Why there is no default profile for what a program asks about.
fn no_profile(device: u64, kind: u32, sub: u32, out: u64) -> u32 {
    if out == 0 || kind > CPT_LAST || (device == 0 && sub < CPST_RGB_WORKING_SPACE) {
        ERROR_INVALID_PARAMETER
    } else {
        ERROR_FILE_NOT_FOUND
    }
}

/// `text` into `buffer`, `*size` bytes long, and its own size into `size`.
fn give(memory: &mut dyn GuestMemory, text: &[u16], wide: bool, buffer: u64, size: u64) -> u32 {
    let room = memory.read_bytes_at(size, 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let needed = (text.len() as u32 + 1) * unit(wide);
    let _ = memory.write_bytes_at(size, &needed.to_le_bytes());
    if buffer == 0 || room < needed {
        return ERROR_INSUFFICIENT_BUFFER;
    }
    write_text_at(memory, buffer, text, wide, true);
    ERROR_SUCCESS
}

#[cfg(test)]
#[path = "mscms_tests.rs"]
mod tests;
