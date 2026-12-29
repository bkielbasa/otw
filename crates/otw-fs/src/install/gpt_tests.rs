//! The partition table's bytes, and what is made of the tables found.

use super::device::BlockDevice;
use super::gpt::*;
use super::testing::MemDisk;
use crate::archive::crc32::crc32;

/// A GUID from its text, as stored.
pub(super) fn guid(text: &str) -> Guid {
    let hex: Vec<u8> = text.replace('-', "").as_bytes().chunks(2).map(|pair| u8::from_str_radix(core::str::from_utf8(pair).unwrap(), 16).unwrap()).collect();
    let mut stored: Guid = hex.try_into().unwrap();
    stored[0..4].reverse();
    stored[4..6].reverse();
    stored[6..8].reverse();
    stored
}

const SECTORS_64_MIB: u64 = 64 << 11;

/// The table of `testdata/sgdisk-64mib.bin`.
fn reference() -> Table {
    let mut table = Table::empty(guid("11111111-2222-3333-4444-555555555555"), SECTORS_64_MIB, 512);
    table.set(0, &Entry { type_guid: ESP_TYPE, unique_guid: guid("AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE"), first: 2048, last: 34815, attributes: 0, name: "OTW".into() });
    table.set(1, &Entry { type_guid: BASIC_DATA_TYPE, unique_guid: guid("01234567-89AB-CDEF-0123-456789ABCDEF"), first: 34816, last: 129023, attributes: 0, name: "OTW-C".into() });
    table
}

fn disk_with(table: &Table, sectors: u64) -> MemDisk {
    let disk = MemDisk::new(sectors, 512);
    disk.put_table(table);
    disk
}

/// Rewrite the header in `sector` with a right checksum after `change`.
fn reheader(disk: &MemDisk, lba: u64, change: impl FnOnce(&mut [u8])) {
    let mut sector = disk.bytes(lba, 1);
    change(&mut sector);
    sector[16..20].fill(0);
    let crc = crc32(&sector[..HEADER_SIZE]);
    sector[16..20].copy_from_slice(&crc.to_le_bytes());
    disk.put(lba, &sector);
}

#[test]
fn the_table_written_is_byte_for_byte_what_sgdisk_writes() {
    let expected = include_bytes!("testdata/sgdisk-64mib.bin");
    let image = reference().image(SECTORS_64_MIB, 512);
    assert_eq!(image.primary_entries_lba, 2);
    assert_eq!(image.backup_entries_lba, SECTORS_64_MIB - 33);
    assert_eq!(image.backup_header_lba, SECTORS_64_MIB - 1);
    let written = [&image.mbr[..], &image.primary_header, &image.entries, &image.entries, &image.backup_header].concat();
    assert_eq!(written.len(), expected.len());
    for (sector, (ours, theirs)) in written.chunks(512).zip(expected.chunks(512)).enumerate() {
        assert_eq!(ours, theirs, "sector {sector} of the 67");
    }
}

#[test]
fn guids_are_stored_and_said_as_the_specification_has_them() {
    assert_eq!(guid("C12A7328-F81F-11D2-BA4B-00A0C93EC93B"), ESP_TYPE);
    assert_eq!(guid("EBD0A0A2-B9E5-4433-87C0-68B6B72699C7"), BASIC_DATA_TYPE);
    assert_eq!(guid_text(&ESP_TYPE), "C12A7328-F81F-11D2-BA4B-00A0C93EC93B");
}

#[test]
fn a_disk_too_large_for_chs_and_for_32_bits_has_the_protective_mbr_say_so() {
    let sectors = 8u64 << 31; // 8 TiB
    let image = Table::empty([7; 16], sectors, 512).image(sectors, 512);
    assert_eq!(image.mbr[446..462], [0, 0, 2, 0, 0xEE, 0xFF, 0xFF, 0xFF, 1, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF]);
    assert_eq!(image.mbr[510..512], [0x55, 0xAA]);
    assert!(image.mbr[..446].iter().all(|&b| b == 0), "no boot code");
}

#[test]
fn a_table_written_is_read_back_whole_with_a_sound_backup() {
    let table = reference();
    let disk = disk_with(&table, SECTORS_64_MIB);
    assert_eq!(inspect(&disk), Layout::Gpt(table.clone(), Backup::Sound));
    let partitions = table.partitions();
    assert_eq!(partitions.len(), 2);
    assert_eq!((partitions[0].0, partitions[0].1.name.as_str(), partitions[0].1.sectors()), (0, "OTW", 32768));
    assert_eq!((partitions[1].0, partitions[1].1.name.as_str(), partitions[1].1.first), (1, "OTW-C", 34816));
    assert_eq!(table.free_slot(), Some(2));
    assert_eq!(table.slots(), 128);
    assert_eq!(firmware_view(&disk), Some(table));
}

#[test]
fn a_table_for_4096_byte_sectors_takes_four_sectors_of_entries() {
    let sectors = 1u64 << 20;
    let mut table = Table::empty([9; 16], sectors, 4096);
    assert_eq!((table.first_usable, table.last_usable), (6, sectors - 6));
    table.set(0, &Entry { type_guid: ESP_TYPE, unique_guid: [1; 16], first: 256, last: 65791, attributes: 0, name: "OTW".into() });
    let disk = MemDisk::new(sectors, 4096);
    disk.put_table(&table);
    let image = table.image(sectors, 4096);
    assert_eq!((image.entries.len(), image.backup_entries_lba, image.primary_header.len()), (4 * 4096, sectors - 5, 4096));
    assert_eq!(inspect(&disk), Layout::Gpt(table, Backup::Sound));
}

#[test]
fn what_another_system_put_in_an_entry_stays_when_one_is_added() {
    let mut table = reference();
    // Attribute bits and bytes past a short name OTW knows nothing of.
    table.entries[48..56].copy_from_slice(&0x8000_0000_0000_0001u64.to_le_bytes());
    table.entries[120..128].copy_from_slice(&[0xAB; 8]);
    let before = table.entries[..256].to_vec();
    let slot = table.free_slot().unwrap();
    table.set(slot, &Entry { type_guid: BASIC_DATA_TYPE, unique_guid: [3; 16], first: 129024, last: 130000, attributes: 0, name: "new".into() });
    assert_eq!(table.entries[..256], before[..]);
    assert_eq!(table.partitions()[0].1.attributes, 0x8000_0000_0000_0001);
}

#[test]
fn a_disk_of_zeros_is_empty_and_one_with_other_bytes_is_unknown() {
    let disk = MemDisk::new(SECTORS_64_MIB, 512);
    assert_eq!(inspect(&disk), Layout::Empty);
    disk.put_bytes(0, b"LUKS\xba\xbe");
    assert_eq!(inspect(&disk), Layout::Unknown);
}

#[test]
fn a_disk_with_zeros_only_in_its_first_sectors_is_not_empty() {
    // ext4's superblock (1 KiB in), RAID's (4 KiB), Btrfs' (64 KiB), a
    // first partition whose table was wiped (1 MiB), RAID's at the end,
    // and something in the middle.
    let sectors = 1u64 << 27; // 64 GiB
    let middle = sectors / 66 * 30 / 2048 * 2048;
    for lba in [2, 8, 128, 2048, 8191, middle, middle + 7, sectors - 128, sectors - 2] {
        let disk = MemDisk::new(sectors, 512);
        assert_eq!(inspect(&disk), Layout::Empty);
        disk.put_bytes(lba, &[0, 0, 0x53, 0xEF]);
        assert_eq!(inspect(&disk), Layout::Unknown, "sector {lba}");
    }
    // One that cannot be looked at is not said to be empty.
    let disk = MemDisk::new(sectors, 512);
    disk.fail_read(128);
    assert_eq!(inspect(&disk), Layout::Damaged(Damage::Unreadable));
    // The smallest disk looked at is read within its bounds.
    assert_eq!(inspect(&MemDisk::new(8192, 512)), Layout::Empty);
    assert_eq!(inspect(&MemDisk::new(1024, 4096)), Layout::Empty);
}

#[test]
fn a_volume_over_the_whole_disk_is_not_an_mbr_with_partitions() {
    let boot_sector = |at: usize, name: &[u8]| {
        let disk = MemDisk::new(SECTORS_64_MIB, 512);
        let mut sector = [0u8; 512];
        sector[at..at + name.len()].copy_from_slice(name);
        // Its messages, where an MBR has its entries.
        sector[440..500].copy_from_slice(&b"Disk error, press any key to restart. ".repeat(2)[..60]);
        sector[510..512].copy_from_slice(&[0x55, 0xAA]);
        disk.put(0, &sector);
        inspect(&disk)
    };
    for (at, name) in [(3, &b"NTFS    "[..]), (3, b"EXFAT   "), (54, b"FAT16   "), (82, b"FAT32   ")] {
        assert_eq!(boot_sector(at, name), Layout::Unknown, "{}", String::from_utf8_lossy(name));
    }
    // Without a volume's name it is an MBR, whatever its entries say.
    assert!(matches!(boot_sector(3, b"MBRBOOT "), Layout::Mbr(_)));
}

#[test]
fn an_mbr_disk_is_its_primary_partitions() {
    let disk = MemDisk::new(SECTORS_64_MIB, 512);
    let mut mbr = [0u8; 512];
    mbr[446 + 4] = 0x07;
    mbr[446 + 8..446 + 12].copy_from_slice(&2048u32.to_le_bytes());
    mbr[446 + 12..446 + 16].copy_from_slice(&100_000u32.to_le_bytes());
    mbr[510..512].copy_from_slice(&[0x55, 0xAA]);
    disk.put(0, &mbr);
    let Layout::Mbr(entries) = inspect(&disk) else { panic!("not an MBR disk") };
    assert_eq!(entries.iter().map(|e| (e.kind, e.start, e.count)).collect::<Vec<_>>(), [(0x07, 2048, 100_000)]);
}

#[test]
fn wrong_checksums_are_damage_not_a_table() {
    let table = reference();
    let disk = disk_with(&table, SECTORS_64_MIB);
    let mut header = disk.bytes(1, 1);
    header[48] ^= 1;
    disk.put(1, &header);
    assert_eq!(inspect(&disk), Layout::Damaged(Damage::HeaderChecksum));

    let disk = disk_with(&table, SECTORS_64_MIB);
    let mut entries = disk.bytes(2, 1);
    entries[40] ^= 1;
    disk.put(2, &entries);
    assert_eq!(inspect(&disk), Layout::Damaged(Damage::EntriesChecksum));
}

#[test]
fn a_backup_that_is_missing_differs_or_is_not_at_the_end_is_told_apart() {
    let table = reference();
    // A 64 MiB disk's image copied onto a 128 MiB one.
    let larger = MemDisk::new(2 * SECTORS_64_MIB, 512);
    for (lba, sector) in disk_with(&table, SECTORS_64_MIB).contents() {
        larger.put(lba, &sector);
    }
    assert_eq!(inspect(&larger), Layout::Gpt(table.clone(), Backup::Unsound));

    let disk = disk_with(&table, SECTORS_64_MIB);
    disk.put(SECTORS_64_MIB - 1, &[0u8; 512]);
    assert_eq!(inspect(&disk), Layout::Gpt(table.clone(), Backup::Unsound), "no backup header");

    let disk = disk_with(&table, SECTORS_64_MIB);
    let mut entries = disk.bytes(SECTORS_64_MIB - 33, 1);
    entries[130] ^= 1;
    disk.put(SECTORS_64_MIB - 33, &entries);
    assert_eq!(inspect(&disk), Layout::Gpt(table.clone(), Backup::Unsound), "other entries in the backup");

    // The primary gone: the firmware goes by the backup, OTW writes nothing.
    let disk = disk_with(&table, SECTORS_64_MIB);
    disk.put(1, &[0u8; 512]);
    assert_eq!(inspect(&disk), Layout::Damaged(Damage::PrimaryMissing));
    assert_eq!(firmware_view(&disk), Some(table));
}

#[test]
fn a_table_written_for_the_other_sector_size_is_damage() {
    // A 4096-byte-sector disk's image on a 512-byte one: the header is
    // 4096 bytes in, sector 8.
    let disk = MemDisk::new(SECTORS_64_MIB, 512);
    let image = reference().image(SECTORS_64_MIB, 512);
    disk.put_bytes(0, &image.mbr);
    disk.put_bytes(8, &image.primary_header);
    assert_eq!(inspect(&disk), Layout::Damaged(Damage::SectorSize));

    // The reverse: 512 bytes into sector 0 of a 4096-byte disk.
    let disk = MemDisk::new(1 << 20, 4096);
    let mut sector = vec![0u8; 4096];
    sector[..512].copy_from_slice(&image.mbr);
    sector[512..1024].copy_from_slice(&image.primary_header);
    disk.put(0, &sector);
    assert_eq!(inspect(&disk), Layout::Damaged(Damage::SectorSize));
}

#[test]
fn a_protective_mbr_alone_and_an_mbr_with_its_own_partitions_are_damage() {
    let table = reference();
    let image = table.image(SECTORS_64_MIB, 512);
    let disk = MemDisk::new(SECTORS_64_MIB, 512);
    disk.put_bytes(0, &image.mbr);
    assert_eq!(inspect(&disk), Layout::Damaged(Damage::PrimaryMissing));

    // A hybrid MBR: the protective entry and a partition of its own.
    let disk = disk_with(&table, SECTORS_64_MIB);
    let mut mbr = disk.bytes(0, 1);
    mbr[462 + 4] = 0x0c;
    mbr[462 + 8..462 + 12].copy_from_slice(&2048u32.to_le_bytes());
    mbr[462 + 12..462 + 16].copy_from_slice(&32768u32.to_le_bytes());
    disk.put(0, &mbr);
    assert_eq!(inspect(&disk), Layout::Damaged(Damage::MbrDisagrees));

    // A table under an MBR that is not protective at all.
    let mut other = table.clone();
    other.set(1, &Entry { name: "Data".into(), ..table.partitions()[1].1.clone() });
    let disk = disk_with(&other, SECTORS_64_MIB);
    disk.put(0, &[0u8; 512]);
    assert_eq!(inspect(&disk), Layout::Damaged(Damage::MbrDisagrees));
    // With OTW's two partitions alone: what an install of the whole disk
    // is before its last write (`half_tests`).
    let disk = disk_with(&table, SECTORS_64_MIB);
    disk.put(0, &[0u8; 512]);
    assert!(matches!(inspect(&disk), Layout::HalfInstall(half) if half.table == table && !half.beside));
}

#[test]
fn a_table_of_another_shape_or_with_impossible_partitions_is_damage() {
    let table = reference();
    let unusual = |disk: &MemDisk| matches!(inspect(disk), Layout::Damaged(Damage::Unusual(_)));

    let disk = disk_with(&table, SECTORS_64_MIB);
    reheader(&disk, 1, |h| h[72..80].copy_from_slice(&3u64.to_le_bytes()));
    assert!(unusual(&disk), "entries not at sector 2");

    let disk = disk_with(&table, SECTORS_64_MIB);
    reheader(&disk, 1, |h| h[84..88].copy_from_slice(&256u32.to_le_bytes()));
    assert!(unusual(&disk), "entries of 256 bytes");

    let disk = disk_with(&table, SECTORS_64_MIB);
    reheader(&disk, 1, |h| h[48..56].copy_from_slice(&SECTORS_64_MIB.to_le_bytes()));
    assert!(unusual(&disk), "usable sectors past the disk's end");

    let mut overlapping = table.clone();
    overlapping.set(2, &Entry { type_guid: BASIC_DATA_TYPE, unique_guid: [5; 16], first: 34815, last: 40000, attributes: 0, name: String::new() });
    assert!(unusual(&disk_with(&overlapping, SECTORS_64_MIB)), "two partitions share sector 34815");

    let mut outside = table.clone();
    outside.set(2, &Entry { type_guid: BASIC_DATA_TYPE, unique_guid: [5; 16], first: 129024, last: SECTORS_64_MIB - 20, attributes: 0, name: String::new() });
    assert!(unusual(&disk_with(&outside, SECTORS_64_MIB)), "a partition over the backup table");

    let mut backwards = table;
    backwards.set(2, &Entry { type_guid: BASIC_DATA_TYPE, unique_guid: [5; 16], first: 130000, last: 129024, attributes: 0, name: String::new() });
    assert!(unusual(&disk_with(&backwards, SECTORS_64_MIB)), "a partition that ends before it starts");
}

#[test]
fn a_disk_that_cannot_be_read_or_has_odd_sectors_is_damage() {
    let disk = disk_with(&reference(), SECTORS_64_MIB);
    disk.fail_read(1);
    assert_eq!(inspect(&disk), Layout::Damaged(Damage::Unreadable));
    let disk = disk_with(&reference(), SECTORS_64_MIB);
    disk.fail_read(2);
    assert_eq!(inspect(&disk), Layout::Damaged(Damage::Unreadable));
    assert_eq!(inspect(&MemDisk::new(1 << 20, 520)), Layout::Damaged(Damage::Geometry));
    assert_eq!(inspect(&MemDisk::new(1000, 512)), Layout::Damaged(Damage::Geometry));
    assert_eq!(MemDisk::new(1000, 512).sector_size(), 512);
}
