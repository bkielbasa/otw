//! Disks: what a driver offers (whole sectors), the partitions on them
//! (GPT, or an MBR), and a partition as a volume (FAT32, NTFS), read
//! through a cache and written through it to the disk.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;

pub use otw_vm::fat32;

use crate::lazy_flush::{self, LazyFlush};
use crate::sync::SpinLock;

pub trait Disk: Send + Sync {
    fn name(&self) -> String;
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
}

/// Disks written to, each with when it is next flushed (`lazy_flush`).
static WRITTEN: SpinLock<Vec<(Arc<dyn Disk>, Arc<LazyFlush>)>> = SpinLock::new(Vec::new());

/// A volume on `disk` asked for what it wrote to reach the medium: it does
/// a while later, from a task of its own, not while the writer waits.
fn flush_soon(disk: &Arc<dyn Disk>) {
    let now = crate::apic::now_us();
    let first = {
        let mut written = WRITTEN.lock();
        let first = written.is_empty();
        match written.iter().find(|(d, _)| Arc::ptr_eq(d, disk)) {
            Some((_, flush)) => flush.wrote(now),
            None => {
                let flush = Arc::new(LazyFlush::new());
                flush.wrote(now);
                written.push((disk.clone(), flush));
            }
        }
        first
    };
    if first {
        crate::sched::spawn(|| loop {
            crate::sched::sleep_us(lazy_flush::PERIOD_US / 4);
            let now = crate::apic::now_us();
            let due: Vec<Arc<dyn Disk>> = WRITTEN.lock().iter().filter(|(_, f)| f.due(now) && f.take()).map(|(d, _)| d.clone()).collect();
            for disk in due {
                let started = crate::apic::now_us();
                if let Err(error) = disk.flush() {
                    crate::log!("OTW kernel: disk {} cannot be flushed: {error}", disk.name());
                }
                crate::disk_stats::FLUSHES.add(0, crate::apic::now_us() - started);
            }
        });
    }
}

/// Have what was written to every disk reach its medium (out of the
/// disks' caches): before the machine is turned off or restarted.
pub fn flush_all() {
    for (_, flush) in WRITTEN.lock().iter() {
        flush.take();
    }
    let disks: Vec<Arc<dyn Disk>> = DISKS.lock().clone();
    for disk in disks.iter().filter(|d| d.writable()) {
        match disk.flush() {
            Ok(()) => crate::log!("OTW kernel: disk {} flushed", disk.name()),
            Err(error) => crate::log!("OTW kernel: disk {} cannot be flushed: {error}", disk.name()),
        }
    }
}

/// Mount the NTFS volumes on a disk (read-only unless that is safe).
pub fn find_ntfs(disk: &Arc<dyn Disk>) {
    for partition in ntfs_partitions(disk) {
        let volume = Arc::new(PartitionVolume::new(&partition));
        let place = alloc::format!("{} at sector {}", disk.name(), partition.first_lba);
        match otw_vm::ntfs::NtfsFileSystem::from_volume(volume) {
            Ok(fs) => {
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

/// The drives found, taken (once).
pub fn take_found() -> Vec<(String, alloc::boxed::Box<dyn otw_vm::filesystem::FileSystem>)> {
    core::mem::take(&mut *FOUND.lock())
}

const BLOCK: u64 = 64 * 1024;
const CACHE_BLOCKS: usize = 512; // 32 MiB

/// A partition as bytes, read a block at a time and kept in a cache;
/// writes go to the disk at once (and to the cache).
pub struct PartitionVolume {
    disk: Arc<dyn Disk>,
    offset: u64,
    size: u64,
    cache: SpinLock<Cache>,
}

struct Cache {
    /// Blocks by index: when last used, the bytes.
    blocks: BTreeMap<u64, (u64, Arc<Vec<u8>>)>,
    clock: u64,
    /// Writes so far: a block read from the disk while one was made may
    /// be old, and is not kept.
    writes: u64,
}

impl Cache {
    fn insert(&mut self, index: u64, data: Arc<Vec<u8>>) {
        if !self.blocks.contains_key(&index) && self.blocks.len() >= CACHE_BLOCKS {
            // Drop the least recently used block.
            if let Some(oldest) = self.blocks.iter().min_by_key(|(_, (used, _))| *used).map(|(&k, _)| k) {
                self.blocks.remove(&oldest);
            }
        }
        self.clock += 1;
        let clock = self.clock;
        self.blocks.insert(index, (clock, data));
    }
}

impl PartitionVolume {
    pub fn new(partition: &Partition) -> Self {
        let sector = partition.disk.sector_size() as u64;
        Self {
            disk: partition.disk.clone(),
            offset: partition.first_lba * sector,
            size: (partition.last_lba + 1 - partition.first_lba) * sector,
            cache: SpinLock::new(Cache { blocks: BTreeMap::new(), clock: 0, writes: 0 }),
        }
    }

    /// A block's length in bytes (the last may be shorter), whole sectors.
    fn block_length(&self, index: u64) -> usize {
        let sector = self.disk.sector_size() as u64;
        (BLOCK.min(self.size - index * BLOCK).div_ceil(sector) * sector) as usize
    }

    fn block(&self, index: u64) -> Result<Arc<Vec<u8>>, fat32::Fat32Error> {
        let writes = {
            let mut cache = self.cache.lock();
            cache.clock += 1;
            let clock = cache.clock;
            if let Some(entry) = cache.blocks.get_mut(&index) {
                entry.0 = clock;
                return Ok(entry.1.clone());
            }
            cache.writes
        };
        let sector = self.disk.sector_size() as u64;
        let start = index * BLOCK;
        let length = self.block_length(index);
        let mut data = vec![0u8; length];
        let started = crate::apic::now_us();
        self.disk
            .read((self.offset + start) / sector, &mut data)
            .map_err(|_| fat32::Fat32Error::OutOfBounds(start, length))?;
        crate::disk_stats::DISK_READS.add(length as u64, crate::apic::now_us() - started);
        let data = Arc::new(data);
        let mut cache = self.cache.lock();
        if cache.writes == writes {
            cache.insert(index, data.clone());
        }
        Ok(data)
    }
}

impl fat32::Volume for PartitionVolume {
    fn size(&self) -> u64 {
        self.size
    }

    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> Result<(), fat32::Fat32Error> {
        if offset + buffer.len() as u64 > self.size {
            return Err(fat32::Fat32Error::OutOfBounds(offset, buffer.len()));
        }
        let mut done = 0;
        while done < buffer.len() {
            let at = offset + done as u64;
            let block = self.block(at / BLOCK)?;
            let within = (at % BLOCK) as usize;
            let n = (buffer.len() - done).min(block.len() - within);
            buffer[done..done + n].copy_from_slice(&block[within..within + n]);
            done += n;
        }
        Ok(())
    }

    fn writable(&self) -> bool {
        self.disk.writable()
    }

    fn write_at(&self, offset: u64, data: &[u8]) -> Result<(), fat32::Fat32Error> {
        if offset + data.len() as u64 > self.size {
            return Err(fat32::Fat32Error::OutOfBounds(offset, data.len()));
        }
        let sector = self.disk.sector_size();
        let mut done = 0;
        while done < data.len() {
            let at = offset + done as u64;
            let index = at / BLOCK;
            let within = (at % BLOCK) as usize;
            let length = self.block_length(index);
            let n = (data.len() - done).min(length - within);
            // The block with the new bytes in: read first unless all new.
            let mut block = if within == 0 && n == length {
                Vec::new()
            } else {
                self.block(index)?.as_ref().clone()
            };
            block.resize(length, 0);
            block[within..within + n].copy_from_slice(&data[done..done + n]);
            // The sectors that changed go to the disk.
            let first = within / sector * sector;
            let end = (within + n).div_ceil(sector) * sector;
            let lba = (self.offset + index * BLOCK + first as u64) / sector as u64;
            {
                let mut cache = self.cache.lock();
                cache.writes += 1;
            }
            let started = crate::apic::now_us();
            self.disk.write(lba, &block[first..end]).map_err(fat32::Fat32Error::Io)?;
            crate::disk_stats::DISK_WRITES.add((end - first) as u64, crate::apic::now_us() - started);
            {
                let mut cache = self.cache.lock();
                cache.writes += 1;
                cache.insert(index, Arc::new(block));
            }
            done += n;
        }
        Ok(())
    }

    fn flush(&self) -> Result<(), fat32::Fat32Error> {
        flush_soon(&self.disk);
        Ok(())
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
