//! Functions of SHLWAPI and SHELL32 programs import and OTW lacked
//! (#2264). Measured (`shl2264.c`, testdata/shl2264-more-windows.txt):
//!
//! - PathMakePretty changes a path with no small letter in it only: all
//!   small, then the first character a capital.
//! - PathUndecorate takes `[1]` (digits or none) off just before the
//!   extension, unless the file's name starts with it.
//! - PathSearchAndQualify looks a bare name up as SearchPath does; what it
//!   does not find, and any other path, is that path whole. Too small a
//!   buffer: an empty text and FALSE.
//! - StrFromTimeInterval: seconds, rounded, and as many digits as asked,
//!   each part rounded down to the digits left for it.
//! - SHQueryValueEx: a string always ends, a REG_EXPAND_SZ is expanded and
//!   said to be a REG_SZ. The size it asks for has room for one more NUL
//!   (two for a REG_MULTI_SZ), the size it gives has not.
//! - SHPathPrepareForWrite: S_OK for a folder that is there or was made;
//!   with SHPPFW_ASKDIRCREATE and no window to ask in, cancelled.
//! - SHGetFolderPathAndSubDir: the folder below is made
//!   (CSIDL_FLAG_CREATE), not looked at (CSIDL_FLAG_DONT_VERIFY) or has to
//!   be there.
//! - ReadCabinetState writes the defaults where the registry has no state
//!   and says FALSE.
//!
//! Not as Windows: SHPathPrepareForWrite does not try the disk, and
//! ReadCabinetState gives a stored state as documented, not as measured.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

use super::{api, api_whole, forward_whole, is_wide, read_text_at, release, scratch, scratch_wide, unit, whole_all, write_text_at};

const S_OK: u32 = 0;
const E_FAIL: u32 = 0x8000_4005;
const E_INVALIDARG: u32 = 0x8007_0057;
const FACILITY_WIN32: u32 = 0x8007_0000;
const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_PATH_NOT_FOUND: u32 = 3;
const ERROR_BAD_NETPATH: u32 = 53;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_INVALID_NAME: u32 = 123;
const ERROR_ALREADY_EXISTS: u32 = 183;
const ERROR_MORE_DATA: u32 = 234;
const ERROR_DIRECTORY: u32 = 267;
const ERROR_CANCELLED: u32 = 1223;

const MAX_PATH: usize = 260;
const BACKSLASH: u16 = b'\\' as u16;
const COLON: u16 = b':' as u16;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;

const CSIDL_FLAG_CREATE: u64 = 0x8000;
const CSIDL_FLAG_DONT_VERIFY: u64 = 0x4000;
/// The last of the CSIDLs (CSIDL_COMPUTERSNEARME).
const LAST_CSIDL: u64 = 0x3D;

const SHPPFW_DIRCREATE: u64 = 1;
const SHPPFW_ASKDIRCREATE: u64 = 2;
const SHPPFW_IGNOREFILENAME: u64 = 4;

const REG_SZ: u32 = 1;
const REG_EXPAND_SZ: u32 = 2;
const REG_MULTI_SZ: u32 = 7;

const K32: &str = "KERNEL32.dll";

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "PathMakePrettyA" | "PathMakePrettyW" | "PathUndecorateA" | "PathUndecorateW" => 1,
        "ReadCabinetState" => 2,
        "PathSearchAndQualifyA" | "PathSearchAndQualifyW" => 3,
        "StrFromTimeIntervalA" | "StrFromTimeIntervalW" | "SHPathPrepareForWriteA" | "SHPathPrepareForWriteW" | "SHGetKnownFolderIDList" => 4,
        "SHBindToObject" => 5,
        "SHQueryValueExA" | "SHQueryValueExW" | "SHGetFolderPathAndSubDirA" | "SHGetFolderPathAndSubDirW" => 6,
        _ => return None,
    })
}

// ── Texts ────────────────────────────────────────────────────────────────

fn changed(units: &[u16], change: fn(char) -> Option<char>) -> Vec<u16> {
    units.iter().map(|&u| char::from_u32(u.into()).and_then(change).and_then(|c| u16::try_from(c as u32).ok()).unwrap_or(u)).collect()
}

/// PathMakePretty's path, None for one it leaves.
fn pretty(path: &[u16]) -> Option<Vec<u16>> {
    if path.iter().any(|&u| char::from_u32(u.into()).is_some_and(char::is_lowercase)) {
        return None;
    }
    let mut made = changed(path, |c| c.to_lowercase().next());
    if let Some(first) = made.first_mut() {
        *first = changed(&[*first], |c| c.to_uppercase().next())[0];
    }
    Some(made)
}

/// PathUndecorate's path, None for one without a number to take off.
fn undecorated(path: &[u16]) -> Option<Vec<u16>> {
    let name = path.iter().rposition(|&u| u == BACKSLASH).map_or(0, |at| at + 1);
    let extension = super::shlwapi_path::extension(path);
    let inside = path[name..extension].strip_suffix(&[u16::from(b']')])?;
    let digits = inside.iter().rev().take_while(|&&u| (0x30..=0x39).contains(&u)).count();
    let rest = inside[..inside.len() - digits].strip_suffix(&[u16::from(b'[')])?;
    (!rest.is_empty()).then(|| [&path[..name + rest.len()], &path[extension..]].concat())
}

/// StrFromTimeInterval's text of `ms` in `digits` digits.
fn interval(ms: u32, digits: u32) -> String {
    let seconds = ms.wrapping_add(500) / 1000;
    let (hours, minutes) = (seconds / 3600, seconds / 60 % 60);
    let mut left = digits;
    let mut text = String::new();
    for (value, name, shown) in [(hours, "hr", hours != 0), (minutes, "min", minutes != 0), (seconds % 60, "sec", true)] {
        if !shown || left == 0 {
            continue;
        }
        let count = value.checked_ilog10().unwrap_or(0) + 1;
        let taken = count.min(left);
        let step = 10u32.pow(count - taken);
        text += &format!(" {} {name}", value / step * step);
        left -= taken;
    }
    text
}

/// The path of `file` as SearchPath finds it, else whole
/// (GetFullPathName).
fn qualified(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: &[u16]) -> Vec<u16> {
    const ROOM: usize = 1024;
    let out = scratch(ctx, memory, ROOM * 2);
    if !file.iter().any(|&u| u == BACKSLASH || u == COLON || u == u16::from(b'/')) {
        // (OTW's own call: UTF-8.)
        let name = String::from_utf16_lossy(file);
        let at = scratch(ctx, memory, name.len() + 1);
        let _ = memory.write_bytes(at, name.as_bytes());
        let length = api(ctx, memory, K32, "SearchPathA", &[0, at, 0, ROOM as u32, out, 0]) as usize;
        release(ctx, at);
        if (1..ROOM).contains(&length) {
            let found = memory.read_bytes(out, length).unwrap_or_default();
            release(ctx, out);
            return String::from_utf8_lossy(&found).encode_utf16().collect();
        }
    }
    let at = scratch_wide(ctx, memory, file, 0);
    let length = api(ctx, memory, K32, "GetFullPathNameW", &[at, ROOM as u32, out, 0]) as usize;
    let mut whole = if length < ROOM { read_text_at(memory, out.into(), true) } else { Vec::new() };
    // (Dots and blanks at the end of a name are none of it; OTW's
    // GetFullPathName leaves them, #2539.)
    while whole.last().is_some_and(|&u| u == u16::from(b'.') || u == u16::from(b' ')) {
        whole.pop();
    }
    release(ctx, at);
    release(ctx, out);
    whole
}

// ── Folders ──────────────────────────────────────────────────────────────

/// A file's attributes, or the error for one that has none.
fn attributes(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &[u16]) -> Result<u32, u32> {
    let at = scratch_wide(ctx, memory, path, 0);
    let found = api(ctx, memory, K32, "GetFileAttributesW", &[at]);
    release(ctx, at);
    if found == u32::MAX { Err(ctx.shared.borrow().last_error) } else { Ok(found) }
}

/// Every folder of `path` made; the HRESULT.
fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &[u16]) -> u32 {
    let at = scratch_wide(ctx, memory, path, 0);
    let error = api(ctx, memory, "SHELL32.dll", "SHCreateDirectoryExW", &[0, at, 0]);
    release(ctx, at);
    match error {
        0 | ERROR_ALREADY_EXISTS => S_OK,
        error => FACILITY_WIN32 | error,
    }
}

/// Whether the user in `owner` wants the folder made.
fn asked(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u64, path: &[u16]) -> bool {
    const MB_YESNO_QUESTION: u32 = 0x24;
    const IDYES: u32 = 6;
    let mut text: Vec<u16> = "The folder ".encode_utf16().collect();
    text.extend_from_slice(path);
    text.extend(" is not there. Create it?".encode_utf16());
    let text = scratch_wide(ctx, memory, &text, 0);
    let caption = scratch_wide(ctx, memory, &"Create folder".encode_utf16().collect::<Vec<_>>(), 0);
    let answer = api(ctx, memory, "USER32.dll", "MessageBoxW", &[owner as u32, text, caption, MB_YESNO_QUESTION]);
    release(ctx, text);
    release(ctx, caption);
    answer == IDYES
}

fn prepared(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u64, path: &[u16], flags: u64) -> u32 {
    let last = path.iter().rposition(|&u| u == BACKSLASH);
    let folder = match last {
        _ if flags & SHPPFW_IGNOREFILENAME == 0 => path,
        // (All of `C:` too.)
        None if path.get(1) == Some(&COLON) => path,
        None => &[],
        Some(at) => &path[..=at],
    };
    if folder.is_empty() {
        return S_OK;
    }
    let error = match attributes(ctx, memory, folder) {
        Ok(found) if found & FILE_ATTRIBUTE_DIRECTORY != 0 => return S_OK,
        Ok(_) => return FACILITY_WIN32 | ERROR_DIRECTORY,
        Err(error) => error,
    };
    // A file with a backslash after it.
    if let Some(file) = folder.strip_suffix(&[BACKSLASH]) {
        if attributes(ctx, memory, file).is_ok_and(|found| found & FILE_ATTRIBUTE_DIRECTORY == 0) {
            return FACILITY_WIN32 | ERROR_DIRECTORY;
        }
    }
    // No such server or share, no such drive, no root at all.
    let server = folder.starts_with(&[BACKSLASH; 2]);
    let root = super::shlwapi_path::skip_root(folder).map_or(&[][..], |end| &folder[..end]);
    if root.is_empty() || (root.len() > 1 && attributes(ctx, memory, root).is_err()) {
        return FACILITY_WIN32 | if server { ERROR_BAD_NETPATH } else { ERROR_PATH_NOT_FOUND };
    }
    if flags & SHPPFW_ASKDIRCREATE != 0 {
        if owner == 0 || !asked(ctx, memory, owner, folder) {
            return FACILITY_WIN32 | ERROR_CANCELLED;
        }
    } else if folder.iter().any(|&u| u8::try_from(u).is_ok_and(|b| b"*?\"<>|".contains(&b))) {
        return FACILITY_WIN32 | ERROR_INVALID_NAME;
    } else if flags & SHPPFW_DIRCREATE == 0 {
        return FACILITY_WIN32 | if error == ERROR_FILE_NOT_FOUND { ERROR_PATH_NOT_FOUND } else { error };
    }
    create(ctx, memory, folder)
}

/// SHGetFolderPathAndSubDir's path of `csidl` and `sub` below it.
fn folder_and_below(ctx: &ApiContext, memory: &mut dyn GuestMemory, csidl: u64, sub: &[u16]) -> Result<Vec<u16>, u32> {
    let out = scratch(ctx, memory, (MAX_PATH + 1) * 2);
    let hr = api(ctx, memory, "SHELL32.dll", "SHGetFolderPathW", &[0, csidl as u32 & 0xFF, 0, 0, out]);
    let mut path = read_text_at(memory, out.into(), true);
    release(ctx, out);
    if hr != S_OK {
        return Err(if csidl & 0xFF > LAST_CSIDL { E_INVALIDARG } else { hr });
    }
    let sub = sub.strip_prefix(&[BACKSLASH]).unwrap_or(sub);
    if sub.is_empty() {
        return Ok(path);
    }
    if path.last() != Some(&BACKSLASH) {
        path.push(BACKSLASH);
    }
    path.extend_from_slice(sub);
    if path.len() >= MAX_PATH {
        return Err(FACILITY_WIN32 | ERROR_INSUFFICIENT_BUFFER);
    }
    if csidl & CSIDL_FLAG_CREATE != 0 {
        match create(ctx, memory, &path) {
            S_OK => {}
            hr => return Err(hr),
        }
    } else if csidl & CSIDL_FLAG_DONT_VERIFY == 0 && !attributes(ctx, memory, &path).is_ok_and(|found| found & FILE_ATTRIBUTE_DIRECTORY != 0) {
        return Err(FACILITY_WIN32 | ERROR_PATH_NOT_FOUND);
    }
    Ok(path)
}

/// The known folders that are no file-system folder, and the desktop,
/// whose list is the empty one: their CSIDLs.
const VIRTUAL: [(&str, u32); 4] = [
    ("B4BFCC3A-DB2C-424C-B029-7FE99A87C641", 0x00), // Desktop
    ("0AC0837C-BBF8-452A-850D-79D08E667CA7", 0x11), // Computer
    ("D20BEEC4-5CA8-4905-AE3B-BF251EA09B53", 0x12), // Network
    ("B7534046-3ECB-4C18-BE4E-64CD4CB7D6AC", 0x0A), // RecycleBin
];

/// SHGetKnownFolderIDList's list, 0 for an id that is no folder's.
fn known_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    use crate::win32::shellfolder;
    let id = memory.read_bytes_at(a[0], 16).unwrap_or_default();
    let is = |text: &str| crate::win32::shell::parse_guid(text).is_some_and(|guid| guid.as_slice() == id);
    if let Some(list) = VIRTUAL.iter().find(|(text, _)| is(text)).and_then(|&(_, csidl)| shellfolder::special_items(csidl)) {
        return shellfolder::alloc_list(ctx, memory, &list);
    }
    let slot = scratch(ctx, memory, 8);
    let hr = api_whole(ctx, memory, "SHELL32.dll", "SHGetKnownFolderPath", &[a[0], a[1], a[2], slot.into()]);
    let text = memory.read_u32(slot).unwrap_or(0);
    release(ctx, slot);
    if hr != S_OK || text == 0 {
        return 0;
    }
    let path = String::from_utf16_lossy(&read_text_at(memory, text.into(), true));
    release(ctx, text);
    crate::win32::unicode::make_pidl(ctx, memory, &path)
}

// ── The registry ─────────────────────────────────────────────────────────

/// SHQueryValueEx(key, name, reserved, &type, data, &size).
fn query(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64], wide: bool) -> u32 {
    let (kind_at, data, size_at) = (a[3], a[4], a[5]);
    if data != 0 && size_at == 0 {
        return ERROR_INVALID_PARAMETER;
    }
    let function = if wide { "RegQueryValueExW" } else { "RegQueryValueExA" };
    let slots = scratch(ctx, memory, 16);
    let ask = |memory: &mut dyn GuestMemory, buffer: u32| {
        let status = forward_whole(ctx, memory, "ADVAPI32.dll", function, &[a[0], a[1], 0, slots.into(), buffer.into(), u64::from(slots) + 8]);
        (status, memory.read_u32(slots).unwrap_or(0), memory.read_u32(slots + 8).unwrap_or(0))
    };
    let (mut status, kind, stored) = ask(memory, 0);
    let mut bytes = Vec::new();
    if status == 0 && stored != 0 && size_at != 0 {
        let buffer = scratch(ctx, memory, stored as usize);
        status = ask(memory, buffer).0;
        bytes = memory.read_bytes(buffer, stored as usize).unwrap_or_default();
        release(ctx, buffer);
    }
    release(ctx, slots);
    if kind_at != 0 {
        let told = if status != 0 { 0 } else if kind == REG_EXPAND_SZ { REG_SZ } else { kind };
        let _ = memory.write_u32_at(kind_at, told);
    }
    if status != 0 || size_at == 0 {
        return status;
    }
    let size = unit(wide) as usize;
    let nul = |bytes: &[u8]| bytes.len() >= size && bytes[bytes.len() - size..].iter().all(|&b| b == 0);
    // The bytes given, the room they take, the size asked for.
    let (given, room, asked) = match kind {
        REG_SZ => {
            let mut given = bytes[..bytes.len() / size * size].to_vec();
            if !nul(&given) {
                given.resize(given.len() + size, 0);
            }
            let room = given.len().max(bytes.len());
            (given, room, bytes.len() + size)
        }
        REG_EXPAND_SZ => {
            let units: Vec<u16> = if wide {
                bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect()
            } else {
                bytes.iter().map(|&b| crate::win32::unicode::cp_unit(crate::win32::unicode::ACP, b)).collect()
            };
            let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
            let text = crate::win32::env::expand(ctx, &String::from_utf16_lossy(&units[..end]));
            let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
            let given = if wide { units.iter().flat_map(|u| u.to_le_bytes()).collect() } else { crate::win32::unicode::wide_to_cp(crate::win32::unicode::ACP, &units) };
            let room = given.len().max(bytes.len());
            (given, room, room)
        }
        REG_MULTI_SZ => {
            let mut given = bytes[..bytes.len() / size * size].to_vec();
            while !(nul(&given) && nul(&given[..given.len() - size])) {
                given.resize(given.len() + size, 0);
            }
            let room = given.len();
            (given, room, bytes.len() + 2 * size)
        }
        _ => {
            let room = bytes.len();
            (bytes, room, room)
        }
    };
    let offered = memory.read_u32_at(size_at).unwrap_or(0) as usize;
    let fits = data != 0 && offered >= room;
    if fits {
        let _ = memory.write_bytes_at(data, &given);
    }
    // (An expanded string's size stays that of the longer of the two.)
    let told = if !fits { asked } else if kind == REG_EXPAND_SZ { room } else { given.len() };
    let _ = memory.write_u32_at(size_at, told as u32);
    if data == 0 || fits { 0 } else { ERROR_MORE_DATA }
}

/// CABINETSTATE: cLength, nVersion, the flags, fMenuEnumFilter. OTW keeps
/// none itself; a program may have stored one.
fn cabinet_state(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, room: usize) -> u32 {
    const DEFAULTS: [u8; 12] = [12, 0, 2, 0, 0x0A, 1, 0, 0, 0x60, 0, 0, 0];
    const HKEY_CURRENT_USER: u32 = 0x8000_0001;
    if out == 0 {
        return 0;
    }
    let wide = |text: &str| text.encode_utf16().collect::<Vec<_>>();
    let key = scratch_wide(ctx, memory, &wide("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\CabinetState"), 0);
    let value = scratch_wide(ctx, memory, &wide("Settings"), 0);
    let block = scratch(ctx, memory, 24);
    let _ = memory.write_u32(block + 12, 12);
    let stored = api(ctx, memory, "SHLWAPI.dll", "SHGetValueW", &[HKEY_CURRENT_USER, key, value, 0, block, block + 12]) == 0 && memory.read_u32(block + 12) == Some(12);
    let mut state = memory.read_bytes(block, 12).filter(|_| stored).unwrap_or_else(|| DEFAULTS.to_vec());
    for va in [key, value, block] {
        release(ctx, va);
    }
    let length = room.min(state.len());
    state[..2].copy_from_slice(&(length as u16).to_le_bytes());
    let _ = memory.write_bytes_at(out, &state[..length]);
    u32::from(stored)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    let wide = is_wide(name);
    let a = whole_all(ctx, args);
    Some(match name {
        "ReadCabinetState" => cabinet_state(ctx, memory, a[0], a[1] as u32 as usize),
        // (id, flags, token, &list)
        "SHGetKnownFolderIDList" => {
            if a[3] == 0 {
                return Some(E_INVALIDARG);
            }
            let list = known_list(ctx, memory, &a);
            let _ = memory.write_ptr_at(a[3], list.into());
            if list == 0 { FACILITY_WIN32 | ERROR_FILE_NOT_FOUND } else { S_OK }
        }
        // (folder, list, bind context, IID, &object)
        "SHBindToObject" => crate::win32::shellfolder::bind_object_at(ctx, memory, &a),
        _ => match &name[..name.len() - 1] {
            "PathMakePretty" => {
                if a[0] == 0 {
                    return Some(0);
                }
                let made = pretty(&read_text_at(memory, a[0], wide));
                if let Some(path) = &made {
                    write_text_at(memory, a[0], path, wide, true);
                }
                made.is_some().into()
            }
            "PathUndecorate" => {
                if a[0] != 0 {
                    if let Some(path) = undecorated(&read_text_at(memory, a[0], wide)) {
                        write_text_at(memory, a[0], &path, wide, true);
                    }
                }
                0
            }
            // (path, buffer, its characters)
            "PathSearchAndQualify" => {
                let (file, room) = (read_text_at(memory, a[0], wide), args[2] as usize);
                let path = if file.is_empty() { file } else { qualified(ctx, memory, &file) };
                let fits = !path.is_empty() && path.len() < room;
                if a[1] != 0 && room != 0 {
                    write_text_at(memory, a[1], if fits { &path } else { &[] }, wide, true);
                }
                fits.into()
            }
            // (buffer, its characters, milliseconds, digits)
            "StrFromTimeInterval" => {
                let mut text: Vec<u16> = interval(args[2], (args[3] as i32).max(0) as u32).encode_utf16().collect();
                if a[0] != 0 {
                    if args[1] == 0 {
                        return Some(read_text_at(memory, a[0], wide).len() as u32);
                    }
                    text.truncate(args[1] as usize - 1);
                    write_text_at(memory, a[0], &text, wide, true);
                }
                text.len() as u32
            }
            // (window, site, path, flags)
            "SHPathPrepareForWrite" => {
                if a[2] == 0 {
                    return Some(E_INVALIDARG);
                }
                let path = read_text_at(memory, a[2], wide);
                prepared(ctx, memory, a[0], &path, a[3])
            }
            "SHQueryValueEx" => query(ctx, memory, &a, wide),
            // (window, CSIDL and flags, token, SHGFP_TYPE, folder below, out)
            "SHGetFolderPathAndSubDir" => {
                if a[5] == 0 {
                    return Some(E_INVALIDARG);
                }
                let sub = read_text_at(memory, a[4], wide);
                match folder_and_below(ctx, memory, a[1], &sub) {
                    Ok(path) => {
                        write_text_at(memory, a[5], &path, wide, true);
                        S_OK
                    }
                    Err(hr) => {
                        // (The W function leaves the buffer for a CSIDL
                        // without a path.)
                        if !wide || !matches!(hr, E_FAIL | E_INVALIDARG) {
                            write_text_at(memory, a[5], &[], wide, true);
                        }
                        hr
                    }
                }
            }
            _ => return None,
        },
    })
}

#[cfg(test)]
#[path = "shell_more_tests.rs"]
mod tests;
