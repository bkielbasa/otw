//! KERNEL32's GetVolumeNameForVolumeMountPointW and A (#1906:
//! qBittorrent names the volume its downloads go to): a drive's volume
//! by its GUID name, `\\?\Volume{GUID}\`.
//!
//! As measured on Windows (`api1906.c` `vol-*`, Server 2025 and 2022, x86
//! and x64): a drive's root (`C:\`, `c:\`) or a volume's own GUID name
//! answers that name (49 characters), TRUE, and the last error set to
//! ERROR_MORE_DATA (234) even so. A path without its last backslash
//! (`C:`, `C:\Windows`) or `\\?\GLOBALROOT\` is ERROR_INVALID_NAME, a
//! folder with one (`C:\Windows\`) ERROR_NOT_A_REPARSE_POINT, a drive
//! there is none of ERROR_FILE_NOT_FOUND; a buffer of fewer than 50
//! characters ERROR_FILENAME_EXCED_RANGE, of none ERROR_INVALID_PARAMETER.
//! A failure with a buffer writes the empty string to it.
//!
//! OTW mounts no volumes inside folders, and its volumes' GUIDs are made
//! of their drive letters, the same in every run.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{fail, read_text, set_error, write_text};
use crate::win32::{ApiContext, GuestMemory};

const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INVALID_NAME: u32 = 123;
const ERROR_FILENAME_EXCED_RANGE: u32 = 206;
const ERROR_MORE_DATA: u32 = 234;
const ERROR_NOT_A_REPARSE_POINT: u32 = 4390;

/// The GUID name of a drive's volume.
pub fn volume_name(letter: u8) -> String {
    format!("\\\\?\\Volume{{4f545700-0000-0000-0000-0000000000{:02x}}}\\", letter.to_ascii_uppercase())
}

/// The volume GetVolumeNameForVolumeMountPoint names for `path`, or its
/// error; `drives`: GetLogicalDrives' mask of the local drives.
pub fn mount_point_volume(path: &str, drives: u32) -> Result<String, u32> {
    if !path.ends_with('\\') {
        return Err(ERROR_INVALID_NAME);
    }
    let local = |letter: u8| letter.is_ascii_alphabetic() && drives & 1 << (letter.to_ascii_uppercase() - b'A') != 0;
    if let Some(name) = path.strip_prefix("\\\\?\\") {
        // A volume's own name, in any case.
        return (b'A'..=b'Z')
            .filter(|&l| local(l))
            .map(volume_name)
            .find(|v| v[4..].eq_ignore_ascii_case(name))
            .ok_or(ERROR_INVALID_NAME);
    }
    let bytes = path.as_bytes();
    if bytes.len() < 3 || bytes[1] != b':' || !bytes[0].is_ascii_alphabetic() {
        return Err(ERROR_INVALID_NAME);
    }
    if !local(bytes[0]) {
        return Err(ERROR_FILE_NOT_FOUND);
    }
    if bytes.len() > 3 {
        return Err(ERROR_NOT_A_REPARSE_POINT);
    }
    Ok(volume_name(bytes[0]))
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetVolumeNameForVolumeMountPointW" | "GetVolumeNameForVolumeMountPointA" => 3,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let wide = name.ends_with('W');
    let (path, buffer, room) = (a[0] as u32, a[1] as u32, a[2] as u32);
    if room == 0 || buffer == 0 {
        return Some(fail(ctx, ERROR_INVALID_PARAMETER));
    }
    let drives = crate::win32::crt::drive_letters() & !crate::win32::netfs::mapped_letters();
    let result = mount_point_volume(&read_text(memory, path, wide), drives).and_then(|volume| {
        if (volume.len() as u32) < room { Ok(volume) } else { Err(ERROR_FILENAME_EXCED_RANGE) }
    });
    Some(match result {
        Ok(volume) => {
            write_text(memory, buffer, &volume, wide);
            set_error(ctx, ERROR_MORE_DATA);
            1
        }
        Err(code) => {
            write_text(memory, buffer, "", wide);
            fail(ctx, code)
        }
    })
}

#[cfg(test)]
#[path = "volume_tests.rs"]
mod tests;
