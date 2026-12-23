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
/// standard names, then each drive letter there is (`C:`).
pub fn dos_device_names() -> Vec<String> {
    let mask = drive_letters();
    STANDARD.iter().map(|(name, _)| (*name).to_string()).chain((b'A'..=b'Z').filter(|l| mask & 1 << (l - b'A') != 0).map(|l| format!("{}:", l as char))).collect()
}

/// What QueryDosDevice says of `name` (#1410, view1409.c's `mapped1410
/// dosdevice` line): a drive there is (`C:`, `c:`) its volume's device
/// (`volume_device`); a drive's root (`C:\`) ERROR_INVALID_HANDLE; a
/// standard name (`NUL`, any case) its device; any other name
/// ERROR_FILE_NOT_FOUND.
pub fn dos_device(name: &[u16]) -> Result<String, u32> {
    let text = String::from_utf16_lossy(name);
    if let Some((_, device)) = STANDARD.iter().find(|(known, _)| known.eq_ignore_ascii_case(&text)) {
        return Ok((*device).to_string());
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

/// QueryDosDevice(name, buffer, room) as (the return value, the last
/// error, the characters stored), measured on Windows (#1410, #1527).
/// A name: its device and two NULs (a list of one); a short W buffer gets
/// the device and one NUL when they fit, else nothing. No name: every
/// name (`dos_device_names`), each NUL-ended, and one NUL more; a short
/// W buffer gets the whole names that fit with a NUL to spare after them
/// (the one that does not and the rest are left out), the A function a
/// short buffer nothing. A short buffer is 0 and ERROR_INSUFFICIENT_BUFFER.
pub fn dos_query(name: Option<&[u16]>, room: u32, wide: bool) -> (u32, u32, Vec<u16>) {
    let Some(name) = name else {
        let mut stored: Vec<u16> = Vec::new();
        let mut left = room as usize;
        for each in dos_device_names() {
            let units: Vec<u16> = each.encode_utf16().collect();
            if units.len() + 2 > left {
                return (0, 122, if wide { stored } else { Vec::new() });
            }
            left -= units.len() + 1;
            stored.extend(units);
            stored.push(0);
        }
        if left == 0 {
            return (0, 122, if wide { stored } else { Vec::new() });
        }
        stored.push(0);
        return (stored.len() as u32, 0, stored);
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
pub fn query_dos_device(ctx: &crate::win32::ApiContext, memory: &mut dyn crate::win32::GuestMemory, name: u32, buffer: u32, room: u32, wide: bool) -> u32 {
    let asked: Option<Vec<u16>> = (name != 0).then(|| {
        if wide {
            crate::win32::unicode::read_wstr(memory, name)
        } else {
            let mut bytes = Vec::new();
            while bytes.len() < 260 {
                match memory.read_bytes(name + bytes.len() as u32, 1).and_then(|b| b.first().copied()) {
                    Some(0) | None => break,
                    Some(byte) => bytes.push(byte),
                }
            }
            crate::win32::unicode::ansi_to_wide(&bytes)
        }
    });
    let (value, error, units) = dos_query(asked.as_deref(), room, wide);
    if !units.is_empty() {
        let bytes: Vec<u8> = if wide { units.iter().flat_map(|u| u.to_le_bytes()).collect() } else { units.iter().map(|&u| u as u8).collect() };
        let _ = memory.write_bytes(buffer, &bytes);
    }
    if error != 0 {
        ctx.shared.borrow_mut().last_error = error;
    }
    value
}
