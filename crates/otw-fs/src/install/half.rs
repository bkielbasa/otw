//! What an install of OTW leaves when the power goes while it writes the
//! partition table (#15): recognised, so that the install can be done
//! again instead of the disk being refused as damaged.
//!
//! The table is written in a fixed order (`run::write_table`: the backup
//! copy's entries, its header, the primary copy's entries, its header,
//! the protective MBR), a sector at a time, each on the medium before the
//! next. So one copy is whole at every moment, and what is left is one of:
//!
//! - the primary copy whole and as it was, OTW's partitions in the backup
//!   only ([`backup_is_ours`], `Backup::HalfInstall`): the primary counts;
//! - the backup whole with OTW's partitions, the primary copy not yet
//!   ([`primary_is_ours`], `Layout::HalfInstall`): what the primary copy
//!   is to be made again first is known, and proved by its checksum.
//!
//! Anything else stays what it was: damage OTW does not write to.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::vec::Vec;

use super::device::BlockDevice;
use super::gpt::{parse_header, read, sane, Entry, Table, BASIC_DATA_TYPE, ENTRY_SIZE, ESP_TYPE};
use super::plan::{DRIVE_C_NAME, ESP_NAME};
use crate::archive::crc32::crc32;
use crate::filesystem::MbrEntry;

/// A disk whose primary table an install did not finish.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HalfInstall {
    /// What the primary copy is made before anything else is written:
    /// the disk's own old table (`beside`), or the new one with OTW's
    /// two partitions only (the whole disk).
    pub table: Table,
    /// Other systems' partitions are on the disk, untouched: the install
    /// was into the free space.
    pub beside: bool,
    /// The partitions in sector 0's MBR that the whole-disk install was
    /// replacing.
    pub mbr: Vec<MbrEntry>,
}

fn ours_esp(entry: &Entry) -> bool {
    entry.type_guid == ESP_TYPE && entry.name == ESP_NAME
}

fn ours_drive_c(entry: &Entry) -> bool {
    entry.type_guid == BASIC_DATA_TYPE && entry.name == DRIVE_C_NAME
}

/// The slots of a pair of partitions an install makes, one after the
/// other on the disk.
fn pairs(table: &Table) -> Vec<(usize, usize)> {
    let partitions = table.partitions();
    let mut pairs = Vec::new();
    for (esp, boot) in partitions.iter().filter(|(_, e)| ours_esp(e)) {
        pairs.extend(partitions.iter().filter(|(_, e)| ours_drive_c(e) && boot.last.checked_add(1) == Some(e.first)).map(|(drive_c, _)| (*esp, *drive_c)));
    }
    pairs
}

/// Whether the backup copy of the whole, sound primary `table` is what
/// an install into the free space had made of it: the table's own header
/// but for the checksums, and entries that differ only in slots `table`
/// has free, by OTW's own partitions.
pub(super) fn backup_is_ours(device: &dyn BlockDevice, table: &Table) -> bool {
    let image = table.image(device.sectors(), device.sector_size());
    let count = image.entries.len() as u64 / device.sector_size() as u64;
    let (Ok(mut header), Ok(entries)) = (read(device, image.backup_header_lba, 1), read(device, image.backup_entries_lba, count)) else {
        return false;
    };
    if parse_header(&header).is_err() {
        return false;
    }
    let mut own = image.backup_header;
    for sector in [&mut header, &mut own] {
        sector[16..20].fill(0);
        sector[88..92].fill(0);
    }
    if header != own {
        return false;
    }
    let bytes = table.entries.len();
    let there = Table { entries: entries[..bytes].to_vec(), ..table.clone() };
    let added = there.partitions();
    entries[bytes..].iter().all(|&b| b == 0)
        && there.entries != table.entries
        && there.entries.chunks(ENTRY_SIZE).zip(table.entries.chunks(ENTRY_SIZE)).enumerate().all(|(slot, (now, old))| {
            now == old || old.iter().all(|&b| b == 0) && added.iter().any(|(at, entry)| *at == slot && (ours_esp(entry) || ours_drive_c(entry)))
        })
}

/// The backup copy, when it is whole, at the disk's end, sound, and has a
/// pair of OTW's partitions.
fn backup(device: &dyn BlockDevice) -> Option<Table> {
    let last = device.sectors() - 1;
    let sector = read(device, last, 1).ok()?;
    if &sector[0..8] != b"EFI PART" {
        return None;
    }
    let header = parse_header(&sector).ok()?;
    let bytes = header.count * ENTRY_SIZE;
    let count = bytes.div_ceil(device.sector_size() as usize) as u64;
    let entries = read(device, last.checked_sub(count)?, count).ok()?;
    let table = Table { disk_guid: header.disk_guid, first_usable: header.first_usable, last_usable: header.last_usable, entries: entries[..bytes].to_vec() };
    // The very copy OTW writes there: its checksums, its place.
    let image = table.image(device.sectors(), device.sector_size());
    let whole = sector == image.backup_header && entries == image.entries;
    (whole && sane(&table, device).is_ok() && !pairs(&table).is_empty()).then_some(table)
}

/// What an install that did not finish the primary copy had been doing,
/// if the backup copy and what there is of the primary one prove it.
/// `sector1` is the disk's sector 1; `mbr` the entries of sector 0, none
/// of them protective unless `protective`.
pub(super) fn primary_is_ours(device: &dyn BlockDevice, sector1: &[u8], mbr: &[MbrEntry], protective: bool) -> Option<HalfInstall> {
    let new = backup(device)?;
    let image = new.image(device.sectors(), device.sector_size());
    let count = image.entries.len() as u64 / device.sector_size() as u64;
    let entries = read(device, image.primary_entries_lba, count).ok()?;
    // A whole-disk install: OTW's two partitions and no other.
    let whole_disk = pairs(&new) == [(0, 1)] && new.partitions().len() == 2 && {
        let empty = Table::empty(new.disk_guid, device.sectors(), device.sector_size());
        (new.first_usable, new.last_usable, new.entries.len()) == (empty.first_usable, empty.last_usable, empty.entries.len())
    };
    let whole = whole_disk.then(|| HalfInstall { table: new.clone(), beside: false, mbr: if protective { Vec::new() } else { mbr.to_vec() } });
    if &sector1[0..8] != b"EFI PART" {
        // Over a disk without a table: its header is not written yet. (A
        // protective MBR is the last thing written, never there now.)
        return whole.filter(|_| !protective);
    }
    if sector1 == image.primary_header {
        // All but the protective MBR.
        return whole.filter(|_| !protective && entries == image.entries);
    }
    // The old header, over entries that are no longer all the old ones.
    let old = parse_header(sector1).ok()?;
    if !protective || old.current != 1 || old.entries_lba != image.primary_entries_lba {
        return None;
    }
    let size = device.sector_size() as usize;
    // Beside other systems: the old entries are the new ones without
    // OTW's pair, as the old header's checksum says; and each sector of
    // the primary copy is the old one or the new one.
    if (old.disk_guid, old.first_usable, old.last_usable, old.count * ENTRY_SIZE) == (new.disk_guid, new.first_usable, new.last_usable, new.entries.len()) {
        for (esp, drive_c) in pairs(&new) {
            let mut before = new.clone();
            for slot in [esp, drive_c] {
                before.entries[slot * ENTRY_SIZE..(slot + 1) * ENTRY_SIZE].fill(0);
            }
            let mut padded = before.entries.clone();
            padded.resize(image.entries.len(), 0);
            let either = entries.chunks(size).zip(padded.chunks(size).zip(image.entries.chunks(size))).all(|(now, (old, new))| now == old || now == new);
            if crc32(&before.entries) == old.entries_crc && either && sane(&before, device).is_ok() {
                return Some(HalfInstall { table: before, beside: true, mbr: Vec::new() });
            }
        }
        return None;
    }
    // Over a disk with a table: its first sector of entries is OTW's.
    whole.filter(|_| entries[..size] == image.entries[..size])
}
