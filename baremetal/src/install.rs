//! Installing OTW onto another disk of the computer (#15), the kernel's
//! side: the disks found at start as the planner sees them, and a plan
//! carried out by a task of its own (`otw_vm::install` decides and
//! writes; this file only joins it to the drivers).
//!
//! What keeps it from the wrong disk: a disk is named by its place in
//! the list made once at start ([`found`]; never reordered, never
//! removed from); the disk the boot partition or drive C: was taken
//! from is marked there and refused here again, by the very disk, not
//! by anything read from it; and `otw_vm::install::run` starts only if
//! the disk still holds what the plan was made for. Partitions of the
//! disk that are drives of the running system are closed before the
//! first write (`otw_vm::install::release` decides; [`Drives`] does).

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

use otw_vm::fat32::{CachedVolume, Fat32FileSystem, Volume};
use otw_vm::install::device::BlockDevice;
use otw_vm::install::gpt;
use otw_vm::install::plan::{self, Plan};
use otw_vm::install::release;
use otw_vm::install::run::{self, Progress, Source, Stage};
use otw_vm::install::volume::SpanVolume;
use otw_vm::shell::install_page::{Status, Survey};

use crate::disk::{self, Disk};
use crate::sync::SpinLock;

struct Known {
    disk: Arc<dyn Disk>,
    usb: bool,
    /// The boot partition or drive C: of the running system is on it.
    runs_otw: bool,
}

/// The disks found when the kernel started, in the order found.
static KNOWN: SpinLock<Vec<Known>> = SpinLock::new(Vec::new());
/// The running system's drive C:.
static DRIVE_C: SpinLock<Option<Fat32FileSystem>> = SpinLock::new(None);
static STATUS: SpinLock<Status> = SpinLock::new(Status::Idle);
static RUNNING: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);

/// A disk found at start: `runs_otw` when the running system's boot
/// partition or drive C: is on it.
pub fn found(disk: &Arc<dyn Disk>, usb: bool, runs_otw: bool) {
    KNOWN.lock().push(Known { disk: disk.clone(), usb, runs_otw });
}

pub fn set_drive_c(drive_c: &Fat32FileSystem) {
    *DRIVE_C.lock() = Some(drive_c.clone());
}

/// A driver's disk as the install writes it.
struct Device(Arc<dyn Disk>);

impl BlockDevice for Device {
    fn sector_size(&self) -> u32 {
        self.0.sector_size() as u32
    }

    fn sectors(&self) -> u64 {
        self.0.sectors()
    }

    fn read(&self, lba: u64, buffer: &mut [u8]) -> Result<(), &'static str> {
        self.0.read(lba, buffer)
    }

    fn write(&self, lba: u64, data: &[u8]) -> Result<(), &'static str> {
        if !self.0.writable() {
            return Err("the disk cannot be written");
        }
        self.0.write(lba, data)
    }

    fn flush(&self) -> Result<(), &'static str> {
        self.0.flush()
    }
}

/// The drives of the running system on a disk about to be erased, as
/// `release` lets go of them.
struct Drives(Arc<dyn Disk>);

impl release::Drives for Drives {
    fn write_back(&self) {
        otw_vm::platform::fs::write_back_held(true);
    }

    fn hide(&self, letter: u8, hidden: bool) {
        crate::system::hide_drive(letter, hidden);
    }

    fn in_use(&self, letter: u8) -> Vec<release::InUse> {
        let processes = otw_vm::win32::procs::snapshot();
        let name = |pid: u32| processes.iter().find(|process| process.pid == pid).map_or_else(|| alloc::format!("Program {pid}"), |process| process.name().into());
        let handles: Vec<(String, String)> = otw_vm::win32::shares::with(|shares| shares.handles()).into_iter().map(|(pid, path)| (name(pid), path)).collect();
        let programs: Vec<(String, Vec<String>)> = processes
            .iter()
            .filter(|process| process.exit.is_none())
            .map(|process| (process.name().into(), core::iter::once(process.path.clone()).chain(process.modules.iter().map(|module| module.path.clone())).collect()))
            .collect();
        release::in_use(letter, &handles, &programs, &otw_vm::platform::fs::open_paths())
    }

    fn close(&self, letter: u8) {
        disk::close_drive(letter);
        crate::log!("OTW kernel: drive {}: on {} is closed: its disk is erased for an install", letter as char, self.0.name());
    }

    fn flush(&self) -> Result<(), &'static str> {
        if self.0.writable() {
            self.0.flush()
        } else {
            Ok(())
        }
    }
}

/// The running system's two volumes, or why there is nothing to install
/// from.
fn volumes() -> Result<(Fat32FileSystem, Fat32FileSystem), String> {
    if crate::update::on_trial() {
        return Err("An update of OTW is being tried. Restart OTW first.".into());
    }
    let esp = crate::vga::esp().ok_or("The partition OTW was started from was not found among the disks, so there is no kernel to copy.")?;
    let drive_c = DRIVE_C.lock().clone().ok_or("OTW runs without a drive C: on a disk, so there is nothing to copy.")?;
    Ok((esp, drive_c))
}

/// The disks, each read now, and what the running system needs.
pub fn survey() -> Result<Survey, String> {
    let (esp, drive_c) = volumes()?;
    let needs = Source { esp: &esp, drive_c: &drive_c }.needs().map_err(|e| e.text())?;
    let known: Vec<(Arc<dyn Disk>, bool, bool)> = KNOWN.lock().iter().map(|k| (k.disk.clone(), k.usb, k.runs_otw)).collect();
    let serials: Vec<String> = known.iter().map(|(disk, ..)| disk.serial()).collect();
    let mut disks: Vec<plan::Disk> = known
        .into_iter()
        .map(|(disk, usb, runs_otw)| plan::Disk {
            model: disk.name(),
            sectors: disk.sectors(),
            sector_size: disk.sector_size() as u32,
            removable: usb,
            runs_otw,
            // Its NTFS volumes that are the running system's drives D:
            // and on (not the ones closed for an install since).
            drives: disk::drives_on(&disk),
            layout: gpt::inspect(&Device(disk.clone())),
        })
        .collect();
    plan::tell_apart(&mut disks, &serials);
    Ok(Survey { disks, needs })
}

/// A random number (the processor's, if it has them).
fn random() -> u64 {
    #[cfg(target_arch = "x86_64")]
    {
        if core::arch::x86_64::__cpuid(1).ecx & (1 << 30) != 0 {
            let mut value = 0u64;
            for _ in 0..10 {
                // SAFETY: RDRAND is there (CPUID said so).
                if unsafe { core::arch::x86_64::_rdrand64_step(&mut value) } == 1 {
                    return value;
                }
            }
        }
    }
    // Mixed time stamps otherwise.
    let t = crate::arch::rdtsc() ^ crate::apic::now_us().rotate_left(32);
    t.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (t >> 29)
}

/// A new random GUID (version 4), as a partition table stores it.
pub fn guid() -> [u8; 16] {
    let mut guid = [0u8; 16];
    guid[..8].copy_from_slice(&random().to_le_bytes());
    guid[8..].copy_from_slice(&random().to_le_bytes());
    guid[7] = guid[7] & 0x0F | 0x40;
    guid[8] = guid[8] & 0x3F | 0x80;
    guid
}

pub fn status() -> Status {
    STATUS.lock().clone()
}

/// Ask the install under way to stop (it does while it copies; not
/// once the partition table is being written).
pub fn stop() {
    STOP.store(true, Ordering::SeqCst);
}

fn cache_limit(kept: usize) -> usize {
    let (total, free) = crate::memory();
    otw_vm::fat32::share_of_memory(total, free, kept)
}

fn carry_out(disk: Arc<dyn Disk>, plan: &Plan) -> Result<run::Done, String> {
    let (esp, drive_c) = volumes()?;
    // What open files hold back is on drive C: before it is copied.
    otw_vm::platform::fs::write_back_held(false);
    let cache = |volume: SpanVolume| -> Arc<dyn Volume> { Arc::new(CachedVolume::new(volume, 512, cache_limit)) };
    let mut progress = |progress: Progress| {
        *STATUS.lock() = Status::Running { stage: progress.stage, done: progress.done, total: progress.total };
        // Once the table is being written it is written whole.
        progress.stage == Stage::WritingTable || !STOP.load(Ordering::SeqCst)
    };
    let serials = (random() as u32, random() as u32);
    run::install(Arc::new(Device(disk)), plan, &Source { esp: &esp, drive_c: &drive_c }, serials, &cache, &mut progress).map_err(|failure| failure.text())
}

/// Start installing as `plan` says, in a task of its own; [`status`]
/// says how far it is.
pub fn start(plan: Plan) -> Result<(), String> {
    let disk = {
        let known = KNOWN.lock();
        let Some(chosen) = known.get(plan.disk) else {
            return Err(plan::Refusal::NoSuchDisk.text());
        };
        // Whatever the plan says: never the disk OTW runs from, and
        // only the disk the plan was made for.
        if chosen.runs_otw {
            return Err(plan::Refusal::RunsOtw.text());
        }
        if chosen.disk.sectors() != plan.sectors || chosen.disk.sector_size() as u32 != plan.sector_size {
            return Err(run::Failure::Changed.text());
        }
        chosen.disk.clone()
    };
    if RUNNING.swap(true, Ordering::SeqCst) {
        return Err("An install is running already.".into());
    }
    // The disk's partitions that are drives of the running system (D:
    // and on) are let go of first where the whole disk is erased: only
    // those the plan names, and none while a program has a file open
    // there (#2275). Beside them, in the free space, they stay (#15).
    let mounted = disk::drives_on(&disk);
    if let Err(kept) = release::release_for(&plan, &Drives(disk.clone()), &mounted) {
        RUNNING.store(false, Ordering::SeqCst);
        let why = kept.text();
        crate::log!("OTW kernel: OTW is not installed on {}: {why}", disk.name());
        return Err(why);
    }
    STOP.store(false, Ordering::SeqCst);
    *STATUS.lock() = Status::Running { stage: Stage::Checking, done: 0, total: 0 };
    crate::log!("OTW kernel: installing OTW on {} ({:?}): boot partition at sector {}, drive C: at sector {}", disk.name(), plan.mode, plan.esp.first, plan.drive_c.first);
    crate::sched::spawn(move || {
        let name = disk.name();
        let outcome = carry_out(disk, &plan);
        match &outcome {
            Ok(done) => crate::log!(
                "OTW kernel: OTW is installed on {name}: {} files, {} bytes; its boot entry is asked for on the new boot partition{} ({})",
                done.files,
                done.bytes,
                if done.asked_here { " and on the one OTW was started from" } else { " only" },
                if plan.start_first { "first in the boot order" } else { "after the entries there" }
            ),
            Err(why) => crate::log!("OTW kernel: OTW was not installed on {name}: {why}"),
        }
        *STATUS.lock() = match outcome {
            Ok(done) => Status::Done { files: done.files, bytes: done.bytes, disk: name, mode: plan.mode, start_first: plan.start_first, asked_here: done.asked_here },
            Err(why) => Status::Failed(why),
        };
        RUNNING.store(false, Ordering::SeqCst);
    });
    Ok(())
}

/// What the shell's install page asks of the kernel.
pub struct Host;

impl otw_vm::shell::install_page::Host for Host {
    fn survey(&self) -> Result<Survey, String> {
        survey()
    }

    fn guid(&self) -> [u8; 16] {
        guid()
    }

    fn start(&self, plan: Plan) -> Result<(), String> {
        start(plan)
    }

    fn status(&self) -> Status {
        status()
    }

    fn stop(&self) {
        stop()
    }
}
