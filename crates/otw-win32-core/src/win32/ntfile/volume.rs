//! NtQueryVolumeInformationFile (and ZwQueryVolumeInformationFile) over
//! what GetVolumeInformation and GetDiskFreeSpaceEx say of a drive, as
//! measured on Windows (`scripts/windows-oracle/ntfile1599.c`, #1599):
//! - a file's or folder's volume answers the volume, size, device,
//!   attribute, control, full size, object id, sector size and data copy
//!   classes; the driver path and volume flags classes are
//!   STATUS_INVALID_PARAMETER, the label (set only) and classes past the
//!   last STATUS_INVALID_INFO_CLASS;
//! - a pipe's (NPFS) the volume (label `NamedPipe`, no serial), size (no
//!   units, 1 sector of 1 byte), device, attribute (`NPFS`) and full size
//!   (all 0) classes, the others STATUS_NOT_SUPPORTED (the control class
//!   STATUS_ACCESS_DENIED without the right to read);
//! - the console's and NUL's the device class only, the rest
//!   STATUS_INVALID_DEVICE_REQUEST;
//! - a name that does not fit (the label, the file system's) is
//!   STATUS_BUFFER_OVERFLOW with the buffer full.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::query::{
    deliver, handle_arg, kind_of, units_bytes, writable_at, write_io_status_at, Answer, Kind, STATUS_ACCESS_DENIED, STATUS_ACCESS_VIOLATION, STATUS_INFO_LENGTH_MISMATCH,
    STATUS_INVALID_DEVICE_REQUEST, STATUS_INVALID_HANDLE, STATUS_INVALID_INFO_CLASS, STATUS_INVALID_PARAMETER,
};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const STATUS_NOT_SUPPORTED: u32 = 0xC000_00BB;

/// The classes there is a query of and their fixed parts.
pub fn fixed_length(class: u32) -> Option<usize> {
    Some(match class {
        1 | 3 => 24,
        4 => 8,
        5 => 16,
        6 => 48,
        7 => 32,
        8 => 64,
        11 => 28,
        9 | 10 | 12 | 13 => 4,
        _ => return None,
    })
}

/// What a volume says of itself (GetVolumeInformation's and
/// GetDiskFreeSpaceEx's numbers).
#[derive(Debug, Clone, Default)]
pub(crate) struct Volume {
    pub label: String,
    pub file_system: String,
    pub serial: u32,
    pub flags: u32,
    pub max_component: u32,
    pub total: u64,
    pub free: u64,
    pub cluster: u32,
}

/// The volume the file open as `handle` is on: its drive's.
fn volume_of(ctx: &ApiContext, handle: u32) -> Volume {
    let path = ctx.shared.borrow().file_paths.get(&handle).cloned().unwrap_or_default();
    let absolute = crate::win32::crt::absolute(ctx, &path);
    let letter = if absolute.len() >= 2 && absolute[1] == b':' { absolute[0] } else { b'C' };
    let (file_system, label) = crate::win32::crt::drive_file_system(letter);
    // GetDiskFreeSpaceEx's numbers: a drive whose volume does not say,
    // 8 GB free of 16.
    let (free, total, cluster) = crate::win32::crt::drive_space(letter).unwrap_or((8 << 30, 16 << 30, 4096));
    // GetVolumeInformation's serial, name length and flags.
    Volume { label, file_system, serial: 0x1234_5678, flags: 0x1F, max_component: 255, total, free, cluster: cluster.max(512) }
}

/// `answer` into the caller's buffer (`query::deliver`); a file system's
/// name cut short says how much of it is there.
pub(crate) fn deliver_class(memory: &mut dyn GuestMemory, buffer: u64, length: usize, class: u32, answer: &Answer) -> Option<(u32, u64)> {
    let (status, information) = deliver(memory, buffer, length, answer)?;
    if class == 5 && status != 0 {
        memory.write_u32_at(buffer + 8, information as u32 - 12)?;
    }
    Some((status, information))
}

fn put32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn put64(bytes: &mut [u8], at: usize, value: u64) {
    bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
}

/// FILE_FS_VOLUME_INFORMATION: creation time, serial, label length,
/// SupportsObjects, label.
fn volume_information(time: u64, serial: u32, label: &str, objects: bool) -> Vec<u8> {
    let label: Vec<u16> = label.encode_utf16().collect();
    let mut bytes = vec![0u8; 18];
    put64(&mut bytes, 0, time);
    put32(&mut bytes, 8, serial);
    put32(&mut bytes, 12, label.len() as u32 * 2);
    bytes[16] = u8::from(objects);
    bytes.extend(units_bytes(&label));
    bytes
}

/// FILE_FS_ATTRIBUTE_INFORMATION: flags, longest name, the file system's
/// name.
fn attribute_information(flags: u32, max_component: u32, name: &str) -> Vec<u8> {
    let name: Vec<u16> = name.encode_utf16().collect();
    let mut bytes = vec![0u8; 12];
    put32(&mut bytes, 0, flags);
    put32(&mut bytes, 4, max_component);
    put32(&mut bytes, 8, name.len() as u32 * 2);
    bytes.extend(units_bytes(&name));
    bytes
}

/// FILE_FS_SIZE_INFORMATION and FILE_FS_FULL_SIZE_INFORMATION's numbers.
fn sizes(total_units: u64, free_units: u64, sectors: u32, bytes_per_sector: u32, full: bool) -> Vec<u8> {
    let mut bytes = vec![0u8; if full { 32 } else { 24 }];
    put64(&mut bytes, 0, total_units);
    put64(&mut bytes, 8, free_units);
    let mut at = 16;
    if full {
        put64(&mut bytes, 16, free_units);
        at = 24;
    }
    put32(&mut bytes, at, sectors);
    put32(&mut bytes, at + 4, bytes_per_sector);
    bytes
}

/// The volume class `class` (one of [`fixed_length`]'s) for a handle of
/// `kind` on `volume` (with `access`).
pub(crate) fn answer(class: u32, kind: Kind, volume: &Volume, access: u32) -> Result<Answer, u32> {
    let whole = false;
    let bytes = match (kind, class) {
        // The driver path's (any device's), the volume flags' and 13's
        // (a disk's).
        (_, 9) | (Kind::File | Kind::Directory, 10 | 13) => return Err(STATUS_INVALID_PARAMETER),
        (_, 4) => {
            // FILE_DEVICE_DISK (mounted), NAMED_PIPE, NULL (secure open),
            // CONSOLE; FILE_DEVICE_ALLOW_APPCONTAINER_TRAVERSAL but NUL's.
            let (device, characteristics) = match kind {
                Kind::File | Kind::Directory => (0x7, 0x2_0020),
                Kind::Pipe { .. } => (0x11, 0x2_0000),
                Kind::Nul => (0x15, 0x100),
                Kind::Console { .. } => (0x50, 0x2_0000),
            };
            [device, characteristics].iter().flat_map(|v: &u32| v.to_le_bytes()).collect()
        }
        (Kind::File | Kind::Directory, _) => {
            let cluster = u64::from(volume.cluster.max(512));
            let sectors = volume.cluster.max(512) / 512;
            match class {
                1 => volume_information(0x01D0_0000_0000_0000, volume.serial, &volume.label, volume.file_system == "NTFS"),
                3 => sizes(volume.total / cluster, volume.free / cluster, sectors, 512, false),
                5 => attribute_information(volume.flags, volume.max_component, &volume.file_system),
                // FILE_FS_CONTROL_INFORMATION: no quotas.
                6 => vec![0; 48],
                7 => sizes(volume.total / cluster, volume.free / cluster, sectors, 512, true),
                // FILE_FS_OBJECTID_INFORMATION: the volume's id from its serial.
                8 => {
                    let mut bytes = vec![0u8; 64];
                    put32(&mut bytes, 0, volume.serial);
                    put32(&mut bytes, 4, 0x4F54_5700);
                    bytes
                }
                // FILE_FS_SECTOR_SIZE_INFORMATION: 512-byte sectors in
                // 4 KiB physical ones, aligned (SSINFO_FLAGS_ALIGNED_DEVICE,
                // _PARTITION_ALIGNED_ON_DEVICE, _NO_SEEK_PENALTY).
                11 => [512u32, 4096, 4096, 4096, 0xB, 0, 0].iter().flat_map(|v| v.to_le_bytes()).collect(),
                // FILE_FS_DATA_COPY_INFORMATION: one copy.
                12 => 1u32.to_le_bytes().to_vec(),
                _ => return Err(STATUS_INVALID_PARAMETER),
            }
        }
        (Kind::Pipe { .. }, _) => match class {
            1 => volume_information(0, 0, "NamedPipe", false),
            3 => sizes(0, 0, 1, 1, false),
            5 => attribute_information(0x2, u32::MAX, "NPFS"),
            7 => vec![0; 32],
            6 if access & 0x1 == 0 => return Err(STATUS_ACCESS_DENIED),
            _ => return Err(STATUS_NOT_SUPPORTED),
        },
        (Kind::Nul | Kind::Console { .. }, _) => return Err(STATUS_INVALID_DEVICE_REQUEST),
    };
    Ok(Answer { bytes, whole })
}

/// NtQueryVolumeInformationFile(handle, &io status, buffer, length, class).
pub(crate) fn query(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0);
    // (The status block and the buffer whole, #1960.)
    let (status_at, buffer, length, class) = (p(1), p(2), p(3) as u32 as usize, p(4) as u32);
    let Some(fixed) = fixed_length(class) else {
        return STATUS_INVALID_INFO_CLASS;
    };
    if length < fixed {
        return STATUS_INFO_LENGTH_MISMATCH;
    }
    let ptr = memory.ptr_size();
    if !writable_at(memory, buffer, length) || !writable_at(memory, status_at, 2 * ptr as usize) {
        return STATUS_ACCESS_VIOLATION;
    }
    let Some(handle) = handle_arg(ctx, p(0)) else {
        return STATUS_INVALID_HANDLE;
    };
    let kind = match kind_of(ctx, handle) {
        Ok(kind) => kind,
        Err(status) => return status,
    };
    let volume = if kind.on_disk() { volume_of(ctx, handle) } else { Volume::default() };
    let access = super::query::facts(ctx, handle, kind).access;
    let answer = match answer(class, kind, &volume, access) {
        Ok(answer) => answer,
        Err(status) => return status,
    };
    match deliver_class(memory, buffer, length, class, &answer) {
        Some((status, information)) => {
            write_io_status_at(memory, status_at, status, information);
            status
        }
        None => STATUS_ACCESS_VIOLATION,
    }
}
