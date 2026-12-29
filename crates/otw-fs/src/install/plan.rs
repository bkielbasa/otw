//! What an install would do to a disk, decided before anything is
//! written: from the disks found and what each holds ([`Disk`]), the
//! partitions OTW makes, the partition table that results byte for byte,
//! what is erased in plain words — or why not ([`Refusal`]).
//!
//! Two ways: the whole disk (a new table; everything on it goes), or the
//! free space of a disk with a sound GUID partition table (two
//! partitions added in the largest unallocated run; nothing else
//! changes). OTW always makes its own EFI system partition: its updater
//! replaces `\EFI\BOOT\BOOTX64.EFI` on the partition it was started
//! from, which on another system's would be that system's file. It does
//! not make another system's partition smaller. Partitions of the disk
//! that are drives of the running OTW (D: and on) are closed before the
//! whole disk is erased (`release`); the plan names them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::{string::String, vec::Vec};

use super::gpt::{guid_text, Backup, Damage, Entry, Guid, Image, Layout, Table, BASIC_DATA_TYPE, ESP_TYPE};
use crate::filesystem::MbrEntry;

pub const MIB: u64 = 1 << 20;
/// OTW's EFI system partition, as `scripts/build-os-image.sh` makes it.
pub const ESP_BYTES: u64 = 256 * MIB;
/// The partitions' names: the kernel finds drive C: by its.
pub const ESP_NAME: &str = "OTW";
pub const DRIVE_C_NAME: &str = "OTW-C";
/// What is typed to agree to a disk's contents being erased.
pub const CONFIRM_WORD: &str = "ERASE";
/// The sectors a FAT32 volume can have (a 32-bit count), less a megabyte.
const FAT32_MAX_BYTES: u64 = (u32::MAX as u64 + 1) * 512 - MIB;
/// The least drive C: is made, and the least free room on it.
const DRIVE_C_LEAST: u64 = 1024 * MIB;
const DRIVE_C_LEAST_FREE: u64 = 512 * MIB;

/// A disk found, and what it holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Disk {
    /// What it calls itself (its model, or the driver's name for it).
    pub model: String,
    pub sectors: u64,
    pub sector_size: u32,
    /// A USB disk (a stick, an external drive).
    pub removable: bool,
    /// OTW runs from it: it holds the partition the kernel was started
    /// from, or drive C:.
    pub runs_otw: bool,
    /// The drives of the running system its partitions are open as
    /// (their letters: `b'D'` and on).
    pub drives: Vec<u8>,
    pub layout: Layout,
}

impl Disk {
    pub fn bytes(&self) -> u64 {
        self.sectors * self.sector_size as u64
    }
}

/// Disks of one model and size (two of the same drives) by their names
/// too: each gets its serial number, as on its label (`serials`, a disk's
/// each), or its place in the list where that does not tell them apart.
pub fn tell_apart(disks: &mut [Disk], serials: &[String]) {
    let shown: Vec<(String, String)> = disks.iter().map(|disk| (disk.model.clone(), size_text(disk.bytes()))).collect();
    let serial = |index: usize| serials.get(index).map_or("", |serial| serial.trim());
    for index in 0..disks.len() {
        let alike: Vec<usize> = (0..shown.len()).filter(|&other| other != index && shown[other] == shown[index]).collect();
        if alike.is_empty() {
            continue;
        }
        let own = serial(index);
        let name = if own.is_empty() || alike.iter().any(|&other| serial(other) == own) { format!("number {} in this list", index + 1) } else { format!("serial number {own}") };
        disks[index].model = format!("{} ({name})", shown[index].0);
    }
}

/// What the running system needs room for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Needs {
    /// The files on the partition OTW was started from, as they lie on
    /// it (whole clusters).
    pub esp_bytes: u64,
    /// What is used on drive C:.
    pub drive_c_bytes: u64,
}

impl Needs {
    /// The least drive C: partition these need, in bytes (whole MiB).
    pub fn drive_c_least(&self) -> u64 {
        let wanted = self.drive_c_bytes + (self.drive_c_bytes / 4).max(DRIVE_C_LEAST_FREE);
        wanted.max(DRIVE_C_LEAST).div_ceil(MIB) * MIB
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// A new partition table: everything on the disk goes.
    WholeDisk,
    /// Two partitions more in the unallocated space; the rest stays.
    FreeSpace,
}

/// Why a disk is not installed to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    NoSuchDisk,
    /// OTW runs from it.
    RunsOtw,
    Damaged(Damage),
    /// Sectors of this many bytes: OTW makes its file systems for 512.
    SectorSize(u32),
    /// The whole disk is too small: bytes needed, and its size.
    TooSmall { needed: u64, size: u64 },
    /// Free space was asked for on a disk with no GUID partition table.
    NoTable,
    /// The table's backup copy is not sound at the disk's end.
    BackupUnsound,
    /// Free space was asked for on a disk OTW was taking whole when it
    /// was cut off.
    HalfInstall,
    /// No unallocated run is large enough: bytes needed, and the largest.
    NoRoom { needed: u64, largest: u64 },
    /// The table has no two entries left.
    TableFull,
    /// The boot partition's files do not fit a new one with room for an
    /// update beside them.
    BootFiles { bytes: u64 },
    /// The GUIDs given for the new table are not usable (zeros, or one
    /// the disk has already).
    Guids,
}

impl Refusal {
    /// Why, in plain words.
    pub fn text(&self) -> String {
        match self {
            Self::NoSuchDisk => "The disk is not there any more.".into(),
            Self::RunsOtw => "OTW is running from this disk.".into(),
            Self::Damaged(damage) => format!("OTW does not write to this disk: {}. Repair or erase it with the system that made it.", damage.text()),
            Self::SectorSize(size) => format!("This disk has sectors of {size} bytes; OTW makes its file systems for 512-byte sectors only."),
            Self::TooSmall { needed, size } => format!("The disk is too small: OTW needs {}, the disk has {}.", size_text(*needed), size_text(*size)),
            Self::NoTable => "This disk has no GUID partition table, so there is no free space to add partitions to. OTW can use the whole disk.".into(),
            Self::BackupUnsound => "The backup copy of this disk's partition table is missing, differs, or is not at the disk's end (as after a smaller disk's image was copied onto it). OTW adds no partitions to such a table; it can use the whole disk.".into(),
            Self::HalfInstall => "An install of OTW onto the whole of this disk was cut off, so there is no free space to add partitions to. OTW can use the whole disk again.".into(),
            Self::NoRoom { needed, largest } => format!(
                "There is not enough unallocated space: OTW needs {} in one piece, the largest piece is {}. OTW does not make another system's partition smaller: free the space with that system's own tools first.",
                size_text(*needed),
                size_text(*largest)
            ),
            Self::TableFull => "The disk's partition table has no room for two more partitions.".into(),
            Self::BootFiles { bytes } => format!("The files on OTW's boot partition ({}) do not fit a new boot partition of {} with room for an update.", size_text(*bytes), size_text(ESP_BYTES)),
            Self::Guids => "The identifiers made for the new partitions cannot be used. Try again.".into(),
        }
    }
}

/// A run of sectors: its first and last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub first: u64,
    pub last: u64,
}

impl Span {
    pub fn sectors(&self) -> u64 {
        self.last - self.first + 1
    }
}

/// An install decided.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The disk, by its place in the list the plan was made from.
    pub disk: usize,
    pub mode: Mode,
    pub sectors: u64,
    pub sector_size: u32,
    /// What the disk held when the plan was made: the install starts
    /// only if it still does.
    pub before: Layout,
    /// The new EFI system partition and drive C:.
    pub esp: Span,
    pub drive_c: Span,
    /// The table that results, and its sectors.
    pub table: Table,
    pub image: Image,
    /// What is lost, a line each; empty when nothing is.
    pub erased: Vec<String>,
    /// What stays as it is, a line each.
    pub kept: Vec<String>,
    /// What OTW makes, a line each.
    pub made: Vec<String>,
    /// Whether [`CONFIRM_WORD`] must be typed first.
    pub typed_confirmation: bool,
    /// The drives of the running system that are closed first, for good
    /// (the whole of a disk whose partitions are open as drives): the
    /// user is asked about them once more, by name.
    pub closes: Vec<u8>,
    /// Whether OTW is put first in the firmware's order of systems to
    /// start (`boot_entry`). The user's to change in the summary; as
    /// planned, yes for the whole disk and no beside another system.
    pub start_first: bool,
}

/// Drives by their letters, as a sentence names them: "drive D:",
/// "drives D: and E:", "drives D:, E: and F:".
pub fn drives_text(letters: &[u8]) -> String {
    let names: Vec<String> = letters.iter().map(|letter| format!("{}:", *letter as char)).collect();
    match names.as_slice() {
        [] => "no drive".into(),
        [one] => format!("drive {one}"),
        [first @ .., last] => format!("drives {} and {last}", first.join(", ")),
    }
}

/// What the summary says is lost with the drives a plan closes.
pub fn closed_line(letters: &[u8]) -> String {
    let name = drives_text(letters);
    format!("D{} of this OTW, with every file on {}: closed first, and gone from OTW", &name[1..], if letters.len() == 1 { "it" } else { "them" })
}

/// `bytes` as people say it: "256 MB", "476.9 GB".
pub fn size_text(bytes: u64) -> String {
    let tenths = |unit: u64| (bytes as u128 * 10 / unit as u128) as u64;
    if bytes >= 1 << 40 {
        let t = tenths(1 << 40);
        format!("{}.{} TB", t / 10, t % 10)
    } else if bytes >= 1 << 30 {
        let t = tenths(1 << 30);
        format!("{}.{} GB", t / 10, t % 10)
    } else {
        format!("{} MB", bytes >> 20)
    }
}

/// What a partition of this type is, as far as its type says.
fn kind_text(type_guid: &Guid) -> String {
    match guid_text(type_guid).as_str() {
        "C12A7328-F81F-11D2-BA4B-00A0C93EC93B" => "EFI system partition (another system's boot files)".into(),
        "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7" => "data partition (Windows, or FAT/NTFS/exFAT files)".into(),
        "E3C9E316-0B5C-4DB8-817D-F92DF00215AE" => "Microsoft reserved partition".into(),
        "DE94BBA4-06D1-4D40-A16A-BFD50179D6AC" => "Windows recovery partition".into(),
        "0FC63DAF-8483-4772-8E79-3D69D8477DE4" => "Linux file system".into(),
        "0657FD6D-A4AB-43C4-84E5-0933C84B4F4F" => "Linux swap".into(),
        "E6D6D379-F507-44C2-A23C-238F2A3DF928" => "Linux LVM volume".into(),
        "CA7D7CCB-63ED-4C53-861C-1742536059CC" => "encrypted Linux volume (LUKS)".into(),
        "7C3457EF-0000-11AA-AA11-00306543ECAC" => "Apple APFS volume".into(),
        other => format!("partition of type {other}"),
    }
}

fn mbr_kind_text(kind: u8) -> String {
    match kind {
        0x07 => "NTFS or exFAT partition".into(),
        0x0b | 0x0c => "FAT32 partition".into(),
        0x01 | 0x04 | 0x06 | 0x0e => "FAT partition".into(),
        0x05 | 0x0f | 0x85 => "extended partition (with the partitions in it)".into(),
        0x82 => "Linux swap".into(),
        0x83 => "Linux partition".into(),
        0x8e => "Linux LVM volume".into(),
        0xef => "EFI system partition".into(),
        other => format!("partition of type {other:02X}"),
    }
}

/// What a disk holds, a line for each thing: for the list of disks, and
/// for what an install erases or keeps.
pub fn contents(disk: &Disk) -> Vec<String> {
    let bytes = |sectors: u64| size_text(sectors * disk.sector_size as u64);
    let of_mbr = |entries: &[MbrEntry]| -> Vec<String> { entries.iter().enumerate().map(|(i, e)| format!("Partition {}: {}, {}", i + 1, mbr_kind_text(e.kind), bytes(e.count))).collect() };
    let of_table = |table: &Table| -> Vec<String> {
        table
            .partitions()
            .iter()
            .map(|(slot, e)| {
                let name = if e.name.is_empty() { String::new() } else { format!(" \"{}\"", e.name) };
                format!("Partition {}{name}: {}, {}", slot + 1, kind_text(&e.type_guid), bytes(e.sectors()))
            })
            .collect()
    };
    match &disk.layout {
        Layout::Empty => Vec::new(),
        Layout::Unknown => vec!["No partition table, but the disk is not empty: a file system over the whole disk, or something OTW does not recognise".into()],
        Layout::Damaged(damage) => vec![format!("Cannot be said: {}", damage.text())],
        Layout::Mbr(entries) => of_mbr(entries),
        Layout::Gpt(table, _) => of_table(table),
        Layout::HalfInstall(half) if half.beside => of_table(&half.table),
        Layout::HalfInstall(half) => {
            let mut lines = vec!["An install of OTW onto the whole of this disk that was cut off, and whatever else is on it".to_string()];
            lines.extend(of_mbr(&half.mbr));
            lines
        }
    }
}

/// The unallocated runs of `table`, each cut to whole megabytes
/// (`align` sectors), the largest first.
fn free_runs(table: &Table, align: u64) -> Vec<Span> {
    let mut taken: Vec<(u64, u64)> = table.partitions().iter().map(|(_, e)| (e.first, e.last)).collect();
    taken.sort_unstable();
    let mut runs = Vec::new();
    let mut at = table.first_usable;
    // One past the last usable sector ends the last run.
    for (first, last) in taken.into_iter().chain([(table.last_usable + 1, table.last_usable + 1)]) {
        let (start, end) = (at.div_ceil(align) * align, first / align * align);
        if end > start {
            runs.push(Span { first: start, last: end - 1 });
        }
        at = at.max(last + 1);
    }
    runs.sort_by_key(|run| core::cmp::Reverse(run.sectors()));
    runs
}

/// The table of a disk that partitions can be added to beside those that
/// are there; or why there is none.
pub(super) fn added_to(layout: &Layout) -> Result<&Table, Refusal> {
    match layout {
        Layout::Gpt(table, Backup::Sound | Backup::HalfInstall) => Ok(table),
        Layout::Gpt(_, Backup::Unsound) => Err(Refusal::BackupUnsound),
        Layout::HalfInstall(half) if half.beside => Ok(&half.table),
        Layout::HalfInstall(_) => Err(Refusal::HalfInstall),
        Layout::Damaged(damage) => Err(Refusal::Damaged(*damage)),
        Layout::Empty | Layout::Unknown | Layout::Mbr(_) => Err(Refusal::NoTable),
    }
}

/// Plan an install of `mode` to `disks[index]` for a system that needs
/// `needs`. `guids` gives the new table's identifiers (random ones on a
/// computer): the disk's (whole disk only), the EFI system partition's
/// and drive C:'s, in that order.
pub fn plan(disks: &[Disk], index: usize, mode: Mode, needs: &Needs, guids: &mut dyn FnMut() -> Guid) -> Result<Plan, Refusal> {
    let disk = disks.get(index).ok_or(Refusal::NoSuchDisk)?;
    if disk.runs_otw {
        return Err(Refusal::RunsOtw);
    }
    if let Layout::Damaged(damage) = &disk.layout {
        return Err(Refusal::Damaged(*damage));
    }
    if disk.sector_size != 512 {
        return Err(Refusal::SectorSize(disk.sector_size));
    }
    if needs.esp_bytes * 2 > ESP_BYTES {
        return Err(Refusal::BootFiles { bytes: needs.esp_bytes });
    }
    let sector = disk.sector_size as u64;
    let align = MIB / sector;
    let esp_sectors = ESP_BYTES / sector;
    let needed = ESP_BYTES + needs.drive_c_least();
    let (mut table, run) = match mode {
        Mode::WholeDisk => {
            let table = Table::empty(guids(), disk.sectors, disk.sector_size);
            // The table's two copies and the megabyte before the first
            // partition are the disk's, not OTW's partitions'.
            let run = free_runs(&table, align).first().copied().filter(|run| run.sectors() * sector >= needed);
            (table, run.ok_or(Refusal::TooSmall { needed: needed + 2 * MIB, size: disk.bytes() })?)
        }
        Mode::FreeSpace => {
            let table = added_to(&disk.layout)?;
            let largest = free_runs(table, align).first().copied();
            let run = largest.filter(|run| run.sectors() * sector >= needed).ok_or(Refusal::NoRoom { needed, largest: largest.map_or(0, |run| run.sectors() * sector) })?;
            (table.clone(), run)
        }
    };
    let esp = Span { first: run.first, last: run.first + esp_sectors - 1 };
    let drive_c = Span { first: esp.last + 1, last: run.last.min(esp.last + FAT32_MAX_BYTES / sector) };
    let (esp_guid, drive_c_guid) = (guids(), guids());
    let mut known: Vec<Guid> = table.partitions().iter().map(|(_, e)| e.unique_guid).collect();
    known.push(table.disk_guid);
    if [table.disk_guid, esp_guid, drive_c_guid].contains(&[0u8; 16]) || esp_guid == drive_c_guid || known.contains(&esp_guid) || known.contains(&drive_c_guid) {
        return Err(Refusal::Guids);
    }
    for (span, type_guid, unique_guid, name) in [(esp, ESP_TYPE, esp_guid, ESP_NAME), (drive_c, BASIC_DATA_TYPE, drive_c_guid, DRIVE_C_NAME)] {
        let slot = table.free_slot().ok_or(Refusal::TableFull)?;
        table.set(slot, &Entry { type_guid, unique_guid, first: span.first, last: span.last, attributes: 0, name: name.into() });
    }
    let there = contents(disk);
    // The whole of a disk whose partitions are drives of the running
    // system: the drives are closed first (the kernel refuses while a
    // program has a file open there). Free space is no drive's:
    // partitions added there touch none.
    let closes = if mode == Mode::WholeDisk { disk.drives.clone() } else { Vec::new() };
    let (erased, kept) = match mode {
        Mode::WholeDisk => (there, Vec::new()),
        Mode::FreeSpace => (Vec::new(), there),
    };
    let made = vec![
        format!("OTW's boot partition \"{ESP_NAME}\" (EFI system partition, FAT32), {}", size_text(esp.sectors() * sector)),
        format!("Drive C: \"{DRIVE_C_NAME}\" (FAT32), {}", size_text(drive_c.sectors() * sector)),
    ];
    Ok(Plan {
        disk: index,
        mode,
        sectors: disk.sectors,
        sector_size: disk.sector_size,
        before: disk.layout.clone(),
        esp,
        drive_c,
        image: table.image(disk.sectors, disk.sector_size),
        table,
        typed_confirmation: mode == Mode::WholeDisk && (disk.layout != Layout::Empty || !closes.is_empty()),
        closes,
        start_first: mode == Mode::WholeDisk,
        erased,
        kept,
        made,
    })
}
