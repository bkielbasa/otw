//! Vendor firmware: some adapters do not work until the host loads
//! firmware into them (Intel's in their bootloader) or work badly without
//! a patch (Realtek's). The files are Linux's (linux-firmware: `rtl_bt/`,
//! `intel/`), copied to `C:\ProgramData\OTW\Bluetooth\firmware`. This is
//! what the host needs to know: which file, and the commands that carry
//! it. Pure: tested with made-up files.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::hci::{command, opcode};

/// Where firmware files are looked for (as the kernel names drive C:).
pub const DIRECTORY: &str = "/C/ProgramData/OTW/Bluetooth/firmware";

pub const MANUFACTURER_INTEL: u16 = 2;
pub const MANUFACTURER_REALTEK: u16 = 93;

// ── Realtek ──

pub const RTL_READ_ROM_VERSION: u16 = opcode(0x3F, 0x6D);
pub const RTL_DOWNLOAD: u16 = opcode(0x3F, 0x20);

/// The patch file of a Realtek chip (by LMP subversion and HCI revision,
/// as Read Local Version Information gives them before it is patched).
pub fn realtek_file(lmp_subversion: u16, hci_revision: u16) -> Option<&'static str> {
    Some(match (lmp_subversion, hci_revision) {
        (0x8723, 0xB) => "rtl_bt/rtl8723b_fw.bin",
        (0x8723, 0xD) => "rtl_bt/rtl8723d_fw.bin",
        (0x8821, 0xA) => "rtl_bt/rtl8821a_fw.bin",
        (0x8821, 0xC) => "rtl_bt/rtl8821c_fw.bin",
        (0x8761, 0xA) => "rtl_bt/rtl8761a_fw.bin",
        (0x8761, 0xB) => "rtl_bt/rtl8761bu_fw.bin",
        (0x8822, 0xB) => "rtl_bt/rtl8822b_fw.bin",
        (0x8822, 0xC) => "rtl_bt/rtl8822cu_fw.bin",
        (0x8852, 0xA) => "rtl_bt/rtl8852au_fw.bin",
        (0x8852, 0xB) => "rtl_bt/rtl8852bu_fw.bin",
        (0x8852, 0xC) => "rtl_bt/rtl8852cu_fw.bin",
        _ => return None,
    })
}

/// The patch for the chip with this ROM version, out of an "epatch" file
/// (the file's version in its last four bytes, as the chip wants).
pub fn realtek_patch(file: &[u8], rom_version: u8) -> Result<Vec<u8>, String> {
    if file.starts_with(b"RTBTCore") {
        return Err("Realtek firmware of the newer format is not supported yet".into());
    }
    if !file.starts_with(b"Realtech") || file.len() < 14 {
        return Err("not a Realtek patch file".into());
    }
    if !file.ends_with(&[0x51, 0x04, 0xFD, 0x77]) {
        return Err("the Realtek patch file has no extension signature".into());
    }
    let version = u32::from_le_bytes(file[8..12].try_into().unwrap_or_default());
    let count = u16::from_le_bytes([file[12], file[13]]) as usize;
    let table = 14;
    let word = |at: usize| file.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let long = |at: usize| file.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    for i in 0..count {
        let chip = word(table + 2 * i).ok_or("the patch table is cut short")?;
        if chip != rom_version as u16 + 1 {
            continue;
        }
        let length = word(table + 2 * count + 2 * i).ok_or("the patch table is cut short")? as usize;
        let offset = long(table + 4 * count + 4 * i).ok_or("the patch table is cut short")? as usize;
        let mut patch = file.get(offset..offset + length).ok_or("the patch lies outside the file")?.to_vec();
        if patch.len() < 4 {
            return Err("the patch is too short".into());
        }
        let n = patch.len();
        patch[n - 4..].copy_from_slice(&version.to_le_bytes());
        return Ok(patch);
    }
    Err(format!("no patch for ROM version {rom_version}"))
}

/// The download commands carrying a patch: 252 bytes each, numbered
/// (the last one marked).
pub fn realtek_commands(patch: &[u8]) -> Vec<Vec<u8>> {
    let count = patch.len().div_ceil(252);
    patch
        .chunks(252)
        .enumerate()
        .map(|(i, chunk)| {
            let mut index = if i > 0x7F { (i & 0x7F) + 1 } else { i } as u8;
            if i + 1 == count {
                index |= 0x80;
            }
            let mut p = Vec::with_capacity(1 + chunk.len());
            p.push(index);
            p.extend_from_slice(chunk);
            command(RTL_DOWNLOAD, &p)
        })
        .collect()
}

// ── Intel ──

pub const INTEL_RESET: u16 = opcode(0x3F, 0x01);
pub const INTEL_READ_VERSION: u16 = opcode(0x3F, 0x05);
pub const INTEL_SECURE_SEND: u16 = opcode(0x3F, 0x09);
pub const INTEL_READ_BOOT_PARAMS: u16 = opcode(0x3F, 0x0D);

/// What Intel Read Version (the older, fixed layout) says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IntelVersion {
    pub hw_variant: u8,
    /// 0x06: the bootloader runs (firmware needed); 0x23: the firmware.
    pub fw_variant: u8,
}

impl IntelVersion {
    /// From the command's return parameters (status first). None for the
    /// newer layout (type-length-value), not supported yet.
    pub fn parse(data: &[u8]) -> Option<Self> {
        if data.len() != 10 || data[0] != 0 {
            return None;
        }
        Some(Self { hw_variant: data[2], fw_variant: data[4] })
    }

    pub fn bootloader(&self) -> bool {
        self.fw_variant == 0x06
    }
}

/// The firmware file of an Intel adapter in its bootloader, from its
/// hardware variant and device revision (Read Boot Params).
pub fn intel_file(version: IntelVersion, boot_params: &[u8]) -> Option<String> {
    // Status, OTP format, content, path, then the device revision.
    let revision = u16::from_le_bytes([*boot_params.get(4)?, *boot_params.get(5)?]);
    Some(format!("intel/ibt-{}-{}.sfi", version.hw_variant, revision))
}

/// The commands that load an Intel .sfi file (its signed header, public
/// key and signature, then its commands in pieces a multiple of four
/// bytes long), and the boot address to reset into.
pub fn intel_commands(file: &[u8]) -> Result<(Vec<Vec<u8>>, u32), String> {
    const HEADER: usize = 128;
    const KEY: usize = 256;
    const SIGNATURE: usize = 256;
    let body = HEADER + KEY + SIGNATURE + 4;
    if file.len() < body {
        return Err("the Intel firmware file is too short".into());
    }
    let mut commands = Vec::new();
    let mut send = |kind: u8, data: &[u8]| {
        for chunk in data.chunks(252) {
            let mut p = Vec::with_capacity(1 + chunk.len());
            p.push(kind);
            p.extend_from_slice(chunk);
            commands.push(command(INTEL_SECURE_SEND, &p));
        }
    };
    send(0x00, &file[..HEADER]);
    send(0x03, &file[HEADER..HEADER + KEY]);
    send(0x02, &file[HEADER + KEY..HEADER + KEY + SIGNATURE]);
    let mut boot_address = 0;
    let (mut start, mut at) = (body, body);
    while at + 3 <= file.len() {
        let op = u16::from_le_bytes([file[at], file[at + 1]]);
        let length = file[at + 2] as usize;
        if at + 3 + length > file.len() {
            return Err("an Intel firmware command is cut short".into());
        }
        // The boot address is in the "write boot params" command.
        if op == 0xFC0E && length >= 4 {
            boot_address = u32::from_le_bytes(file[at + 3..at + 7].try_into().unwrap_or_default());
        }
        at += 3 + length;
        if (at - start) % 4 == 0 {
            send(0x01, &file[start..at]);
            start = at;
        }
    }
    if start != at {
        return Err("the Intel firmware's commands do not end on a four-byte boundary".into());
    }
    Ok((commands, boot_address))
}

/// Reset into the loaded firmware.
pub fn intel_reset(boot_address: u32) -> Vec<u8> {
    let mut p = alloc::vec![0x00, 0x01, 0x00, 0x01];
    p.extend_from_slice(&boot_address.to_le_bytes());
    command(INTEL_RESET, &p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    /// An epatch file with patches for chips 1 and 2.
    fn epatch() -> Vec<u8> {
        let mut f = b"Realtech".to_vec();
        f.extend_from_slice(&0x1122_3344u32.to_le_bytes());
        f.extend_from_slice(&2u16.to_le_bytes());
        f.extend_from_slice(&1u16.to_le_bytes());
        f.extend_from_slice(&2u16.to_le_bytes());
        f.extend_from_slice(&6u16.to_le_bytes());
        f.extend_from_slice(&8u16.to_le_bytes());
        let base = (f.len() + 8) as u32;
        f.extend_from_slice(&base.to_le_bytes());
        f.extend_from_slice(&(base + 6).to_le_bytes());
        f.extend_from_slice(&[1, 1, 1, 1, 1, 1]);
        f.extend_from_slice(&[2, 2, 2, 2, 2, 2, 2, 2]);
        f.extend_from_slice(&[0x51, 0x04, 0xFD, 0x77]);
        f
    }

    #[test]
    fn the_patch_for_the_rom_version_is_chosen() {
        // ROM version 1 is chip 2.
        assert_eq!(realtek_patch(&epatch(), 1).unwrap(), [2, 2, 2, 2, 0x44, 0x33, 0x22, 0x11]);
        assert_eq!(realtek_patch(&epatch(), 0).unwrap(), [1, 1, 0x44, 0x33, 0x22, 0x11]);
        assert!(realtek_patch(&epatch(), 5).is_err());
        assert!(realtek_patch(b"RTBTCore....", 0).is_err());
        assert!(realtek_patch(b"nonsense", 0).is_err());
        assert_eq!(realtek_file(0x8761, 0xB), Some("rtl_bt/rtl8761bu_fw.bin"));
        assert_eq!(realtek_file(0x1234, 0), None);
    }

    #[test]
    fn a_patch_goes_in_numbered_252_byte_pieces() {
        let commands = realtek_commands(&vec![7u8; 252 * 0x81 + 10]);
        assert_eq!(commands.len(), 0x82);
        assert_eq!(commands[0][..4], [0x20, 0xFC, 253, 0]);
        assert_eq!(commands[0x7F][3], 0x7F);
        // Past 0x7F the numbers wrap (to 1).
        assert_eq!(commands[0x80][3], 0x01);
        // The last is marked.
        assert_eq!(commands[0x81][..4], [0x20, 0xFC, 11, 0x80 | 0x02]);
    }

    #[test]
    fn intel_versions_and_files() {
        let version = IntelVersion::parse(&[0, 0x37, 0x0B, 0x10, 0x06, 0x10, 0, 0, 0, 0]).unwrap();
        assert!(version.bootloader());
        assert_eq!(intel_file(version, &[0, 0, 0, 0, 0x05, 0x00]).as_deref(), Some("intel/ibt-11-5.sfi"));
        assert_eq!(IntelVersion::parse(&[0, 1, 2]), None);
    }

    #[test]
    fn intel_firmware_goes_header_key_signature_then_commands() {
        let mut file = vec![0xAAu8; 128];
        file.extend_from_slice(&[0xBB; 256]);
        file.extend_from_slice(&[0xCC; 256]);
        file.extend_from_slice(&[0; 4]);
        // A 1-byte command (4 bytes), then boot params (3 + 5: 8 bytes).
        file.extend_from_slice(&[0x01, 0xFC, 1, 9]);
        file.extend_from_slice(&[0x0E, 0xFC, 5, 0x00, 0x08, 0x10, 0x00, 0]);
        let (commands, boot) = intel_commands(&file).unwrap();
        assert_eq!(boot, 0x0010_0800);
        // Header (1), key (2), signature (2), then the two commands.
        assert_eq!(commands.len(), 7);
        assert_eq!(commands[0][3], 0x00);
        assert_eq!(commands[1][3], 0x03);
        assert_eq!(commands[3][3], 0x02);
        assert_eq!(commands[5][3..], [0x01, 0x01, 0xFC, 1, 9]);
        assert_eq!(commands[6][2], 9);
        assert_eq!(intel_reset(boot), [0x01, 0xFC, 8, 0, 1, 0, 1, 0x00, 0x08, 0x10, 0x00]);
        // A command running past the end.
        file.extend_from_slice(&[0x01, 0xFC, 9]);
        assert!(intel_commands(&file).is_err());
    }
}
