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
    /// The bytes asked for ahead (`Volume::prefetch`).
    pub ahead: AtomicU64,
}

impl Counted {
    pub fn new(image: Vec<u8>) -> Arc<Self> {
        Arc::new(Self { image: MemoryVolume::new(image), read: AtomicU64::new(0), written: AtomicU64::new(0), ahead: AtomicU64::new(0) })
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
    fn prefetch(&self, _offset: u64, length: u64) {
        self.ahead.fetch_add(length, Ordering::SeqCst);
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
fn a_file_read_on_is_asked_for_ahead_and_a_jump_asks_for_nothing() {
    let size = 16u64 << 20;
    let mut stream = Stream { next: u64::MAX, ahead: 0, window: 0 };
    assert_eq!(stream.read(0, 4096, size), None, "a first read: nothing ahead");
    assert_eq!(stream.read(4096, 4096, size), Some((4096, 8192 + AHEAD_LEAST)));
    // Read on to the end: what is asked for follows on, never more than
    // the most at a time ahead, up to the end and no further.
    let mut asked = vec![(4096, 8192 + AHEAD_LEAST)];
    for at in (8192..size).step_by(4096) {
        asked.extend(stream.read(at, 4096, size));
    }
    for pair in asked.windows(2) {
        assert_eq!(pair[0].1, pair[1].0, "follows on: {pair:?}");
        assert!(pair[1].1 - pair[1].0 <= AHEAD_MOST);
    }
    assert_eq!(asked.last().unwrap().1, size);
    assert!(asked.len() < 24, "{} asks for 16 MiB", asked.len());
    // A jump: nothing, the window back to none.
    assert_eq!(stream.read(1 << 20, 4096, size), None);
    assert_eq!(stream.window, 0);
}

#[test]
fn pages_filled_one_run_after_another_ask_for_nothing_ahead_and_keep_the_files_reads_on() {
    // #1973: Firefox's faults reading on through omni.ja, 64 KiB at a
    // time, read 2.4 times what they asked for ahead of them.
    let volume = Counted::new(format(8192, 8, "PAGE"));
    let fs = mount(volume.clone());
    let data = bytes(1973, 1 << 20);
    fs.write_file("/omni.ja", &data).unwrap();
    let mut buffer = vec![0u8; 64 * 1024];
    for run in 0..8u64 {
        assert_eq!(fs.read_paging_at("/omni.ja", run * 65536, &mut buffer), Ok(65536));
        assert_eq!(buffer[..], data[run as usize * 65536..][..65536]);
    }
    assert_eq!(volume.ahead.load(Ordering::SeqCst), 0, "nothing ahead of page fills");
    // A program reading on through the file meanwhile still is read for
    // ahead, its pages filled between its reads or not.
    let mut part = vec![0u8; 4096];
    fs.read_at("/omni.ja", 0, &mut part).unwrap();
    fs.read_paging_at("/omni.ja", 9 * 65536, &mut buffer).unwrap();
    fs.read_at("/omni.ja", 4096, &mut part).unwrap();
    assert!(volume.ahead.load(Ordering::SeqCst) >= AHEAD_LEAST, "the program's reads on");
    assert_eq!(part[..], data[4096..8192]);
}

#[test]
fn reads_in_parts_equal_the_whole_file_across_clusters_and_fragments() {
    let (_, fs, data) = fragmented();
    let entry = fs.entry("/frag.bin").unwrap();
    let extents = fs.extents(entry.cluster).unwrap();
    assert!(extents.runs.len() > 5, "in pieces: {:?}", extents.runs);
    assert_eq!(fs.read_file("/frag.bin").unwrap(), data);
    // Without memory for all of it: an error, which ended the kernel
    // (#2853).
    let (read, refused) = crate::platform::sized::TestHeap::refusing(data.len(), 0, || fs.read_file("/frag.bin"));
    assert_eq!((read, refused), (Err(crate::fat32::NO_MEMORY), true));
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

// ── Files changed in place (`write_parts`) ──

/// The volume is sound: no problem a check finds (but the FAT's second
/// copy behind the first, a cut between the two leaves on any FAT
/// driver); what a cut left is only space lost, which
/// `free_lost_clusters` gives back.
fn sound(fs: &Fat32FileSystem) -> u32 {
    let report = fs.check().unwrap();
    let problems: Vec<_> = report.problems.iter().filter(|p| !p.starts_with("FAT copy 1 differs")).collect();
    assert!(problems.is_empty(), "{problems:?}");
    report.lost_clusters
}

fn clean(fs: &Fat32FileSystem) {
    let report = fs.check().unwrap();
    assert!(report.clean(), "{report:?}");
}

#[test]
fn changes_in_place_equal_a_model_after_random_operations() {
    for seed in 1..=6u64 {
        let (_, fs, start) = fragmented();
        let mut model = start;
        let mut numbers = Numbers::new(seed * 7919);
        for step in 0..60 {
            let len = model.len() as u64;
            let (size, parts): (u64, Vec<(u64, Vec<u8>)>) = match numbers.below(5) {
                // Overwritten where it is.
                0 | 1 => {
                    let parts = (0..1 + numbers.below(4)).map(|i| {
                        let at = numbers.below(len.max(1));
                        let n = numbers.below((len - at.min(len)).min(3000) + 1) as usize;
                        (at, bytes(seed * 1000 + step * 10 + i, n))
                    });
                    (len, parts.collect())
                }
                // Appended to.
                2 => (len + 1 + numbers.below(5000), Vec::new()),
                // Written past the end, a gap of zeros before.
                3 => {
                    let at = len + numbers.below(4000);
                    let data = bytes(seed + step, 1 + numbers.below(4000) as usize);
                    (at + data.len() as u64, vec![(at, data)])
                }
                // Cut.
                _ => (numbers.below(len + 1), Vec::new()),
            };
            // An append's bytes are the new end.
            let parts = if parts.is_empty() && size > len { vec![(len, bytes(step, (size - len) as usize))] } else { parts };
            let borrowed: Vec<(u64, &[u8])> = parts.iter().map(|(at, data)| (*at, data.as_slice())).collect();
            fs.write_parts("/frag.bin", size, &borrowed).unwrap();
            model.resize(size as usize, 0);
            for (at, data) in &parts {
                let at = *at as usize;
                let n = data.len().min(model.len().saturating_sub(at));
                model[at..at + n].copy_from_slice(&data[..n]);
            }
            assert_eq!(fs.read_file("/frag.bin").unwrap(), model, "seed {seed} step {step}");
            clean(&fs);
        }
        // Mounted again (nothing kept): the same.
        let again = Fat32FileSystem::from_volume(fs.volume.clone()).unwrap();
        assert_eq!(again.read_file("/frag.bin").unwrap(), model);
    }
}

#[test]
fn a_kib_rewritten_in_a_big_file_writes_that_kib_and_the_entry() {
    let volume = Counted::new(format(16_384, 8, "C"));
    let fs = mount(volume.clone());
    let data = bytes(5, 4 << 20);
    fs.write_file("/places.sqlite", &data).unwrap();
    volume.take();
    fs.write_parts("/places.sqlite", data.len() as u64, &[(1 << 20, &[9u8; 1024])]).unwrap();
    let (_, written) = volume.take();
    // The KiB, and the entry's 32 bytes (its size and time): not 4 MiB.
    assert_eq!(written, 1024 + 32);
    // Appended 1 KiB: the KiB, the new cluster's FAT sector and then the
    // old last one's (in each FAT: the new is chained before the file's
    // chain reaches it), the entry.
    let size = data.len() as u64;
    fs.write_parts("/places.sqlite", size + 1024, &[(size, &[8u8; 1024])]).unwrap();
    let (_, written) = volume.take();
    assert_eq!(written, 1024 + 4 * 512 + 32);
    let mut expected = data;
    expected[1 << 20..(1 << 20) + 1024].fill(9);
    expected.extend_from_slice(&[8u8; 1024]);
    assert_eq!(fs.read_file("/places.sqlite").unwrap(), expected);
    clean(&fs);
}

#[test]
fn an_empty_file_grown_and_cut_to_nothing_gives_its_clusters_back() {
    let (_, fs, _) = fragmented();
    fs.write_file("/new.bin", b"").unwrap();
    let free = fs.free_cluster_count().unwrap();
    let data = bytes(3, 5000);
    fs.write_parts("/new.bin", 5000, &[(0, &data)]).unwrap();
    assert_eq!(fs.read_file("/new.bin").unwrap(), data);
    assert_eq!(fs.free_cluster_count().unwrap(), free - 10);
    fs.write_parts("/new.bin", 0, &[]).unwrap();
    assert_eq!(fs.entry("/new.bin").unwrap().cluster, 0);
    assert_eq!(fs.free_cluster_count().unwrap(), free);
    clean(&fs);
    assert!(matches!(fs.write_parts("/none.bin", 1, &[]), Err(Fat32Error::NotFound(_))));
    fs.create_dir("/dir").unwrap();
    assert!(matches!(fs.write_parts("/dir", 1, &[]), Err(Fat32Error::IsADirectory(_))));
    assert!(matches!(fs.write_parts("/new.bin", 1 << 32, &[]), Err(Fat32Error::TooLarge(_))));
}

/// A volume whose power goes after `budget` sectors written (each write
/// lands a sector at a time, in order).
struct Cut {
    image: MemoryVolume,
    budget: AtomicU64,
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
        let mut done = 0;
        while done < data.len() {
            let at = offset + done as u64;
            let n = ((512 - at % 512) as usize).min(data.len() - done);
            if self.budget.load(Ordering::SeqCst) == 0 {
                return Err(Fat32Error::Io("the power went"));
            }
            self.budget.fetch_sub(1, Ordering::SeqCst);
            self.image.write_at(at, &data[done..done + n])?;
            done += n;
        }
        Ok(())
    }
}

#[test]
fn a_cut_after_any_sector_of_a_change_in_place_leaves_a_sound_volume() {
    // Grown (new clusters), overwritten, and cut: at every sector the
    // power may go, the volume is sound, the file is as long as before
    // or after, and each byte of it is the old one or the new.
    let (_, fs, old) = fragmented();
    let image = fs.volume.clone();
    let mut base = vec![0u8; image.size() as usize];
    image.read_at(0, &mut base).unwrap();
    let changes: [(u64, Vec<(u64, Vec<u8>)>); 3] = [
        (old.len() as u64 + 9000, vec![(1000, bytes(1, 3000)), (old.len() as u64 + 100, bytes(2, 8000))]),
        (old.len() as u64, vec![(0, bytes(3, 2000)), (40_000, bytes(4, 5000))]),
        (7000, vec![(6000, bytes(5, 1000))]),
    ];
    for (size, parts) in &changes {
        let borrowed: Vec<(u64, &[u8])> = parts.iter().map(|(at, data)| (*at, data.as_slice())).collect();
        let mut new = old.clone();
        new.resize(*size as usize, 0);
        for (at, data) in parts {
            new[*at as usize..*at as usize + data.len()].copy_from_slice(data);
        }
        let mut cut = 0;
        loop {
            let volume = Arc::new(Cut { image: MemoryVolume::new(base.clone()), budget: AtomicU64::new(cut) });
            let fs = Fat32FileSystem::from_volume(volume.clone()).unwrap();
            let done = fs.write_parts("/frag.bin", *size, &borrowed).is_ok();
            // Started again from what is on the disk.
            let after = Fat32FileSystem::from_volume(Arc::new(MemoryVolume::new(volume.image.image()))).unwrap();
            sound(&after);
            let data = after.read_file("/frag.bin").unwrap();
            assert!(data.len() == old.len() || data.len() == new.len(), "cut {cut}: {} bytes", data.len());
            for (i, &byte) in data.iter().enumerate() {
                let was = old.get(i).copied().unwrap_or(0);
                let will = new.get(i).copied().unwrap_or(0);
                assert!(byte == was || byte == will, "cut {cut}: byte {i}");
            }
            after.free_lost_clusters().unwrap();
            assert_eq!(sound(&after), 0, "cut {cut}: space left lost");
            if done {
                assert_eq!(data, new);
                break;
            }
            cut += 1;
        }
        assert!(cut > 3, "the change took {cut} sectors");
    }
}
