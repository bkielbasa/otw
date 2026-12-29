//! The install itself, a plan carried out on a disk:
//!
//! 1. the plan is checked against itself and the disk against the plan
//!    (the disk must hold what it held when the plan was made);
//! 2. the two new partitions are formatted (FAT32) and the running
//!    system's boot partition and drive C: copied into them — every
//!    write through a [`Fence`] that takes only those partitions'
//!    sectors;
//! 3. the files are read back from the disk and compared by SHA-256;
//! 4. only then the partition table: its backup copy at the disk's end,
//!    then the primary copy's entries, its header, and the protective
//!    MBR last, the disk flushed between each. Cut off anywhere, the
//!    disk has its old table or the new one whole (`run_tests.rs` cuts
//!    after every sector), and the install can be done again (`half`):
//!    it then starts by making the primary copy whole;
//! 5. a request for the firmware's boot entry (`boot_entry`) is left on
//!    the new boot partition (with the files, before the table) and,
//!    once the table stands, on the one the running system was started
//!    from: the kernel that starts next makes the entry.
//!
//! Until step 4 the disk's old table stands. After a whole-disk install
//! that failed or was stopped, the old partitions are still listed but
//! what they held is partly overwritten, as the summary said it would
//! be.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::{string::String, sync::Arc, vec, vec::Vec};

use super::boot_entry::{self, kernel_place, Request, REQUEST_FILE};
use super::copy::{copy_tree, tree_bytes, verify, CopyError};
use super::device::BlockDevice;
use super::gpt::{inspect, Backup, Layout, BASIC_DATA_TYPE, ENTRY_SIZE, ESP_TYPE};
use super::half::HalfInstall;
use super::mkfs;
use super::plan::{added_to, Mode, Needs, Plan, Span, DRIVE_C_NAME, ESP_NAME, MIB};
use super::volume::{Fence, SpanVolume};
use crate::fat32::{Fat32Error, Fat32FileSystem, Volume};
use crate::update::{boot, failed};

/// What the install is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Checking,
    Formatting,
    CopyingBootFiles,
    CopyingDriveC,
    /// Reading the files back.
    CheckingCopy,
    WritingTable,
}

/// How far it is: bytes of the stage done, of how many, and the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress<'a> {
    pub stage: Stage,
    pub done: u64,
    pub total: u64,
    pub path: &'a str,
}

/// Why an install did not finish.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The plan is not one OTW makes: what is wrong with it.
    Plan(&'static str),
    /// The disk does not hold what it held when the plan was made.
    Changed,
    /// A kernel update waits to be tried on the running system.
    UpdatePending,
    /// The running system's boot partition has no kernel where the
    /// firmware looks.
    NoKernel,
    /// A new file system could not be made.
    Format(String),
    Copy(CopyError),
    /// The disk refused a read, a write or a flush.
    Disk(&'static str),
    /// The partition table written does not read back as planned.
    TableDiffers,
}

impl Failure {
    pub fn text(&self) -> String {
        match self {
            Self::Plan(what) => format!("OTW's plan for this disk is not sound ({what}). Nothing was written."),
            Self::Changed => "The disk does not hold what it held when it was chosen. Nothing was written: choose the disk again.".into(),
            Self::UpdatePending => "An update of OTW waits for a restart. Restart OTW first, then install. Nothing was written.".into(),
            Self::NoKernel => "OTW's kernel was not found on the partition OTW was started from. Nothing was written.".into(),
            Self::Format(why) => format!("{why}."),
            Self::Copy(error) => error.text(),
            Self::Disk(why) => format!("The disk failed: {why}."),
            Self::TableDiffers => "The partition table does not read back from the disk as it was written: the disk may be failing.".into(),
        }
    }
}

/// An install that finished.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Done {
    pub files: u64,
    pub bytes: u64,
    /// Whether the request for a boot entry is also on the partition
    /// the running system was started from: its next start makes the
    /// entry. (The new boot partition always has it.)
    pub asked_here: bool,
}

/// The request for the firmware's boot entry of `plan`'s new boot
/// partition (`boot_entry`): the kernel's file on it, and whether OTW
/// goes first.
pub fn entry_request(plan: &Plan) -> Option<Request> {
    let partitions = plan.table.partitions();
    let (slot, entry) = partitions.iter().find(|(_, entry)| entry.first == plan.esp.first && entry.last == plan.esp.last)?;
    // The partition is OTW's own: its kernel is the file a firmware
    // tries by itself, and the entry names that file.
    let place = kernel_place(true, false, boot::BOOT_FILE);
    Request::new(entry.unique_guid, *slot as u32 + 1, plan.esp.first, plan.esp.sectors(), &format!("\\{}", place.kernel.replace('/', "\\")), plan.start_first)
}

/// Leave `request` on the boot partition `esp` for its next start.
fn leave_request(esp: &Fat32FileSystem, request: &Request) -> Result<(), Fat32Error> {
    let folders: Vec<&str> = REQUEST_FILE.split('/').collect();
    for depth in 1..folders.len() {
        // (There already, most often.)
        let _ = esp.create_dir(&folders[..depth].join("/"));
    }
    esp.write_file(REQUEST_FILE, request.text().as_bytes())
}

/// The running system: the partition it was started from, and drive C:.
pub struct Source<'a> {
    pub esp: &'a Fat32FileSystem,
    pub drive_c: &'a Fat32FileSystem,
}

/// The files of the boot partition that are the running system's own
/// state and no part of a new one: an update's staged kernel and its
/// trial, the kernel before (a second name of the kernel's clusters),
/// what an update left to say, an earlier install's request for a boot
/// entry.
const NOT_COPIED: [&str; 11] =
    [boot::STAGED, "EFI/OTW/STAGED.NEW", boot::MARKER, boot::TRIAL, boot::PREVIOUS, boot::STAGED_SYM, boot::PREVIOUS_SYM, boot::REFUSED, boot::NOTICE, failed::FILE, boot_entry::REQUEST_FILE];

/// Whether `path` of the boot partition stays behind.
pub fn not_copied(path: &str) -> bool {
    NOT_COPIED.iter().any(|name| name.eq_ignore_ascii_case(path))
}

impl Source<'_> {
    /// What the running system needs room for.
    pub fn needs(&self) -> Result<Needs, CopyError> {
        let cluster = self.esp.cluster_size() as u64;
        // Each file's bytes, and a cluster each for what a cluster
        // rounds up; the planner leaves half the partition besides.
        let esp_bytes = tree_bytes(self.esp, &not_copied)?.div_ceil(cluster) * cluster;
        let free = self.drive_c.free_cluster_count().map_err(|e| CopyError::Source(String::new(), e))? as u64;
        let used = (self.drive_c.cluster_count() as u64).saturating_sub(free);
        Ok(Needs { esp_bytes, drive_c_bytes: used * self.drive_c.cluster_size() as u64 })
    }
}

/// A stage's bytes counted, and said.
struct Meter<'a> {
    progress: &'a mut dyn FnMut(Progress) -> bool,
    stage: Stage,
    done: u64,
    total: u64,
}

impl Meter<'_> {
    fn step(&mut self, path: &str, bytes: u64) -> bool {
        self.done += bytes;
        (self.progress)(Progress { stage: self.stage, done: self.done, total: self.total, path })
    }
}

fn overlaps(a: Span, first: u64, last: u64) -> bool {
    a.first <= last && first <= a.last
}

/// Whether `plan` is one [`super::plan::plan`] makes: what is wrong
/// with it otherwise. The install trusts nothing it did not check here.
pub fn check_plan(plan: &Plan) -> Result<(), &'static str> {
    if plan.sector_size != 512 {
        return Err("the sectors are not 512 bytes");
    }
    let align = MIB / plan.sector_size as u64;
    for span in [plan.esp, plan.drive_c] {
        if span.first > span.last || span.first < plan.table.first_usable || span.last > plan.table.last_usable || span.last >= plan.sectors {
            return Err("a new partition is outside the sectors partitions may use");
        }
        if span.first % align != 0 || (span.last + 1) % align != 0 {
            return Err("a new partition does not start and end on a megabyte");
        }
    }
    if overlaps(plan.esp, plan.drive_c.first, plan.drive_c.last) {
        return Err("the new partitions overlap");
    }
    if plan.image != plan.table.image(plan.sectors, plan.sector_size) {
        return Err("the table's sectors are not the table's");
    }
    let now = plan.table.partitions();
    let has = |span: Span, type_guid, name: &str| now.iter().filter(|(_, e)| e.first == span.first && e.last == span.last && e.type_guid == type_guid && e.name == name).count() == 1;
    if !has(plan.esp, ESP_TYPE, ESP_NAME) || !has(plan.drive_c, BASIC_DATA_TYPE, DRIVE_C_NAME) {
        return Err("the table does not have the new partitions");
    }
    let kept = match (plan.mode, &plan.before) {
        (Mode::WholeDisk, Layout::Damaged(_)) => return Err("the disk's table is damaged"),
        (Mode::WholeDisk, _) => 0,
        (Mode::FreeSpace, before) => {
            let before = added_to(before).map_err(|_| "free space of a disk without a sound partition table")?;
            if (before.disk_guid, before.first_usable, before.last_usable, before.entries.len()) != (plan.table.disk_guid, plan.table.first_usable, plan.table.last_usable, plan.table.entries.len()) {
                return Err("the table is not the disk's own with two partitions more");
            }
            for (slot, old) in before.partitions() {
                let bytes = slot * ENTRY_SIZE..(slot + 1) * ENTRY_SIZE;
                if before.entries[bytes.clone()] != plan.table.entries[bytes] {
                    return Err("a partition that is there would be changed");
                }
                if overlaps(plan.esp, old.first, old.last) || overlaps(plan.drive_c, old.first, old.last) {
                    return Err("a new partition overlaps one that is there");
                }
            }
            before.partitions().len()
        }
    };
    if now.len() != kept + 2 {
        return Err("the table has other partitions than the disk's and the two new ones");
    }
    Ok(())
}

/// Write `bytes` (whole sectors) at `lba`, the sectors that differ from
/// what the disk has only.
fn write_changed(device: &dyn BlockDevice, lba: u64, bytes: &[u8]) -> Result<(), &'static str> {
    let size = device.sector_size() as usize;
    let mut there = vec![0u8; bytes.len()];
    device.read(lba, &mut there)?;
    for (i, (new, old)) in bytes.chunks(size).zip(there.chunks(size)).enumerate() {
        if new != old {
            device.write(lba + i as u64, new)?;
            // On the medium before the next: a disk's cache may write
            // them in any order.
            device.flush()?;
        }
    }
    Ok(())
}

/// Make the primary copy whole on a disk an install was cut off on
/// (`half`): the disk's own old table where other partitions are kept,
/// else the one with OTW's two partitions. Until it is, the backup copy,
/// which stays as it is, is the only whole one: nothing else may be
/// written first. Cut off in here, the disk is what it was: half
/// installed.
fn settle(device: &Arc<dyn BlockDevice>, half: &HalfInstall) -> Result<Layout, &'static str> {
    let image = half.table.image(device.sectors(), device.sector_size());
    let entry_sectors = image.entries.len() as u64 / device.sector_size() as u64;
    let primary = Fence::new(device.clone(), vec![Span { first: 0, last: 1 }, Span { first: image.primary_entries_lba, last: image.primary_entries_lba + entry_sectors - 1 }]);
    write_changed(&primary, image.primary_entries_lba, &image.entries)?;
    // (Beside other partitions the old header was never touched.)
    if half.beside {
        return Ok(Layout::Gpt(half.table.clone(), Backup::HalfInstall));
    }
    write_changed(&primary, 1, &image.primary_header)?;
    write_changed(&primary, 0, &image.mbr)?;
    Ok(Layout::Gpt(half.table.clone(), Backup::Sound))
}

/// Write `plan`'s partition table: the backup copy's entries, its header,
/// the primary copy's entries, its header, the protective MBR (the whole
/// disk only) — each sector on the medium before the next (`half` knows
/// what is left by where this order was cut).
pub fn write_table(device: &Arc<dyn BlockDevice>, plan: &Plan) -> Result<(), &'static str> {
    let image = &plan.image;
    let size = plan.sector_size as u64;
    let entry_sectors = image.entries.len() as u64 / size;
    let run = |first: u64, count: u64| Span { first, last: first + count - 1 };
    let table = Fence::new(
        device.clone(),
        vec![run(0, 1), run(1, 1), run(image.primary_entries_lba, entry_sectors), run(image.backup_entries_lba, entry_sectors), run(image.backup_header_lba, 1)],
    );
    // What was copied is on the medium before the table names it.
    table.flush()?;
    write_changed(&table, image.backup_entries_lba, &image.entries)?;
    write_changed(&table, image.backup_header_lba, &image.backup_header)?;
    write_changed(&table, image.primary_entries_lba, &image.entries)?;
    write_changed(&table, 1, &image.primary_header)?;
    // Beside other systems sector 0 is protective already (`inspect`),
    // and what else is in it is theirs: a boot loader's code, a length
    // written another way.
    if plan.mode == Mode::WholeDisk {
        write_changed(&table, 0, &image.mbr)?;
    }
    Ok(())
}

/// Install as `plan` says to `device`, copying `source`. `serials` are
/// the new volumes' serial numbers (random on a computer). `cache` puts
/// what the file systems are written through over a partition (the
/// kernel's block cache; the partition itself in tests). `progress` is
/// told how far it is; false from it stops the install while the old
/// partition table still stands.
pub fn install(
    device: Arc<dyn BlockDevice>,
    plan: &Plan,
    source: &Source,
    serials: (u32, u32),
    cache: &dyn Fn(SpanVolume) -> Arc<dyn Volume>,
    progress: &mut dyn FnMut(Progress) -> bool,
) -> Result<Done, Failure> {
    let cancelled = Failure::Copy(CopyError::Cancelled);
    if !progress(Progress { stage: Stage::Checking, done: 0, total: 0, path: "" }) {
        return Err(cancelled);
    }
    check_plan(plan).map_err(Failure::Plan)?;
    if device.sectors() != plan.sectors || device.sector_size() != plan.sector_size || inspect(&*device) != plan.before {
        return Err(Failure::Changed);
    }
    if source.esp.entry(boot::MARKER).is_ok() || source.esp.entry(boot::STAGED).is_ok() {
        return Err(Failure::UpdatePending);
    }
    if !source.esp.entry(boot::BOOT_FILE).is_ok_and(|kernel| !kernel.is_directory() && kernel.size > 0) {
        return Err(Failure::NoKernel);
    }
    let boot_bytes = tree_bytes(source.esp, &not_copied).map_err(Failure::Copy)?;
    let drive_c_bytes = tree_bytes(source.drive_c, &|_| false).map_err(Failure::Copy)?;

    // An install that was cut off here is put right first.
    if let Layout::HalfInstall(half) = &plan.before {
        let whole = settle(&device, half).map_err(Failure::Disk)?;
        if inspect(&*device) != whole {
            return Err(Failure::TableDiffers);
        }
    }
    // From here on the disk is written: the two new partitions only.
    let fence: Arc<dyn BlockDevice> = Arc::new(Fence::new(device.clone(), vec![plan.esp, plan.drive_c]));
    let volume = |span: Span| SpanVolume::new(fence.clone(), span).ok_or(Failure::Plan("a new partition is not on the disk"));
    if !progress(Progress { stage: Stage::Formatting, done: 0, total: 0, path: "" }) {
        return Err(cancelled);
    }
    let mut made = Vec::new();
    for (span, label, serial) in [(plan.esp, ESP_NAME, serials.0), (plan.drive_c, DRIVE_C_NAME, serials.1)] {
        let cached = cache(volume(span)?);
        mkfs::format(&*cached, label, serial, span.first).map_err(Failure::Format)?;
        made.push(Fat32FileSystem::from_volume(cached).map_err(|e| Failure::Format(format!("the new file system cannot be read: {e}")))?);
    }
    let (esp, drive_c) = (&made[0], &made[1]);

    let mut meter = Meter { progress: &mut *progress, stage: Stage::CopyingBootFiles, done: 0, total: boot_bytes };
    let mut files = copy_tree(source.esp, esp, &not_copied, &mut |path, bytes| meter.step(path, bytes)).map_err(Failure::Copy)?;
    let boot_files = files.len();
    // The new system asks for its own boot entry at its first start.
    let request = entry_request(plan).ok_or(Failure::Plan("the new boot partition is not in the table"))?;
    leave_request(esp, &request).map_err(|e| Failure::Format(format!("the request for a boot entry could not be written to the new boot partition: {e}")))?;
    let mut meter = Meter { progress: &mut *progress, stage: Stage::CopyingDriveC, done: 0, total: drive_c_bytes };
    files.extend(copy_tree(source.drive_c, drive_c, &|_| false, &mut |path, bytes| meter.step(path, bytes)).map_err(Failure::Copy)?);
    for fs in [esp, drive_c] {
        fs.record_free_clusters().and_then(|()| fs.sync()).map_err(|e| Failure::Format(format!("the new file system could not be finished: {e}")))?;
    }
    fence.flush().map_err(Failure::Disk)?;

    // Read back from the disk itself, through no cache.
    let total: u64 = files.iter().map(|file| file.size).sum();
    let mut meter = Meter { progress: &mut *progress, stage: Stage::CheckingCopy, done: 0, total };
    for (span, files) in [(plan.esp, &files[..boot_files]), (plan.drive_c, &files[boot_files..])] {
        let read_back = Fat32FileSystem::from_volume(Arc::new(volume(span)?)).map_err(|_| Failure::Copy(CopyError::Differs("the new file system".into())))?;
        verify(&read_back, files, &mut |path, bytes| meter.step(path, bytes)).map_err(Failure::Copy)?;
        if span == plan.esp && read_back.read_file(REQUEST_FILE).ok().as_deref() != Some(request.text().as_bytes()) {
            return Err(Failure::Copy(CopyError::Differs(REQUEST_FILE.into())));
        }
    }
    // The kernel is where the firmware looks for it.
    if !files[..boot_files].iter().any(|file| file.path.eq_ignore_ascii_case(boot::BOOT_FILE) && file.size > 0) {
        return Err(Failure::NoKernel);
    }
    if !progress(Progress { stage: Stage::WritingTable, done: 0, total: 0, path: "" }) {
        return Err(cancelled);
    }
    write_table(&device, plan).map_err(Failure::Disk)?;
    if inspect(&*device) != Layout::Gpt(plan.table.clone(), Backup::Sound) {
        return Err(Failure::TableDiffers);
    }
    // The running system asks too, at its next start: whichever of the
    // two starts first makes the entry. Only now: a request for a
    // partition no table names would be for nothing. Not having it here
    // fails nothing: the new system has its own.
    let asked_here = leave_request(source.esp, &request).is_ok();
    Ok(Done { files: files.len() as u64, bytes: total, asked_here })
}
