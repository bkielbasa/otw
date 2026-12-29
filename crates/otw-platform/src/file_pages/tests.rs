#[allow(unused_imports)]
use crate as std;
#[allow(unused_imports)]
use crate::prelude::*;
use super::*;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// One file on a drive, counting the bytes read from it and written to
/// it, and the writes.
#[derive(Default)]
struct Drive {
    data: Mutex<Option<Vec<u8>>>,
    read: AtomicU64,
    written: AtomicU64,
    writes: AtomicU64,
    /// Of the writes, those of the whole file.
    whole: AtomicU64,
}

impl Drive {
    fn with(data: Vec<u8>) -> Self {
        Self { data: Mutex::new(Some(data)), ..Self::default() }
    }
    fn data(&self) -> Vec<u8> {
        self.data.lock().unwrap().clone().unwrap()
    }
    fn gone(&self) {
        *self.data.lock().unwrap() = None;
    }
}

impl Store for Drive {
    fn read_at(&self, _: &str, offset: u64, buffer: &mut [u8]) -> Option<usize> {
        let data = self.data.lock().unwrap();
        let data = data.as_ref()?;
        let start = (offset as usize).min(data.len());
        let n = buffer.len().min(data.len() - start);
        buffer[..n].copy_from_slice(&data[start..start + n]);
        self.read.fetch_add(n as u64, Ordering::SeqCst);
        Some(n)
    }
    fn write_whole(&self, _: &str, data: &[u8]) -> bool {
        self.written.fetch_add(data.len() as u64, Ordering::SeqCst);
        self.writes.fetch_add(1, Ordering::SeqCst);
        self.whole.fetch_add(1, Ordering::SeqCst);
        *self.data.lock().unwrap() = Some(data.to_vec());
        true
    }
    fn write_parts(&self, _: &str, size: u64, parts: &[(u64, &[u8])]) -> bool {
        self.written.fetch_add(parts.iter().map(|(_, part)| part.len() as u64).sum(), Ordering::SeqCst);
        self.writes.fetch_add(1, Ordering::SeqCst);
        let mut data = self.data.lock().unwrap();
        patch(data.as_mut().unwrap(), size, parts)
    }
}

/// Seeded numbers (xorshift): the same sequence every run.
struct Numbers(u64);

impl Numbers {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

fn pattern(len: usize, seed: u8) -> Vec<u8> {
    (0..len).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect()
}

#[test]
fn a_read_takes_from_the_drive_only_what_it_asks_for() {
    // Opening a big file read all of it: now 4 KiB of a 100 MiB file
    // reads 4 KiB.
    let drive = Drive::with(pattern(100 << 20, 3));
    let contents = Contents::on_drive("/C/xul.dll", None, 100 << 20);
    let mut buffer = vec![0u8; 4096];
    assert_eq!(contents.read_at(&drive, 50 << 20, &mut buffer), Some(4096));
    assert_eq!(&buffer[..], &drive.data()[50 << 20..(50 << 20) + 4096]);
    assert_eq!(drive.read.load(Ordering::SeqCst), 4096);
    // Past the end: nothing; at it: what is left.
    assert_eq!(contents.read_at(&drive, 100 << 20, &mut buffer), Some(0));
    assert_eq!(contents.read_at(&drive, (100 << 20) - 10, &mut buffer), Some(10));
}

#[test]
fn pages_written_cover_the_drive_s_bytes_and_a_cut_reads_as_zeros_after() {
    let drive = Drive::with(pattern(20_000, 1));
    let mut contents = Contents::on_drive("/C/a.bin", None, 20_000);
    // Half a page: the rest of the page from the drive.
    contents.write_at(&drive, 5000, &[0xEE; 100], false).unwrap();
    let read_for_the_page = drive.read.swap(0, Ordering::SeqCst);
    assert_eq!(read_for_the_page, 4096);
    let mut expected = drive.data();
    expected[5000..5100].fill(0xEE);
    assert_eq!(contents.read_all(&drive).unwrap(), expected);
    // A whole page reads nothing to be written.
    drive.read.store(0, Ordering::SeqCst);
    contents.write_at(&drive, 8192, &[0xDD; 4096], false).unwrap();
    assert_eq!(drive.read.load(Ordering::SeqCst), 0);
    expected[8192..12288].fill(0xDD);
    // Cut, then grown: what was cut off is zeros, not the drive's.
    contents.set_len(6000);
    contents.set_len(15_000);
    expected.truncate(6000);
    expected.resize(15_000, 0);
    assert_eq!(contents.read_all(&drive).unwrap(), expected);
    assert!(contents.flush(&drive));
    assert_eq!(drive.data(), expected);
    assert_eq!(contents.held(), 0, "nothing kept once written back");
    assert_eq!(contents.read_all(&drive).unwrap(), expected);
}

#[test]
fn random_writes_cuts_and_flushes_equal_a_model() {
    for seed in 1..=8u64 {
        let mut numbers = Numbers(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        // Half of them small (written back whole), half not (in parts).
        let start = pattern(numbers.below(if seed % 2 == 0 { 30_000 } else { 700_000 }) as usize, seed as u8);
        let drive = Drive::with(start.clone());
        let mut contents = Contents::on_drive("/C/model.bin", None, start.len() as u64);
        let mut model = start;
        for step in 0..300 {
            match numbers.below(10) {
                0..=4 => {
                    let at = numbers.below(model.len() as u64 + 9000);
                    let bytes = pattern(numbers.below(9000) as usize, step as u8);
                    let append = numbers.below(6) == 0;
                    let end = contents.write_at(&drive, at, &bytes, append).unwrap();
                    let at = if append { model.len() } else { at as usize };
                    if model.len() < at + bytes.len() {
                        model.resize(at + bytes.len(), 0);
                    }
                    model[at..at + bytes.len()].copy_from_slice(&bytes);
                    assert_eq!(end as usize, at + bytes.len());
                }
                5 | 6 => {
                    let size = numbers.below(model.len() as u64 + 9000) as usize;
                    contents.set_len(size as u64);
                    model.resize(size, 0);
                }
                7 => assert!(contents.flush(&drive)),
                _ => {
                    let at = numbers.below(model.len() as u64 + 100);
                    let mut buffer = vec![0x55; numbers.below(12_000) as usize];
                    let n = contents.read_at(&drive, at, &mut buffer).unwrap();
                    let from = (at as usize).min(model.len());
                    let want = &model[from..(from + buffer.len()).min(model.len())];
                    assert_eq!(&buffer[..n], want, "seed {seed} step {step}");
                }
            }
            assert_eq!(contents.len(), model.len() as u64);
        }
        assert_eq!(contents.read_all(&drive).unwrap(), model, "seed {seed}");
        assert!(contents.flush(&drive));
        assert_eq!(drive.data(), model, "seed {seed}: written back");
    }
}

#[test]
fn a_file_detached_from_its_drive_keeps_its_bytes() {
    // Deleted (or replaced by a rename) while a handle reads it: as on
    // Windows, the handle still reads what the file held.
    let drive = Drive::with(pattern(10_000, 9));
    let mut contents = Contents::on_drive("/C/old.dll", None, 10_000);
    contents.write_at(&drive, 0, b"MZ", false).unwrap();
    let mut expected = drive.data();
    expected[..2].copy_from_slice(b"MZ");
    assert!(contents.detach(&drive));
    drive.gone();
    assert_eq!(contents.read_all(&drive).unwrap(), expected);
    contents.deleted = true;
    assert!(contents.flush(&drive));
    assert_eq!(drive.writes.load(Ordering::SeqCst), 0, "a deleted file is not written back");
}

#[test]
fn a_file_there_is_no_memory_to_hold_stays_on_its_drive() {
    // A running program's file, deleted: its pages are read from it still,
    // so it is not let go before all of it is held (#2853).
    use crate::sized::TestHeap;
    let drive = Drive::with(pattern(10_000, 9));
    let mut contents = Contents::on_drive("/C/app.exe", None, 10_000);
    contents.write_at(&drive, 4096, b"new", false).unwrap();
    let expected = contents.read_all(&drive).unwrap();
    // (Its other two pages are read: the first is given, or neither.)
    for given in 0..2 {
        assert_eq!(TestHeap::refusing(PAGE, given, || contents.detach(&drive)), (false, true));
        assert_eq!(contents.held(), PAGE, "what it held before, no more");
        assert_eq!(contents.read_all(&drive).unwrap(), expected);
    }
    assert!(contents.detach(&drive));
    drive.gone();
    assert_eq!(contents.read_all(&drive).unwrap(), expected);
}

#[test]
fn a_file_not_changed_is_not_written_back() {
    let drive = Drive::with(pattern(5000, 2));
    let mut contents = Contents::on_drive("/C/read.only", None, 5000);
    contents.read_all(&drive).unwrap();
    assert!(contents.flush(&drive));
    assert_eq!(drive.writes.load(Ordering::SeqCst), 0);
}

#[test]
fn a_kib_changed_in_a_big_file_writes_back_its_page_only() {
    // Glean, SQLite: a few bytes changed in a big file, flushed. It was
    // written back whole (Firefox: an IndexedDB file, 512 MB in 40).
    let drive = Drive::with(pattern(10 << 20, 4));
    let mut contents = Contents::on_drive("/C/places.sqlite", None, 10 << 20);
    contents.write_at(&drive, 5 << 20, &[1; 1024], false).unwrap();
    assert!(contents.flush(&drive));
    assert_eq!(drive.written.load(Ordering::SeqCst), PAGE as u64);
    assert_eq!(drive.whole.load(Ordering::SeqCst), 0);
    // Appended: the new bytes only (the last page's whole).
    drive.written.store(0, Ordering::SeqCst);
    contents.write_at(&drive, 0, &[2; 100], true).unwrap();
    assert!(contents.flush(&drive));
    assert_eq!(drive.written.load(Ordering::SeqCst), 100);
    let mut expected = pattern(10 << 20, 4);
    expected[5 << 20..(5 << 20) + 1024].fill(1);
    expected.extend_from_slice(&[2; 100]);
    assert_eq!(drive.data(), expected);
}

#[test]
fn a_small_file_is_written_back_whole() {
    // Old or new after a cut, as before: a new copy for the old.
    let drive = Drive::with(pattern(1000, 5));
    let mut contents = Contents::on_drive("/C/data.safe.tmp", None, 1000);
    contents.write_at(&drive, 10, b"glean", false).unwrap();
    assert!(contents.flush(&drive));
    assert_eq!(drive.whole.load(Ordering::SeqCst), 1);
    assert_eq!(drive.written.load(Ordering::SeqCst), 1000);
}

#[test]
fn a_big_file_cut_and_grown_is_cut_on_the_drive_first() {
    let drive = Drive::with(pattern(1 << 20, 6));
    let mut contents = Contents::on_drive("/C/update.mar", None, 1 << 20);
    contents.set_len(300_000);
    contents.set_len(900_000);
    contents.write_at(&drive, 899_000, &[3; 1000], false).unwrap();
    assert!(contents.flush(&drive));
    let mut expected = pattern(1 << 20, 6);
    expected.truncate(300_000);
    expected.resize(900_000, 0);
    expected[899_000..].fill(3);
    assert_eq!(drive.data(), expected);
    assert_eq!(drive.writes.load(Ordering::SeqCst), 2, "the cut, then the parts");
}

#[test]
fn changes_held_past_the_limit_are_written_back_as_they_come() {
    // A download written a piece at a time and closed at the end: what
    // it holds stays bounded.
    let drive = Drive::with(Vec::new());
    let mut contents = Contents::on_drive("/C/update.mar", None, 0);
    let piece = vec![7u8; 64 * 1024];
    for _ in 0..(3 * HELD / piece.len()) {
        contents.write_at(&drive, 0, &piece, true).unwrap();
        assert!(contents.held() <= HELD + piece.len());
    }
    assert!(drive.writes.load(Ordering::SeqCst) >= 2);
    assert!(contents.flush(&drive));
    assert_eq!(drive.data(), vec![7u8; 3 * HELD]);
}

#[test]
fn a_file_patched_whole_is_cut_or_grown_then_written_over() {
    let mut data = b"0123456789".to_vec();
    assert!(patch(&mut data, 4, &[(1, b"ab")]));
    assert_eq!(data, b"0ab3");
    assert!(patch(&mut data, 8, &[(6, b"xyz")]));
    assert_eq!(data, b"0ab3\0\0xy");
}

#[test]
fn a_held_change_is_due_a_while_after_the_first_and_not_before() {
    // #1826: a log written a little at a time reached the disk only when
    // closed. Its first change starts the time; later ones do not put it
    // off.
    let drive = Drive::with(pattern(1 << 20, 3));
    let mut contents = Contents::on_drive("/log.txt", None, 1 << 20);
    assert!(!contents.due(10 * WRITE_BACK_AFTER_US, Some(WRITE_BACK_AFTER_US)), "nothing changed");
    contents.write_at(&drive, 0, b"first", false).unwrap();
    contents.changed(1_000);
    for at in (1..10).map(|i| 1_000 + i * WRITE_BACK_AFTER_US / 10) {
        contents.write_at(&drive, at, b"more", false).unwrap();
        contents.changed(at);
    }
    assert!(!contents.due(1_000 + WRITE_BACK_AFTER_US - 1, Some(WRITE_BACK_AFTER_US)));
    assert!(contents.due(1_000 + WRITE_BACK_AFTER_US, Some(WRITE_BACK_AFTER_US)));
    // Stopping: due at once.
    assert!(contents.due(1_000, None));
    assert!(contents.flush(&drive));
    assert_eq!(&drive.data()[..5], b"first");
    assert_eq!(contents.since, None);
    assert!(!contents.due(u64::MAX, None), "written back: nothing due");
    // A new change starts a new time; a deleted file is never due.
    contents.set_len(10);
    contents.changed(50_000_000);
    assert!(!contents.due(50_000_000 + WRITE_BACK_AFTER_US - 1, Some(WRITE_BACK_AFTER_US)));
    assert!(contents.due(50_000_000 + WRITE_BACK_AFTER_US, Some(WRITE_BACK_AFTER_US)));
    contents.deleted = true;
    assert!(!contents.due(u64::MAX, None));
}

/// The bytes of a cluster of [`Space`].
const CLUSTER: u64 = 4096;

fn clusters(from: u64, to: u64) -> u64 {
    to.div_ceil(CLUSTER).saturating_sub(from.div_ceil(CLUSTER))
}

/// A drive's free clusters, promised as FAT32's are
/// (`Fat32FileSystem::promise`), saying what it was asked.
#[derive(Default)]
struct Space {
    free: Mutex<u64>,
    promised: Mutex<u64>,
    asked: Mutex<Vec<(u64, u64)>>,
}

impl Space {
    fn with(free: u64) -> Self {
        Self { free: Mutex::new(free), ..Self::default() }
    }
    fn now(&self) -> (u64, u64) {
        (*self.free.lock().unwrap(), *self.promised.lock().unwrap())
    }
}

/// A file on a drive of [`Space`]: written back, it takes the clusters
/// it grows by and gives back those it is cut by.
struct Room<'a> {
    drive: &'a Drive,
    space: &'a Space,
}

impl Room<'_> {
    /// The file made `size` bytes long on the drive, if there is room.
    fn resize(&self, size: u64) -> bool {
        let old = self.drive.data().len() as u64;
        let mut free = self.space.free.lock().unwrap();
        if clusters(old, size) > *free {
            return false;
        }
        *free = *free - clusters(old, size) + clusters(size, old);
        true
    }
}

impl Store for Room<'_> {
    fn read_at(&self, path: &str, offset: u64, buffer: &mut [u8]) -> Option<usize> {
        self.drive.read_at(path, offset, buffer)
    }
    fn write_whole(&self, path: &str, data: &[u8]) -> bool {
        self.resize(data.len() as u64) && self.drive.write_whole(path, data)
    }
    fn write_parts(&self, path: &str, size: u64, parts: &[(u64, &[u8])]) -> bool {
        self.resize(size) && self.drive.write_parts(path, size, parts)
    }
    fn can_hold(&self, _: &str, from: u64, to: u64) -> bool {
        *self.space.promised.lock().unwrap() + clusters(from, to) <= *self.space.free.lock().unwrap()
    }
    fn promise(&self, _: &str, from: u64, to: u64) -> Option<u64> {
        self.space.asked.lock().unwrap().push((from, to));
        let mut promised = self.space.promised.lock().unwrap();
        if *promised + clusters(from, to) > *self.space.free.lock().unwrap() {
            return None;
        }
        *promised += clusters(from, to);
        Some(to.div_ceil(CLUSTER) * CLUSTER)
    }
    fn unpromise(&self, _: &str, from: u64, to: u64) {
        let mut promised = self.space.promised.lock().unwrap();
        *promised = promised.checked_sub(clusters(from, to)).expect("gave back what was not promised");
    }
}

#[test]
fn a_size_the_drive_cannot_hold_is_refused_at_once_and_changes_nothing() {
    // #1828: SetEndOfFile past the free space said yes, and the flush
    // (or the close) failed later; Windows refuses it at the call.
    let drive = Drive::with(pattern(1 << 20, 5));
    let space = Space::with((1 << 20) / CLUSTER);
    let room = Room { drive: &drive, space: &space };
    let mut contents = Contents::on_drive("/places.sqlite", None, 1 << 20);
    contents.write_at(&room, 10, b"held", false).unwrap();
    assert!(!contents.resize(&room, 3 << 20));
    assert_eq!(space.asked.lock().unwrap().as_slice(), [(1 << 20, 3 << 20)], "asked with what the drive holds now");
    assert_eq!(contents.len(), 1 << 20, "unchanged");
    let mut model = pattern(1 << 20, 5);
    model[10..14].copy_from_slice(b"held");
    assert_eq!(contents.read_all(&room).unwrap(), model);
    // What fits is set, and kept for it (#1834).
    assert!(contents.resize(&room, 2 << 20));
    assert_eq!(contents.len(), 2 << 20);
    assert_eq!(space.now(), (256, 256));
    assert!(contents.can_hold(&room, 2 << 20), "promised: no more to ask");
    assert!(!contents.can_hold(&room, (2 << 20) + 1));
    // Cut shorter: nothing to ask.
    space.asked.lock().unwrap().clear();
    assert!(contents.resize(&room, 100));
    assert_eq!(contents.len(), 100);
    assert!(space.asked.lock().unwrap().is_empty());
    assert!(contents.flush(&room));
    assert_eq!(drive.data(), &model[..100]);
    assert_eq!(space.now(), (511, 0), "what it gave back free, nothing promised");
}

#[test]
fn a_write_past_the_free_space_is_refused_at_once_and_changes_nothing() {
    // #1834: WriteFile making a file longer than the drive has room for
    // said yes, and the write-back failed later (at a flush, the close or
    // the lazy writer), where the program cannot see it. Windows' FAT
    // takes the clusters before it writes, and the write fails with
    // ERROR_DISK_FULL, nothing written.
    let drive = Drive::with(pattern(1 << 20, 5));
    let space = Space::with(16);
    let room = Room { drive: &drive, space: &space };
    let mut contents = Contents::on_drive("/download.part", None, 1 << 20);
    assert_eq!(contents.write(&room, 1 << 20, &[1; 16 * 4096], false), Ok((1 << 20) + 16 * 4096));
    assert_eq!(space.now(), (16, 16));
    let before = contents.read_all(&room).unwrap();
    assert_eq!(contents.write(&room, (1 << 20) + 16 * 4096, b"x", false), Err(Refused::Full));
    assert_eq!(contents.write(&room, 0, b"x", true), Err(Refused::Full), "appending");
    assert_eq!(contents.len(), (1 << 20) + 16 * 4096, "the file as it was");
    assert_eq!(contents.read_all(&room).unwrap(), before);
    assert_eq!(space.now(), (16, 16), "the free count as it was");
    // Within the file: no room needed.
    assert_eq!(contents.write(&room, 0, b"x", false), Ok(1));
    // Written back: the clusters taken, nothing promised any more.
    assert!(contents.flush(&room));
    assert_eq!(space.now(), (0, 0));
    assert_eq!(drive.data().len(), (1 << 20) + 16 * 4096);
}

#[test]
fn a_file_written_a_line_at_a_time_asks_for_room_once_a_cluster() {
    let drive = Drive::with(Vec::new());
    let space = Space::with(4);
    let room = Room { drive: &drive, space: &space };
    let mut contents = Contents::on_drive("/log.txt", None, 0);
    for _ in 0..50 {
        contents.write(&room, 0, &[b'.'; 100], true).unwrap();
    }
    assert_eq!(space.asked.lock().unwrap().as_slice(), [(0, 100), (4096, 4100)], "5000 bytes: two clusters, two asks");
    assert_eq!(space.now(), (4, 2));
    assert!(contents.flush(&room));
    assert_eq!(space.now(), (2, 0));
}

#[test]
fn two_files_cannot_both_be_promised_the_last_free_clusters() {
    // The room each write asks for is kept for it until it is written
    // back: a second file asking meanwhile finds it taken.
    let (first, second) = (Drive::with(Vec::new()), Drive::with(Vec::new()));
    let space = Space::with(4);
    let (a, b) = (Room { drive: &first, space: &space }, Room { drive: &second, space: &space });
    let mut one = Contents::on_drive("/one.bin", None, 0);
    let mut two = Contents::on_drive("/two.bin", None, 0);
    assert!(one.write(&a, 0, &[1; 3 * 4096], false).is_ok());
    assert_eq!(two.write(&b, 0, &[2; 2 * 4096], false), Err(Refused::Full), "one cluster left, not two");
    assert!(!two.resize(&b, 2 * 4096), "nor by a size set");
    assert!(two.write(&b, 0, &[2; 4096], false).is_ok(), "the last one");
    assert_eq!(space.now(), (4, 4));
    assert_eq!(one.write(&a, 3 * 4096, b"x", false), Err(Refused::Full));
    // Each written back takes what it was promised: both fit.
    assert!(two.flush(&b));
    assert!(one.flush(&a));
    assert_eq!(space.now(), (0, 0));
    assert_eq!((first.data(), second.data()), (vec![1; 3 * 4096], vec![2; 4096]));
    // A file deleted while open gives back what it was promised.
    let space = Space::with(4);
    let room = Room { drive: &first, space: &space };
    let mut gone = Contents::on_drive("/gone.tmp", None, 3 * 4096);
    gone.write(&room, 3 * 4096, &[3; 4096], false).unwrap();
    assert_eq!(space.now(), (4, 1));
    gone.deleted = true;
    assert!(gone.flush(&room));
    assert_eq!(space.now(), (4, 0));
}

#[test]
fn a_change_written_back_with_the_rest_held_starts_no_time() {
    // More than HELD written: written back as it comes, nothing left to
    // be due.
    let drive = Drive::with(pattern(4 * HELD, 1));
    let mut contents = Contents::on_drive("/big.bin", None, 4 * HELD as u64);
    contents.write_at(&drive, 0, &pattern(HELD + PAGE, 9), false).unwrap();
    contents.changed(7);
    assert!(!contents.dirty);
    assert_eq!(contents.since, None);
    assert!(!contents.due(u64::MAX, None));
}
