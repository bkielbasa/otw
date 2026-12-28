//! QueryDosDeviceA and W: what each MS-DOS device name is, and the list of
//! every name (#1410, #1527; view1409.c's `mapped1410 dosdevice` and
//! `dosdevices1527` lines).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The names every Windows has besides the drive letters, and the NT
/// device each is (as measured; GLOBALROOT is the empty string).
const STANDARD: &[(&str, &str)] = &[
    ("NUL", "\\Device\\Null"),
    ("CON", "\\Device\\ConDrv\\Console"),
    ("PRN", "\\DosDevices\\LPT1"),
    ("AUX", "\\DosDevices\\COM1"),
    ("PIPE", "\\Device\\NamedPipe"),
    ("MAILSLOT", "\\Device\\MailSlot"),
    ("UNC", "\\Device\\Mup"),
    ("GLOBALROOT", ""),
    ("PhysicalDrive0", "\\Device\\Harddisk0\\DR0"),
    ("CONIN$", "\\Device\\ConDrv\\CurrentIn"),
    ("CONOUT$", "\\Device\\ConDrv\\CurrentOut"),
    ("Global", "\\Global??"),
];

/// Every MS-DOS device name, as QueryDosDevice(NULL) lists them: the
/// standard names, those programs defined (`dos_defined`), then each
/// drive letter there is (`C:`).
pub fn dos_device_names() -> Vec<String> {
    let mask = drive_letters();
    STANDARD.iter().map(|(name, _)| (*name).to_string()).chain(dos_defined::defined_names()).chain((b'A'..=b'Z').filter(|l| mask & 1 << (l - b'A') != 0).map(|l| format!("{}:", l as char))).collect()
}

/// The standard name whose device is `device`.
pub(super) fn standard_name(device: &str) -> Option<&'static str> {
    STANDARD.iter().find(|(_, target)| target.eq_ignore_ascii_case(device)).map(|(name, _)| *name)
}

/// Whether `name` is a device or a drive OTW has itself, not one a
/// program defined (DefineDosDevice, #2260).
pub fn is_own_device(name: &str) -> bool {
    let drives = own_drive_letters() | crate::win32::netfs::mapped_letters();
    let is_drive = matches!(name.as_bytes(), [letter, b':'] if letter.is_ascii_alphabetic() && drives & 1 << (letter.to_ascii_uppercase() - b'A') != 0);
    is_drive || STANDARD.iter().any(|(known, _)| known.eq_ignore_ascii_case(name))
}

/// Whether `name` begins with the letter of a drive there is.
fn is_there(name: &[u16]) -> bool {
    match name {
        [letter, colon, ..] if *colon == u16::from(b':') && *letter < 0x80 && (*letter as u8).is_ascii_alphabetic() => drive_letters() & 1 << ((*letter as u8).to_ascii_uppercase() - b'A') != 0,
        _ => false,
    }
}

/// What QueryDosDevice says of `name` (#1410, view1409.c's `mapped1410
/// dosdevice` line): a drive there is (`C:`, `c:`) its volume's device
/// (`volume_device`); a drive's root (`C:\`) ERROR_INVALID_HANDLE; a
/// standard name (`NUL`, any case) its device; one a program defined all
/// it stands for, a NUL between (`dos_defined`); any other name
/// ERROR_FILE_NOT_FOUND, with a backslash in it ERROR_PATH_NOT_FOUND
/// (`kern2260.c`, section `dos`, #2260).
pub fn dos_device(name: &[u16]) -> Result<String, u32> {
    let text = String::from_utf16_lossy(name);
    if let Some((_, device)) = STANDARD.iter().find(|(known, _)| known.eq_ignore_ascii_case(&text)) {
        return Ok((*device).to_string());
    }
    if let Some(list) = dos_defined::device_list(&text) {
        return Ok(list);
    }
    if text.is_empty() {
        return Err(6);
    }
    if !is_there(name) && text.contains('\\') {
        return Err(3);
    }
    let letter = match name {
        [letter, colon, ..] if *colon == u16::from(b':') && *letter < 0x80 && (*letter as u8).is_ascii_alphabetic() => (*letter as u8).to_ascii_uppercase(),
        _ => return Err(2),
    };
    if drive_letters() & 1 << (letter - b'A') == 0 {
        return Err(2);
    }
    match &name[2..] {
        [] => Ok(volume_device(letter)),
        [slash] if *slash == u16::from(b'\\') => Err(6),
        _ => Err(2),
    }
}

/// What QueryDosDevice(NULL) stores of `names` in `room` characters, `wide`
/// or not, in a 64-bit process or not (`dos1535-windows-x64.txt`, `-x86.txt`,
/// #1535, scripts/windows-oracle/pipe1582.c `dos`): the list (each name
/// NUL-ended, one NUL more) when it fits whole; else, for W, nothing below
/// the first name and its NUL and 6 characters (29 in a 32-bit process),
/// the first name from there, and for A nothing (Windows takes the names
/// from the directory in blocks, the first of them of some 60 names, and
/// copies a block when all of it fits, so on its own list of 150 names a
/// buffer of 1000 characters gets the first name only; OTW's list is one
/// block). Returns the characters and whether they are the whole list.
pub fn dos_list_stored(names: &[Vec<u16>], room: usize, wide: bool, x64: bool) -> (Vec<u16>, bool) {
    let whole: usize = names.iter().map(|n| n.len() + 1).sum::<usize>() + 1;
    if room >= whole {
        let mut stored: Vec<u16> = names.iter().flat_map(|n| n.iter().copied().chain([0])).collect();
        stored.push(0);
        return (stored, true);
    }
    match names.first() {
        Some(first) if wide && room >= first.len() + 1 + if x64 { 6 } else { 29 } => {
            let mut stored = first.clone();
            stored.push(0);
            (stored, false)
        }
        _ => (Vec::new(), false),
    }
}

/// QueryDosDevice(name, buffer, room) as (the return value, the last
/// error, the characters stored), measured on Windows (#1410, #1527,
/// #1535). A name: its device and two NULs (a list of one); a short W
/// buffer gets the device and one NUL when they fit, else nothing. No
/// name: every name (`dos_device_names`), each NUL-ended, and one NUL more
/// (`dos_list_stored`); a short buffer is 0 and ERROR_INSUFFICIENT_BUFFER.
pub fn dos_query(name: Option<&[u16]>, room: u32, wide: bool) -> (u32, u32, Vec<u16>) {
    dos_query_in(name, room, wide, true)
}

/// `dos_query` for a 64-bit process or a 32-bit one.
pub fn dos_query_in(name: Option<&[u16]>, room: u32, wide: bool, x64: bool) -> (u32, u32, Vec<u16>) {
    let Some(name) = name else {
        let names: Vec<Vec<u16>> = dos_device_names().iter().map(|n| n.encode_utf16().collect()).collect();
        let (stored, whole) = dos_list_stored(&names, room as usize, wide, x64);
        return if whole { (stored.len() as u32, 0, stored) } else { (0, 122, stored) };
    };
    let device = match dos_device(name) {
        Ok(device) => device,
        Err(code) => return (0, code, Vec::new()),
    };
    let mut units: Vec<u16> = device.encode_utf16().collect();
    let length = units.len() as u32;
    // Room for the name and one NUL: those stored, and still 0.
    let nuls = room.saturating_sub(length).min(2);
    if nuls < 2 {
        if nuls == 1 && wide {
            units.push(0);
            return (0, 122, units);
        }
        return (0, 122, Vec::new());
    }
    units.extend([0, 0]);
    (length + 2, 0, units)
}

/// QueryDosDeviceA/W(name, buffer, characters): `dos_query` for the name
/// (NULL for the list of every name) written to the guest.
/// The name and the buffer are whole: a 64-bit program's above 4 GiB were
/// read and written at their low halves (#2028).
pub fn query_dos_device(ctx: &crate::win32::ApiContext, memory: &mut dyn crate::win32::GuestMemory, name: u64, buffer: u64, room: u32, wide: bool) -> u32 {
    let asked: Option<Vec<u16>> = (name != 0).then(|| {
        if wide {
            crate::win32::unicode::read_wstr_at(memory, name)
        } else {
            let mut bytes = Vec::new();
            while bytes.len() < 260 {
                match memory.read_bytes_at(name + bytes.len() as u64, 1).and_then(|b| b.first().copied()) {
                    Some(0) | None => break,
                    Some(byte) => bytes.push(byte),
                }
            }
            crate::win32::unicode::ansi_to_wide(&bytes)
        }
    });
    let x64 = ctx.shared.borrow().x64;
    let (value, error, units) = dos_query_in(asked.as_deref(), room, wide, x64);
    if !units.is_empty() {
        let bytes: Vec<u8> = if wide { units.iter().flat_map(|u| u.to_le_bytes()).collect() } else { units.iter().map(|&u| u as u8).collect() };
        let _ = memory.write_bytes_at(buffer, &bytes);
    }
    if error != 0 {
        ctx.shared.borrow_mut().last_error = error;
    }
    value
}
