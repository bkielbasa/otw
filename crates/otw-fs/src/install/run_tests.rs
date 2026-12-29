//! Whole installs onto disks in memory: what ends up on the disk, what
//! is never written, what a power cut and a failing disk leave.

use std::sync::Arc;

use super::copy::CopyError;
use super::boot_entry;
use super::device::BlockDevice;
use super::gpt::*;
use super::mkfs;
use super::plan::*;
use super::plan_tests::{counting, windows_table};
use super::run::*;
use super::testing::{MemDisk, Op};
use super::volume::{Fence, SpanVolume, OUTSIDE};
use crate::fat32::{self, Fat32Error, Fat32FileSystem, MemoryVolume, Volume};
use crate::update::boot;

const GIB: u64 = 1 << 21; // sectors

/// Bytes that differ everywhere: file `seed`'s contents.
fn bytes(seed: u8, len: usize) -> Vec<u8> {
    (0..len).map(|i| (i as u32).wrapping_mul(2654435761).rotate_left(seed as u32 % 13).to_le_bytes()[1] ^ seed).collect()
}

/// A FAT32 volume of `mib` MiB in memory.
fn volume(mib: u32, label: &str) -> Fat32FileSystem {
    Fat32FileSystem::from_volume(Arc::new(MemoryVolume::new(fat32::format(mib * 2048, 1, label)))).unwrap()
}

/// What a running OTW has: the boot partition's files and drive C:'s.
const BOOT_FILES: [(&str, u8, usize); 3] = [("EFI/BOOT/BOOTX64.EFI", 1, 300_000), ("EFI/OTW/KERNEL.SYM", 2, 70_000), ("EFI/OTW/SCALE.TXT", 3, 4)];
const DRIVE_C_FILES: [(&str, u8, usize); 6] = [
    ("Windows/System32/big.dll", 4, 5_000_000), // more than a chunk
    ("Windows/System32/kernel32.dll", 5, 123_457),
    ("Users/Default/Desktop/A long name with spaces and ąę.txt", 6, 2_000),
    ("Program Files/App/empty.dat", 7, 0),
    ("Program Files/App/hidden.ini", 8, 77),
    ("otw.log", 9, 5_000),
];

pub(super) struct Running {
    esp: Fat32FileSystem,
    drive_c: Fat32FileSystem,
}

impl Running {
    pub(super) fn source(&self) -> Source<'_> {
        Source { esp: &self.esp, drive_c: &self.drive_c }
    }
}

fn put(fs: &Fat32FileSystem, path: &str, data: &[u8]) {
    let folders: Vec<&str> = path.split('/').collect();
    for depth in 1..folders.len() {
        let _ = fs.create_dir(&folders[..depth].join("/"));
    }
    fs.write_file(path, data).unwrap();
}

pub(super) fn running() -> Running {
    let (esp, drive_c) = (volume(40, "OTW"), volume(48, "OTW-C"));
    for (path, seed, len) in BOOT_FILES {
        put(&esp, path, &bytes(seed, len));
    }
    for (path, seed, len) in DRIVE_C_FILES {
        put(&drive_c, path, &bytes(seed, len));
    }
    drive_c.create_dir("Users/Default/Documents").unwrap();
    drive_c.set_attributes("Program Files/App/hidden.ini", 0x02).unwrap();
    Running { esp, drive_c }
}

fn disks(disk: &MemDisk) -> [Disk; 1] {
    [Disk { model: "Test disk".into(), sectors: disk.sectors(), sector_size: disk.sector_size(), removable: false, runs_otw: false, drives: Vec::new(), layout: inspect(disk) }]
}

pub(super) fn planned(disk: &MemDisk, mode: Mode, running: &Running) -> Plan {
    plan(&disks(disk), 0, mode, &running.source().needs().unwrap(), &mut counting()).unwrap()
}

fn uncached(volume: SpanVolume) -> Arc<dyn Volume> {
    Arc::new(volume)
}

pub(super) fn run(disk: &Arc<MemDisk>, plan: &Plan, running: &Running) -> Result<Done, Failure> {
    install(disk.clone(), plan, &running.source(), (0x1111_2222, 0x3333_4444), &uncached, &mut |_| true)
}

/// A partition of `disk` as OTW mounts it.
fn mounted(disk: &Arc<MemDisk>, span: Span) -> Fat32FileSystem {
    Fat32FileSystem::from_volume(Arc::new(SpanVolume::new(disk.clone(), span).unwrap())).unwrap()
}

/// A 64 GiB disk with Windows on it to 20 GiB, and marks in each of its
/// partitions and in the megabyte before the first.
pub(super) fn windows_disk() -> Arc<MemDisk> {
    let disk = Arc::new(MemDisk::new(64 * GIB, 512));
    let table = windows_table(64 * GIB, 20 * GIB - 1);
    disk.put_table(&table);
    for (_, entry) in table.partitions() {
        for lba in [entry.first, entry.first + 1, (entry.first + entry.last) / 2, entry.last] {
            disk.put(lba, &[0x5A; 512]);
        }
    }
    disk.put(40, &[0x77; 512]);
    disk
}

/// The sectors `log` wrote, each with the write call it was in.
fn written(log: &[Op]) -> Vec<u64> {
    log.iter()
        .flat_map(|op| match op {
            Op::Write(lba, data) => (*lba..*lba + data.len() as u64 / 512).collect::<Vec<_>>(),
            Op::Flush => Vec::new(),
        })
        .collect()
}

pub(super) fn table_sectors(plan: &Plan) -> Vec<u64> {
    let image = &plan.image;
    let mut sectors = vec![0, 1, image.backup_header_lba];
    sectors.extend(image.primary_entries_lba..image.primary_entries_lba + 32);
    sectors.extend(image.backup_entries_lba..image.backup_entries_lba + 32);
    sectors
}

#[test]
fn an_empty_disk_gets_both_partitions_every_file_and_a_sound_table() {
    let running = running();
    let disk = Arc::new(MemDisk::new(2 * GIB, 512));
    let plan = planned(&disk, Mode::WholeDisk, &running);
    let mut stages = Vec::new();
    let done = install(disk.clone(), &plan, &running.source(), (0x1111_2222, 0x3333_4444), &uncached, &mut |progress| {
        if stages.last() != Some(&progress.stage) {
            stages.push(progress.stage);
        }
        assert!(progress.done <= progress.total, "{progress:?}");
        true
    })
    .unwrap();
    assert_eq!(stages, [Stage::Checking, Stage::Formatting, Stage::CopyingBootFiles, Stage::CopyingDriveC, Stage::CheckingCopy, Stage::WritingTable]);
    let total: usize = BOOT_FILES.iter().chain(&DRIVE_C_FILES).map(|file| file.2).sum();
    assert_eq!(done, Done { files: 9, bytes: total as u64, asked_here: true });

    assert_eq!(inspect(&*disk), Layout::Gpt(plan.table.clone(), Backup::Sound));
    let (esp, drive_c) = (mounted(&disk, plan.esp), mounted(&disk, plan.drive_c));
    for (fs, files, label) in [(&esp, &BOOT_FILES[..], "OTW"), (&drive_c, &DRIVE_C_FILES[..], "OTW-C")] {
        for &(path, seed, len) in files {
            assert_eq!(fs.read_file(path).unwrap(), bytes(seed, len), "{path}");
        }
        assert_eq!(fs.volume_label().trim(), label);
        let report = fs.check().unwrap();
        assert!(report.clean(), "{}", report.summary(label));
        assert!(fs.cleanly_shut_down().unwrap());
    }
    // 2 KiB clusters on the boot partition, 4 KiB on a small drive C:,
    // which is as large as its partition.
    assert_eq!((esp.cluster_size(), drive_c.cluster_size()), (2048, 4096));
    assert_eq!(drive_c.total_sectors() as u64, plan.drive_c.sectors());
    assert!(drive_c.free_cluster_count().unwrap() as u64 * 4096 > 1 << 30, "the room of the larger partition is free");
    // Folders, an empty one too; attributes; names as they were.
    assert!(drive_c.entry("Users/Default/Documents").unwrap().is_directory());
    assert_eq!(drive_c.entry("Program Files/App/hidden.ini").unwrap().attributes & 0x02, 0x02);
    let desktop: Vec<String> = drive_c.list("Users/Default/Desktop").unwrap().into_iter().map(|e| e.name).filter(|name| !name.starts_with('.')).collect();
    assert_eq!(desktop, ["A long name with spaces and ąę.txt"]);
    let source_time = running.drive_c.entry("otw.log").unwrap().modified;
    assert_eq!(drive_c.entry("otw.log").unwrap().modified, source_time);

    // Nothing outside the two partitions and the table's own sectors.
    let table = table_sectors(&plan);
    for lba in written(&disk.log()) {
        let inside = (plan.esp.first..=plan.esp.last).contains(&lba) || (plan.drive_c.first..=plan.drive_c.last).contains(&lba);
        assert!(inside || table.contains(&lba), "sector {lba} was written");
    }
}

#[test]
fn free_space_beside_windows_leaves_every_other_sector_as_it_was() {
    let running = running();
    let disk = windows_disk();
    let before = disk.contents();
    let plan = planned(&disk, Mode::FreeSpace, &running);
    run(&disk, &plan, &running).unwrap();

    assert_eq!(inspect(&*disk), Layout::Gpt(plan.table.clone(), Backup::Sound));
    assert_eq!(plan.table.partitions().len(), 6);
    assert_eq!(mounted(&disk, plan.drive_c).read_file("Windows/System32/big.dll").unwrap(), bytes(4, 5_000_000));
    assert_eq!(mounted(&disk, plan.esp).read_file("EFI/BOOT/BOOTX64.EFI").unwrap(), bytes(1, 300_000));
    // Every sector that was not zeros before and is outside the new
    // partitions and the table: the same. (The marks in Windows'
    // partitions, the one before the first partition.)
    let table = table_sectors(&plan);
    let after = disk.contents();
    let ours = |lba: &u64| (plan.esp.first..=plan.drive_c.last).contains(lba) || table.contains(lba);
    assert_eq!(before.iter().filter(|(lba, _)| !ours(lba)).count(), 17);
    for (lba, sector) in before.iter().filter(|(lba, _)| !ours(lba)) {
        assert_eq!(after.get(lba), Some(sector), "sector {lba}");
    }
    assert!(after.keys().all(|lba| ours(lba) || before.contains_key(lba)), "a sector outside was written");
    // And the log says the same of every write, zeros too.
    assert!(written(&disk.log()).iter().all(ours));
    // The protective MBR and the first sector of entries were right
    // already: not written again.
    assert!(!written(&disk.log()).contains(&0));
    assert!(!written(&disk.log()).contains(&2), "the four old entries' sector");
}

#[test]
fn both_new_volumes_say_how_many_clusters_are_free() {
    // `fsck.fat -n` said "Free cluster summary uninitialized".
    let running = running();
    let disk = Arc::new(MemDisk::new(2 * GIB, 512));
    let plan = planned(&disk, Mode::WholeDisk, &running);
    run(&disk, &plan, &running).unwrap();
    for span in [plan.esp, plan.drive_c] {
        let fs = mounted(&disk, span);
        let words = |sector: u64| {
            let info = disk.bytes(span.first + sector, 1);
            [488, 492].map(|at| u32::from_le_bytes(info[at..at + 4].try_into().unwrap()))
        };
        let [free, next] = words(1);
        assert_eq!(free, fs.free_cluster_count().unwrap());
        // The next free one: no cluster before it is.
        let fat = disk.bytes(span.first + 32 + next as u64 / 128, 1);
        assert_eq!(fat[next as usize % 128 * 4..][..4], [0; 4]);
        assert!(next > 2);
        assert_eq!(words(7), [free, next], "the backup's");
        // A write after it makes them unknown, not wrong.
        fs.write_file("more.txt", &[1; 10_000]).unwrap();
        assert_eq!(words(1), [u32::MAX; 2]);
        fs.record_free_clusters().unwrap();
        fs.write_file("and more.txt", &[1; 10_000]).unwrap();
        assert_eq!(words(1), [u32::MAX; 2], "the same volume, still open");
    }
}

#[test]
fn free_space_leaves_a_boot_loader_in_the_mbr_sector_alone_and_the_whole_disk_does_not() {
    // GRUB's code for a BIOS and a disk signature in sector 0, and the
    // length as Windows writes it.
    let with_loader = || {
        let disk = windows_disk();
        let mut mbr = disk.bytes(0, 1);
        mbr[..440].fill(0xEB);
        mbr[440..444].copy_from_slice(&[1, 2, 3, 4]);
        mbr[446 + 12..446 + 16].fill(0xFF);
        disk.put(0, &mbr);
        (disk, mbr)
    };
    let running = running();
    let (disk, mbr) = with_loader();
    let plan = planned(&disk, Mode::FreeSpace, &running);
    run(&disk, &plan, &running).unwrap();
    assert_eq!(disk.bytes(0, 1), mbr);
    assert_eq!(inspect(&*disk), Layout::Gpt(plan.table.clone(), Backup::Sound));
    let (disk, _) = with_loader();
    let plan = planned(&disk, Mode::WholeDisk, &running);
    run(&disk, &plan, &running).unwrap();
    assert_eq!(disk.bytes(0, 1), plan.image.mbr);
}

#[test]
fn the_boot_partitions_update_state_stays_behind() {
    let running = running();
    for path in ["EFI/OTW/PREVIOUS.EFI", "EFI/OTW/PREVIOUS.SYM", "EFI/OTW/NOTICE.TXT", "EFI/OTW/REFUSED.TXT", "EFI/OTW/FAILED.TXT", "EFI/OTW/TRIAL.TXT"] {
        put(&running.esp, path, b"old");
    }
    let disk = Arc::new(MemDisk::new(2 * GIB, 512));
    let plan = planned(&disk, Mode::WholeDisk, &running);
    assert_eq!(run(&disk, &plan, &running).unwrap().files, 9);
    let mut names: Vec<String> = mounted(&disk, plan.esp).list("EFI/OTW").unwrap().into_iter().map(|e| e.name).filter(|name| !name.starts_with('.')).collect();
    names.sort();
    // (And the new system's own request for a boot entry, #2274.)
    assert_eq!(names, ["ENTRY.TXT", "KERNEL.SYM", "SCALE.TXT"]);
    assert!(not_copied("efi/otw/entry.txt"), "an earlier install's request is the stick's own");
    assert!(not_copied("efi/otw/staged.efi") && not_copied(boot::MARKER) && !not_copied(boot::BOOT_FILE) && !not_copied(boot::KERNEL_SYM));
}

#[test]
fn both_boot_partitions_are_left_the_request_for_a_boot_entry() {
    // (#2274) Whichever kernel starts next makes the entry: the new
    // system's and the stick's are asked the same.
    let running = running();
    let disk = windows_disk();
    let mut plan = planned(&disk, Mode::FreeSpace, &running);
    assert!(!plan.start_first, "beside another system OTW is not first unless the user says so");
    plan.start_first = true;
    let request = entry_request(&plan).unwrap();
    // The new boot partition: the table's fifth, by its own GUID, where
    // it lies; the kernel at the path OTW's updater keeps it.
    let (slot, entry) = plan.table.partitions().into_iter().find(|(_, e)| e.name == "OTW").unwrap();
    assert_eq!((request.number, request.partition, request.start, request.sectors), (slot as u32 + 1, entry.unique_guid, plan.esp.first, 524_288));
    assert_eq!((request.number, request.path(), request.start_first), (5, "\\EFI\\BOOT\\BOOTX64.EFI", true));

    assert!(run(&disk, &plan, &running).unwrap().asked_here);
    let on_disk = mounted(&disk, plan.esp).read_file(boot_entry::REQUEST_FILE).unwrap();
    assert_eq!(boot_entry::Request::parse(&on_disk), Some(request));
    assert_eq!(running.esp.read_file(boot_entry::REQUEST_FILE).unwrap(), on_disk);
    // The whole disk: first by default; the table's first partition.
    let empty = Arc::new(MemDisk::new(2 * GIB, 512));
    let whole = planned(&empty, Mode::WholeDisk, &running);
    let request = entry_request(&whole).unwrap();
    assert_eq!((request.number, request.start, request.start_first), (1, 2048, true));
    // The stick's request from the install before is not copied: the
    // new disk has its own.
    run(&empty, &whole, &running).unwrap();
    assert_eq!(boot_entry::Request::parse(&mounted(&empty, whole.esp).read_file(boot_entry::REQUEST_FILE).unwrap()), Some(request));
    assert_eq!(boot_entry::Request::parse(&running.esp.read_file(boot_entry::REQUEST_FILE).unwrap()), Some(request));
}

#[test]
fn an_install_that_does_not_finish_leaves_no_request_where_otw_runs() {
    let running = running();
    let disk = Arc::new(MemDisk::new(2 * GIB, 512));
    let plan = planned(&disk, Mode::WholeDisk, &running);
    // Stopped while it copies; and a disk that fails in the table.
    let stopped = install(disk.clone(), &plan, &running.source(), (1, 2), &uncached, &mut |progress| progress.stage != Stage::CopyingDriveC);
    assert_eq!(stopped, Err(Failure::Copy(CopyError::Cancelled)));
    assert!(running.esp.entry(boot_entry::REQUEST_FILE).is_err());
    // (What was copied is on it: no longer an empty disk.)
    assert_eq!(run(&disk, &plan, &running), Err(Failure::Changed));
    let plan = planned(&disk, Mode::WholeDisk, &running);
    assert!(plan.typed_confirmation);
    disk.fail_write(1);
    assert_eq!(run(&disk, &plan, &running), Err(Failure::Disk("a sector cannot be written")));
    assert!(running.esp.entry(boot_entry::REQUEST_FILE).is_err(), "a request for a partition no table names");
}

#[test]
fn a_waiting_update_or_a_missing_kernel_stops_it_before_a_write() {
    let disk = Arc::new(MemDisk::new(2 * GIB, 512));
    let waiting = running();
    let plan = planned(&disk, Mode::WholeDisk, &waiting);
    put(&waiting.esp, boot::MARKER, b"1.2.3");
    assert_eq!(run(&disk, &plan, &waiting), Err(Failure::UpdatePending));
    let headless = running();
    headless.esp.remove("EFI/BOOT/BOOTX64.EFI").unwrap();
    assert_eq!(run(&disk, &plan, &headless), Err(Failure::NoKernel));
    assert!(disk.log().is_empty());
    assert!(Failure::UpdatePending.text().ends_with("Nothing was written."));
}

#[test]
fn a_disk_that_changed_since_the_plan_is_not_written() {
    let running = running();
    let disk = windows_disk();
    let plan = planned(&disk, Mode::FreeSpace, &running);
    // Another partition appeared where OTW was going to be.
    let mut table = windows_table(64 * GIB, 20 * GIB - 1);
    table.set(4, &Entry { type_guid: BASIC_DATA_TYPE, unique_guid: [0x44; 16], first: 30 * GIB, last: 40 * GIB - 1, attributes: 0, name: "new".into() });
    disk.put_table(&table);
    assert_eq!(run(&disk, &plan, &running), Err(Failure::Changed));
    // A disk of another size than planned for, with the same contents.
    let other = Arc::new(MemDisk::new(64 * GIB + 2048, 512));
    assert_eq!(run(&other, &plan, &running), Err(Failure::Changed));
    // An empty disk planned, something on it now.
    let empty = Arc::new(MemDisk::new(2 * GIB, 512));
    let plan = planned(&empty, Mode::WholeDisk, &running);
    empty.put(0, &[1; 512]);
    assert_eq!(run(&empty, &plan, &running), Err(Failure::Changed));
    assert!(disk.log().is_empty() && other.log().is_empty() && empty.log().is_empty());
}

#[test]
fn a_plan_that_is_not_otws_own_is_not_carried_out() {
    let running = running();
    let disk = windows_disk();
    let good = planned(&disk, Mode::FreeSpace, &running);
    assert_eq!(check_plan(&good), Ok(()));
    let windows = good.table.partitions()[2].1.clone();
    let cases: Vec<(&str, Box<dyn Fn(&mut Plan)>)> = vec![
        ("over Windows", Box::new(move |p| p.drive_c = Span { first: windows.first, last: windows.last })),
        ("drive C: a megabyte into the boot partition", Box::new(|p| p.drive_c.first -= 2048)),
        ("not on a megabyte", Box::new(|p| p.esp.first += 1)),
        ("past the usable sectors", Box::new(|p| p.drive_c.last = p.sectors - 1)),
        ("Windows' entry changed", Box::new(|p| p.table.entries[2 * ENTRY_SIZE + 40] ^= 1)),
        ("Windows' entry gone", Box::new(|p| p.table.entries[2 * ENTRY_SIZE..3 * ENTRY_SIZE].fill(0))),
        ("another disk GUID", Box::new(|p| p.table.disk_guid = [9; 16])),
        ("sectors that are not the table's", Box::new(|p| p.image.primary_header[60] ^= 1)),
        ("a third new partition", Box::new(|p| p.table.set(9, &Entry { type_guid: BASIC_DATA_TYPE, unique_guid: [0x66; 16], first: 2048, last: 4095, attributes: 0, name: "x".into() }))),
        ("whole-disk mode with the old partitions kept", Box::new(|p| p.mode = Mode::WholeDisk)),
        ("free space of an empty disk", Box::new(|p| p.before = Layout::Empty)),
        ("4096-byte sectors", Box::new(|p| p.sector_size = 4096)),
        ("backwards", Box::new(|p| p.esp.last = p.esp.first - 2049)),
    ];
    for (what, change) in cases {
        let mut bad = good.clone();
        change(&mut bad);
        // The image follows the table where the case is not about it.
        if what != "sectors that are not the table's" && bad.sector_size == 512 {
            bad.image = bad.table.image(bad.sectors, 512);
        }
        assert!(check_plan(&bad).is_err(), "{what}");
        assert!(matches!(run(&disk, &bad, &running), Err(Failure::Plan(_))), "{what}");
    }
    let mut damaged = planned(&Arc::new(MemDisk::new(2 * GIB, 512)), Mode::WholeDisk, &running);
    damaged.before = Layout::Damaged(Damage::HeaderChecksum);
    assert!(check_plan(&damaged).is_err());
    assert!(disk.log().is_empty(), "nothing was written for any of them");
}

/// What a firmware would make of `disk`: its table, or (none) sector 0.
fn view(disk: &MemDisk) -> Result<Table, Vec<u8>> {
    firmware_view(disk).ok_or_else(|| disk.bytes(0, 1))
}

/// Install onto `disk` as `mode`, then cut the power after every sector
/// the table's writes put down (and after every write call before
/// them): the disk must show its old table or the new one whole.
fn cut_everywhere(disk: Arc<MemDisk>, mode: Mode) {
    let running = running();
    let old = view(&disk);
    let cut = disk.copy();
    let plan = planned(&disk, mode, &running);
    run(&disk, &plan, &running).unwrap();
    let new: Result<Table, Vec<u8>> = Ok(plan.table.clone());
    assert_ne!(old, new);
    let log = disk.log();
    let table = table_sectors(&plan);
    let first_table_write = log.iter().position(|op| matches!(op, Op::Write(lba, _) if table.contains(lba))).unwrap();
    // The copy is flushed before the table is touched, and the disk is
    // flushed between the backup copy, the entries, the header, the MBR.
    assert_eq!(log[first_table_write - 1], Op::Flush);
    let table_ops = &log[first_table_write..];
    let order: Vec<u64> = table_ops.iter().filter_map(|op| if let Op::Write(lba, _) = op { Some(*lba) } else { None }).collect();
    assert!(order.iter().all(|lba| table.contains(lba)), "only the table is written after the copy");
    let place = |lba: u64| order.iter().position(|&l| l == lba);
    let (backup_header, header) = (place(plan.image.backup_header_lba).unwrap(), place(1).unwrap());
    assert!(order[..backup_header].iter().all(|&lba| lba >= plan.image.backup_entries_lba), "the backup copy first");
    assert!(order[backup_header + 1..header].iter().all(|&lba| (2..34).contains(&lba)), "then the primary entries");
    assert!(place(0).is_none_or(|mbr| mbr == order.len() - 1 && mbr == header + 1), "the MBR last");
    assert_eq!(table_ops.last(), Some(&Op::Flush));
    let flush_before = |lba: u64| {
        let at = table_ops.iter().position(|op| matches!(op, Op::Write(l, _) if *l == lba)).unwrap();
        at == 0 || table_ops[at - 1] == Op::Flush
    };
    assert!(flush_before(1) && place(0).is_none_or(|_| flush_before(0)));
    assert!(table_ops[..table_ops.iter().position(|op| matches!(op, Op::Write(l, _) if (2..34).contains(l))).unwrap()].contains(&Op::Flush), "the backup is on the medium before the primary changes");

    let mut seen_new = false;
    for (index, op) in log.iter().enumerate() {
        let Op::Write(lba, data) = op else { continue };
        for (i, sector) in data.chunks(512).enumerate() {
            cut.put(lba + i as u64, sector);
            // Before the table: one look per write call is enough.
            if index >= first_table_write || i == 0 {
                let now = view(&cut);
                assert!(now == old || now == new, "cut after sector {} of write {index}: neither the old table nor the new", lba + i as u64);
                assert!(!seen_new || now == new, "the old table came back at write {index}");
                seen_new = now == new;
            }
        }
    }
    assert!(seen_new);
    assert_eq!(cut.contents(), disk.contents());
}

#[test]
fn a_power_cut_anywhere_leaves_the_old_table_or_the_new_one_over_windows() {
    cut_everywhere(windows_disk(), Mode::WholeDisk);
}

#[test]
fn a_power_cut_anywhere_leaves_the_old_table_or_the_new_one_beside_windows() {
    cut_everywhere(windows_disk(), Mode::FreeSpace);
}

#[test]
fn a_power_cut_anywhere_leaves_the_old_mbr_or_the_new_table() {
    let disk = Arc::new(MemDisk::new(2 * GIB, 512));
    let mut mbr = [0u8; 512];
    mbr[446 + 4] = 0x07;
    mbr[446 + 8..446 + 12].copy_from_slice(&2048u32.to_le_bytes());
    mbr[446 + 12..446 + 16].copy_from_slice(&4_000_000u32.to_le_bytes());
    mbr[510..512].copy_from_slice(&[0x55, 0xAA]);
    disk.put(0, &mbr);
    cut_everywhere(disk, Mode::WholeDisk);
}

#[test]
fn a_power_cut_anywhere_leaves_an_empty_disk_without_a_table_or_with_the_new_one() {
    cut_everywhere(Arc::new(MemDisk::new(2 * GIB, 512)), Mode::WholeDisk);
}

#[test]
fn a_disk_that_fails_while_files_are_copied_keeps_its_table() {
    let running = running();
    // How many writes the copy takes before the table's first.
    let good = windows_disk();
    let plan = planned(&good, Mode::FreeSpace, &running);
    run(&good, &plan, &running).unwrap();
    let table = table_sectors(&plan);
    let copy_writes = good.log().iter().filter(|op| matches!(op, Op::Write(..))).position(|op| matches!(op, Op::Write(lba, _) if table.contains(lba))).unwrap() as u64;
    assert!(copy_writes > 20 && (good.writes() as u64) < copy_writes + 8, "{copy_writes} writes of {}", good.writes());
    for writes in [0, 1, 5, copy_writes / 2, copy_writes - 1] {
        let disk = windows_disk();
        let before = inspect(&*disk);
        let plan = planned(&disk, Mode::FreeSpace, &running);
        disk.fail_after_writes(writes);
        let failure = run(&disk, &plan, &running).unwrap_err();
        // (The last of them may be the table's first write: a file's
        // time of writing can take one write fewer.)
        assert!(matches!(failure, Failure::Format(_) | Failure::Copy(CopyError::Target(..)) | Failure::Disk(_)), "{writes}: {failure:?}");
        assert_eq!(inspect(&*disk), before, "after {writes} writes");
        assert!(!failure.text().is_empty());
    }
    // A flush that fails after the copy: the table is not started.
    let disk = windows_disk();
    let plan = planned(&disk, Mode::FreeSpace, &running);
    disk.fail_flush();
    assert!(run(&disk, &plan, &running).is_err());
    assert!(written(&disk.log()).iter().all(|lba| !table_sectors(&plan).contains(lba)));
}

#[test]
fn a_disk_that_fails_in_the_table_leaves_one_of_the_two() {
    let running = running();
    let good = windows_disk();
    let plan = planned(&good, Mode::FreeSpace, &running);
    let old = firmware_view(&*good);
    for lba in table_sectors(&plan) {
        let disk = windows_disk();
        disk.fail_write(lba);
        match run(&disk, &plan, &running) {
            // A sector that needed no write.
            Ok(_) => assert!(lba == 0 || (2..34).contains(&lba) || lba >= plan.image.backup_entries_lba, "sector {lba}"),
            Err(failure) => {
                assert_eq!(failure, Failure::Disk("a sector cannot be written"), "sector {lba}");
                let now = firmware_view(&*disk);
                assert!(now == old || now == Some(plan.table.clone()), "sector {lba}");
            }
        }
    }
    // A sector of the table that keeps other bytes than written.
    let disk = windows_disk();
    disk.corrupt(plan.image.backup_header_lba);
    assert_eq!(run(&disk, &plan, &running), Err(Failure::TableDiffers));
}

#[test]
fn a_file_that_reads_back_differently_fails_the_install_before_the_table() {
    let running = running();
    // Where kernel32.dll's bytes land, found on a disk that works.
    let good = Arc::new(MemDisk::new(2 * GIB, 512));
    let plan = planned(&good, Mode::WholeDisk, &running);
    run(&good, &plan, &running).unwrap();
    let wanted = bytes(5, 123_457)[4096..4608].to_vec();
    let lba = *good.contents().iter().find(|(_, sector)| **sector == wanted).unwrap().0;

    let disk = Arc::new(MemDisk::new(2 * GIB, 512));
    disk.corrupt(lba);
    let failure = run(&disk, &plan, &running).unwrap_err();
    assert_eq!(failure, Failure::Copy(CopyError::Differs("Windows/System32/kernel32.dll".into())));
    assert_eq!(firmware_view(&*disk), None, "no table was written");
    assert!(failure.text().contains("does not read back"));
}

#[test]
fn stopping_it_leaves_the_table_alone() {
    let running = running();
    for stop_at in [Stage::Checking, Stage::Formatting, Stage::CopyingBootFiles, Stage::CopyingDriveC, Stage::CheckingCopy, Stage::WritingTable] {
        let disk = windows_disk();
        let before = inspect(&*disk);
        let plan = planned(&disk, Mode::FreeSpace, &running);
        let stopped = install(disk.clone(), &plan, &running.source(), (1, 2), &uncached, &mut |progress| progress.stage != stop_at);
        assert_eq!(stopped, Err(Failure::Copy(CopyError::Cancelled)), "{stop_at:?}");
        assert_eq!(inspect(&*disk), before, "{stop_at:?}");
    }
}

#[test]
fn a_file_written_while_it_is_copied_is_copied_again_and_one_that_never_rests_fails() {
    // The log is written once more while its first copy is under way.
    let running = running();
    let disk = Arc::new(MemDisk::new(2 * GIB, 512));
    let plan = planned(&disk, Mode::WholeDisk, &running);
    let mut rewritten = false;
    install(disk.clone(), &plan, &running.source(), (1, 2), &uncached, &mut |progress| {
        if progress.stage == Stage::CopyingDriveC && progress.path == "otw.log" && !rewritten {
            rewritten = true;
            running.drive_c.write_file("otw.log", b"a line more than before").unwrap();
        }
        true
    })
    .unwrap();
    assert!(rewritten);
    assert_eq!(mounted(&disk, plan.drive_c).read_file("otw.log").unwrap(), b"a line more than before");

    // Written again each time it is copied.
    let disk = Arc::new(MemDisk::new(2 * GIB, 512));
    let mut turn = 0u8;
    let failure = install(disk.clone(), &plan, &running.source(), (1, 2), &uncached, &mut |progress| {
        if progress.stage == Stage::CopyingDriveC && progress.path == "otw.log" {
            turn += 1;
            running.drive_c.write_file("otw.log", &vec![turn; 100 + turn as usize]).unwrap();
        }
        true
    })
    .unwrap_err();
    assert_eq!(failure, Failure::Copy(CopyError::Changing("otw.log".into())));
    assert_eq!(firmware_view(&*disk), None);
}

#[test]
fn drive_c_is_as_large_as_its_partition_whatever_the_running_ones_size() {
    let running = running();
    let disk = Arc::new(MemDisk::new(2 * GIB, 512));
    let plan = planned(&disk, Mode::WholeDisk, &running);
    // The same install with drive C: ending earlier: 1100 MiB.
    let mut small = plan.clone();
    small.drive_c.last = small.drive_c.first + 1100 * 2048 - 1;
    let slot = small.table.partitions()[1].0;
    let mut entry = small.table.partitions()[1].1.clone();
    entry.last = small.drive_c.last;
    small.table.set(slot, &entry);
    small.image = small.table.image(small.sectors, 512);
    assert_eq!(check_plan(&small), Ok(()));
    run(&disk, &small, &running).unwrap();
    assert_eq!(mounted(&disk, small.drive_c).total_sectors(), 1100 * 2048);
}

#[test]
fn what_the_running_system_needs_is_its_boot_files_and_drive_cs_used_clusters() {
    let running = running();
    let needs = running.source().needs().unwrap();
    // 300 000 + 70 000 + 4 bytes in 512-byte clusters.
    assert_eq!(needs.esp_bytes, 370_176);
    let used = (running.drive_c.cluster_count() - running.drive_c.free_cluster_count().unwrap()) as u64 * 512;
    assert_eq!(needs.drive_c_bytes, used);
    assert!(used > 5_130_000 && used < 5_200_000, "{used}");
    // Staged update files do not count.
    put(&running.esp, "EFI/OTW/PREVIOUS.EFI", &[0; 100_000]);
    assert_eq!(running.source().needs().unwrap().esp_bytes, 370_176);
}

#[test]
fn a_new_volume_is_laid_out_as_the_image_builder_lays_it_out() {
    // 2 KiB clusters at 256 MiB, 4 KiB above, to 32 KiB.
    let of = |mib: u64| mkfs::Layout::of(mib * 2048).unwrap().sectors_per_cluster;
    assert_eq!([of(256), of(1024), of(8192), of(8193), of(16385), of(32769), of(2_000_000)], [4, 8, 8, 16, 32, 64, 64]);
    assert!(mkfs::Layout::of(100 * 2048).is_err(), "too few 2 KiB clusters for FAT32");
    assert!(mkfs::Layout::of(1 << 33).is_err());
    let layout = mkfs::Layout::of(256 * 2048).unwrap();
    assert_eq!((layout.fat_sectors, layout.clusters, layout.data_start()), (1024, 130_552, 2080));

    // Byte for byte `fat32::format`'s volume (what tests of the FAT32
    // writer run on), with a serial number of 0 and no hidden sectors.
    let whole = Span { first: 0, last: 256 * 2048 - 1 };
    let disk = Arc::new(MemDisk::new(256 * 2048, 512));
    mkfs::format(&SpanVolume::new(disk.clone(), whole).unwrap(), "otw", 0, 0).unwrap();
    let expected = fat32::format(256 * 2048, 4, "otw");
    let sectors: std::collections::BTreeMap<u64, Vec<u8>> = expected.chunks(512).enumerate().filter(|(_, sector)| sector.iter().any(|&b| b != 0)).map(|(lba, sector)| (lba as u64, sector.to_vec())).collect();
    assert!(disk.contents() == sectors, "the reserved sectors, both FATs and the root directory");
    assert!(written(&disk.log()).iter().all(|&lba| lba < 2080 + 4), "the data clusters past the root's are not written");
    // The boot sector is the last thing written.
    assert!(matches!(disk.log().last(), Some(Op::Write(0, _))));

    let disk = Arc::new(MemDisk::new(256 * 2048, 512));
    mkfs::format(&SpanVolume::new(disk.clone(), whole).unwrap(), "OTW", 0xCAFE_F00D, 2048).unwrap();
    let boot = disk.bytes(0, 1);
    assert_eq!((&boot[67..71], &boot[28..32]), (&0xCAFE_F00Du32.to_le_bytes()[..], &2048u32.to_le_bytes()[..]));
    assert_eq!(disk.bytes(6, 1), boot, "the boot sector's backup");
    assert!(mkfs::format(&MemoryVolume::new(vec![0; 1000]), "OTW", 0, 0).is_err());
}

#[test]
fn a_partition_as_a_volume_cannot_reach_past_itself_and_the_fence_takes_only_its_sectors() {
    let disk = Arc::new(MemDisk::new(8192, 512));
    disk.put(99, &[0xAA; 512]);
    disk.put(200, &[0xBB; 512]);
    let span = Span { first: 100, last: 199 };
    let volume = SpanVolume::new(disk.clone(), span).unwrap();
    assert_eq!(volume.size(), 100 * 512);
    volume.write_at(0, &[1; 512]).unwrap();
    volume.write_at(99 * 512, &[2; 512]).unwrap();
    // Part of a sector, and bytes over a sector's edge.
    volume.write_at(700, &[3; 10]).unwrap();
    volume.write_at(1020, &[4; 8]).unwrap();
    let mut read = [0u8; 12];
    volume.read_at(699, &mut read).unwrap();
    assert_eq!(read, [0, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 0]);
    volume.read_at(1018, &mut read).unwrap();
    assert_eq!(read, [0, 0, 4, 4, 4, 4, 4, 4, 4, 4, 0, 0]);
    for (offset, length) in [(100 * 512, 1), (99 * 512 + 1, 512), (u64::MAX, 2)] {
        assert_eq!(volume.write_at(offset, &vec![9; length]), Err(Fat32Error::OutOfBounds(offset, length)));
        assert_eq!(volume.read_at(offset, &mut vec![0; length]), Err(Fat32Error::OutOfBounds(offset, length)));
    }
    assert_eq!((disk.bytes(99, 1), disk.bytes(200, 1)), (vec![0xAA; 512], vec![0xBB; 512]));
    assert!(SpanVolume::new(disk.clone(), Span { first: 8000, last: 8192 }).is_none());
    assert!(SpanVolume::new(disk.clone(), Span { first: 10, last: 9 }).is_none());

    let fence = Fence::new(disk.clone(), vec![span, Span { first: 300, last: 300 }]);
    assert_eq!(fence.write(100, &[5; 512 * 100]), Ok(()));
    assert_eq!(fence.write(300, &[5; 512]), Ok(()));
    for (lba, sectors) in [(99, 1), (99, 2), (199, 2), (200, 1), (0, 1), (300, 2), (8191, 1), (8192, 1), (u64::MAX, 1)] {
        assert_eq!(fence.write(lba, &vec![6; 512 * sectors]), Err(OUTSIDE), "{sectors} at {lba}");
    }
    assert_eq!(fence.write(100, &[6; 100]), Err(OUTSIDE), "not whole sectors");
    assert_eq!(fence.write(100, &[]), Err(OUTSIDE));
    assert_eq!((disk.bytes(99, 1), disk.bytes(200, 1), disk.bytes(0, 1)), (vec![0xAA; 512], vec![0xBB; 512], vec![0; 512]));
    assert_eq!((fence.sectors(), fence.sector_size()), (8192, 512));
}
