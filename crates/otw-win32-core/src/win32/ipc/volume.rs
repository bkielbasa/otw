//! A drive's volume and the disk as devices (#1990): CreateFile of
//! `\\.\C:` (`\\?\C:`, any case) or `\\.\PhysicalDrive0`, and what the
//! handle answers. Total Commander 11.58 opens `\\.\c:` with READ_CONTROL
//! and OPEN_ALWAYS as it reads its drive list; OTW resolved the name as
//! the relative path `c:` and made a file of that name in the drive's
//! root, which Total Commander then listed.
//!
//! What Windows does (`scripts/windows-oracle/vol1990.c`, run 51661825719,
//! Windows Server 2025, x86 and x64 alike; kept as
//! `testdata/vol1990-windows.txt`, replayed by `volume_tests.rs`), for an
//! elevated administrator and the same token restricted (Administrators
//! deny-only, impersonated):
//!
//! - A volume or the disk opens with no access, READ_CONTROL or
//!   FILE_READ_ATTRIBUTES whatever the disposition but TRUNCATE_EXISTING,
//!   for either caller, the last error 0; nothing is made. With
//!   GENERIC_READ (or more) only an administrator opens it: a volume with
//!   OPEN_EXISTING, or OPEN_ALWAYS with ERROR_ALREADY_EXISTS; CREATE_NEW
//!   and CREATE_ALWAYS ERROR_ACCESS_DENIED, TRUNCATE_EXISTING
//!   ERROR_INVALID_PARAMETER, and a share mode without read and write
//!   ERROR_SHARING_VIOLATION (the system has it open). The disk only with
//!   OPEN_EXISTING (else ERROR_INVALID_PARAMETER; TRUNCATE_EXISTING
//!   ERROR_INVALID_FUNCTION). Anyone else ERROR_ACCESS_DENIED.
//!   TRUNCATE_EXISTING without a right to write is ERROR_INVALID_PARAMETER
//!   first, as for any file.
//! - A drive that is not there (`\\.\Q:`, `\\.\A:`), a disk that is not
//!   (`\\.\PhysicalDrive9`) and `\\.\C` ERROR_FILE_NOT_FOUND; `\\.\C:\`
//!   (without FILE_FLAG_BACKUP_SEMANTICS) ERROR_PATH_NOT_FOUND.
//! - GetFileType FILE_TYPE_DISK, the last error untouched.
//!   GetFileInformationByHandle, GetFileSize and GetFinalPathNameByHandleW
//!   fail: ERROR_INVALID_PARAMETER for a volume opened to read, else
//!   ERROR_INVALID_FUNCTION. GetVolumeInformationByHandleW fails
//!   ERROR_INVALID_FUNCTION without read access; with it a volume says
//!   what its file system is, the disk "RAW".
//! - DeviceIoControl: see [`control`]. ReadFile without read access
//!   ERROR_ACCESS_DENIED, of a part of a sector ERROR_INVALID_PARAMETER.
//! - GetFileAttributes(Ex) and FindFirstFile of a device path (round
//!   `attrs2014`, run 51679705243, `testdata/vol2014-windows.txt`):
//!   see [`path_answer`].
//!
//! OTW's own: its drives are partitions of one disk, PhysicalDrive0
//! (C: the first, `crt::volume_device`), in the order of their letters,
//! each its drive's size; a whole sector read is ERROR_ACCESS_DENIED
//! whoever asks (OTW keeps the disk's sectors to itself), and a write
//! always is.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const ERROR_INVALID_FUNCTION: u32 = 1;
const ERROR_PATH_NOT_FOUND: u32 = 3;
const ERROR_SHARING_VIOLATION: u32 = 32;
const ERROR_BAD_LENGTH: u32 = 24;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
/// The rights that read or write a device's data: GENERIC_READ,
/// GENERIC_WRITE, GENERIC_ALL, FILE_READ_DATA, FILE_WRITE_DATA,
/// FILE_APPEND_DATA.
const DATA_RIGHTS: u32 = 0x8000_0000 | 0x4000_0000 | 0x1000_0000 | 0x1 | 0x2 | 0x4;
const WRITE_RIGHTS: u32 = 0x4000_0000 | 0x1000_0000 | 0x2 | 0x4;
const SECTOR: u64 = 512;
const MIB: u64 = 1 << 20;
/// The volumes' serial number, as GetVolumeInformation gives it.
const SERIAL: u32 = 0x1234_5678;

pub const IOCTL_STORAGE_CHECK_VERIFY: u32 = 0x002D_4800;
pub const IOCTL_STORAGE_CHECK_VERIFY2: u32 = 0x002D_0800;
pub const IOCTL_DISK_CHECK_VERIFY: u32 = 0x0007_4800;
pub const IOCTL_STORAGE_GET_DEVICE_NUMBER: u32 = 0x002D_1080;
pub const IOCTL_DISK_GET_DRIVE_GEOMETRY: u32 = 0x0007_0000;
pub const IOCTL_DISK_GET_DRIVE_GEOMETRY_EX: u32 = 0x0007_00A0;
pub const IOCTL_DISK_GET_LENGTH_INFO: u32 = 0x0007_405C;
pub const IOCTL_DISK_GET_PARTITION_INFO_EX: u32 = 0x0007_0048;
pub const IOCTL_DISK_IS_WRITABLE: u32 = 0x0007_0024;
pub const IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS: u32 = 0x0056_0000;
pub const IOCTL_STORAGE_GET_HOTPLUG_INFO: u32 = 0x002D_0C14;
pub const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
pub const FSCTL_IS_VOLUME_MOUNTED: u32 = 0x0009_0028;
pub const FSCTL_GET_NTFS_VOLUME_DATA: u32 = 0x0009_0064;

/// What a volume handle is of: a drive's volume (its letter, upper case)
/// or a disk (its number).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Volume(u8),
    Disk(u32),
}

/// What a device path names: a device there is, one that is not, or a
/// drive's root through its volume (`\\.\C:\`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Named {
    Device(Device),
    Missing,
    Root,
}

/// The drives that are OTW's own volumes: C: and the letters given a
/// folder (not those mapped to shares).
fn local_drives() -> Vec<u8> {
    core::iter::once(b'C').chain((b'D'..=b'Z').filter(|&l| crate::win32::crt::drive_letter_root(l).is_some())).collect()
}

/// What `path` names, if it is a volume's or a disk's device path (None:
/// anything else, left to the files).
pub(super) fn named(path: &str, drives: &[u8]) -> Option<Named> {
    let rest = path.strip_prefix("\\\\.\\").or_else(|| path.strip_prefix("\\\\?\\"))?;
    let there = |letter: &u8| drives.contains(&letter.to_ascii_uppercase());
    match rest.as_bytes() {
        [letter, b':'] if letter.is_ascii_alphabetic() => Some(if there(letter) { Named::Device(Device::Volume(letter.to_ascii_uppercase())) } else { Named::Missing }),
        [letter, b':', b'\\'] if letter.is_ascii_alphabetic() && there(letter) => Some(Named::Root),
        [letter] if letter.is_ascii_alphabetic() => Some(Named::Missing),
        _ => {
            let number = rest.get(..13).filter(|head| head.eq_ignore_ascii_case("PhysicalDrive")).and_then(|_| rest.get(13..))?;
            if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            Some(if number == "0" { Named::Device(Device::Disk(0)) } else { Named::Missing })
        }
    }
}

/// CreateFile's answer for a device there is, opened with `access`,
/// `share` and `disposition` by an administrator or not: refused with an
/// error, or opened with the last error it leaves (see the module's
/// notes).
pub(super) fn open_answer(device: Device, access: u32, share: u32, disposition: u32, administrator: bool) -> Result<u32, u32> {
    if access & DATA_RIGHTS == 0 {
        return Ok(0);
    }
    if !administrator {
        return Err(ERROR_ACCESS_DENIED);
    }
    match (device, disposition) {
        (Device::Volume(_), 1 | 2) => Err(ERROR_ACCESS_DENIED),
        (Device::Volume(_), 5) => Err(ERROR_INVALID_PARAMETER),
        (Device::Disk(_), 1 | 2 | 4) => Err(ERROR_INVALID_PARAMETER),
        (Device::Disk(_), 5) => Err(ERROR_INVALID_FUNCTION),
        (Device::Volume(_), _) if share & 3 != 3 => Err(ERROR_SHARING_VIOLATION),
        (_, 4) => Ok(ERROR_ALREADY_EXISTS),
        _ => Ok(0),
    }
}

/// Where a volume is on the disk: its first byte, its size and its
/// partition's number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Place {
    pub(super) start: u64,
    pub(super) length: u64,
    pub(super) number: u32,
}

/// The disk OTW's drives are on: its size and each volume's place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Disk {
    pub(super) size: u64,
    pub(super) volumes: Vec<(u8, Place)>,
}

impl Disk {
    /// The disk of volumes `sizes` (letter, bytes): each from the next
    /// whole MiB after the last, the first at 1 MiB, a MiB after the last.
    pub(super) fn of(sizes: &[(u8, u64)]) -> Disk {
        let mut at = MIB;
        let mut volumes = Vec::new();
        for &(letter, size) in sizes {
            let length = (size.max(MIB) / SECTOR) * SECTOR;
            volumes.push((letter, Place { start: at, length, number: u32::from(letter - b'C') + 1 }));
            at += length.div_ceil(MIB) * MIB;
        }
        Disk { size: at + MIB, volumes }
    }

    /// OTW's disk: its drives, each its folder's disk's size (16 GiB for
    /// one that does not say).
    fn now() -> Disk {
        let sizes: Vec<(u8, u64)> = local_drives().into_iter().map(|l| (l, crate::win32::crt::drive_space(l).map_or(16 << 30, |(_, total, _)| total))).collect();
        Disk::of(&sizes)
    }

    fn place(&self, letter: u8) -> Place {
        self.volumes.iter().find(|(l, _)| *l == letter).map_or(Place { start: MIB, length: MIB, number: 1 }, |(_, place)| *place)
    }

    /// DISK_GEOMETRY: cylinders, FixedMedia, 255 tracks of 63 sectors of
    /// 512 bytes (Windows' answer for its disk, a volume's too).
    fn geometry(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(24);
        out.extend_from_slice(&(self.size / (255 * 63 * SECTOR)).to_le_bytes());
        for value in [12u32, 255, 63, SECTOR as u32] {
            out.extend_from_slice(&value.to_le_bytes());
        }
        out
    }
}

fn u32s(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// The partition type GUID of a basic data partition (GPT).
const BASIC_DATA: [u8; 16] = [0xA2, 0xA0, 0xD0, 0xEB, 0xE5, 0xB9, 0x33, 0x44, 0x87, 0xC0, 0x68, 0xB6, 0xB7, 0x26, 0x99, 0xC7];

/// DeviceIoControl `code` of a `device` handle (`data`: opened to read or
/// write it) with `input`, for an out buffer of `room` bytes: what to
/// write there (its length *lpBytesReturned), or the error. As Windows
/// (vol1990.c), with OTW's disk's numbers (`disk`, `file_system` of the
/// volume):
///
/// - IOCTL_STORAGE_CHECK_VERIFY and IOCTL_DISK_CHECK_VERIFY need read
///   access (else ERROR_ACCESS_DENIED), IOCTL_DISK_GET_LENGTH_INFO too;
///   IOCTL_STORAGE_CHECK_VERIFY2 and IOCTL_DISK_IS_WRITABLE succeed
///   writing nothing.
/// - IOCTL_STORAGE_GET_DEVICE_NUMBER: FILE_DEVICE_DISK, disk 0, the
///   volume's partition (the disk's 0); IOCTL_DISK_GET_DRIVE_GEOMETRY the
///   disk's geometry; either with less room ERROR_INSUFFICIENT_BUFFER.
/// - IOCTL_DISK_GET_DRIVE_GEOMETRY_EX 112 bytes (geometry, size, a GPT
///   partition and no detection information);
///   IOCTL_DISK_GET_PARTITION_INFO_EX 144 (GPT, the volume's partition,
///   the whole disk for the disk); IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS
///   one extent of a volume (ERROR_INVALID_FUNCTION of the disk);
///   IOCTL_STORAGE_GET_HOTPLUG_INFO nothing removable;
///   IOCTL_STORAGE_QUERY_PROPERTY's device descriptor a fixed disk.
/// - FSCTL_IS_VOLUME_MOUNTED and FSCTL_GET_NTFS_VOLUME_DATA of a volume
///   need read access (else ERROR_INVALID_FUNCTION); the second 96 bytes,
///   128 with NTFS_EXTENDED_VOLUME_DATA (3.1) where there is room, less
///   than 96 ERROR_INSUFFICIENT_BUFFER, and only of an NTFS volume. Any
///   file system control of the disk opened to read
///   ERROR_INVALID_PARAMETER, else ERROR_INVALID_FUNCTION; any other code
///   ERROR_INVALID_FUNCTION.
///
/// (Not measured, OTW's own: the room the _EX answers, the extents and
/// the descriptor need; a property other than the device's.)
pub(super) fn control(device: Device, data: bool, code: u32, input: &[u8], room: usize, disk: &Disk, file_system: &str) -> Result<Vec<u8>, u32> {
    let fits = |out: Vec<u8>, needed: usize| if room < needed { Err(ERROR_INSUFFICIENT_BUFFER) } else { Ok(out) };
    let (place, partition) = match device {
        Device::Volume(letter) => {
            let place = disk.place(letter);
            (place, place.number)
        }
        Device::Disk(_) => (Place { start: 0, length: disk.size, number: 0 }, 0),
    };
    match code {
        IOCTL_STORAGE_CHECK_VERIFY | IOCTL_DISK_CHECK_VERIFY if !data => Err(ERROR_ACCESS_DENIED),
        IOCTL_STORAGE_CHECK_VERIFY | IOCTL_DISK_CHECK_VERIFY | IOCTL_STORAGE_CHECK_VERIFY2 | IOCTL_DISK_IS_WRITABLE => Ok(Vec::new()),
        // FILE_DEVICE_DISK.
        IOCTL_STORAGE_GET_DEVICE_NUMBER => fits(u32s(&[7, 0, partition]), 12),
        IOCTL_DISK_GET_DRIVE_GEOMETRY => fits(disk.geometry(), 24),
        IOCTL_DISK_GET_DRIVE_GEOMETRY_EX => {
            let mut out = disk.geometry();
            out.extend_from_slice(&disk.size.to_le_bytes());
            // DISK_PARTITION_INFO (GPT, no disk id) and DISK_DETECTION_INFO
            // (none).
            out.extend_from_slice(&u32s(&[24, 1]));
            out.extend_from_slice(&[0; 16]);
            out.extend_from_slice(&u32s(&[56]));
            out.extend_from_slice(&[0; 52]);
            if room < 32 {
                Err(ERROR_INSUFFICIENT_BUFFER)
            } else if room < out.len() {
                Ok(out[..32].to_vec())
            } else {
                Ok(out)
            }
        }
        IOCTL_DISK_GET_LENGTH_INFO if !data => Err(ERROR_ACCESS_DENIED),
        IOCTL_DISK_GET_LENGTH_INFO => fits(place.length.to_le_bytes().to_vec(), 8),
        IOCTL_DISK_GET_PARTITION_INFO_EX => {
            // PARTITION_INFORMATION_EX: GPT, the start, the length, the
            // number, then PARTITION_INFORMATION_GPT (its type and id; no
            // attributes or name).
            let mut out = u32s(&[1, 0]);
            out.extend_from_slice(&place.start.to_le_bytes());
            out.extend_from_slice(&place.length.to_le_bytes());
            out.extend_from_slice(&u32s(&[partition, 0]));
            let mut id = [0u8; 16];
            if let Device::Volume(letter) = device {
                out.extend_from_slice(&BASIC_DATA);
                id[..4].copy_from_slice(b"OTW\0");
                id[15] = letter;
            } else {
                out.extend_from_slice(&[0; 16]);
            }
            out.extend_from_slice(&id);
            out.resize(144, 0);
            fits(out, 144)
        }
        IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS => match device {
            Device::Disk(_) => Err(ERROR_INVALID_FUNCTION),
            Device::Volume(_) => {
                let mut out = u32s(&[1, 0, 0, 0]);
                out.extend_from_slice(&place.start.to_le_bytes());
                out.extend_from_slice(&place.length.to_le_bytes());
                fits(out, 32)
            }
        },
        IOCTL_STORAGE_GET_HOTPLUG_INFO => fits(u32s(&[8, 0]), 8),
        IOCTL_STORAGE_QUERY_PROPERTY => {
            let (Some(property), Some(query)) = (input.get(..4), input.get(4..8)) else {
                return Err(ERROR_INVALID_PARAMETER);
            };
            match (u32::from_le_bytes(property.try_into().unwrap_or_default()), u32::from_le_bytes(query.try_into().unwrap_or_default())) {
                (0, 1) => Ok(Vec::new()),
                (0, 0) => {
                    let descriptor = device_descriptor();
                    if room < 8 {
                        Err(ERROR_INSUFFICIENT_BUFFER)
                    } else {
                        Ok(descriptor[..room.min(descriptor.len())].to_vec())
                    }
                }
                _ => Err(ERROR_INVALID_FUNCTION),
            }
        }
        FSCTL_IS_VOLUME_MOUNTED | FSCTL_GET_NTFS_VOLUME_DATA if !data => Err(ERROR_INVALID_FUNCTION),
        _ if matches!(device, Device::Disk(_)) && data && code >> 16 == 9 => Err(ERROR_INVALID_PARAMETER),
        FSCTL_IS_VOLUME_MOUNTED => Ok(Vec::new()),
        FSCTL_GET_NTFS_VOLUME_DATA if file_system.eq_ignore_ascii_case("NTFS") => ntfs_volume_data(place.length, room),
        _ => Err(ERROR_INVALID_FUNCTION),
    }
}

/// STORAGE_DEVICE_DESCRIPTOR of OTW's disk: version 40 (its own size),
/// a direct-access device, fixed, on a virtual bus, its vendor, product
/// and revision after it.
fn device_descriptor() -> Vec<u8> {
    const BUS_TYPE_VIRTUAL: u32 = 14;
    let strings: [&[u8]; 3] = [b"OTW\0", b"Virtual Disk\0", b"1.0\0"];
    let mut offsets = Vec::new();
    let mut at = 40u32;
    for s in strings {
        offsets.push(at);
        at += s.len() as u32;
    }
    let mut out = u32s(&[40, at]);
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(&u32s(&[offsets[0], offsets[1], offsets[2], 0, BUS_TYPE_VIRTUAL, 0]));
    // (RawDeviceProperties[1], padded.)
    out.resize(40, 0);
    for s in strings {
        out.extend_from_slice(s);
    }
    out
}

/// FSCTL_GET_NTFS_VOLUME_DATA of a volume of `length` bytes into `room`:
/// NTFS_VOLUME_DATA_BUFFER (512-byte sectors, 4 KiB clusters, 1 KiB file
/// records, as Windows' volume), then NTFS_EXTENDED_VOLUME_DATA 3.1 where
/// there is room for it; less than 96 bytes ERROR_INSUFFICIENT_BUFFER.
pub(super) fn ntfs_volume_data(length: u64, room: usize) -> Result<Vec<u8>, u32> {
    if room < 96 {
        return Err(ERROR_INSUFFICIENT_BUFFER);
    }
    let clusters = length / 4096;
    let mft = (clusters / 4).min(0xC_0000);
    let mut out = Vec::with_capacity(128);
    for value in [u64::from(SERIAL), length / SECTOR, clusters, clusters / 2, 0] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&u32s(&[SECTOR as u32, 4096, 1024, 0]));
    for value in [0x0040_0000u64, mft, 2, mft, mft + 0x8000] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    if room >= 128 {
        // ByteCount, version 3.1, 512-byte physical sectors, log file 2.0,
        // no trim limits.
        out.extend_from_slice(&u32s(&[32]));
        out.extend_from_slice(&[3, 0, 1, 0]);
        out.extend_from_slice(&u32s(&[SECTOR as u32]));
        out.extend_from_slice(&[2, 0, 0, 0]);
        out.extend_from_slice(&[0; 16]);
    }
    Ok(out)
}

/// The error GetFileInformationByHandle, GetFileSize and
/// GetFinalPathNameByHandleW fail with.
fn no_file_error(device: Device, data: bool) -> u32 {
    if data && matches!(device, Device::Volume(_)) {
        ERROR_INVALID_PARAMETER
    } else {
        ERROR_INVALID_FUNCTION
    }
}

/// The device a handle of this process is, and whether it was opened to
/// read or write its data.
fn handle_of(ctx: &ApiContext, handle: u64) -> Option<(Device, bool)> {
    let handle = u32::try_from(handle).ok().filter(|h| (kobj::FIRST_HANDLE..kobj::END_HANDLE).contains(h))?;
    let me = pid(ctx);
    kobj::with(|k| match k.get(me, handle) {
        Some(Object::Volume { device, data }) => Some((*device, *data)),
        _ => None,
    })
}

const ERROR_INVALID_NAME: u32 = 123;

/// Which call [`path_answer`] answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Query {
    Attributes,
    AttributesEx,
    Find,
}

/// What GetFileAttributes, GetFileAttributesEx and FindFirstFile (and
/// FindFirstFileEx, in A and W) answer of a device path, as Windows does
/// (`vol1990.c attrs2014`, run 51679705243, an elevated and an
/// unprivileged caller alike; x86 and x64 alike): Ok(attributes) or the
/// error (the data left untouched); None: an ordinary path.
///
/// - A volume (`\\.\C:`, `\\?\C:`, any case) ERROR_INVALID_PARAMETER,
///   FindFirstFile ERROR_INVALID_NAME; the disk (`\\.\PhysicalDrive0`)
///   ERROR_INVALID_FUNCTION, FindFirstFile ERROR_INVALID_NAME; a drive or
///   disk that is not there, and `\\.\C`, ERROR_FILE_NOT_FOUND, FindFirstFile
///   ERROR_INVALID_NAME.
/// - A volume's root (`\\.\C:\`) has the attributes of a drive's root
///   (0x16: the ordinary path answers them); FindFirstFile of it
///   ERROR_FILE_NOT_FOUND. What is in it is a path like any other.
/// - `\\.\NUL` and `\\.\CON` (any case; `\\?\` too) ERROR_INVALID_PARAMETER,
///   FindFirstFile ERROR_INVALID_NAME; any other device named alone (a
///   COM port there is not, `\\.\NoSuchDevice`) ERROR_FILE_NOT_FOUND,
///   FindFirstFile ERROR_INVALID_NAME.
/// - A wildcard in the name of a device path (`\\.\C:\*`) ERROR_INVALID_NAME
///   from GetFileAttributes(Ex); FindFirstFile lists what it matches.
/// - A name ending in a colon (`C:\c:`, `C:\Windows:`, a stream with no name)
///   ERROR_INVALID_NAME from GetFileAttributes(Ex), of what is there or not;
///   a search of a name with a colon in it (`C:\c:x`, a stream's)
///   ERROR_INVALID_NAME, or ERROR_PATH_NOT_FOUND when its folder is not there.
/// - `NUL` and `CON` as the last name of a path with no such prefix
///   (`C:\nul`) are files of the archive attribute (0x20): GetFileAttributes
///   says so, GetFileAttributesEx fails ERROR_INVALID_PARAMETER;
///   FindFirstFile finds them (attributes 0x20, the name as typed: #2035).
pub(super) fn path_answer(path: &str, drives: &[u8], query: Query) -> Option<Result<u32, u32>> {
    let find = query == Query::Find;
    let (invalid, missing) = (if find { ERROR_INVALID_NAME } else { ERROR_INVALID_PARAMETER }, if find { ERROR_INVALID_NAME } else { ERROR_FILE_NOT_FOUND });
    if let Some(named) = named(path, drives) {
        return match named {
            Named::Device(Device::Volume(_)) => Some(Err(invalid)),
            Named::Device(Device::Disk(_)) => Some(Err(if find { ERROR_INVALID_NAME } else { ERROR_INVALID_FUNCTION })),
            Named::Missing => Some(Err(missing)),
            Named::Root if find => Some(Err(ERROR_FILE_NOT_FOUND)),
            Named::Root => None,
        };
    }
    let device = path.strip_prefix("\\\\.\\");
    if let Some(rest) = device.or_else(|| path.strip_prefix("\\\\?\\")) {
        if rest.is_empty() || rest.contains(['\\', '/']) {
            // (A wildcard names no file: `\\.\C:\*`, ERROR_INVALID_NAME.)
            return (query != Query::Find && rest.contains(['*', '?'])).then_some(Err(ERROR_INVALID_NAME));
        }
        let standard = rest.eq_ignore_ascii_case("NUL") || rest.eq_ignore_ascii_case("CON");
        return if standard {
            Some(Err(invalid))
        } else {
            // (Under `\\?\` only the names above are measured.)
            device.map(|_| Err(missing))
        };
    }
    // A name ending in a colon is a file's stream with no name (`C:\c:`,
    // `C:\Windows:`): ERROR_INVALID_NAME, of a file or folder that is
    // there or not (a stream of a name, `C:\c:x`, is not found, which OTW,
    // with no streams, answers as for a file of that name).
    if query != Query::Find && path.len() > 3 && path.ends_with(':') && path.as_bytes()[1] == b':' && path[2..].contains(['\\', '/']) {
        return Some(Err(ERROR_INVALID_NAME));
    }
    let last = path.rsplit(['\\', '/', ':']).next().unwrap_or(path);
    if !(last.eq_ignore_ascii_case("NUL") || last.eq_ignore_ascii_case("CON")) {
        return None;
    }
    match query {
        Query::Attributes => Some(Ok(0x20)),
        Query::AttributesEx => Some(Err(ERROR_INVALID_PARAMETER)),
        Query::Find => Some(Ok(0x20)),
    }
}

/// GetFileAttributes(Ex)A/W and FindFirstFile(Ex)A/W of a device path
/// (`first`: the address of its name; `data`: where a search writes what
/// it found), if it is one: see [`path_answer`].
pub fn path_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, first: u64, second: u64, third: u64) -> Option<ApiOutcome> {
    let wide = name.ends_with('W');
    let data = if name.starts_with("FindFirstFileEx") { third } else { second };
    let (count, query) = match name.strip_suffix('A').or_else(|| name.strip_suffix('W'))? {
        "GetFileAttributes" => (1, Query::Attributes),
        "GetFileAttributesEx" => (3, Query::AttributesEx),
        "FindFirstFile" => (2, Query::Find),
        "FindFirstFileEx" => (6, Query::Find),
        _ => return None,
    };
    if first == 0 {
        return None;
    }
    let path = name_in(memory, first, wide);
    // (Only a path that can name a device is looked at further.)
    let answer = match path_answer(&path, &local_drives(), query) {
        Some(answer) => answer,
        // A search of a name with a colon after the drive (a stream's):
        // ERROR_INVALID_NAME, or ERROR_PATH_NOT_FOUND when its folder is
        // not there.
        None if query == Query::Find && path.len() > 2 && path.as_bytes()[1] == b':' && path[2..].rsplit(['\\', '/']).next().is_some_and(|last| last.contains(':')) => {
            let folder = crate::win32::crt::split_folder(path.as_bytes()).map_or(Vec::new(), |(folder, _)| folder.to_vec());
            let there = crate::win32::crt::resolve(ctx, &folder, crate::win32::security::FileOp::List).is_ok_and(|host| host.is_dir());
            Err(if there { ERROR_INVALID_NAME } else { ERROR_PATH_NOT_FOUND })
        }
        None => return None,
    };
    set_error(ctx, answer.err().unwrap_or(0));
    // A device found as a file (`NUL`, `CON`, #2035): a search with that
    // one entry, the name as typed, no size and no times.
    if let (Query::Find, Ok(attributes)) = (query, answer) {
        let last = path.rsplit(['\\', '/', ':']).next().unwrap_or(&path);
        let mut bytes = vec![0u8; if wide { 592 } else { 320 }];
        bytes[0..4].copy_from_slice(&attributes.to_le_bytes());
        if wide {
            for (i, unit) in last.encode_utf16().take(259).enumerate() {
                bytes[44 + 2 * i..46 + 2 * i].copy_from_slice(&unit.to_le_bytes());
            }
        } else {
            bytes[44..44 + last.len().min(259)].copy_from_slice(&last.as_bytes()[..last.len().min(259)]);
        }
        let mut shared = ctx.shared.borrow_mut();
        let Some(handle) = shared.alloc_kernel_handle() else { return Some(ApiOutcome::wide(INVALID_HANDLE_VALUE, count)) };
        shared.finds.insert(handle, crate::win32::FindSearch { entries: Vec::new(), next: 0, details: Vec::new() });
        drop(shared);
        let _ = memory.write_bytes(u32::try_from(data).unwrap_or(0), &bytes);
        return Some(ApiOutcome::wide(u64::from(handle), count));
    }
    // (A failed search is INVALID_HANDLE_VALUE whole, to a 64-bit caller.)
    let failed = match query {
        Query::Attributes => u64::from(u32::MAX),
        Query::AttributesEx => 0,
        Query::Find => INVALID_HANDLE_VALUE,
    };
    Some(ApiOutcome::wide(answer.map_or(failed, u64::from), count))
}

fn administrator(ctx: &ApiContext) -> bool {
    let token = crate::win32::security::handles::effective(ctx);
    token.is_admin() && token.is_member(&crate::win32::security::Sid::parse(crate::win32::security::sid::ADMINISTRATORS).expect("well-known SIDs parse"))
}

/// CreateFile of a volume's or a disk's name, or a file call of a volume
/// handle; None for anything else.
pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = match name {
        "CreateFileW" | "CreateFileA" => 7,
        "DeviceIoControl" | "GetVolumeInformationByHandleW" => 8,
        "ReadFile" | "WriteFile" => 5,
        "GetFinalPathNameByHandleW" => 4,
        "GetFileInformationByHandle" | "GetFileSize" | "GetFileSizeEx" => 2,
        "GetFileType" => 1,
        _ => return None,
    };
    let w = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| w(i) as u32;
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    let fail = |code: u32, value: u64| {
        set_error(ctx, code);
        Some(ApiOutcome::wide(value, count))
    };
    if name.starts_with("CreateFile") {
        if w(0) == 0 {
            return None;
        }
        let path = name_in(memory, w(0), name == "CreateFileW");
        if !path.starts_with("\\\\") {
            return None;
        }
        let named = named(&path, &local_drives())?;
        let (access, share, disposition, flags) = (p(1), p(2), p(4), p(5));
        // (TRUNCATE_EXISTING without a right to write: as for a file.)
        if !(1..=5).contains(&disposition) || disposition == 5 && access & WRITE_RIGHTS == 0 {
            return fail(ERROR_INVALID_PARAMETER, INVALID_HANDLE_VALUE);
        }
        let device = match named {
            Named::Missing => return fail(ERROR_FILE_NOT_FOUND, INVALID_HANDLE_VALUE),
            Named::Root if flags & FILE_FLAG_BACKUP_SEMANTICS != 0 => return None,
            Named::Root => return fail(ERROR_PATH_NOT_FOUND, INVALID_HANDLE_VALUE),
            Named::Device(device) => device,
        };
        let error = match open_answer(device, access, share, disposition, administrator(ctx)) {
            Ok(error) => error,
            Err(code) => return fail(code, INVALID_HANDLE_VALUE),
        };
        let me = pid(ctx);
        let data = access & DATA_RIGHTS != 0;
        let Some(handle) = kobj::with(|k| k.create(me, Object::Volume { device, data })) else {
            return fail(crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES, INVALID_HANDLE_VALUE);
        };
        if inherits(memory, w(3)) {
            kobj::with(|k| k.set_inheritable(me, handle, true));
        }
        set_error(ctx, error);
        return ok(u64::from(handle));
    }
    let (device, data) = handle_of(ctx, w(0))?;
    match name {
        // FILE_TYPE_DISK, the last error as it was.
        "GetFileType" => ok(1),
        "GetFileInformationByHandle" | "GetFileSizeEx" | "GetFinalPathNameByHandleW" => fail(no_file_error(device, data), 0),
        // (The high half untouched.)
        "GetFileSize" => fail(no_file_error(device, data), u64::from(u32::MAX)),
        // (handle, buffer, length, &done, overlapped)
        "ReadFile" | "WriteFile" => {
            if w(3) != 0 {
                let _ = memory.write_u32_at(w(3), 0);
            }
            let code = if name == "ReadFile" && data && u64::from(p(2)) % SECTOR != 0 { ERROR_INVALID_PARAMETER } else { ERROR_ACCESS_DENIED };
            fail(code, 0)
        }
        // (handle, label, its size, &serial, &longest name, &flags, file
        // system, its size)
        "GetVolumeInformationByHandleW" => {
            if !data {
                return fail(ERROR_INVALID_FUNCTION, 0);
            }
            let (system, label, serial, longest, flags) = match device {
                Device::Volume(letter) => {
                    let (system, label) = crate::win32::crt::drive_file_system(letter);
                    (system, label, SERIAL, 255, 0x1F)
                }
                Device::Disk(_) => ("RAW".to_string(), String::new(), 0, 0, 0),
            };
            let put = |memory: &mut dyn GuestMemory, at: u64, room: u32, text: &str| -> bool {
                let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
                if units.len() > room as usize {
                    return false;
                }
                memory.write_bytes_at(at, &units.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>()).is_some()
            };
            if w(1) != 0 && !put(memory, w(1), p(2), &label) {
                return fail(ERROR_BAD_LENGTH, 0);
            }
            for (at, value) in [(w(3), serial), (w(4), longest), (w(5), flags)] {
                if at != 0 {
                    let _ = memory.write_u32_at(at, value);
                }
            }
            if w(6) != 0 && !put(memory, w(6), p(7), &system) {
                return fail(ERROR_BAD_LENGTH, 0);
            }
            set_error(ctx, 0);
            ok(1)
        }
        // (handle, code, in, in size, out, out size, &returned, overlapped)
        "DeviceIoControl" => {
            let input = if w(2) != 0 { memory.read_bytes_at(w(2), p(3).min(4096) as usize).unwrap_or_default() } else { Vec::new() };
            let room = if w(4) != 0 { p(5) as usize } else { 0 };
            let file_system = match device {
                Device::Volume(letter) => crate::win32::crt::drive_file_system(letter).0,
                Device::Disk(_) => String::new(),
            };
            match control(device, data, p(1), &input, room, &Disk::now(), &file_system) {
                Ok(out) => {
                    if !out.is_empty() {
                        let _ = memory.write_bytes_at(w(4), &out);
                    }
                    if w(6) != 0 {
                        let _ = memory.write_u32_at(w(6), out.len() as u32);
                    }
                    set_error(ctx, 0);
                    ok(1)
                }
                Err(code) => fail(code, 0),
            }
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "volume_tests.rs"]
mod tests;
