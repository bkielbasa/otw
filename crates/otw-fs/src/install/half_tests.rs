//! An install cut off at every write of the partition table, and done
//! again (#15).

use std::collections::BTreeMap;
use std::sync::Arc;

use super::device::BlockDevice;
use super::gpt::*;
use super::plan::*;
use super::plan_tests::{counting, NEEDS};
use super::run_tests::{planned, run, running, table_sectors, windows_disk, Running};
use super::testing::{MemDisk, Op};

const GIB: u64 = 1 << 21; // sectors

/// What is in the partitions of `table`, sector by sector.
fn held(disk: &MemDisk, table: &Table) -> BTreeMap<u64, Vec<u8>> {
    let spans: Vec<(u64, u64)> = table.partitions().iter().map(|(_, e)| (e.first, e.last)).collect();
    disk.contents().into_iter().filter(|(lba, _)| spans.iter().any(|(first, last)| (first..=last).contains(&lba))).collect()
}

/// The disk after an install of `mode` onto `disk` was cut off, for each
/// write of the table: before it, the others done. And the plan it had.
fn cuts(disk: &Arc<MemDisk>, mode: Mode, running: &Running) -> (Vec<Arc<MemDisk>>, Plan) {
    let whole = Arc::new(disk.copy());
    let plan = planned(&whole, mode, running);
    run(&whole, &plan, running).unwrap();
    let table = table_sectors(&plan);
    let cut = disk.copy();
    let mut states = Vec::new();
    for op in whole.log() {
        let Op::Write(lba, data) = op else { continue };
        if table.contains(&lba) {
            states.push(Arc::new(cut.copy()));
        }
        cut.put_bytes(lba, &data);
    }
    assert!(states.len() >= 4, "{}", states.len());
    (states, plan)
}

/// Install as `mode` onto what was left: it is planned and carried out,
/// and what other systems hold is as it was.
fn again(disk: &Arc<MemDisk>, mode: Mode, running: &Running, old: &Table, what: &str) {
    let before = held(disk, old);
    let layout = inspect(&**disk);
    let state = [Disk { model: "Test disk".into(), sectors: disk.sectors(), sector_size: 512, removable: false, runs_otw: false, drives: Vec::new(), layout: layout.clone() }];
    // Other identifiers than the first install's.
    let mut next = 0x70;
    let mut guids = || {
        next += 1;
        [next; 16]
    };
    let plan = plan(&state, 0, mode, &running.source().needs().unwrap(), &mut guids).unwrap_or_else(|refusal| panic!("{what}: {}", refusal.text()));
    run(disk, &plan, running).unwrap_or_else(|failure| panic!("{what}: {failure:?}"));
    assert_eq!(inspect(&**disk), Layout::Gpt(plan.table.clone(), Backup::Sound), "{what}");
    if mode == Mode::FreeSpace {
        assert_eq!(held(disk, old), before, "{what}");
        let mut entries = plan.table.entries.clone();
        for (slot, entry) in plan.table.partitions() {
            if entry.unique_guid == [0x71; 16] || entry.unique_guid == [0x72; 16] {
                entries[slot * ENTRY_SIZE..(slot + 1) * ENTRY_SIZE].fill(0);
            }
        }
        assert_eq!(entries, old.entries, "{what}: the others' entries, and OTW's two once");
    } else {
        assert_eq!(plan.table.partitions().len(), 2, "{what}");
        assert!(plan.typed_confirmation, "{what}: what is erased is asked about");
    }
}

/// Cut off at every write of the table, then at every write of putting
/// that right, the install can be done again.
fn cut_and_repeat(disk: Arc<MemDisk>, mode: Mode) {
    let running = running();
    let old = match inspect(&*disk) {
        Layout::Gpt(table, _) => table,
        _ => Table::empty([1; 16], disk.sectors(), 512),
    };
    let (states, _) = cuts(&disk, mode, &running);
    for (index, state) in states.iter().enumerate() {
        again(&Arc::new(state.copy()), mode, &running, &old, &format!("{mode:?} cut before write {index}"));
        if let Layout::HalfInstall(_) = inspect(&**state) {
            for writes in 0..4 {
                let twice = Arc::new(state.copy());
                let plan = planned(&twice, mode, &running);
                twice.fail_after_writes(writes);
                run(&twice, &plan, &running).unwrap_err();
                again(&Arc::new(twice.copy()), mode, &running, &old, &format!("{mode:?} cut before write {index}, then after {writes} more"));
            }
        }
    }
}

/// Seven partitions: OTW's two entries are in two sectors of the table.
fn seven_partitions() -> Arc<MemDisk> {
    let disk = windows_disk();
    let Layout::Gpt(mut table, _) = inspect(&*disk) else { panic!() };
    for slot in 4..7u64 {
        let first = (slot + 17) * GIB;
        table.set(slot as usize, &Entry { type_guid: BASIC_DATA_TYPE, unique_guid: [0xB0 + slot as u8; 16], first, last: first + GIB - 1, attributes: slot, name: format!("Data {slot}") });
        disk.put(first, &[slot as u8; 512]);
    }
    disk.put_table(&table);
    disk
}

#[test]
fn an_install_beside_windows_cut_off_in_the_table_can_be_done_again() {
    cut_and_repeat(windows_disk(), Mode::FreeSpace);
}

#[test]
fn an_install_whose_entries_are_in_two_sectors_can_be_done_again() {
    cut_and_repeat(seven_partitions(), Mode::FreeSpace);
}

#[test]
fn a_whole_disk_install_cut_off_in_the_table_can_be_done_again() {
    cut_and_repeat(windows_disk(), Mode::WholeDisk);
    cut_and_repeat(seven_partitions(), Mode::WholeDisk);
    cut_and_repeat(Arc::new(MemDisk::new(2 * GIB, 512)), Mode::WholeDisk);
    cut_and_repeat(mbr_disk(), Mode::WholeDisk);
}

/// A disk with an MBR and one NTFS partition, and a boot loader's code
/// in the sectors after it.
fn mbr_disk() -> Arc<MemDisk> {
    let disk = Arc::new(MemDisk::new(2 * GIB, 512));
    let mut mbr = [0u8; 512];
    mbr[446 + 4] = 0x07;
    mbr[446 + 8..446 + 12].copy_from_slice(&2048u32.to_le_bytes());
    mbr[446 + 12..446 + 16].copy_from_slice(&4_000_000u32.to_le_bytes());
    mbr[510..512].copy_from_slice(&[0x55, 0xAA]);
    disk.put(0, &mbr);
    disk.put_bytes(1, &[0x90; 512 * 20]);
    disk
}

#[test]
fn free_space_cut_off_at_any_write_of_the_copy_leaves_table_and_partitions_as_they_were() {
    let running = running();
    let disk = windows_disk();
    let before = inspect(&*disk);
    let Layout::Gpt(old, Backup::Sound) = &before else { panic!() };
    let theirs = held(&disk, old);
    let cut = disk.copy();
    let plan = planned(&disk, Mode::FreeSpace, &running);
    run(&disk, &plan, &running).unwrap();
    let table = table_sectors(&plan);
    let mut looked = 0;
    for op in disk.log() {
        let Op::Write(lba, data) = op else { continue };
        assert!(table.contains(&lba) || old.partitions().iter().all(|(_, e)| lba > e.last || lba + (data.len() as u64 / 512) <= e.first), "sector {lba}");
        if table.contains(&lba) {
            break;
        }
        cut.put_bytes(lba, &data);
        assert_eq!(inspect(&cut), before, "after the write at {lba}");
        looked += 1;
    }
    assert!(looked > 20);
    assert_eq!(held(&cut, old), theirs);
    // Such an install is simply done again.
    again(&Arc::new(cut), Mode::FreeSpace, &running, old, "cut in the copy");
}

#[test]
fn what_is_left_is_said_and_free_space_of_a_disk_taken_whole_is_refused() {
    let running = running();
    let of = |disk: &Arc<MemDisk>| Disk { model: "Test disk".into(), sectors: disk.sectors(), sector_size: 512, removable: false, runs_otw: false, drives: Vec::new(), layout: inspect(&**disk) };
    // Beside Windows: its partitions, not OTW's half.
    let windows = windows_disk();
    let whole = of(&windows);
    let (states, _) = cuts(&windows, Mode::FreeSpace, &running);
    let kinds: Vec<&str> = states
        .iter()
        .map(|state| match inspect(&**state) {
            Layout::Gpt(_, Backup::Sound) => "as it was",
            Layout::Gpt(_, Backup::HalfInstall) => "in the backup",
            Layout::HalfInstall(half) if half.beside => "in the primary",
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(kinds, ["as it was", "in the backup", "in the backup", "in the primary"]);
    for state in &states {
        assert_eq!(contents(&of(state)), contents(&whole));
    }
    // The whole of an MBR disk: what is still in the MBR too.
    let (states, _) = cuts(&mbr_disk(), Mode::WholeDisk, &running);
    let last = of(states.last().unwrap());
    assert_eq!(contents(&last), ["An install of OTW onto the whole of this disk that was cut off, and whatever else is on it", "Partition 1: NTFS or exFAT partition, 1.9 GB"]);
    let refused = plan(&[last], 0, Mode::FreeSpace, &NEEDS, &mut counting()).unwrap_err();
    assert_eq!(refused, Refusal::HalfInstall);
    assert!(refused.text().contains("was cut off"));
}

#[test]
fn damage_that_is_not_an_install_cut_off_is_still_damage() {
    let running = running();
    let (states, plan) = cuts(&windows_disk(), Mode::FreeSpace, &running);
    let half = states.last().unwrap();
    assert!(matches!(inspect(&**half), Layout::HalfInstall(_)));
    // A byte of the primary entries that is neither the old nor the new.
    let disk = half.copy();
    let mut sector = disk.bytes(2, 1);
    sector[300] ^= 1;
    disk.put(2, &sector);
    assert_eq!(inspect(&disk), Layout::Damaged(Damage::EntriesChecksum));
    // The backup damaged as well.
    let disk = half.copy();
    let mut sector = disk.bytes(plan.image.backup_entries_lba, 1);
    sector[300] ^= 1;
    disk.put(plan.image.backup_entries_lba, &sector);
    assert_eq!(inspect(&disk), Layout::Damaged(Damage::EntriesChecksum));
    // A backup with a partition more that is not OTW's: unsound, as
    // before, and nothing is added to it.
    let disk = windows_disk();
    let Layout::Gpt(old, _) = inspect(&*disk) else { panic!() };
    let mut other = old.clone();
    other.set(4, &Entry { type_guid: BASIC_DATA_TYPE, unique_guid: [9; 16], first: 30 * GIB, last: 31 * GIB - 1, attributes: 0, name: "Data".into() });
    let image = other.image(disk.sectors(), 512);
    disk.put_bytes(image.backup_entries_lba, &image.entries);
    disk.put_bytes(image.backup_header_lba, &image.backup_header);
    assert_eq!(inspect(&*disk), Layout::Gpt(old.clone(), Backup::Unsound));
    // The primary copy lost under a protective MBR, OTW beside Windows in
    // the backup: no install leaves that.
    let disk = Arc::new(windows_disk().copy());
    let done = planned(&disk, Mode::FreeSpace, &running);
    run(&disk, &done, &running).unwrap();
    disk.put(1, &[0; 512]);
    assert_eq!(inspect(&*disk), Layout::Damaged(Damage::PrimaryMissing));
}
