#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::sync::Arc;
use core::sync::atomic::{AtomicU64, Ordering};

use super::*;
use crate::fat32::{format, MemoryVolume, Volume};

/// A volume in memory that counts the bytes read from it and written to
/// it.
pub(super) struct Counted {
    image: MemoryVolume,
    pub read: AtomicU64,
    pub written: AtomicU64,
}

impl Counted {
    pub fn new(image: Vec<u8>) -> Arc<Self> {
        Arc::new(Self { image: MemoryVolume::new(image), read: AtomicU64::new(0), written: AtomicU64::new(0) })
    }
    /// The bytes read and written since the last call.
    pub fn take(&self) -> (u64, u64) {
        (self.read.swap(0, Ordering::SeqCst), self.written.swap(0, Ordering::SeqCst))
    }
}

impl Volume for Counted {
    fn size(&self) -> u64 {
        self.image.size()
    }
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> Result<(), Fat32Error> {
        self.read.fetch_add(buffer.len() as u64, Ordering::SeqCst);
        self.image.read_at(offset, buffer)
    }
    fn writable(&self) -> bool {
        true
    }
    fn write_at(&self, offset: u64, data: &[u8]) -> Result<(), Fat32Error> {
        self.written.fetch_add(data.len() as u64, Ordering::SeqCst);
        self.image.write_at(offset, data)
    }
}

/// Seeded numbers (xorshift): the same sequence every run.
pub(super) struct Numbers(u64);

impl Numbers {
    pub fn new(seed: u64) -> Self {
        Self(seed | 1)
    }
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    pub fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next() % n }
    }
}

pub(super) fn bytes(seed: u64, len: usize) -> Vec<u8> {
    let mut numbers = Numbers::new(seed);
    (0..len).map(|_| numbers.next() as u8).collect()
}

fn mount(volume: Arc<Counted>) -> Fat32FileSystem {
    Fat32FileSystem::from_volume(volume).unwrap()
}

/// A volume of 512-byte clusters with `/frag.bin` in pieces all over it
/// (files between its parts removed), and what it holds.
fn fragmented() -> (Arc<Counted>, Fat32FileSystem, Vec<u8>) {
    let volume = Counted::new(format(8192, 1, "FRAG"));
    let fs = mount(volume.clone());
    for i in 0..40 {
        fs.write_file(&format!("/pad{i}.bin"), &bytes(i, 700 + 300 * (i as usize % 5))).unwrap();
    }
    for i in (0..40).step_by(2) {
        fs.remove(&format!("/pad{i}.bin")).unwrap();
    }
    let data = bytes(99, 60_000);
    fs.write_file("/frag.bin", &data).unwrap();
    (volume, fs, data)
}

#[test]
fn extents_join_neighbouring_clusters_and_find_any() {
    let extents = Extents::from_chain(&[5, 6, 7, 20, 9, 10]);
    assert_eq!(extents.runs, vec![(0, 5, 3), (3, 20, 1), (4, 9, 2)]);
    assert_eq!(extents.clusters(), 6);
    assert_eq!(extents.find(0), Some((5, 3)));
    assert_eq!(extents.find(2), Some((7, 1)));
    assert_eq!(extents.find(3), Some((20, 1)));
    assert_eq!(extents.find(5), Some((10, 1)));
    assert_eq!(extents.find(6), None);
    assert_eq!(extents.chain(), vec![5, 6, 7, 20, 9, 10]);
    assert_eq!(Extents::from_chain(&[]).find(0), None);
}

#[test]
fn reads_in_parts_equal_the_whole_file_across_clusters_and_fragments() {
    let (_, fs, data) = fragmented();
    let entry = fs.entry("/frag.bin").unwrap();
    let extents = fs.extents(entry.cluster).unwrap();
    assert!(extents.runs.len() > 5, "in pieces: {:?}", extents.runs);
    assert_eq!(fs.read_file("/frag.bin").unwrap(), data);
    let mut numbers = Numbers::new(1806);
    for _ in 0..500 {
        let offset = numbers.below(data.len() as u64 + 600);
        let len = numbers.below(3000) as usize;
        let mut buffer = vec![0xAAu8; len];
        let n = fs.read_at("/FRAG.BIN", offset, &mut buffer).unwrap();
        let start = (offset as usize).min(data.len());
        let expected = &data[start..(start + len).min(data.len())];
        assert_eq!(n, expected.len(), "at {offset} for {len}");
        assert_eq!(&buffer[..n], expected, "at {offset} for {len}");
        assert!(buffer[n..].iter().all(|&b| b == 0xAA), "nothing past the end is written");
    }
    // An empty file, a directory, a file not there.
    fs.write_file("/empty.bin", b"").unwrap();
    assert_eq!(fs.read_at("/empty.bin", 0, &mut [0; 10]), Ok(0));
    fs.create_dir("/dir").unwrap();
    assert!(matches!(fs.read_at("/dir", 0, &mut [0; 10]), Err(Fat32Error::IsADirectory(_))));
    assert!(matches!(fs.read_at("/none.bin", 0, &mut [0; 10]), Err(Fat32Error::NotFound(_))));
}

#[test]
fn a_chain_changed_by_a_write_is_walked_again() {
    let (_, fs, data) = fragmented();
    let mut buffer = vec![0u8; 100];
    fs.read_at("/frag.bin", 59_000, &mut buffer).unwrap();
    assert_eq!(&buffer[..], &data[59_000..59_100]);
    // Replaced (a new chain, the old given back and taken by another).
    let new = bytes(7, 61_000);
    fs.write_file("/frag.bin", &new).unwrap();
    fs.write_file("/other.bin", &bytes(8, 60_000)).unwrap();
    fs.read_at("/frag.bin", 59_000, &mut buffer).unwrap();
    assert_eq!(&buffer[..], &new[59_000..59_100]);
    // Removed, and the name made again.
    fs.remove("/frag.bin").unwrap();
    fs.write_file("/frag.bin", &data[..1000]).unwrap();
    assert_eq!(fs.read_at("/frag.bin", 900, &mut buffer), Ok(100));
    assert_eq!(&buffer[..], &data[900..1000]);
}

#[test]
fn four_kib_of_a_100_mib_file_read_without_the_rest() {
    // 32 KiB clusters, as a drive C: of that size has.
    let volume = Counted::new(format(220_000, 64, "BIG"));
    let fs = mount(volume.clone());
    let mut data = vec![0u8; 100 << 20];
    for (i, chunk) in data.chunks_mut(4096).enumerate() {
        chunk[..8].copy_from_slice(&(i as u64).to_le_bytes());
    }
    fs.write_file("/xul.dll", &data).unwrap();
    // Mounted again: nothing kept from the write.
    let fs = mount(volume.clone());
    volume.take();
    let mut buffer = vec![0u8; 4096];
    let at = 77 << 20;
    assert_eq!(fs.read_at("/xul.dll", at, &mut buffer), Ok(4096));
    assert_eq!(&buffer[..], &data[at as usize..at as usize + 4096]);
    let (read, _) = volume.take();
    // The root's cluster, 64 KiB of the FAT (the chain: 3,200 links) and
    // the 4 KiB: no more.
    assert!(read <= 32 * 1024 + 64 * 1024 + 4096 + 512, "{read} bytes read");
    // Again elsewhere: the directory and the chain are kept, only the
    // bytes asked for are read.
    assert_eq!(fs.read_at("/xul.dll", 3 << 20, &mut buffer), Ok(4096));
    assert_eq!(volume.take().0, 4096);
}
