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
//!
//! And the volumes listed (#2163: GLib's GIO lists mounts with them, GIMP
//! 3 imports them): FindFirstVolumeW, FindNextVolumeW, FindVolumeClose and
//! GetVolumePathNamesForVolumeNameW (and their A forms), a volume per
//! local drive, as measured on Windows (`reg2162.c` `vol-*`, Server 2025,
//! x64 and x86; the functions' answers in `find_first`, `find_next`,
//! `path_names`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{fail, new_handle, read_text_at, set_error, write_text_at};
use crate::win32::GuestMemoryAt;
use crate::win32::{ApiContext, GuestMemory};

const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_NO_MORE_FILES: u32 = 18;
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
        "FindVolumeClose" => 1,
        "FindFirstVolumeW" | "FindFirstVolumeA" => 2,
        "FindNextVolumeW" | "FindNextVolumeA" => 3,
        "GetVolumePathNamesForVolumeNameW" | "GetVolumePathNamesForVolumeNameA" => 4,
        _ => return None,
    })
}

/// The local drives (GetLogicalDrives' less the mapped shares and the
/// folders a program defined as drives, #2260): the volumes OTW has, one
/// a drive.
fn local_drives() -> u32 {
    crate::win32::crt::own_drive_letters()
}

/// Whether `path` is a drive a program defined as a folder that is there:
/// it has no volume of its own, ERROR_INVALID_PARAMETER (`kern2260.c`,
/// section `dos`; one that is not there is no drive).
fn is_defined_folder(path: &str) -> bool {
    matches!(path.as_bytes(), [letter, b':', b'\\'] if crate::win32::crt::defined_folder_is_there(*letter) == Some(true))
}

/// Whether `name` is the GUID name of a volume there is.
pub fn is_volume(name: &str) -> bool {
    name.starts_with("\\\\?\\Volume{") && mount_point_volume(name, local_drives()).is_ok()
}

/// The drive letters of `drives`, in order: the volumes as
/// FindFirstVolume and FindNextVolume list them (Windows' first is C:'s,
/// `reg2162.c` `vol-c-listed`).
pub fn volumes(drives: u32) -> Vec<u8> {
    (b'A'..=b'Z').filter(|&l| drives & 1 << (l - b'A') != 0).collect()
}

/// GetVolumePathNamesForVolumeName's paths of volume `name`: the
/// multi-string (each path and its terminator, then one more), or the
/// error (`reg2162.c` `vol-paths`): a name without its last backslash
/// ERROR_INVALID_NAME, one not `\\?\Volume{` ERROR_INVALID_PARAMETER (a
/// drive's root too, and the name in capitals), a volume there is none of
/// ERROR_FILE_NOT_FOUND.
pub fn volume_paths(name: &str, drives: u32) -> Result<String, u32> {
    if !name.ends_with('\\') {
        return Err(ERROR_INVALID_NAME);
    }
    if !name.starts_with("\\\\?\\Volume{") {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let letter = volumes(drives).into_iter().find(|&l| volume_name(l)[11..].eq_ignore_ascii_case(&name[11..])).ok_or(ERROR_FILE_NOT_FOUND)?;
    Ok(format!("{}:\\\0\0", letter as char))
}

/// What GetVolumePathNamesForVolumeName answers with room for `room`
/// characters: (TRUE or FALSE, what it writes, the length it gives).
/// Windows writes the paths' first `room` characters even when they do
/// not fit, and gives one more for the length when the room is a path's
/// length without its terminator (`vol-paths c-3`: 6, not 5).
pub fn paths_in(paths: &str, room: u32) -> (bool, String, u32) {
    let needed = paths.chars().count() as u32;
    if room >= needed {
        return (true, paths.to_owned(), needed);
    }
    let first = paths.split('\0').next().map_or(0, |p| p.chars().count() as u32);
    (false, paths.chars().take(room as usize).collect(), if room == first { needed + 1 } else { needed })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let wide = name.ends_with('W');
    match name {
        "FindFirstVolumeW" | "FindFirstVolumeA" => return Some(find_first(ctx, memory, a[0], a[1] as u32, wide, local_drives())),
        "FindNextVolumeW" | "FindNextVolumeA" => return Some(find_next(ctx, memory, a[0] as u32, a[1], a[2] as u32, wide, local_drives())),
        "FindVolumeClose" => {
            // (Windows' with a handle that is none corrupts its heap,
            // `reg2162.c`: OTW's says it is none.)
            let open = ctx.shared.borrow_mut().nt6.volume_finds.remove(&(a[0] as u32)).is_some();
            return Some(if open { 1 } else { fail(ctx, ERROR_INVALID_HANDLE) });
        }
        "GetVolumePathNamesForVolumeNameW" | "GetVolumePathNamesForVolumeNameA" => return Some(path_names(ctx, memory, a, wide, local_drives())),
        _ => {}
    }
    let (path, buffer, room) = (a[0], a[1], a[2] as u32);
    if room == 0 || buffer == 0 {
        return Some(fail(ctx, ERROR_INVALID_PARAMETER));
    }
    let path = read_text_at(memory, path, wide);
    if is_defined_folder(&path) {
        return Some(fail(ctx, ERROR_INVALID_PARAMETER));
    }
    let result = mount_point_volume(&path, local_drives()).and_then(|volume| {
        if (volume.len() as u32) < room { Ok(volume) } else { Err(ERROR_FILENAME_EXCED_RANGE) }
    });
    Some(match result {
        Ok(volume) => {
            write_text_at(memory, buffer, &volume, wide);
            set_error(ctx, ERROR_MORE_DATA);
            1
        }
        Err(code) => {
            write_text_at(memory, buffer, "", wide);
            fail(ctx, code)
        }
    })
}

/// The room a volume's name needs: its 49 characters and the terminator.
const NAME_ROOM: u32 = 50;

/// FindFirstVolume(buffer, room): a search's handle, the first volume's
/// name written and the last error ERROR_MORE_DATA (as Windows sets it);
/// with less room than a name needs INVALID_HANDLE_VALUE,
/// ERROR_FILENAME_EXCED_RANGE and the buffer left as it was.
fn find_first(ctx: &ApiContext, memory: &mut dyn GuestMemory, buffer: u64, room: u32, wide: bool, drives: u32) -> u64 {
    if room < NAME_ROOM {
        set_error(ctx, ERROR_FILENAME_EXCED_RANGE);
        return u64::from(u32::MAX);
    }
    let Some(&first) = volumes(drives).first() else {
        set_error(ctx, ERROR_NO_MORE_FILES);
        return u64::from(u32::MAX);
    };
    write_text_at(memory, buffer, &volume_name(first), wide);
    let handle = new_handle(ctx);
    ctx.shared.borrow_mut().nt6.volume_finds.insert(handle, first + 1);
    set_error(ctx, ERROR_MORE_DATA);
    u64::from(handle)
}

/// FindNextVolume(search, buffer, room): the next volume's name, the last
/// error as it was; at the end FALSE and ERROR_NO_MORE_FILES (again on
/// each call after); with too little room FALSE, ERROR_FILENAME_EXCED_RANGE
/// and the search where it was.
fn find_next(ctx: &ApiContext, memory: &mut dyn GuestMemory, search: u32, buffer: u64, room: u32, wide: bool, drives: u32) -> u64 {
    let Some(next) = ctx.shared.borrow().nt6.volume_finds.get(&search).copied() else {
        return fail(ctx, ERROR_INVALID_HANDLE);
    };
    let Some(letter) = volumes(drives).into_iter().find(|&l| l >= next) else {
        return fail(ctx, ERROR_NO_MORE_FILES);
    };
    if room < NAME_ROOM {
        return fail(ctx, ERROR_FILENAME_EXCED_RANGE);
    }
    write_text_at(memory, buffer, &volume_name(letter), wide);
    ctx.shared.borrow_mut().nt6.volume_finds.insert(search, letter + 1);
    1
}

/// GetVolumePathNamesForVolumeName(volume, buffer, room, &length): the
/// volume's paths (its drive's root) as a multi-string, TRUE and
/// ERROR_MORE_DATA (Windows sets it for a volume with paths); with too
/// little room FALSE, ERROR_MORE_DATA and the length needed. The length
/// and the buffer are left alone on the other errors.
fn path_names(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64], wide: bool, drives: u32) -> u64 {
    let (volume, buffer, room, length) = (a[0], a[1], a[2] as u32, a[3]);
    let paths = match volume_paths(&read_text_at(memory, volume, wide), drives) {
        Ok(paths) => paths,
        Err(code) => return fail(ctx, code),
    };
    let (fits, written, needed) = paths_in(&paths, if buffer == 0 { 0 } else { room });
    if !written.is_empty() {
        write_multi(memory, buffer, &written, wide);
    }
    if length != 0 {
        let _ = memory.write_u32_at(length, needed);
    }
    set_error(ctx, ERROR_MORE_DATA);
    u64::from(fits)
}

/// Characters as they are, terminators included, in UTF-16 or ANSI.
fn write_multi(memory: &mut dyn GuestMemory, at: u64, text: &str, wide: bool) {
    if wide {
        let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let _ = memory.write_bytes_at(at, &bytes);
    } else {
        let _ = memory.write_bytes_at(at, &crate::win32::unicode::string_to_cp(text));
    }
}

#[cfg(test)]
#[path = "volume_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "volume_list_tests.rs"]
mod list_tests;
