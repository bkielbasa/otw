#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::sync::Arc;
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use super::*;
use crate::fat32::{format, Fat32FileSystem, MemoryVolume};

/// A disk in memory, read and written in whole sectors only, counting
/// the bytes.
struct Disk {
    image: MemoryVolume,
    read: AtomicU64,
    written: AtomicU64,
}

impl Disk {
    fn new(image: Vec<u8>) -> Self {
        Self { image: MemoryVolume::new(image), read: AtomicU64::new(0), written: AtomicU64::new(0) }
    }
}

impl Volume for Disk {
    fn size(&self) -> u64 {
        self.image.size()
    }
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> Result<(), Fat32Error> {
        assert!(offset % 512 == 0 && buffer.len() % 512 == 0, "a read of whole sectors");
        self.read.fetch_add(buffer.len() as u64, Ordering::SeqCst);
        self.image.read_at(offset, buffer)
    }
    fn writable(&self) -> bool {
        true
    }
    fn write_at(&self, offset: u64, data: &[u8]) -> Result<(), Fat32Error> {
        assert!(offset % 512 == 0 && data.len() % 512 == 0, "a write of whole sectors");
        self.written.fetch_add(data.len() as u64, Ordering::SeqCst);
        self.image.write_at(offset, data)
    }
}

const MIB: usize = 1 << 20;

fn plenty() -> usize {
    64 * MIB
}

static SMALL: AtomicUsize = AtomicUsize::new(2 * BLOCK as usize);

fn small() -> usize {
    SMALL.load(Ordering::SeqCst)
}

#[test]
fn reads_come_from_the_cache_once_read() {
    let image: Vec<u8> = (0..4 * MIB).map(|i| (i % 251) as u8).collect();
    let cached = CachedVolume::new(Disk::new(image.clone()), 512, plenty);
    let mut buffer = vec![0u8; 100_000];
    cached.read_at(70_000, &mut buffer).unwrap();
    assert_eq!(&buffer[..], &image[70_000..170_000]);
    // Blocks 1 and 2: 128 KiB, read whole.
    assert_eq!(cached.inner().read.swap(0, Ordering::SeqCst), 2 * BLOCK);
    cached.read_at(65_536, &mut buffer[..10]).unwrap();
    assert_eq!(cached.inner().read.load(Ordering::SeqCst), 0, "kept");
}

#[test]
fn a_write_sends_only_its_sectors_and_is_read_back() {
    let image = vec![7u8; MIB];
    let cached = CachedVolume::new(Disk::new(image), 512, plenty);
    cached.write_at(1000, &[1, 2, 3]).unwrap();
    assert_eq!(cached.inner().written.load(Ordering::SeqCst), 512, "one sector");
    let mut buffer = [0u8; 5];
    cached.read_at(999, &mut buffer).unwrap();
    assert_eq!(buffer, [7, 1, 2, 3, 7]);
    // A whole block written reads nothing first.
    cached.inner().read.store(0, Ordering::SeqCst);
    cached.write_at(3 * BLOCK, &vec![9u8; BLOCK as usize]).unwrap();
    assert_eq!(cached.inner().read.load(Ordering::SeqCst), 0);
    let mut sector = [0u8; 512];
    cached.inner().image.read_at(3 * BLOCK, &mut sector).unwrap();
    assert_eq!(sector, [9u8; 512], "on the disk");
}

#[test]
fn the_least_recently_used_blocks_go_past_the_limit() {
    SMALL.store(2 * BLOCK as usize, Ordering::SeqCst);
    let cached = CachedVolume::new(Disk::new(vec![0u8; MIB]), 512, small);
    let read = |index: u64| {
        cached.inner().read.store(0, Ordering::SeqCst);
        cached.read_at(index * BLOCK, &mut [0u8; 1]).unwrap();
        cached.inner().read.load(Ordering::SeqCst) > 0
    };
    assert!(read(0) && read(1));
    assert!(!read(0), "kept");
    assert!(read(2), "1 goes, the least recently used");
    assert_eq!(cached.kept(), (2 * BLOCK as usize, 2 * BLOCK as usize));
    assert!(!read(0) && !read(2));
    assert!(read(1));
    // The limit asked again as blocks are kept: lower, fewer kept.
    SMALL.store(BLOCK as usize, Ordering::SeqCst);
    for index in 0..ASK_EVERY as u64 {
        read(index % 16);
    }
    assert_eq!(cached.kept().1, BLOCK as usize);
    assert!(cached.kept().0 <= BLOCK as usize);
}

#[test]
fn a_file_read_again_by_another_open_costs_no_disk_reads() {
    // What one process read of a DLL, the next one's open finds kept
    // (#1806: xul.dll read whole nine times).
    let volume = Arc::new(CachedVolume::new(Disk::new(format(16_384, 8, "C")), 512, plenty));
    let fs = Fat32FileSystem::from_volume(volume.clone()).unwrap();
    let data: Vec<u8> = (0..3 * MIB).map(|i| (i % 253) as u8).collect();
    fs.write_file("/xul.dll", &data).unwrap();
    // Mounted afresh (nothing of the file system kept), the cache kept.
    let first = Fat32FileSystem::from_volume(volume.clone()).unwrap();
    let mut buffer = vec![0u8; MIB];
    first.read_at("/xul.dll", MIB as u64, &mut buffer).unwrap();
    let second = Fat32FileSystem::from_volume(volume.clone()).unwrap();
    volume.inner().read.store(0, Ordering::SeqCst);
    let mut again = vec![0u8; MIB];
    second.read_at("/XUL.DLL", MIB as u64, &mut again).unwrap();
    assert_eq!(again, buffer);
    assert_eq!(&again[..], &data[MIB..2 * MIB]);
    assert_eq!(volume.inner().read.load(Ordering::SeqCst), 0, "no disk reads");
}
