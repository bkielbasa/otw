//! A power cut at every write of an update (#1782), on OTW's FAT32: the
//! volume stops taking writes after the n-th, the machine starts again
//! from what is on it (the firmware boots whatever `BOOTX64.EFI` holds,
//! that kernel does what it decides), until nothing is left to do. At
//! every cut `BOOTX64.EFI` holds one kernel whole, and in the end the new
//! kernel is installed with its symbols, no two files share clusters and
//! no room is lost.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::sync::Arc;
use core::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::fat32::{Fat32Error, Fat32FileSystem, MemoryVolume, Volume};
use crate::update::room::{stage_0_5_0, stand_in_kernel, stand_in_symbols};

/// A volume that takes `budget` writes, then no more (the power is gone).
struct Cut {
    image: MemoryVolume,
    budget: AtomicUsize,
    writes: AtomicUsize,
}

impl Cut {
    fn new(image: Vec<u8>, budget: usize) -> Arc<Self> {
        Arc::new(Self { image: MemoryVolume::new(image), budget: AtomicUsize::new(budget), writes: AtomicUsize::new(0) })
    }
}

impl Volume for Cut {
    fn size(&self) -> u64 {
        self.image.size()
    }
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> Result<(), Fat32Error> {
        self.image.read_at(offset, buffer)
    }
    fn writable(&self) -> bool {
        true
    }
    fn write_at(&self, offset: u64, data: &[u8]) -> Result<(), Fat32Error> {
        self.writes.fetch_add(1, Ordering::SeqCst);
        if self.budget.load(Ordering::SeqCst) == 0 {
            return Err(Fat32Error::ReadOnly);
        }
        self.budget.fetch_sub(1, Ordering::SeqCst);
        self.image.write_at(offset, data)
    }
}

fn mount(image: Vec<u8>) -> Fat32FileSystem {
    Fat32FileSystem::from_volume(Arc::new(MemoryVolume::new(image))).unwrap()
}

/// A 1 MiB ESP with the old kernel installed, and the volume it is on.
fn old_esp(k: &Kernels) -> (Arc<MemoryVolume>, Fat32FileSystem) {
    let volume = Arc::new(MemoryVolume::new(crate::fat32::format(2048, 1, "OTW")));
    let fs = Fat32FileSystem::from_volume(volume.clone()).unwrap();
    for dir in ["EFI", "EFI/BOOT", DIR] {
        fs.create_dir(dir).unwrap();
    }
    fs.write_file(BOOT_FILE, &k.old).unwrap();
    fs.write_file(KERNEL_SYM, &k.old_symbols).unwrap();
    (volume, fs)
}

/// OTW 0.5.0's files: its `remove` gives a file's clusters back whatever
/// else has them (it knows no links).
struct Release050<'a>(&'a Fat32FileSystem);

impl Files for Release050<'_> {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        Files::read(self.0, path)
    }
    fn write(&self, path: &str, data: &[u8]) -> Result<(), String> {
        Files::write(self.0, path, data)
    }
    fn rename(&self, from: &str, to: &str) -> Result<(), String> {
        Files::rename(self.0, from, to)
    }
    fn remove(&self, path: &str) -> Result<(), String> {
        if self.0.entry(path).is_err() {
            return Ok(());
        }
        Fat32FileSystem::remove(self.0, path).map_err(|e| format!("{path}: {e:?}"))
    }
    fn link(&self, _: &str, _: &str) -> Result<(), String> {
        unreachable!("OTW 0.5.0 links nothing")
    }
    fn make_dir(&self, path: &str) {
        Files::make_dir(self.0, path)
    }
    fn free_bytes(&self) -> Option<u64> {
        None
    }
    fn allocated(&self, len: u64) -> u64 {
        len
    }
    fn size(&self, path: &str) -> Option<u64> {
        Files::size(self.0, path)
    }
    fn same_data(&self, _: &str, _: &str) -> bool {
        false
    }
}

const OLD: &str = "0.5.0";
const NEW: &str = "0.6.0";

struct Kernels {
    old: Vec<u8>,
    old_symbols: Vec<u8>,
    new: Vec<u8>,
    new_symbols: Vec<u8>,
}

fn kernels() -> Kernels {
    Kernels { old: stand_in_kernel(300_000, 1), old_symbols: stand_in_symbols(20_000, 1), new: stand_in_kernel(150_000, 2), new_symbols: stand_in_symbols(25_000, 2) }
}

/// A 1 MiB ESP with the old kernel installed, the new one staged by
/// `stage` and tried once (the trial kernel's desktop is up).
fn staged_esp(k: &Kernels, stage: impl Fn(&Fat32FileSystem)) -> Vec<u8> {
    let (volume, fs) = old_esp(k);
    stage(&fs);
    fs.write_file(TRIAL, &attempts_text(1)).unwrap();
    volume.image()
}

/// Start the machine until nothing is left to do: what the kernel in
/// `BOOTX64.EFI` decides, as `baremetal/src/update.rs` does it (the old
/// kernel with OTW 0.5.0's files, the new one with these). Each start
/// checks `BOOTX64.EFI` holds a kernel whole.
fn start_until_settled(fs: &Fat32FileSystem, k: &Kernels, cut: usize) {
    for _ in 0..8 {
        let boot = fs.read_file(BOOT_FILE).unwrap_or_default();
        let marker = staged(fs);
        let attempts = fs.read_file(TRIAL).map(|t| parse_attempts(&t)).unwrap_or(0);
        if boot == k.old {
            match decide(OLD, false, marker.as_ref().map(|m| m.version.as_str()), attempts) {
                Decision::Boot => return,
                Decision::CleanUp => clean_up(&Release050(fs)).unwrap(),
                Decision::RollBack => roll_back(&Release050(fs), &marker.unwrap().version).unwrap(),
                Decision::Try { attempts } => {
                    fs.write_file(TRIAL, &attempts_text(attempts)).unwrap();
                    // The staged kernel starts, reaches its desktop, installs itself.
                    let staged = fs.read_file(STAGED).unwrap();
                    assert!(marker.unwrap().matches(&staged), "cut {cut}: the staged kernel changed");
                    install(fs, NEW).unwrap();
                }
            }
        } else if boot == k.new {
            match decide(NEW, false, marker.as_ref().map(|m| m.version.as_str()), attempts) {
                Decision::Boot => return,
                Decision::CleanUp => finish(fs, NEW).unwrap(),
                other => panic!("cut {cut}: the new kernel decided {other:?}"),
            }
        } else {
            panic!("cut {cut}: BOOTX64.EFI holds neither kernel whole ({} bytes)", boot.len());
        }
    }
    panic!("cut {cut}: the starts never settled");
}

/// Install with a cut after each write in turn; then start until settled.
fn every_cut_of_install(k: &Kernels, staged: &[u8]) {
    let count = {
        let volume = Cut::new(staged.to_vec(), usize::MAX);
        install(&Fat32FileSystem::from_volume(volume.clone()).unwrap(), NEW).unwrap();
        volume.writes.load(Ordering::SeqCst)
    };
    assert!(count > 5, "{count}");
    let free_whole = {
        let fs = mount(staged.to_vec());
        install(&fs, NEW).unwrap();
        fs.free_bytes().unwrap()
    };
    for cut in 0..count {
        let volume = Cut::new(staged.to_vec(), cut);
        let _ = install(&Fat32FileSystem::from_volume(volume.clone()).unwrap(), NEW);
        let fs = mount(volume.image.image());
        start_until_settled(&fs, k, cut);
        assert_eq!(fs.read_file(BOOT_FILE).unwrap(), k.new, "cut {cut}");
        assert_eq!(fs.read_file(KERNEL_SYM).unwrap(), k.new_symbols, "cut {cut}");
        assert_eq!(fs.read_file(PREVIOUS).unwrap(), k.old, "cut {cut}");
        assert_eq!(fs.read_file(PREVIOUS_SYM).unwrap(), k.old_symbols, "cut {cut}");
        for gone in [MARKER, STAGED, STAGED_SYM, TRIAL] {
            assert!(fs.entry(gone).is_err(), "cut {cut}: {gone} is left");
        }
        let report = fs.check().unwrap();
        // A cut between the FAT's two copies leaves them different (as on
        // any FAT driver: the first is the one read, the second a backup).
        let problems: Vec<_> = report.problems.iter().filter(|p| !p.starts_with("FAT copy 1 differs")).collect();
        assert!(problems.is_empty(), "cut {cut}: {problems:?}");
        // A notice or a marker cut off part-way may lose a cluster; never
        // a kernel's worth.
        assert!(fs.free_bytes().unwrap() + 4 * 512 >= free_whole, "cut {cut}: {} lost clusters", report.lost_clusters);
    }
}

#[test]
fn a_cut_anywhere_in_installing_what_0_5_0_staged_leaves_a_kernel_that_boots() {
    let k = kernels();
    let staged = staged_esp(&k, |fs| {
        assert_eq!(stage_0_5_0(fs, &k.new, Some(&k.new_symbols), NEW), Ok(true));
    });
    every_cut_of_install(&k, &staged);
}

#[test]
fn a_cut_anywhere_in_installing_what_this_otw_staged_leaves_a_kernel_that_boots() {
    let k = kernels();
    let staged = staged_esp(&k, |fs| {
        assert_eq!(stage_with_symbols(fs, &k.new, Some(&k.new_symbols), NEW), Ok(true));
    });
    every_cut_of_install(&k, &staged);
}

#[test]
fn a_cut_anywhere_in_staging_leaves_the_installed_kernel_and_room_to_stage_again() {
    let k = kernels();
    let (volume, fs) = old_esp(&k);
    let before = volume.image();
    let free = fs.free_bytes().unwrap();
    let count = {
        let volume = Cut::new(before.clone(), usize::MAX);
        stage_with_symbols(&Fat32FileSystem::from_volume(volume.clone()).unwrap(), &k.new, Some(&k.new_symbols), NEW).unwrap();
        volume.writes.load(Ordering::SeqCst)
    };
    for cut in 0..count {
        let volume = Cut::new(before.clone(), cut);
        let _ = stage_with_symbols(&Fat32FileSystem::from_volume(volume.clone()).unwrap(), &k.new, Some(&k.new_symbols), NEW);
        let fs = mount(volume.image.image());
        assert_eq!(fs.read_file(BOOT_FILE).unwrap(), k.old, "cut {cut}");
        // Staged whole, or not at all: the next start tries it, or boots.
        if let Some(marker) = staged(&fs) {
            assert!(marker.matches(&fs.read_file(STAGED).unwrap()), "cut {cut}");
        }
        // Staging again (after the next start) fits: a cut lost no
        // kernel's worth of room.
        stage_with_symbols(&fs, &k.new, Some(&k.new_symbols), NEW).unwrap();
        assert!(staged(&fs).is_some());
        clean_up(&fs).unwrap();
        assert!(fs.free_bytes().unwrap() + 8 * 512 >= free, "cut {cut}");
    }
}

/// Install with a cut after each write in turn; then the new kernel fails
/// every trial and the old one rolls back (with OTW 0.5.0's files when
/// `by_0_5_0`). Returns in how many cuts PREVIOUS.EFI was left a second
/// name of BOOTX64.EFI's clusters, and checks each volume once
/// [`untangle`] ran (in the rollback, or at a later start).
fn every_cut_then_rolled_back(k: &Kernels, staged: &[u8], by_0_5_0: bool) -> usize {
    let count = {
        let volume = Cut::new(staged.to_vec(), usize::MAX);
        install(&Fat32FileSystem::from_volume(volume.clone()).unwrap(), NEW).unwrap();
        volume.writes.load(Ordering::SeqCst)
    };
    let mut crossed = 0;
    for cut in 0..count {
        let volume = Cut::new(staged.to_vec(), cut);
        let _ = install(&Fat32FileSystem::from_volume(volume.clone()).unwrap(), NEW);
        let fs = mount(volume.image.image());
        if fs.read_file(BOOT_FILE).unwrap() != k.old {
            continue; // Installed already: the new kernel boots.
        }
        // The new kernel never reaches its desktop again: each start counts
        // a trial, the last rolls back.
        let mut settled = false;
        for _ in 0..8 {
            let marker = staged_marker(&fs);
            let attempts = fs.read_file(TRIAL).map(|t| parse_attempts(&t)).unwrap_or(0);
            match decide(OLD, false, marker.as_deref(), attempts) {
                Decision::Boot => {
                    settled = true;
                    break;
                }
                Decision::Try { attempts } => fs.write_file(TRIAL, &attempts_text(attempts)).unwrap(),
                Decision::RollBack if by_0_5_0 => roll_back(&Release050(&fs), &marker.unwrap()).unwrap(),
                Decision::RollBack => roll_back(&fs, &marker.unwrap()).unwrap(),
                Decision::CleanUp if by_0_5_0 => clean_up(&Release050(&fs)).unwrap(),
                Decision::CleanUp => clean_up(&fs).unwrap(),
            }
        }
        assert!(settled, "cut {cut}: the starts never settled");
        assert_eq!(fs.read_file(BOOT_FILE).unwrap(), k.old, "cut {cut}");
        assert_eq!(refused(&fs), [NEW], "cut {cut}");
        if fs.same_data(PREVIOUS, BOOT_FILE) || fs.same_data(PREVIOUS_SYM, KERNEL_SYM) {
            assert!(by_0_5_0, "cut {cut}: this OTW's rollback left a cross-link");
            crossed += 1;
            // What the next start of a kernel of this OTW does.
            assert_eq!(untangle(&fs), Ok(true), "cut {cut}");
        }
        assert_eq!(untangle(&fs), Ok(false), "cut {cut}: nothing left to untangle");
        assert!(!fs.same_data(PREVIOUS, BOOT_FILE) && !fs.same_data(PREVIOUS_SYM, KERNEL_SYM), "cut {cut}");
        assert_eq!(fs.read_file(KERNEL_SYM).unwrap(), k.old_symbols, "cut {cut}");
        let report = fs.check().unwrap();
        let problems: Vec<_> = report.problems.iter().filter(|p| !p.starts_with("FAT copy 1 differs")).collect();
        assert!(problems.is_empty(), "cut {cut}: {problems:?}");
    }
    crossed
}

fn staged_marker(fs: &Fat32FileSystem) -> Option<String> {
    staged(fs).map(|m| m.version)
}

#[test]
fn a_cut_after_previous_is_linked_and_a_rollback_by_0_5_0_leave_no_cross_link_after_the_next_start() {
    let k = kernels();
    let staged = staged_esp(&k, |fs| {
        assert_eq!(stage_with_symbols(fs, &k.new, Some(&k.new_symbols), NEW), Ok(true));
    });
    // The case of #1792 happens (PREVIOUS.EFI linked, BOOTX64.EFI not yet
    // replaced), and is undone.
    assert!(every_cut_then_rolled_back(&k, &staged, true) > 0);
}

#[test]
fn a_cut_after_previous_is_linked_and_a_rollback_by_this_otw_leave_no_cross_link() {
    let k = kernels();
    let staged = staged_esp(&k, |fs| {
        assert_eq!(stage_with_symbols(fs, &k.new, Some(&k.new_symbols), NEW), Ok(true));
    });
    assert_eq!(every_cut_then_rolled_back(&k, &staged, false), 0);
}

#[test]
fn installing_needs_no_room_beside_the_staged_kernel() {
    // The ESP full but for the staged kernel: installing still works (the
    // copies it used to make did not fit; #1782).
    let k = kernels();
    let staged = staged_esp(&k, |fs| {
        assert_eq!(stage_with_symbols(fs, &k.new, Some(&k.new_symbols), NEW), Ok(true));
        let free = fs.free_bytes().unwrap();
        fs.write_file("EFI/OTW/FILLER.BIN", &vec![0u8; (free - 4 * 512) as usize]).unwrap();
    });
    let fs = mount(staged);
    assert!(fs.free_bytes().unwrap() <= 4 * 512);
    install(&fs, NEW).unwrap();
    assert_eq!(fs.read_file(BOOT_FILE).unwrap(), k.new);
    assert_eq!(fs.read_file(PREVIOUS).unwrap(), k.old);
    assert!(fs.check().unwrap().clean(), "{:?}", fs.check());
}
