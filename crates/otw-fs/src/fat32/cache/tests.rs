#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::sync::Arc;
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use super::*;
use crate::fat32::{format, Fat32FileSystem, MemoryVolume};

/// A disk in memory, read and written in whole sectors only, counting
/// the bytes and the reads (commands).
struct Disk {
    image: MemoryVolume,
    read: AtomicU64,
    reads: AtomicU64,
    written: AtomicU64,
}

impl Disk {
    fn new(image: Vec<u8>) -> Self {
        Self { image: MemoryVolume::new(image), read: AtomicU64::new(0), reads: AtomicU64::new(0), written: AtomicU64::new(0) }
    }
    /// The bytes read and the reads since the last call.
    fn take(&self) -> (u64, u64) {
        (self.read.swap(0, Ordering::SeqCst), self.reads.swap(0, Ordering::SeqCst))
    }
}

impl Volume for Disk {
    fn size(&self) -> u64 {
        self.image.size()
    }
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> Result<(), Fat32Error> {
        assert!(offset % 512 == 0 && buffer.len() % 512 == 0, "a read of whole sectors");
        assert!(buffer.len() as u64 <= MOST_AT_ONCE, "a read of at most {MOST_AT_ONCE} bytes");
        self.read.fetch_add(buffer.len() as u64, Ordering::SeqCst);
        self.reads.fetch_add(1, Ordering::SeqCst);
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

fn plenty(_: usize) -> usize {
    64 * MIB
}

static SMALL: AtomicUsize = AtomicUsize::new(2 * BLOCK as usize);

fn small(_: usize) -> usize {
    SMALL.load(Ordering::SeqCst)
}

/// 8 MiB: 128 blocks.
fn eight(_: usize) -> usize {
    8 * MIB
}

/// 8 blocks.
fn eight_blocks(_: usize) -> usize {
    8 * BLOCK as usize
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

fn seeded(seed: u64, len: usize) -> Vec<u8> {
    let mut x = seed | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}

/// Read block `index` (a byte of it): whether that read the disk.
fn touch<V: Volume>(cached: &CachedVolume<V>, index: u64) {
    cached.read_at(index * BLOCK, &mut [0u8; 1]).unwrap();
}

/// Blocks `blocks` each used `times` times in a row, twice over, the
/// second round [`AGAIN`] uses or more after the first: read again.
fn read_twice<V: Volume>(cached: &CachedVolume<V>, blocks: core::ops::Range<u64>, times: u64) {
    assert!((blocks.end - blocks.start) * times >= AGAIN);
    for _ in 0..2 {
        for index in blocks.clone() {
            for _ in 0..times {
                touch(cached, index);
            }
        }
    }
}

#[test]
fn neighbouring_blocks_not_kept_are_read_in_one_command() {
    let cached = CachedVolume::new(Disk::new(vec![0u8; 8 * MIB]), 512, plenty);
    // 1 MiB: sixteen blocks, one command.
    cached.read_at(0, &mut vec![0u8; MIB]).unwrap();
    assert_eq!(cached.inner().take(), (MIB as u64, 1));
    // 3 MiB: three commands of the most there is at once.
    cached.read_at(2 * MIB as u64, &mut vec![0u8; 3 * MIB]).unwrap();
    assert_eq!(cached.inner().take(), (3 * MIB as u64, 3));
    // A block kept in the middle: the blocks on each side, a command each.
    touch(&cached, 100);
    cached.inner().take();
    cached.read_at(96 * BLOCK + 10, &mut vec![0u8; 8 * BLOCK as usize - 20]).unwrap();
    assert_eq!(cached.inner().take(), (7 * BLOCK, 2));
    // All kept: none.
    cached.read_at(96 * BLOCK, &mut vec![0u8; 8 * BLOCK as usize]).unwrap();
    assert_eq!(cached.inner().take(), (0, 0));
}

#[test]
fn a_write_to_a_block_not_kept_reads_only_the_sectors_it_changes_in_part_and_keeps_nothing() {
    let image = seeded(1, MIB);
    let cached = CachedVolume::new(Disk::new(image.clone()), 512, plenty);
    let data = seeded(2, 5000);
    cached.write_at(100, &data).unwrap();
    // Sectors 0 to 9 written; 0 and 9 changed in part, read first.
    assert_eq!(cached.inner().take(), (1024, 2));
    assert_eq!(cached.inner().written.swap(0, Ordering::SeqCst), 5120);
    assert_eq!(cached.kept().0, 0, "nothing kept");
    let mut back = vec![0u8; 6000];
    cached.read_at(0, &mut back).unwrap();
    let mut model = image.clone();
    model[100..5100].copy_from_slice(&data);
    assert_eq!(&back[..], &model[..6000]);
    // Kept now: a write to it changes it in place, reads nothing.
    cached.inner().take();
    cached.write_at(3, &[1, 2]).unwrap();
    assert_eq!(cached.inner().take(), (0, 0));
    cached.read_at(0, &mut back[..8]).unwrap();
    model[3..5].copy_from_slice(&[1, 2]);
    assert_eq!(&back[..8], &model[..8]);
    // Within one sector: that sector, once.
    cached.write_at(BLOCK * 4 + 1000, &[9; 3]).unwrap();
    assert_eq!(cached.inner().take(), (512, 1));
}

fn two_blocks(_: usize) -> usize {
    2 * BLOCK as usize
}

#[test]
fn blocks_written_and_not_read_go_first() {
    let cached = CachedVolume::new(Disk::new(vec![0u8; MIB]), 512, two_blocks);
    touch(&cached, 0);
    for index in 1..4 {
        cached.write_at(index * BLOCK, &vec![index as u8; BLOCK as usize]).unwrap();
    }
    cached.inner().take();
    // Block 0, read, stays; of those written, the last.
    touch(&cached, 0);
    touch(&cached, 3);
    assert_eq!(cached.inner().take(), (0, 0));
    touch(&cached, 1);
    assert_eq!(cached.inner().take(), (BLOCK, 1));
}

#[test]
fn a_long_read_through_a_big_file_leaves_the_blocks_read_again() {
    let cached = CachedVolume::new(Disk::new(vec![0u8; 48 * MIB]), 512, eight);
    // A program's files: 2 MiB, read twice a while apart.
    read_twice(&cached, 0..32, 40);
    // 32 MiB read through once (four times what is kept).
    for at in (8..40).map(|mib| mib * MIB as u64) {
        cached.read_at(at, &mut vec![0u8; MIB]).unwrap();
    }
    cached.inner().take();
    for index in 0..32 {
        touch(&cached, index);
    }
    assert_eq!(cached.inner().take(), (0, 0), "the program's blocks kept");
    // Read once only, they would have gone.
    for index in 700..732 {
        touch(&cached, index);
    }
    for at in (8..40).map(|mib| mib * MIB as u64) {
        cached.read_at(at, &mut vec![0u8; MIB]).unwrap();
    }
    cached.inner().take();
    touch(&cached, 700);
    assert_eq!(cached.inner().take(), (BLOCK, 1));
}

#[test]
fn blocks_read_again_keep_no_more_than_three_quarters_of_the_cache() {
    let cached = CachedVolume::new(Disk::new(vec![0u8; 4 * MIB]), 512, eight_blocks);
    read_twice(&cached, 0..8, 130);
    // Two of them (the least recently used: 0 and 1) moved back with
    // those read once, which new blocks then push out.
    touch(&cached, 10);
    touch(&cached, 11);
    cached.inner().take();
    for index in [10, 11, 2, 3, 4, 5, 6, 7] {
        touch(&cached, index);
    }
    assert_eq!(cached.inner().take(), (0, 0));
    touch(&cached, 0);
    assert_eq!(cached.inner().take(), (BLOCK, 1));
    assert_eq!(cached.kept(), (8 * BLOCK as usize, 8 * BLOCK as usize));
}

#[test]
fn a_program_read_again_after_a_big_download_reads_nothing_from_the_disk() {
    // #1827: Firefox's first start read its files (its processes one
    // after another), then wrote and staged an update of about 370 MB;
    // its second start read 349 MB from the USB stick again, the update
    // having pushed its files out of a 512 MB cache. Here: 5 MiB of
    // program read twice in 4 KiB reads, 64 MiB written (eight times the
    // cache), the program read again.
    let volume = Arc::new(CachedVolume::new(Disk::new(format(160 * 1024, 8, "C")), 512, eight));
    let fs = Fat32FileSystem::from_volume(volume.clone()).unwrap();
    let program = seeded(3, 5 * MIB);
    fs.write_file("/xul.dll", &program).unwrap();
    let start = |fs: &Fat32FileSystem| {
        let mut buffer = vec![0u8; 4096];
        for at in (0..program.len()).step_by(4096) {
            fs.read_at("/xul.dll", at as u64, &mut buffer).unwrap();
            assert_eq!(&buffer[..], &program[at..at + 4096]);
        }
    };
    start(&fs);
    start(&fs);
    for part in 0..64 {
        let name = format!("/update{}.part", part % 4);
        fs.write_file(&name, &seeded(part, MIB)).unwrap();
    }
    volume.inner().take();
    start(&fs);
    let (read, reads) = volume.inner().take();
    assert!(read <= 2 * BLOCK, "the second start read {read} bytes in {reads} reads");
}

#[test]
fn a_file_read_on_from_start_to_end_is_read_ahead_a_command_per_mib() {
    let built = Arc::new(MemoryVolume::new(format(40 * 1024, 8, "C")));
    let data = seeded(4, 8 * MIB);
    Fat32FileSystem::from_volume(built.clone()).unwrap().write_file("/omni.ja", &data).unwrap();
    let volume = Arc::new(CachedVolume::new(Disk::new(built.image()), 512, plenty));
    let fs = Fat32FileSystem::from_volume(volume.clone()).unwrap();
    fs.read_at("/omni.ja", 0, &mut [0u8; 1]).unwrap();
    volume.inner().take();
    let mut buffer = vec![0u8; 4096];
    for at in (0..data.len()).step_by(4096) {
        fs.read_at("/omni.ja", at as u64, &mut buffer).unwrap();
        assert_eq!(&buffer[..], &data[at..at + 4096]);
    }
    let (read, reads) = volume.inner().take();
    // 2048 reads of 4 KiB; 128 blocks; about a command a MiB.
    assert!(reads <= 16, "{reads} commands");
    assert!(read <= data.len() as u64 + 2 * BLOCK, "{read} bytes read");
}

#[test]
fn reads_here_and_there_in_a_file_read_nothing_ahead() {
    let built = Arc::new(MemoryVolume::new(format(40 * 1024, 8, "C")));
    let data = seeded(5, 8 * MIB);
    Fat32FileSystem::from_volume(built.clone()).unwrap().write_file("/xul.dll", &data).unwrap();
    let volume = Arc::new(CachedVolume::new(Disk::new(built.image()), 512, plenty));
    let fs = Fat32FileSystem::from_volume(volume.clone()).unwrap();
    fs.read_at("/xul.dll", 0, &mut [0u8; 1]).unwrap();
    volume.inner().take();
    let mut buffer = vec![0u8; 4096];
    for (i, at) in [7, 3, 100, 50, 120, 9].into_iter().map(|block| block * BLOCK + 512).enumerate() {
        fs.read_at("/xul.dll", at, &mut buffer).unwrap();
        // (Its 4 KiB may end in the next block: one command still.)
        let (read, reads) = volume.inner().take();
        assert!(reads == 1 && read <= 2 * BLOCK, "read {i}: its own blocks only ({read} bytes in {reads})");
    }
}

#[test]
fn the_cache_takes_up_to_a_quarter_of_the_memory_while_a_quarter_stays_free() {
    const GIB: usize = 1 << 30;
    // 4 GiB, little in use: a quarter.
    assert_eq!(share_of_memory(4 * GIB, 3 * GIB, 0), GIB);
    // Programs taking memory: what keeps a quarter free.
    assert_eq!(share_of_memory(4 * GIB, GIB + GIB / 2, GIB / 2), GIB);
    assert_eq!(share_of_memory(4 * GIB, GIB - 100 * MIB, GIB), GIB - 100 * MIB);
    // Under an eighth free: the least.
    assert_eq!(share_of_memory(4 * GIB, GIB / 2 - 1, GIB), CACHE_LEAST);
    // 16 GiB: up to 4 GiB; 1 GiB: at least the least.
    assert_eq!(share_of_memory(16 * GIB, 12 * GIB, 0), 4 * GIB);
    assert_eq!(share_of_memory(64 * GIB, 60 * GIB, 0), CACHE_MOST);
    assert_eq!(share_of_memory(GIB, GIB / 4 + MIB, 0), CACHE_LEAST);
}
