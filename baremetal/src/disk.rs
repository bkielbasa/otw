//! Disks: what a driver offers (whole sectors), the partitions on them
//! (GPT, or an MBR), and a partition as a volume (FAT32, NTFS), read
//! through a cache and written through it to the disk.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;

pub use otw_vm::fat32;
use otw_vm::install::release::{Gate, Gated};

use crate::disk_device::{Device, Region};
use crate::lazy_flush::{self, LazyFlush};
use crate::sync::SpinLock;
use crate::write_errors::{DiskErrors, VolumeErrors};

pub trait Disk: Send + Sync {
    fn name(&self) -> String;
    /// Its serial number, as on its label; empty when it is not known.
    fn serial(&self) -> String {
        String::new()
    }
    fn sector_size(&self) -> usize;
    fn sectors(&self) -> u64;
    /// Read `buffer.len() / sector_size` sectors from `lba`.
    fn read(&self, lba: u64, buffer: &mut [u8]) -> Result<(), &'static str>;
    /// Whether `write` works.
    fn writable(&self) -> bool {
        false
    }
    /// Write `data` (whole sectors) from `lba`.
    fn write(&self, _lba: u64, _data: &[u8]) -> Result<(), &'static str> {
        Err("the disk cannot be written")
    }
    /// Have what was written reach the medium (out of the disk's cache).
    fn flush(&self) -> Result<(), &'static str> {
        Ok(())
    }
    /// `write` when the kernel stops (#28): with interrupts off, the
    /// driver's lock taken only if it comes free soon (the CPU stopping
    /// may hold it), nothing allocated.
    fn write_stopped(&self, _lba: u64, _data: &[u8]) -> Result<(), &'static str> {
        Err("the disk cannot be written when the kernel stops")
    }
    /// `flush`, the same way.
    fn flush_stopped(&self) -> Result<(), &'static str> {
        Ok(())
    }
    /// Whether `write_stopped` can work at all on this disk (not on a USB
    /// one whose controller the stopping CPU cannot reach: the crash
    /// report says so at the start, #1180, #1188).
    fn writes_when_stopped(&self) -> bool {
        true
    }
}

/// How long a stopping kernel tries for a disk driver's lock.
pub const STOP_SPINS: u32 = 50_000_000;

pub struct Partition {
    pub disk: Arc<dyn Disk>,
    pub name: String,
    pub first_lba: u64,
    pub last_lba: u64,
    /// The GPT partition type (zeros: from an MBR, or the whole disk).
    pub type_guid: [u8; 16],
    /// The partition's own GUID (GPT; zeros otherwise).
    pub unique_guid: [u8; 16],
}

/// The GPT type of Windows' basic data partitions (NTFS, FAT):
/// EBD0A0A2-B9E5-4433-87C0-68B6B72699C7 as stored.
pub const BASIC_DATA: [u8; 16] = [0xa2, 0xa0, 0xd0, 0xeb, 0xe5, 0xb9, 0x33, 0x44, 0x87, 0xc0, 0x68, 0xb6, 0xb7, 0x26, 0x99, 0xc7];

/// The GPT type of EFI system partitions:
/// C12A7328-F81F-11D2-BA4B-00A0C93EC93B as stored.
pub const ESP: [u8; 16] = [0x28, 0x73, 0x2a, 0xc1, 0x1f, 0xf8, 0xd2, 0x11, 0xba, 0x4b, 0x00, 0xa0, 0xc9, 0x3e, 0xc9, 0x3b];

/// The partitions in a disk's GPT.
pub fn partitions(disk: &Arc<dyn Disk>) -> Vec<Partition> {
    let size = disk.sector_size();
    let mut header = vec![0u8; size];
    if disk.read(1, &mut header).is_err() || &header[0..8] != b"EFI PART" {
        return Vec::new();
    }
    let u32_at = |b: &[u8], o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let u64_at = |b: &[u8], o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap());
    let entries_lba = u64_at(&header, 72);
    let count = u32_at(&header, 80).min(256) as usize;
    let entry_size = u32_at(&header, 84) as usize;
    if entry_size < 128 {
        return Vec::new();
    }
    let bytes = (count * entry_size).div_ceil(size) * size;
    let mut entries = vec![0u8; bytes];
    if disk.read(entries_lba, &mut entries).is_err() {
        return Vec::new();
    }
    let mut found = Vec::new();
    for i in 0..count {
        let e = &entries[i * entry_size..(i + 1) * entry_size];
        if e[0..16].iter().all(|&b| b == 0) {
            continue;
        }
        let units: Vec<u16> = e[56..128].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
        found.push(Partition {
            disk: disk.clone(),
            name: String::from_utf16_lossy(&units),
            first_lba: u64_at(e, 32),
            last_lba: u64_at(e, 40),
            type_guid: e[0..16].try_into().unwrap(),
            unique_guid: e[16..32].try_into().unwrap(),
        });
    }
    found
}

/// The partitions an MBR lists (none when the disk has a GPT): primary
/// ones and the logical ones in extended partitions, with their types.
pub fn mbr_partitions(disk: &Arc<dyn Disk>) -> Vec<(u8, Partition)> {
    let size = disk.sector_size();
    let mut sector = vec![0u8; size];
    if size < 512 || disk.read(0, &mut sector).is_err() {
        return Vec::new();
    }
    use otw_vm::filesystem::{is_extended, mbr_entries, MBR_GPT_PROTECTIVE};
    let entries = |sector: &[u8]| -> Vec<(u8, u64, u64)> { mbr_entries(sector).into_iter().map(|e| (e.kind, e.start, e.count)).collect() };
    let primary = entries(&sector);
    if primary.iter().any(|&(kind, ..)| kind == MBR_GPT_PROTECTIVE) {
        return Vec::new();
    }
    let sectors = disk.sectors();
    let make = |kind: u8, start: u64, count: u64| -> Option<(u8, Partition)> {
        (start + count <= sectors).then(|| (kind, Partition { disk: disk.clone(), name: String::new(), first_lba: start, last_lba: start + count - 1, type_guid: [0; 16], unique_guid: [0; 16] }))
    };
    let mut found = Vec::new();
    for (kind, start, count) in primary {
        if !is_extended(kind) {
            found.extend(make(kind, start, count));
            continue;
        }
        // Logical partitions: a chain of extended boot records.
        let mut ebr = start;
        for _ in 0..128 {
            if ebr >= sectors || disk.read(ebr, &mut sector).is_err() {
                break;
            }
            let chain = entries(&sector);
            let Some(&(kind, rel, count)) = chain.first() else { break };
            found.extend(make(kind, ebr + rel, count));
            match chain.get(1) {
                Some(&(kind, next, _)) if is_extended(kind) && next != 0 => ebr = start + next,
                _ => break,
            }
        }
    }
    found
}

/// What a partition starts with: its boot sector (512 bytes).
fn boot_sector(partition: &Partition) -> Option<Vec<u8>> {
    let mut sector = vec![0u8; partition.disk.sector_size().max(512)];
    partition.disk.read(partition.first_lba, &mut sector[..partition.disk.sector_size()]).ok()?;
    sector.truncate(512);
    Some(sector)
}

/// NTFS volumes on a disk: in GPT basic data partitions, MBR partitions
/// of type 7, or the whole disk (no partition table).
pub fn ntfs_partitions(disk: &Arc<dyn Disk>) -> Vec<Partition> {
    let gpt = partitions(disk);
    let whole = Partition { disk: disk.clone(), name: String::new(), first_lba: 0, last_lba: disk.sectors().saturating_sub(1), type_guid: [0; 16], unique_guid: [0; 16] };
    let candidates: Vec<Partition> = if !gpt.is_empty() {
        gpt.into_iter().filter(|p| p.type_guid == BASIC_DATA).collect()
    } else if boot_sector(&whole).is_some_and(|b| otw_vm::ntfs::is_ntfs_boot_sector(&b)) {
        // No partition table: the whole disk is the volume (its boot
        // code would read as an MBR's entries).
        vec![whole]
    } else {
        mbr_partitions(disk).into_iter().filter(|(kind, _)| *kind == otw_vm::filesystem::MBR_NTFS).map(|(_, p)| p).collect()
    };
    candidates
        .into_iter()
        .filter(|p| p.last_lba > p.first_lba && boot_sector(p).is_some_and(|b| otw_vm::ntfs::is_ntfs_boot_sector(&b)))
        .collect()
}

/// The drives found besides C: (D: on), for the kernel to serve.
static FOUND: SpinLock<Vec<(String, alloc::boxed::Box<dyn otw_vm::filesystem::FileSystem>)>> = SpinLock::new(Vec::new());

/// Every disk the kernel drives, to flush before the power goes.
static DISKS: SpinLock<Vec<Arc<dyn Disk>>> = SpinLock::new(Vec::new());

pub fn register(disk: &Arc<dyn Disk>) {
    DISKS.lock().push(disk.clone());
    start_writer();
}

/// Disks written to, each with when it is next flushed (`lazy_flush`).
static WRITTEN: SpinLock<Vec<(Arc<dyn Disk>, Arc<LazyFlush>)>> = SpinLock::new(Vec::new());

/// Whether the writer task runs.
static WRITER: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// The kernel's lazy writer, a task started with the first disk: four
/// times a second, open files' changes held a while are written back
/// (`fs::write_back_held`, #1826: a file kept open and written a little
/// at a time reached the disk only when closed), then disks written to a
/// while ago have their caches flushed.
fn start_writer() {
    if WRITER.swap(true, core::sync::atomic::Ordering::SeqCst) {
        return;
    }
    crate::sched::spawn(|| loop {
        crate::sched::sleep_us(lazy_flush::PERIOD_US / 4);
        // (Owners of files changed, waiting for the access lists' journal:
        // #3047. A DACL's change does not wait for this.)
        otw_vm::win32::security::kept_writer::flush();
        otw_vm::platform::fs::write_back_held(false);
        let now = crate::apic::now_us();
        let due: Vec<Arc<dyn Disk>> = WRITTEN.lock().iter().filter(|(_, f)| f.due(now) && f.take()).map(|(d, _)| d.clone()).collect();
        for disk in due {
            let started = crate::apic::now_us();
            let flushed = disk.flush();
            crate::disk_stats::FLUSHES.add(0, crate::apic::now_us() - started);
            if flushed.is_err() {
                // (Nobody waits: the next who flushes a volume is told,
                // and any NTFS volume changed on it is marked dirty.)
                let errors = errors_of(&disk);
                let drives = ntfs_on(&disk);
                crate::write_errors::after_lazy_flush(&disk.name(), &errors, &drives, flushed, || disk.flush(), |line| crate::log!("{line}"));
            }
        }
    });
}

/// The failed flushes of each disk a volume was opened on.
static ERRORS: SpinLock<Vec<(Arc<dyn Disk>, Arc<DiskErrors>)>> = SpinLock::new(Vec::new());

fn errors_of(disk: &Arc<dyn Disk>) -> Arc<DiskErrors> {
    let mut all = ERRORS.lock();
    if let Some((_, errors)) = all.iter().find(|(d, _)| Arc::ptr_eq(d, disk)) {
        return errors.clone();
    }
    let errors = Arc::new(DiskErrors::default());
    all.push((disk.clone(), errors.clone()));
    errors
}

/// A volume on `disk` asked for what it wrote to reach the medium: it does
/// a while later, from the writer task, not while the writer waits.
fn flush_soon(disk: &Arc<dyn Disk>) {
    let now = crate::apic::now_us();
    {
        let mut written = WRITTEN.lock();
        match written.iter().find(|(d, _)| Arc::ptr_eq(d, disk)) {
            Some((_, flush)) => flush.wrote(now),
            None => {
                let flush = Arc::new(LazyFlush::new());
                flush.wrote(now);
                written.push((disk.clone(), flush));
            }
        }
    }
    start_writer();
}

/// Have what was written to every disk reach its medium (out of the
/// disks' caches): before the machine is turned off or restarted.
pub fn flush_all() {
    for (_, flush) in WRITTEN.lock().iter() {
        flush.take();
    }
    let disks: Vec<Arc<dyn Disk>> = DISKS.lock().clone();
    for disk in disks.iter().filter(|d| d.writable()) {
        let errors = errors_of(disk);
        let drives = ntfs_on(disk);
        crate::write_errors::put_disk_away(&disk.name(), &errors, &drives, || disk.flush(), |line| crate::log!("{line}"));
    }
}

/// Mount the NTFS volumes on a disk (read-only unless that is safe).
pub fn find_ntfs(disk: &Arc<dyn Disk>) {
    for partition in ntfs_partitions(disk) {
        let gate = Gate::new();
        let volume = Arc::new(gated_volume(&partition, gate.clone()));
        let place = alloc::format!("{} at sector {}", disk.name(), partition.first_lba);
        match otw_vm::ntfs::NtfsFileSystem::from_volume(volume) {
            Ok(fs) => {
                // The letter the kernel serves it under: D: on, in the
                // order found (`system::Kernel::new`).
                let mut drives = DRIVES.lock();
                if let Some(letter) = (b'D'..=b'Z').nth(drives.len()) {
                    drives.push(Drive { disk: disk.clone(), letter, gate, fs: fs.clone() });
                }
                drop(drives);
                crate::log!(
                    "OTW kernel: NTFS {}.{} volume {:?} on {place}: {}",
                    fs.version().0,
                    fs.version().1,
                    fs.volume_label(),
                    fs.read_only_reason().map(|why| alloc::format!("read-only ({why})")).unwrap_or_else(|| "written to".into())
                );
                FOUND.lock().push((place, alloc::boxed::Box::new(fs)));
            }
            Err(error) => crate::log!("OTW kernel: NTFS volume on {place} cannot be read: {error}"),
        }
    }
}

/// A volume served as a drive after C:: its disk, its letter, the gate
/// that ends every read and write of it, and its file system.
struct Drive {
    disk: Arc<dyn Disk>,
    letter: u8,
    gate: Arc<Gate>,
    fs: otw_vm::ntfs::NtfsFileSystem,
}

static DRIVES: SpinLock<Vec<Drive>> = SpinLock::new(Vec::new());

fn ntfs_on(disk: &Arc<dyn Disk>) -> Vec<(u8, otw_vm::ntfs::NtfsFileSystem)> {
    DRIVES
        .lock()
        .iter()
        .filter(|drive| Arc::ptr_eq(&drive.disk, disk) && !drive.gate.is_shut())
        .map(|drive| (drive.letter, drive.fs.clone()))
        .collect()
}

/// The letters of the drives on `disk` that are still open.
pub fn drives_on(disk: &Arc<dyn Disk>) -> Vec<u8> {
    DRIVES.lock().iter().filter(|drive| Arc::ptr_eq(&drive.disk, disk) && !drive.gate.is_shut()).map(|drive| drive.letter).collect()
}

/// Close drive `letter` for good: its volume takes no read and no write
/// from now on (its disk is about to be erased, #2275).
pub fn close_drive(letter: u8) {
    for drive in DRIVES.lock().iter().filter(|drive| drive.letter == letter) {
        drive.gate.shut();
    }
}

/// The drives found, taken (once).
pub fn take_found() -> Vec<(String, alloc::boxed::Box<dyn otw_vm::filesystem::FileSystem>)> {
    core::mem::take(&mut *FOUND.lock())
}

/// A partition's sectors on its disk, read and written whole (counted in
/// `disk_stats`); the file systems see it through a cache
/// ([`PartitionVolume`]).
pub struct PartitionDisk {
    disk: Arc<dyn Disk>,
    offset: u64,
    size: u64,
    errors: VolumeErrors,
}

/// A partition as bytes: its disk's sectors read a block at a time and
/// kept in a cache as large as the memory lets (`cache_limit`); writes go
/// to the disk at once (and to the cache).
pub type PartitionVolume = fat32::CachedVolume<Gated<PartitionDisk>>;

pub fn partition_volume(partition: &Partition) -> PartitionVolume {
    gated_volume(partition, Gate::new())
}

/// A partition as a volume that `gate` ends: once it is shut nothing of
/// the partition is read or written through this volume (a drive closed
/// before its disk is erased, #2275).
fn gated_volume(partition: &Partition, gate: Arc<Gate>) -> PartitionVolume {
    let sector = partition.disk.sector_size();
    let disk = PartitionDisk {
        disk: partition.disk.clone(),
        offset: partition.first_lba * sector as u64,
        size: (partition.last_lba + 1 - partition.first_lba) * sector as u64,
        errors: VolumeErrors::new(errors_of(&partition.disk)),
    };
    fat32::CachedVolume::new(Gated::new(disk, gate), sector, cache_limit)
}

/// What a partition's cache may keep, keeping `kept` (`fat32::share_of_memory`,
/// #1806, #1827): up to a quarter of the memory while a quarter stays
/// free. It was 32 MiB: Firefox's xul.dll alone is 172 MB.
fn cache_limit(kept: usize) -> usize {
    let (total, free) = crate::memory();
    fat32::share_of_memory(total, free, kept)
}

impl fat32::Volume for PartitionDisk {
    fn size(&self) -> u64 {
        self.size
    }

    /// (Whole sectors from a sector's start, as the cache reads.)
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> Result<(), fat32::Fat32Error> {
        if offset + buffer.len() as u64 > self.size {
            return Err(fat32::Fat32Error::OutOfBounds(offset, buffer.len()));
        }
        let sector = self.disk.sector_size() as u64;
        let started = crate::apic::now_us();
        self.disk.read((self.offset + offset) / sector, buffer).map_err(fat32::Fat32Error::Io)?;
        crate::disk_stats::DISK_READS.add(buffer.len() as u64, crate::apic::now_us() - started);
        Ok(())
    }

    fn writable(&self) -> bool {
        self.disk.writable()
    }

    /// (Whole sectors from a sector's start, as the cache writes.)
    fn write_at(&self, offset: u64, data: &[u8]) -> Result<(), fat32::Fat32Error> {
        if offset + data.len() as u64 > self.size {
            return Err(fat32::Fat32Error::OutOfBounds(offset, data.len()));
        }
        let sector = self.disk.sector_size() as u64;
        let started = crate::apic::now_us();
        if let Err(error) = self.disk.write((self.offset + offset) / sector, data) {
            if self.errors.write_failed() {
                crate::log!("OTW kernel: disk {}: a write to the volume at sector {} failed: {error}", self.disk.name(), self.offset / sector);
            }
            return Err(fat32::Fat32Error::Io(error));
        }
        crate::disk_stats::DISK_WRITES.add(data.len() as u64, crate::apic::now_us() - started);
        Ok(())
    }

    fn flush(&self) -> Result<(), fat32::Fat32Error> {
        flush_soon(&self.disk);
        Ok(())
    }

    /// The disk's cache flushed now, not by the writer task a while
    /// later (a program's FlushFileBuffers, #1833). That one's failure is
    /// told here, if it had one.
    fn sync(&self) -> Result<(), fat32::Fat32Error> {
        let started = crate::apic::now_us();
        let flushed = self.disk.flush();
        crate::disk_stats::FLUSHES.add(0, crate::apic::now_us() - started);
        self.errors.flushed(flushed).map_err(fat32::Fat32Error::Io)
    }

    fn lost_writes(&self) -> bool {
        self.errors.lost()
    }
}

/// Memory for a device to read into or from: whole, aligned pages below
/// what the kernel maps (identity mapped, so its address is physical).
pub struct DmaBuffer {
    pub pointer: *mut u8,
    pub size: usize,
}

unsafe impl Send for DmaBuffer {}
unsafe impl Sync for DmaBuffer {}

impl DmaBuffer {
    pub fn new(size: usize) -> Self {
        let layout = core::alloc::Layout::from_size_align(size.max(4096), 4096).unwrap();
        let pointer = unsafe { alloc::alloc::alloc_zeroed(layout) };
        assert!(!pointer.is_null(), "out of memory for a device buffer");
        Self { pointer, size: size.max(4096) }
    }

    /// Where the device finds it (physical).
    pub fn address(&self) -> u64 {
        crate::paging::to_physical(self.pointer as u64)
    }

    pub fn slice(&self) -> &[u8] {
        unsafe { core::slice::from_raw_parts(self.pointer, self.size) }
    }
}

/// Memory for a disk controller, never given back (a `DmaBuffer` is not
/// freed): one that was given up may still write to it (#2872).
pub fn region(size: usize) -> Region {
    let buffer = DmaBuffer::new(size);
    Region { pointer: buffer.pointer, address: buffer.address(), size: buffer.size }
}

/// A disk controller's registers, or one of its ports', mapped at an
/// address.
pub struct Registers(pub u64);

impl Device for Registers {
    fn read32(&self, offset: u64) -> u32 {
        unsafe { core::ptr::read_volatile((self.0 + offset) as *const u32) }
    }

    fn write32(&self, offset: u64, value: u32) {
        unsafe { core::ptr::write_volatile((self.0 + offset) as *mut u32, value) }
    }

    fn now_us(&self) -> u64 {
        crate::apic::now_us()
    }

    fn pause(&self) {
        core::hint::spin_loop();
    }

    fn write_barrier(&self) {
        crate::arch::dma_wmb();
    }

    fn read_barrier(&self) {
        crate::arch::dma_rmb();
    }
}
