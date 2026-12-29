//! A disk's GUID partition table, read strictly and written whole: both
//! headers, both copies of the entries, every CRC-32 and the protective
//! MBR, as bytes ([`Table::image`]).
//!
//! Reading ([`inspect`]) prefers "damaged" to a guess: a table the
//! install would change must have right checksums in its primary copy,
//! the usual shape (92-byte header, 128-byte entries from sector 2) and
//! partitions that lie inside the usable sectors without overlapping.
//! Whether its backup copy is sound and at the disk's end is told apart
//! ([`Backup`]): a whole-disk install does not need it, adding
//! partitions does.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::{string::String, vec, vec::Vec};

use super::device::{within, BlockDevice};
use super::half::{backup_is_ours, primary_is_ours, HalfInstall};
use crate::archive::crc32::crc32;
use crate::filesystem::{mbr_entries, MbrEntry, MBR_GPT_PROTECTIVE};

/// A GUID as the table stores it (the first three fields little-endian).
pub type Guid = [u8; 16];

/// EFI system partitions: C12A7328-F81F-11D2-BA4B-00A0C93EC93B.
pub const ESP_TYPE: Guid = [0x28, 0x73, 0x2a, 0xc1, 0x1f, 0xf8, 0xd2, 0x11, 0xba, 0x4b, 0x00, 0xa0, 0xc9, 0x3e, 0xc9, 0x3b];
/// Basic data partitions (FAT, NTFS): EBD0A0A2-B9E5-4433-87C0-68B6B72699C7.
pub const BASIC_DATA_TYPE: Guid = [0xa2, 0xa0, 0xd0, 0xeb, 0xe5, 0xb9, 0x33, 0x44, 0x87, 0xc0, 0x68, 0xb6, 0xb7, 0x26, 0x99, 0xc7];

/// The bytes of an entry, and of a header.
pub const ENTRY_SIZE: usize = 128;
pub const HEADER_SIZE: usize = 92;
/// The entries a table OTW makes has, and the most it takes in one found.
pub const ENTRIES: usize = 128;
const SIGNATURE: &[u8; 8] = b"EFI PART";
const REVISION: u32 = 0x0001_0000;
/// The sector the primary copy's entries start at.
const ENTRIES_LBA: u64 = 2;

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

fn u64_at(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

/// A GUID as text: `C12A7328-F81F-11D2-BA4B-00A0C93EC93B`.
pub fn guid_text(guid: &Guid) -> String {
    let g = guid;
    format!(
        "{:02X}{:02X}{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
        g[3], g[2], g[1], g[0], g[5], g[4], g[7], g[6], g[8], g[9], g[10], g[11], g[12], g[13], g[14], g[15]
    )
}

/// One partition of a table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub type_guid: Guid,
    pub unique_guid: Guid,
    /// Its first and last sector.
    pub first: u64,
    pub last: u64,
    pub attributes: u64,
    /// Up to 36 UTF-16 units.
    pub name: String,
}

impl Entry {
    pub fn sectors(&self) -> u64 {
        self.last - self.first + 1
    }

    fn bytes(&self) -> [u8; ENTRY_SIZE] {
        let mut entry = [0u8; ENTRY_SIZE];
        entry[0..16].copy_from_slice(&self.type_guid);
        entry[16..32].copy_from_slice(&self.unique_guid);
        entry[32..40].copy_from_slice(&self.first.to_le_bytes());
        entry[40..48].copy_from_slice(&self.last.to_le_bytes());
        entry[48..56].copy_from_slice(&self.attributes.to_le_bytes());
        for (i, unit) in self.name.encode_utf16().take(36).enumerate() {
            entry[56 + i * 2..58 + i * 2].copy_from_slice(&unit.to_le_bytes());
        }
        entry
    }

    fn parse(entry: &[u8]) -> Option<Self> {
        if entry[0..16].iter().all(|&b| b == 0) {
            return None;
        }
        let units: Vec<u16> = entry[56..128].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
        Some(Self {
            type_guid: entry[0..16].try_into().unwrap(),
            unique_guid: entry[16..32].try_into().unwrap(),
            first: u64_at(entry, 32),
            last: u64_at(entry, 40),
            attributes: u64_at(entry, 48),
            name: String::from_utf16_lossy(&units),
        })
    }
}

/// A partition table, without where on a disk its copies lie (that
/// follows from the disk's size, [`Table::image`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table {
    pub disk_guid: Guid,
    /// The first and last sector partitions may use.
    pub first_usable: u64,
    pub last_usable: u64,
    /// Every entry as on the disk, used or not ([`ENTRY_SIZE`] bytes
    /// each): what OTW does not understand of another system's entry
    /// stays as it was.
    pub entries: Vec<u8>,
}

/// The sectors `bytes` take.
fn sectors_for(bytes: usize, sector_size: u32) -> u64 {
    (bytes as u64).div_ceil(sector_size as u64)
}

impl Table {
    /// An empty table for a disk of `sectors` sectors of `sector_size`
    /// bytes: [`ENTRIES`] entries, usable from the primary copy's end to
    /// the sector before the backup copy (sectors 34 to the 34th from
    /// the end with 512-byte sectors, as other systems' tools make it).
    pub fn empty(disk_guid: Guid, sectors: u64, sector_size: u32) -> Self {
        let entry_sectors = sectors_for(ENTRIES * ENTRY_SIZE, sector_size);
        Self { disk_guid, first_usable: ENTRIES_LBA + entry_sectors, last_usable: sectors.saturating_sub(2 + entry_sectors), entries: vec![0u8; ENTRIES * ENTRY_SIZE] }
    }

    /// How many entries it has room for.
    pub fn slots(&self) -> usize {
        self.entries.len() / ENTRY_SIZE
    }

    /// The partitions, each with its slot, in the table's order.
    pub fn partitions(&self) -> Vec<(usize, Entry)> {
        self.entries.chunks(ENTRY_SIZE).enumerate().filter_map(|(slot, bytes)| Some((slot, Entry::parse(bytes)?))).collect()
    }

    /// The first slot no partition has.
    pub fn free_slot(&self) -> Option<usize> {
        self.entries.chunks(ENTRY_SIZE).position(|bytes| bytes[0..16].iter().all(|&b| b == 0))
    }

    /// Put `entry` in `slot`.
    pub fn set(&mut self, slot: usize, entry: &Entry) {
        self.entries[slot * ENTRY_SIZE..(slot + 1) * ENTRY_SIZE].copy_from_slice(&entry.bytes());
    }

    fn entry_sectors(&self, sector_size: u32) -> u64 {
        sectors_for(self.entries.len(), sector_size)
    }

    fn header(&self, current: u64, other: u64, entries_lba: u64, sector_size: u32) -> Vec<u8> {
        let mut header = vec![0u8; sector_size as usize];
        header[0..8].copy_from_slice(SIGNATURE);
        header[8..12].copy_from_slice(&REVISION.to_le_bytes());
        header[12..16].copy_from_slice(&(HEADER_SIZE as u32).to_le_bytes());
        header[24..32].copy_from_slice(&current.to_le_bytes());
        header[32..40].copy_from_slice(&other.to_le_bytes());
        header[40..48].copy_from_slice(&self.first_usable.to_le_bytes());
        header[48..56].copy_from_slice(&self.last_usable.to_le_bytes());
        header[56..72].copy_from_slice(&self.disk_guid);
        header[72..80].copy_from_slice(&entries_lba.to_le_bytes());
        header[80..84].copy_from_slice(&(self.slots() as u32).to_le_bytes());
        header[84..88].copy_from_slice(&(ENTRY_SIZE as u32).to_le_bytes());
        header[88..92].copy_from_slice(&crc32(&self.entries).to_le_bytes());
        let crc = crc32(&header[..HEADER_SIZE]);
        header[16..20].copy_from_slice(&crc.to_le_bytes());
        header
    }

    /// Every sector the table takes on a disk of `sectors` sectors of
    /// `sector_size` bytes.
    pub fn image(&self, sectors: u64, sector_size: u32) -> Image {
        let entry_sectors = self.entry_sectors(sector_size);
        let mut entries = self.entries.clone();
        entries.resize((entry_sectors * sector_size as u64) as usize, 0);
        let last = sectors - 1;
        let backup_entries_lba = last - entry_sectors;
        let mut mbr = vec![0u8; sector_size as usize];
        // One entry over the whole disk (UEFI 5.2.3): not bootable, from
        // sector 1 (CHS 0/0/2), type EE, to the last sector's CHS (255
        // heads, 63 sectors), FF FF FF when no CHS can say it.
        let (cylinder, rest) = (last / (255 * 63), last % (255 * 63));
        let end = if cylinder > 1023 { [0xFF; 3] } else { [(rest / 63) as u8, (rest % 63 + 1) as u8 | ((cylinder >> 8) as u8) << 6, cylinder as u8] };
        mbr[446 + 1..446 + 4].copy_from_slice(&[0x00, 0x02, 0x00]);
        mbr[446 + 4] = MBR_GPT_PROTECTIVE;
        mbr[446 + 5..446 + 8].copy_from_slice(&end);
        mbr[446 + 8..446 + 12].copy_from_slice(&1u32.to_le_bytes());
        mbr[446 + 12..446 + 16].copy_from_slice(&(last.min(u32::MAX as u64) as u32).to_le_bytes());
        mbr[510..512].copy_from_slice(&[0x55, 0xAA]);
        Image {
            mbr,
            primary_header: self.header(1, last, ENTRIES_LBA, sector_size),
            primary_entries_lba: ENTRIES_LBA,
            backup_header: self.header(last, 1, backup_entries_lba, sector_size),
            backup_header_lba: last,
            backup_entries_lba,
            entries,
        }
    }
}

/// A table as the sectors that hold it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    /// Sector 0: the protective MBR.
    pub mbr: Vec<u8>,
    /// Sector 1.
    pub primary_header: Vec<u8>,
    pub primary_entries_lba: u64,
    /// The entries, padded to whole sectors: the same in both copies.
    pub entries: Vec<u8>,
    pub backup_entries_lba: u64,
    /// The disk's last sector.
    pub backup_header: Vec<u8>,
    pub backup_header_lba: u64,
}

/// What is wrong with a table (or a disk) OTW will not write to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Damage {
    /// A sector could not be read.
    Unreadable,
    /// Sectors that are neither 512 nor 4096 bytes, or too few of them.
    Geometry,
    /// The primary header's CRC-32 is not its bytes'.
    HeaderChecksum,
    /// The entries' CRC-32 is not the one in the header.
    EntriesChecksum,
    /// A table written for another sector size than the disk's (a
    /// 4096-byte-sector disk's image on a 512-byte one, or the reverse).
    SectorSize,
    /// A backup header (or a protective MBR) with no primary header.
    PrimaryMissing,
    /// A valid table whose MBR is not the protective one.
    MbrDisagrees,
    /// Right checksums, but not a shape OTW changes: what.
    Unusual(&'static str),
}

impl Damage {
    /// Why, in plain words.
    pub fn text(self) -> &'static str {
        match self {
            Self::Unreadable => "its partition table cannot be read",
            Self::Geometry => "its sectors are neither 512 nor 4096 bytes, or it is too small to hold a partition table",
            Self::HeaderChecksum => "its partition table's header has a wrong checksum",
            Self::EntriesChecksum => "its partition table's entries have a wrong checksum",
            Self::SectorSize => "its partition table was written for another sector size than the disk's (512 against 4096 bytes)",
            Self::PrimaryMissing => "it has the marks of a GUID partition table, but the table's first copy is missing",
            Self::MbrDisagrees => "it has both a GUID partition table and an MBR with partitions of its own",
            Self::Unusual(what) => what,
        }
    }
}

/// The backup copy of a table found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backup {
    /// At the disk's end, the same as the primary copy.
    Sound,
    /// Not at the disk's end (a smaller disk's image was copied onto
    /// this one), missing, or not the primary copy's.
    Unsound,
    /// At the disk's end, with OTW's own partitions added in slots the
    /// primary copy has free: an install into the free space was cut
    /// off there ([`super::half`]). The primary copy is whole and counts.
    HalfInstall,
}

/// What a disk holds, as far as its first and last sectors say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Layout {
    /// Nothing: zeros wherever it was looked at (`blank`).
    Empty,
    /// No partition table, but not empty: a file system over the whole
    /// disk, or something OTW does not know.
    Unknown,
    /// An MBR's partitions (the primary ones).
    Mbr(Vec<MbrEntry>),
    Gpt(Table, Backup),
    /// An install of OTW was cut off as it wrote the primary copy.
    HalfInstall(HalfInstall),
    Damaged(Damage),
}

pub(super) fn read(device: &dyn BlockDevice, lba: u64, sectors: u64) -> Result<Vec<u8>, Damage> {
    if !within(lba, sectors, device.sectors()) {
        return Err(Damage::Unusual("its partition table points outside the disk"));
    }
    let mut buffer = vec![0u8; (sectors * device.sector_size() as u64) as usize];
    device.read(lba, &mut buffer).map_err(|_| Damage::Unreadable)?;
    Ok(buffer)
}

/// A header's fields, once its signature, size and checksum are right.
pub(super) struct Header {
    pub(super) current: u64,
    other: u64,
    pub(super) first_usable: u64,
    pub(super) last_usable: u64,
    pub(super) disk_guid: Guid,
    pub(super) entries_lba: u64,
    pub(super) count: usize,
    pub(super) entries_crc: u32,
}

pub(super) fn parse_header(sector: &[u8]) -> Result<Header, Damage> {
    if u32_at(sector, 8) != REVISION || u32_at(sector, 12) as usize != HEADER_SIZE {
        return Err(Damage::Unusual("its partition table's header is not the 92-byte one of revision 1.0"));
    }
    let mut header = sector[..HEADER_SIZE].to_vec();
    header[16..20].fill(0);
    if crc32(&header) != u32_at(sector, 16) {
        return Err(Damage::HeaderChecksum);
    }
    let count = u32_at(sector, 80) as usize;
    if u32_at(sector, 84) as usize != ENTRY_SIZE || count == 0 || count > ENTRIES {
        return Err(Damage::Unusual("its partition table's entries are not 128 bytes each, or there are more than 128 of them"));
    }
    Ok(Header {
        current: u64_at(sector, 24),
        other: u64_at(sector, 32),
        first_usable: u64_at(sector, 40),
        last_usable: u64_at(sector, 48),
        disk_guid: sector[56..72].try_into().unwrap(),
        entries_lba: u64_at(sector, 72),
        count,
        entries_crc: u32_at(sector, 88),
    })
}

/// Whether the usable sectors lie between the table's two copies.
fn usable_sound(first_usable: u64, last_usable: u64, entry_sectors: u64, sectors: u64) -> Result<(), Damage> {
    if first_usable < ENTRIES_LBA + entry_sectors || last_usable < first_usable || last_usable >= sectors.saturating_sub(1 + entry_sectors) {
        return Err(Damage::Unusual("its partition table's usable sectors reach into the table itself or past the disk's end"));
    }
    Ok(())
}

/// Whether `table` can be `device`'s: its usable sectors between its two
/// copies, its partitions among them and none over another.
pub(super) fn sane(table: &Table, device: &dyn BlockDevice) -> Result<(), Damage> {
    usable_sound(table.first_usable, table.last_usable, table.entry_sectors(device.sector_size()), device.sectors())?;
    let mut spans: Vec<(u64, u64)> = table.partitions().iter().map(|(_, e)| (e.first, e.last)).collect();
    spans.sort_unstable();
    if spans.iter().any(|&(first, last)| first > last || first < table.first_usable || last > table.last_usable) {
        return Err(Damage::Unusual("a partition lies outside the sectors its partition table says partitions may use"));
    }
    if spans.windows(2).any(|pair| pair[1].0 <= pair[0].1) {
        return Err(Damage::Unusual("two of its partitions overlap"));
    }
    Ok(())
}

fn read_gpt(device: &dyn BlockDevice, sector1: &[u8], protective: bool) -> Result<(Table, Backup), Damage> {
    let (sectors, sector_size) = (device.sectors(), device.sector_size());
    let header = parse_header(sector1)?;
    let entry_sectors = sectors_for(header.count * ENTRY_SIZE, sector_size);
    if header.current != 1 || header.entries_lba != ENTRIES_LBA {
        return Err(Damage::Unusual("its partition table is not where a GUID partition table starts (sectors 1 and 2)"));
    }
    usable_sound(header.first_usable, header.last_usable, entry_sectors, sectors)?;
    let bytes = header.count * ENTRY_SIZE;
    let entries = read(device, header.entries_lba, entry_sectors)?[..bytes].to_vec();
    if crc32(&entries) != header.entries_crc {
        return Err(Damage::EntriesChecksum);
    }
    if !protective {
        return Err(Damage::MbrDisagrees);
    }
    let table = Table { disk_guid: header.disk_guid, first_usable: header.first_usable, last_usable: header.last_usable, entries };
    sane(&table, device)?;
    // The backup: sound only as the very copy `image` would write.
    let image = table.image(sectors, sector_size);
    let sound = header.other == sectors - 1
        && read(device, image.backup_header_lba, 1).is_ok_and(|sector| sector == image.backup_header)
        && read(device, image.backup_entries_lba, entry_sectors).is_ok_and(|bytes| bytes == image.entries);
    let backup = if sound {
        Backup::Sound
    } else if header.other == sectors - 1 && backup_is_ours(device, &table) {
        Backup::HalfInstall
    } else {
        Backup::Unsound
    };
    Ok((table, backup))
}

/// What `device` holds.
pub fn inspect(device: &dyn BlockDevice) -> Layout {
    let (sectors, sector_size) = (device.sectors(), device.sector_size());
    // Room for both copies of a table and a megabyte besides.
    if !matches!(sector_size, 512 | 4096) || sectors < (4u64 << 20) / sector_size as u64 {
        return Layout::Damaged(Damage::Geometry);
    }
    let (sector0, sector1) = match (read(device, 0, 1), read(device, 1, 1)) {
        (Ok(a), Ok(b)) => (a, b),
        _ => return Layout::Damaged(Damage::Unreadable),
    };
    let mbr = mbr_entries(&sector0);
    let protective = mbr.iter().any(|e| e.kind == MBR_GPT_PROTECTIVE);
    if &sector1[0..8] == SIGNATURE {
        // An MBR with partitions of its own beside the table's: two
        // answers to what the disk holds.
        let protective_only = protective && mbr.len() == 1;
        return match read_gpt(device, &sector1, protective_only) {
            Ok((table, backup)) => Layout::Gpt(table, backup),
            Err(damage @ (Damage::EntriesChecksum | Damage::MbrDisagrees)) if protective == protective_only => match primary_is_ours(device, &sector1, &mbr, protective) {
                Some(half) => Layout::HalfInstall(half),
                None => Layout::Damaged(damage),
            },
            Err(damage) => Layout::Damaged(damage),
        };
    }
    // A table written for the other sector size: its header is 4096
    // bytes in on a 512-byte disk, 512 bytes in on a 4096-byte one.
    let misplaced = if sector_size == 512 { read(device, 8, 1).is_ok_and(|s| &s[0..8] == SIGNATURE) } else { &sector0[512..520] == SIGNATURE };
    if misplaced {
        return Layout::Damaged(Damage::SectorSize);
    }
    let backup = match read(device, sectors - 1, 1) {
        Ok(sector) => &sector[0..8] == SIGNATURE,
        Err(damage) => return Layout::Damaged(damage),
    };
    if backup || protective {
        return match primary_is_ours(device, &sector1, &mbr, protective) {
            Some(half) => Layout::HalfInstall(half),
            None => Layout::Damaged(Damage::PrimaryMissing),
        };
    }
    // A volume over the whole disk: its boot code read as an MBR's
    // entries gives partitions that are not there.
    let on_disk = mbr.iter().all(|e| e.start + e.count <= sectors);
    if !mbr.is_empty() && (on_disk || !volume_boot_sector(&sector0)) {
        return Layout::Mbr(mbr);
    }
    if !mbr.is_empty() || sector0.iter().chain(&sector1).any(|&b| b != 0) {
        return Layout::Unknown;
    }
    match blank(device) {
        Ok(true) => Layout::Empty,
        Ok(false) => Layout::Unknown,
        Err(damage) => Layout::Damaged(damage),
    }
}

/// Whether sector 0 is a FAT, exFAT or NTFS volume's boot sector.
fn volume_boot_sector(sector: &[u8]) -> bool {
    [(3, &b"NTFS    "[..]), (3, b"EXFAT   "), (54, b"FAT1"), (82, b"FAT32")].into_iter().any(|(at, name)| sector[at..].starts_with(name))
}

/// Whether nothing is found on a disk whose first two sectors are zeros:
/// nor are they on a disk that is one ext4 (its superblock is 1 KiB in),
/// Btrfs (64 KiB) or RAID member (4 KiB, or at the end) without a
/// partition table, or whose table alone was wiped. The first 4 MiB, the
/// last MiB and 4 KiB at each of 64 places between are looked at.
fn blank(device: &dyn BlockDevice) -> Result<bool, Damage> {
    let sectors = device.sectors();
    let of = |bytes: u64| bytes / device.sector_size() as u64;
    let mib = of(1 << 20);
    let places = (0..4).map(|i| (i * mib, mib)).chain([(sectors - mib, mib)]).chain((1..=64).map(|i| (sectors / 66 * i / mib * mib, of(4096))));
    for (lba, count) in places {
        if read(device, lba, count)?.iter().any(|&b| b != 0) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The table a firmware would go by on `device` — the primary copy when
/// its checksums are right and the MBR is protective, else the backup at
/// the disk's end — as its header's fields and entries; None when there
/// is none. For the tests of what a power cut leaves; the install itself
/// goes by [`inspect`], which is stricter.
pub fn firmware_view(device: &dyn BlockDevice) -> Option<Table> {
    let sector0 = read(device, 0, 1).ok()?;
    if !mbr_entries(&sector0).iter().any(|e| e.kind == MBR_GPT_PROTECTIVE) {
        return None;
    }
    let copy = |lba: u64| -> Option<Table> {
        let sector = read(device, lba, 1).ok()?;
        if &sector[0..8] != SIGNATURE {
            return None;
        }
        let header = parse_header(&sector).ok()?;
        if header.current != lba {
            return None;
        }
        let bytes = header.count * ENTRY_SIZE;
        let entries = read(device, header.entries_lba, sectors_for(bytes, device.sector_size())).ok()?[..bytes].to_vec();
        (crc32(&entries) == header.entries_crc).then_some(Table { disk_guid: header.disk_guid, first_usable: header.first_usable, last_usable: header.last_usable, entries })
    };
    copy(1).or_else(|| copy(device.sectors() - 1))
}
