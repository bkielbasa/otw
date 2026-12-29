//! What an install is planned to do, and every refusal.

use super::gpt::*;
use super::gpt_tests::guid;
use super::plan::*;
use super::testing::MemDisk;
use crate::filesystem::MbrEntry;

const GIB: u64 = 1 << 21; // sectors
const MIB_SECTORS: u64 = 2048;

/// What a small OTW needs: 40 MiB of boot files, 600 MiB on drive C:.
pub(super) const NEEDS: Needs = Needs { esp_bytes: 40 << 20, drive_c_bytes: 600 << 20 };

/// GUIDs 01.., 02.., 03.. in turn.
pub(super) fn counting() -> impl FnMut() -> Guid {
    let mut next = 0u8;
    move || {
        next += 1;
        [next; 16]
    }
}

pub(super) fn disk(sectors: u64, layout: Layout) -> Disk {
    Disk { model: "Example NVMe 256GB".into(), sectors, sector_size: 512, removable: false, runs_otw: false, drives: Vec::new(), layout }
}

/// A laptop's disk of `sectors`: an EFI system partition, Microsoft's
/// reserved one, Windows to sector `windows_end`, and a recovery
/// partition at the end.
pub(super) fn windows_table(sectors: u64, windows_end: u64) -> Table {
    let mut table = Table::empty(guid("0F0F0F0F-1111-2222-3333-444444444444"), sectors, 512);
    let recovery = sectors - GIB;
    let parts = [
        ("C12A7328-F81F-11D2-BA4B-00A0C93EC93B", 2048, 2048 + 100 * MIB_SECTORS - 1, "EFI system partition"),
        ("E3C9E316-0B5C-4DB8-817D-F92DF00215AE", 206848, 206848 + 16 * MIB_SECTORS - 1, "Microsoft reserved partition"),
        ("EBD0A0A2-B9E5-4433-87C0-68B6B72699C7", 239616, windows_end, "Basic data partition"),
        ("DE94BBA4-06D1-4D40-A16A-BFD50179D6AC", recovery, recovery + 600 * MIB_SECTORS - 1, ""),
    ];
    for (slot, (kind, first, last, name)) in parts.into_iter().enumerate() {
        table.set(slot, &Entry { type_guid: guid(kind), unique_guid: [0xA0 + slot as u8; 16], first, last, attributes: 0, name: name.into() });
    }
    table
}

fn refusal(disk: Disk, mode: Mode) -> Refusal {
    plan(&[disk], 0, mode, &NEEDS, &mut counting()).unwrap_err()
}

#[test]
fn the_whole_of_an_empty_disk_becomes_a_boot_partition_and_drive_c() {
    let sectors = 64 * GIB;
    let plan = plan(&[disk(sectors, Layout::Empty)], 0, Mode::WholeDisk, &NEEDS, &mut counting()).unwrap();
    // 1 MiB in, 256 MiB; then drive C: to the last whole megabyte
    // before the backup table.
    assert_eq!(plan.esp, Span { first: 2048, last: 2048 + 524288 - 1 });
    assert_eq!(plan.drive_c, Span { first: 526336, last: sectors - 2048 - 1 });
    assert_eq!(plan.table.disk_guid, [1; 16]);
    let partitions = plan.table.partitions();
    assert_eq!(
        partitions,
        [
            (0, Entry { type_guid: ESP_TYPE, unique_guid: [2; 16], first: 2048, last: 526335, attributes: 0, name: "OTW".into() }),
            (1, Entry { type_guid: BASIC_DATA_TYPE, unique_guid: [3; 16], first: 526336, last: sectors - 2049, attributes: 0, name: "OTW-C".into() }),
        ]
    );
    assert_eq!(plan.image, plan.table.image(sectors, 512));
    assert_eq!((plan.table.first_usable, plan.table.last_usable), (34, sectors - 34));
    assert!(plan.erased.is_empty() && plan.kept.is_empty());
    assert!(!plan.typed_confirmation, "nothing to lose on an empty disk");
    assert_eq!(plan.made, ["OTW's boot partition \"OTW\" (EFI system partition, FAT32), 256 MB", "Drive C: \"OTW-C\" (FAT32), 63.7 GB"]);
    assert_eq!((plan.before.clone(), plan.sectors, plan.sector_size, plan.disk, plan.mode), (Layout::Empty, sectors, 512, 0, Mode::WholeDisk));
    // What it writes is a table OTW itself reads as sound.
    let written = MemDisk::new(sectors, 512);
    written.put_table(&plan.table);
    assert_eq!(inspect(&written), Layout::Gpt(plan.table, Backup::Sound));
}

#[test]
fn every_partition_starts_and_ends_on_a_megabyte() {
    // A disk that is not whole megabytes: 64 GiB and 1000 sectors.
    for mode in [Mode::WholeDisk, Mode::FreeSpace] {
        let sectors = 64 * GIB + 1000;
        // Windows ends in the middle of a megabyte.
        let plan = plan(&[disk(sectors, Layout::Gpt(windows_table(sectors, 20 * GIB + 77), Backup::Sound))], 0, mode, &NEEDS, &mut counting()).unwrap();
        for span in [plan.esp, plan.drive_c] {
            assert_eq!(span.first % MIB_SECTORS, 0, "{mode:?}");
            assert_eq!((span.last + 1) % MIB_SECTORS, 0, "{mode:?}");
        }
        assert_eq!(plan.drive_c.first, plan.esp.last + 1);
    }
}

#[test]
fn the_whole_of_a_disk_with_windows_on_it_says_what_is_erased_and_asks_for_the_word() {
    let sectors = 238 * GIB;
    let before = Layout::Gpt(windows_table(sectors, 200 * GIB), Backup::Sound);
    let plan = plan(&[disk(sectors, before.clone())], 0, Mode::WholeDisk, &NEEDS, &mut counting()).unwrap();
    assert_eq!(
        plan.erased,
        [
            "Partition 1 \"EFI system partition\": EFI system partition (another system's boot files), 100 MB",
            "Partition 2 \"Microsoft reserved partition\": Microsoft reserved partition, 16 MB",
            "Partition 3 \"Basic data partition\": data partition (Windows, or FAT/NTFS/exFAT files), 199.8 GB",
            "Partition 4: Windows recovery partition, 600 MB",
        ]
    );
    assert!(plan.kept.is_empty());
    assert!(plan.typed_confirmation);
    assert_eq!(CONFIRM_WORD, "ERASE");
    // A new table: none of the old partitions, a new disk GUID.
    assert_eq!(plan.table.partitions().len(), 2);
    assert_eq!(plan.table.disk_guid, [1; 16]);
    assert_eq!(plan.before, before);
}

#[test]
fn the_whole_of_an_mbr_disk_or_one_not_recognised_asks_for_the_word_too() {
    let mbr = Layout::Mbr(vec![MbrEntry { kind: 0x07, start: 2048, count: 100 * GIB }, MbrEntry { kind: 0x83, start: 100 * GIB + 2048, count: 20 * GIB }]);
    let plan_mbr = plan(&[disk(128 * GIB, mbr)], 0, Mode::WholeDisk, &NEEDS, &mut counting()).unwrap();
    assert_eq!(plan_mbr.erased, ["Partition 1: NTFS or exFAT partition, 100.0 GB", "Partition 2: Linux partition, 20.0 GB"]);
    assert!(plan_mbr.typed_confirmation);
    let unknown = plan(&[disk(128 * GIB, Layout::Unknown)], 0, Mode::WholeDisk, &NEEDS, &mut counting()).unwrap();
    assert_eq!(unknown.erased.len(), 1);
    assert!(unknown.erased[0].starts_with("No partition table, but the disk is not empty"));
    assert!(unknown.typed_confirmation);
    // A table whose backup is not at the end is still replaced whole.
    let moved = Layout::Gpt(windows_table(128 * GIB, 60 * GIB), Backup::Unsound);
    assert!(plan(&[disk(128 * GIB, moved)], 0, Mode::WholeDisk, &NEEDS, &mut counting()).unwrap().typed_confirmation);
}

#[test]
fn free_space_adds_two_partitions_in_the_largest_run_and_changes_nothing_else() {
    let sectors = 238 * GIB;
    // Windows to 100 GiB; unallocated from there to the recovery
    // partition (the last GiB), and a megabyte before the first partition.
    let old = windows_table(sectors, 100 * GIB - 1);
    let plan = plan(&[disk(sectors, Layout::Gpt(old.clone(), Backup::Sound))], 0, Mode::FreeSpace, &NEEDS, &mut counting()).unwrap();
    assert_eq!(plan.esp, Span { first: 100 * GIB, last: 100 * GIB + 524288 - 1 });
    assert_eq!(plan.drive_c, Span { first: 100 * GIB + 524288, last: sectors - GIB - 1 });
    // The old table's identity and its four entries, byte for byte.
    assert_eq!((plan.table.disk_guid, plan.table.first_usable, plan.table.last_usable), (old.disk_guid, old.first_usable, old.last_usable));
    assert_eq!(plan.table.entries[..4 * ENTRY_SIZE], old.entries[..4 * ENTRY_SIZE]);
    assert_eq!(plan.table.entries[6 * ENTRY_SIZE..], old.entries[6 * ENTRY_SIZE..]);
    let added: Vec<(usize, Entry)> = plan.table.partitions().into_iter().skip(4).collect();
    assert_eq!(
        added,
        [
            (4, Entry { type_guid: ESP_TYPE, unique_guid: [1; 16], first: plan.esp.first, last: plan.esp.last, attributes: 0, name: "OTW".into() }),
            (5, Entry { type_guid: BASIC_DATA_TYPE, unique_guid: [2; 16], first: plan.drive_c.first, last: plan.drive_c.last, attributes: 0, name: "OTW-C".into() }),
        ]
    );
    assert!(plan.erased.is_empty());
    assert_eq!(plan.kept.len(), 4);
    assert!(plan.kept[2].starts_with("Partition 3 \"Basic data partition\""));
    assert!(!plan.typed_confirmation, "nothing is erased");
    assert_eq!(plan.made[1], "Drive C: \"OTW-C\" (FAT32), 136.7 GB");
    // No new partition shares a sector with an old one.
    for (_, old) in old.partitions() {
        for new in [plan.esp, plan.drive_c] {
            assert!(new.last < old.first || new.first > old.last);
        }
    }
}

#[test]
fn free_space_takes_a_freed_slot_and_a_run_between_partitions() {
    let sectors = 64 * GIB;
    let mut table = windows_table(sectors, 20 * GIB - 1);
    // A data partition in the last 30 GiB before recovery: the run
    // between Windows and it (13 GiB) is the largest.
    table.set(7, &Entry { type_guid: BASIC_DATA_TYPE, unique_guid: [0xEE; 16], first: 33 * GIB, last: 63 * GIB - 1, attributes: 0, name: "Data".into() });
    let plan = plan(&[disk(sectors, Layout::Gpt(table, Backup::Sound))], 0, Mode::FreeSpace, &NEEDS, &mut counting()).unwrap();
    assert_eq!((plan.esp.first, plan.drive_c.last), (20 * GIB, 33 * GIB - 1));
    assert_eq!(plan.table.partitions().iter().map(|(slot, _)| *slot).collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5, 7]);
}

#[test]
fn drive_c_stops_at_what_fat32_can_hold() {
    let sectors = 4000 * GIB; // a 4 TB disk
    let plan = plan(&[disk(sectors, Layout::Empty)], 0, Mode::WholeDisk, &NEEDS, &mut counting()).unwrap();
    assert_eq!(plan.drive_c.sectors(), (1u64 << 32) - 2048);
    assert_eq!((plan.drive_c.last + 1) % MIB_SECTORS, 0);
    assert_eq!(plan.made[1], "Drive C: \"OTW-C\" (FAT32), 1.9 TB");
}

#[test]
fn the_whole_of_a_disk_with_drives_of_the_running_otw_names_the_drives_it_closes() {
    // (#2275: it was refused.) Windows' partition is open as D:, a data
    // partition as E:.
    let mounted = Disk { drives: b"DE".to_vec(), ..disk(64 * GIB, Layout::Gpt(windows_table(64 * GIB, 20 * GIB), Backup::Sound)) };
    let whole = plan(&[mounted.clone()], 0, Mode::WholeDisk, &NEEDS, &mut counting()).unwrap();
    assert_eq!(whole.closes, b"DE");
    assert!(whole.typed_confirmation);
    assert_eq!(whole.erased.len(), 4, "the partitions, as without drives");
    assert_eq!(closed_line(&whole.closes), "Drives D: and E: of this OTW, with every file on them: closed first, and gone from OTW");
    assert_eq!(closed_line(b"D"), "Drive D: of this OTW, with every file on it: closed first, and gone from OTW");
    // A volume over the whole of a disk without a table: the word is
    // typed for the drive alone.
    let bare = Disk { drives: b"D".to_vec(), ..disk(64 * GIB, Layout::Unknown) };
    let bare = plan(&[bare], 0, Mode::WholeDisk, &NEEDS, &mut counting()).unwrap();
    assert!(bare.typed_confirmation && bare.closes == b"D");
    // The free space beside the drives is no drive's: none is closed.
    let beside = plan(&[mounted], 0, Mode::FreeSpace, &NEEDS, &mut counting()).unwrap();
    assert!(beside.erased.is_empty() && beside.kept.len() == 4 && beside.closes.is_empty() && !beside.typed_confirmation);
    // A disk with no drive closes none.
    assert!(plan(&[disk(64 * GIB, Layout::Empty)], 0, Mode::WholeDisk, &NEEDS, &mut counting()).unwrap().closes.is_empty());
}

#[test]
fn the_disk_otw_runs_from_is_refused_before_anything_else() {
    for mode in [Mode::WholeDisk, Mode::FreeSpace] {
        let stick = Disk { runs_otw: true, removable: true, ..disk(64 * GIB, Layout::Empty) };
        assert_eq!(refusal(stick, mode), Refusal::RunsOtw);
        // Even when it is damaged or in use as well.
        let both = Disk { runs_otw: true, drives: b"D".to_vec(), ..disk(64 * GIB, Layout::Damaged(Damage::HeaderChecksum)) };
        assert_eq!(refusal(both, mode), Refusal::RunsOtw);
    }
    assert_eq!(plan(&[], 0, Mode::WholeDisk, &NEEDS, &mut counting()).unwrap_err(), Refusal::NoSuchDisk);
    assert_eq!(plan(&[disk(64 * GIB, Layout::Empty)], 1, Mode::WholeDisk, &NEEDS, &mut counting()).unwrap_err(), Refusal::NoSuchDisk);
}

#[test]
fn a_damaged_table_is_refused_either_way() {
    for damage in [Damage::HeaderChecksum, Damage::EntriesChecksum, Damage::SectorSize, Damage::PrimaryMissing, Damage::MbrDisagrees, Damage::Unreadable, Damage::Geometry, Damage::Unusual("two of its partitions overlap")] {
        for mode in [Mode::WholeDisk, Mode::FreeSpace] {
            let refused = refusal(disk(64 * GIB, Layout::Damaged(damage)), mode);
            assert_eq!(refused, Refusal::Damaged(damage));
            assert!(refused.text().contains(damage.text()), "{}", refused.text());
        }
    }
}

#[test]
fn sectors_of_4096_bytes_are_refused() {
    let big = Disk { sector_size: 4096, ..disk(64 * GIB, Layout::Empty) };
    assert_eq!(refusal(big, Mode::WholeDisk), Refusal::SectorSize(4096));
}

#[test]
fn a_disk_too_small_is_refused_with_what_is_needed() {
    // 256 MiB and drive C:'s 600 MiB with 512 MiB free: 1368 MiB, and
    // the megabytes at both ends.
    assert_eq!(NEEDS.drive_c_least(), 1112 << 20);
    let small = 1369 * MIB_SECTORS;
    assert_eq!(refusal(disk(small, Layout::Empty), Mode::WholeDisk), Refusal::TooSmall { needed: 1370 << 20, size: 1369 << 20 });
    assert!(plan(&[disk(1370 * MIB_SECTORS, Layout::Empty)], 0, Mode::WholeDisk, &NEEDS, &mut counting()).is_ok());
    assert_eq!(Refusal::TooSmall { needed: 1370 << 20, size: 1369 << 20 }.text(), "The disk is too small: OTW needs 1.3 GB, the disk has 1.3 GB.");
    // Little on drive C: still makes a gigabyte of it; a lot leaves a
    // quarter free.
    assert_eq!(Needs { esp_bytes: 0, drive_c_bytes: 0 }.drive_c_least(), 1 << 30);
    assert_eq!(Needs { esp_bytes: 0, drive_c_bytes: 40 << 30 }.drive_c_least(), 50 << 30);
}

#[test]
fn free_space_is_refused_without_a_sound_table_or_without_room() {
    for layout in [Layout::Empty, Layout::Unknown, Layout::Mbr(vec![MbrEntry { kind: 7, start: 2048, count: GIB }])] {
        assert_eq!(refusal(disk(64 * GIB, layout), Mode::FreeSpace), Refusal::NoTable);
    }
    let moved = Layout::Gpt(windows_table(64 * GIB, 20 * GIB), Backup::Unsound);
    assert_eq!(refusal(disk(64 * GIB, moved), Mode::FreeSpace), Refusal::BackupUnsound);

    // Windows fills the disk to the recovery partition: the 423 MiB
    // after that one is the largest piece.
    let sectors = 64 * GIB;
    let full = Layout::Gpt(windows_table(sectors, sectors - GIB - 1), Backup::Sound);
    let refused = refusal(disk(sectors, full), Mode::FreeSpace);
    assert_eq!(refused, Refusal::NoRoom { needed: 1368 << 20, largest: 423 << 20 });
    assert!(refused.text().contains("OTW does not make another system's partition smaller"), "{}", refused.text());

    // 1 GiB unallocated is less than the 1368 MiB needed.
    let tight = Layout::Gpt(windows_table(sectors, sectors - 2 * GIB - 1), Backup::Sound);
    assert_eq!(refusal(disk(sectors, tight), Mode::FreeSpace), Refusal::NoRoom { needed: 1368 << 20, largest: 1 << 30 });
}

#[test]
fn a_table_with_one_entry_left_is_refused() {
    let sectors = 64 * GIB;
    let mut table = windows_table(sectors, 20 * GIB);
    for slot in 4..127 {
        let first = 21 * GIB + slot as u64 * 2048;
        table.set(slot, &Entry { type_guid: BASIC_DATA_TYPE, unique_guid: [slot as u8; 16], first, last: first + 2047, attributes: 0, name: String::new() });
    }
    assert_eq!(refusal(disk(sectors, Layout::Gpt(table, Backup::Sound)), Mode::FreeSpace), Refusal::TableFull);
}

#[test]
fn boot_files_too_large_for_the_new_boot_partition_are_refused() {
    let needs = Needs { esp_bytes: 129 << 20, drive_c_bytes: 0 };
    assert_eq!(plan(&[disk(64 * GIB, Layout::Empty)], 0, Mode::WholeDisk, &needs, &mut counting()).unwrap_err(), Refusal::BootFiles { bytes: 129 << 20 });
}

#[test]
fn identifiers_that_are_zeros_or_already_on_the_disk_are_refused() {
    let empty = [disk(64 * GIB, Layout::Empty)];
    assert_eq!(plan(&empty, 0, Mode::WholeDisk, &NEEDS, &mut || [0; 16]).unwrap_err(), Refusal::Guids);
    assert_eq!(plan(&empty, 0, Mode::WholeDisk, &NEEDS, &mut || [5; 16]).unwrap_err(), Refusal::Guids, "the same one three times");
    // 0xA0.. is the first Windows partition's.
    let windows = [disk(64 * GIB, Layout::Gpt(windows_table(64 * GIB, 20 * GIB), Backup::Sound))];
    let mut next = 0xA0u8 - 1;
    let mut taken = || {
        next += 1;
        [next; 16]
    };
    assert_eq!(plan(&windows, 0, Mode::FreeSpace, &NEEDS, &mut taken).unwrap_err(), Refusal::Guids);
}

#[test]
fn the_plan_is_for_the_disk_chosen_among_several() {
    let disks = [Disk { runs_otw: true, removable: true, ..disk(16 * GIB, Layout::Empty) }, disk(64 * GIB, Layout::Empty), disk(128 * GIB, Layout::Empty)];
    let plan = plan(&disks, 2, Mode::WholeDisk, &NEEDS, &mut counting()).unwrap();
    assert_eq!((plan.disk, plan.sectors), (2, 128 * GIB));
}

#[test]
fn two_disks_of_one_model_are_told_apart() {
    let named = |serials: [&str; 4]| -> Vec<String> {
        let mut disks = [disk(64 * GIB, Layout::Empty), disk(64 * GIB, Layout::Empty), disk(128 * GIB, Layout::Empty), Disk { model: "Other".into(), ..disk(64 * GIB, Layout::Empty) }];
        tell_apart(&mut disks, &serials.map(String::from));
        disks.map(|disk| disk.model).to_vec()
    };
    let one = "Example NVMe 256GB";
    // One of another size or model needs nothing more.
    assert_eq!(named(["S1 ", "S2", "S3", "S4"]), [format!("{one} (serial number S1)"), format!("{one} (serial number S2)"), one.into(), "Other".into()]);
    // No serial number, or the same one: by the list.
    assert_eq!(named(["", "S2", "", ""])[..2], [format!("{one} (number 1 in this list)"), format!("{one} (serial number S2)")]);
    assert_eq!(named(["0000", "0000", "", ""])[..2], [format!("{one} (number 1 in this list)"), format!("{one} (number 2 in this list)")]);
}

#[test]
fn what_a_disk_holds_and_sizes_are_said_plainly() {
    assert!(contents(&disk(64 * GIB, Layout::Empty)).is_empty());
    assert_eq!(contents(&disk(64 * GIB, Layout::Damaged(Damage::HeaderChecksum))), ["Cannot be said: its partition table's header has a wrong checksum"]);
    let mut table = Table::empty([1; 16], 64 * GIB, 512);
    table.set(0, &Entry { type_guid: guid("0FC63DAF-8483-4772-8E79-3D69D8477DE4"), unique_guid: [2; 16], first: 2048, last: 2048 + 40 * GIB - 1, attributes: 0, name: "root".into() });
    table.set(1, &Entry { type_guid: guid("12345678-0000-0000-0000-000000000001"), unique_guid: [3; 16], first: 50 * GIB, last: 51 * GIB - 1, attributes: 0, name: String::new() });
    assert_eq!(
        contents(&disk(64 * GIB, Layout::Gpt(table, Backup::Sound))),
        ["Partition 1 \"root\": Linux file system, 40.0 GB", "Partition 2: partition of type 12345678-0000-0000-0000-000000000001, 1.0 GB"]
    );
    assert_eq!(size_text(500 << 20), "500 MB");
    assert_eq!(size_text((1 << 30) + (1 << 29)), "1.5 GB");
    assert_eq!(size_text(3 << 40), "3.0 TB");
    assert_eq!(disk(64 * GIB, Layout::Empty).bytes(), 64 << 30);
}
