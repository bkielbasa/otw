#[allow(unused_imports)]
use crate as std;
#[allow(unused_imports)]
use crate::prelude::*;
use super::*;

fn lock(shared: &Shared) -> std::sync::MutexGuard<'_, Contents> {
    shared.lock().unwrap()
}

/// Files on a drive of one name each, by path in lower case.
#[derive(Default)]
struct Disk(Mutex<BTreeMap<String, Vec<u8>>>);

impl Disk {
    fn with(files: &[(&str, &[u8])]) -> Self {
        Self(Mutex::new(files.iter().map(|(path, data)| (key(path), data.to_vec())).collect()))
    }
    fn set(&self, path: &str, data: &[u8]) {
        self.0.lock().unwrap().insert(key(path), data.to_vec());
    }
    fn size(&self, path: &str) -> Option<u64> {
        self.0.lock().unwrap().get(&key(path)).map(|data| data.len() as u64)
    }
}

impl Store for Disk {
    fn read_at(&self, path: &str, offset: u64, buffer: &mut [u8]) -> Option<usize> {
        let files = self.0.lock().unwrap();
        let data = files.get(&key(path))?;
        let start = (offset as usize).min(data.len());
        let n = buffer.len().min(data.len() - start);
        buffer[..n].copy_from_slice(&data[start..start + n]);
        Some(n)
    }
    fn write_whole(&self, path: &str, data: &[u8]) -> bool {
        self.set(path, data);
        true
    }
    fn write_parts(&self, path: &str, size: u64, parts: &[(u64, &[u8])]) -> bool {
        let mut files = self.0.lock().unwrap();
        files.get_mut(&key(path)).is_some_and(|data| crate::file_pages::patch(data, size, parts))
    }
}

#[test]
fn a_write_goes_where_the_position_is_unless_it_appends() {
    // #580: a handle that appends writes at the end whatever its
    // position; one that does not, over what is there.
    let disk = Disk::with(&[("/C/log.txt", b"start\n")]);
    let mut contents = Contents::on_drive("/C/log.txt", None, 6);
    assert_eq!(contents.write_at(&disk, 0, b"loop\n", true), Some(11));
    assert_eq!(contents.read_all(&disk).unwrap(), b"start\nloop\n");
    assert!(contents.dirty);
    assert_eq!(contents.write_at(&disk, 0, b"S", false), Some(1));
    assert_eq!(contents.read_all(&disk).unwrap(), b"Start\nloop\n");
    // Past the end, not appending: the gap is zeros.
    assert_eq!(contents.write_at(&disk, 13, b"!", false), Some(14));
    assert_eq!(contents.read_all(&disk).unwrap(), b"Start\nloop\n\0\0!");
}

#[test]
fn handles_of_one_file_share_its_contents() {
    // SQLite's second connection reads what the first wrote, before
    // either closes the file.
    let (files, disk) = (OpenFiles::new(), Disk::with(&[("/C/Profile/places.sqlite", b"")]));
    let writer = files.open("/C/Profile/places.sqlite", None, || Some(0)).unwrap();
    lock(&writer).write_at(&disk, 0, b"SQLite format 3\0", false);
    let reader = files.open("/C/PROFILE/Places.sqlite", None, || panic!("looked up on the disk again")).unwrap();
    assert_eq!(&lock(&reader).read_all(&disk).unwrap()[..6], b"SQLite");
    assert!(Arc::ptr_eq(&writer, &reader));
}

#[test]
fn a_file_closed_by_every_handle_is_read_again() {
    let (files, disk) = (OpenFiles::new(), Disk::with(&[("/C/a.txt", b"old")]));
    drop(files.open("/C/a.txt", None, || disk.size("/C/a.txt")).unwrap());
    disk.set("/C/a.txt", b"newer");
    let again = files.open("/C/a.txt", None, || disk.size("/C/a.txt")).unwrap();
    assert_eq!(lock(&again).read_all(&disk).unwrap(), b"newer");
    assert!(files.open("/C/missing.txt", None, || None).is_none());
}

#[test]
fn a_file_is_looked_up_without_the_list_of_open_files_locked() {
    // Looking a file up takes a while: another thread asking about an
    // open file meanwhile (GetFileSize, metadata) does not wait for it
    // (#89). Here the lookup itself asks, which would wait for good with
    // the list locked.
    let files = Arc::new(OpenFiles::new());
    let other = files.open("/C/open.txt", None, || Some(4)).unwrap();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    {
        let files = files.clone();
        std::thread::spawn(move || {
            let big = files.open("/C/big.bin", None, || {
                assert!(files.get("/C/open.txt").is_some());
                Some(1000)
            });
            done_tx.send(big.map(|b| b.lock().unwrap().len())).unwrap();
        });
    }
    let read = done_rx.recv_timeout(std::time::Duration::from_secs(10)).expect("the lookup waited for the list of open files");
    assert_eq!(read, Some(1000));
    drop(other);
}

#[test]
fn an_open_while_another_opens_the_same_file_shares_its_contents() {
    // Two threads open one file at once: the one that comes second
    // takes what the first published (perhaps written to already),
    // not its own copy.
    let (files, disk) = (OpenFiles::new(), Disk::with(&[("/C/places.sqlite", b"first")]));
    let mut inner = None;
    let outer = files
        .open("/C/places.sqlite", None, || {
            inner = files.open("/C/places.sqlite", None, || Some(5));
            lock(inner.as_ref().unwrap()).write_at(&disk, 0, b"!", true);
            Some(5)
        })
        .unwrap();
    assert!(Arc::ptr_eq(&outer, inner.as_ref().unwrap()));
    assert_eq!(lock(&outer).read_all(&disk).unwrap(), b"first!");
}

#[test]
fn a_file_written_while_it_was_looked_up_is_looked_up_again() {
    // A handle's contents written back (closed) while another open was
    // looking the file up: the size that open found may be the old one.
    let files = OpenFiles::new();
    let disk = Disk::with(&[("/C/prefs.js", b"old")]);
    let mut lookups = 0;
    let opened = files
        .open("/C/prefs.js", None, || {
            lookups += 1;
            let size = disk.size("/C/prefs.js");
            if lookups == 1 {
                files.writing(&["/C/PREFS.JS"], || disk.set("/C/prefs.js", b"newer"));
            }
            size
        })
        .unwrap();
    assert_eq!(lookups, 2);
    assert_eq!(lock(&opened).read_all(&disk).unwrap(), b"newer");
    // Another file's write does not make it look again (unless the two
    // happen to count their writes together).
    drop(opened);
    let mut lookups = 0;
    let other = (0..).map(|n| format!("/C/other{n}.txt")).find(|p| group(&key(p)) != group(&key("/C/prefs.js"))).unwrap();
    files.open("/C/prefs.js", None, || {
        lookups += 1;
        files.writing(&[other.as_str()], || ());
        Some(0)
    });
    assert_eq!(lookups, 1);
}

#[test]
fn rename_and_delete_follow_open_files() {
    let files = OpenFiles::new();
    let temp = files.open("/C/data.safe.tmp", None, || Some(3)).unwrap();
    let old = files.open("/C/data.safe.bin", None, || Some(3)).unwrap();
    files.rename("/C/data.safe.tmp", "/C/data.safe.bin", None);
    assert_eq!(lock(&temp).path, "/C/data.safe.bin");
    assert!(lock(&old).deleted, "the file replaced is not written back");
    assert!(Arc::ptr_eq(&files.get("/C/DATA.SAFE.BIN").unwrap(), &temp));
    assert!(files.get("/C/data.safe.tmp").is_none());
    // (A file its drive does not tell apart (FAT) has no other name.)
    files.remove("/C/data.safe.bin", Some("/C/elsewhere.bin"));
    assert!(lock(&temp).deleted);
    assert!(files.get("/C/data.safe.bin").is_none());
}

/// A drive with hard links: names to MFT records, records to data.
struct Drive {
    names: std::collections::BTreeMap<&'static str, u64>,
    records: Mutex<std::collections::BTreeMap<u64, Vec<u8>>>,
}

impl Drive {
    fn new() -> Self {
        let names = [("/d/data.db", 40), ("/d/link.db", 40), ("/d/plain.db", 41)].into_iter().collect();
        let records = Mutex::new([(40, b"one file".to_vec()), (41, b"plain".to_vec())].into_iter().collect());
        Self { names, records }
    }
    fn file(&self, path: &str) -> Option<(u64, u64)> {
        self.names.get(key(path).as_str()).map(|&record| (u64::from(b'D'), record))
    }
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.records.lock().unwrap().get(&self.file(path)?.1).cloned()
    }
    fn size(&self, path: &str) -> Option<u64> {
        self.read(path).map(|data| data.len() as u64)
    }
    /// A handle's close: what it changed written back, through the name
    /// its copy is written back by.
    fn close(&mut self, shared: Shared) {
        assert!(lock(&shared).flush(self));
    }
    /// The name `path` deleted: a name its file still has (as the
    /// kernel's `name_of` finds one by the MFT record), if any.
    fn remove(&mut self, path: &str) -> Option<&'static str> {
        let record = self.names.remove(key(path).as_str()).unwrap();
        let remaining = self.names.iter().find(|(_, &r)| r == record).map(|(&name, _)| name);
        if remaining.is_none() {
            self.records.lock().unwrap().remove(&record);
        }
        remaining
    }
    fn data(&self, shared: &Shared) -> Vec<u8> {
        lock(shared).read_all(self).unwrap()
    }
}

impl Store for Drive {
    fn read_at(&self, path: &str, offset: u64, buffer: &mut [u8]) -> Option<usize> {
        let data = self.read(path)?;
        let start = (offset as usize).min(data.len());
        let n = buffer.len().min(data.len() - start);
        buffer[..n].copy_from_slice(&data[start..start + n]);
        Some(n)
    }
    fn write_whole(&self, path: &str, data: &[u8]) -> bool {
        let record = self.names[key(path).as_str()];
        self.records.lock().unwrap().insert(record, data.to_vec());
        true
    }
    fn write_parts(&self, path: &str, size: u64, parts: &[(u64, &[u8])]) -> bool {
        let record = self.names[key(path).as_str()];
        self.records.lock().unwrap().get_mut(&record).is_some_and(|data| crate::file_pages::patch(data, size, parts))
    }
}

fn open(files: &OpenFiles, drive: &Drive, path: &str) -> Shared {
    files.open(path, drive.file(path), || drive.size(path)).unwrap()
}

#[test]
fn hard_links_of_one_file_open_at_once_are_one_copy() {
    // #1183: two names of one NTFS file (its MFT record) opened at
    // once. Two copies would each be written back whole, the later
    // close losing the other's writes; one copy keeps both.
    let (files, mut drive) = (OpenFiles::new(), Drive::new());
    let first = open(&files, &drive, "/D/data.db");
    let second = files.open("/D/LINK.db", drive.file("/D/link.db"), || panic!("looked up on the disk again")).unwrap();
    assert!(Arc::ptr_eq(&first, &second));
    lock(&first).write_at(&drive, 0, b"ONE", false);
    lock(&second).write_at(&drive, 4, b"FILE", false);
    assert_eq!(drive.data(&first), b"ONE FILE");
    // Now known by both names.
    assert!(Arc::ptr_eq(&files.get("/d/link.db").unwrap(), &first));
    assert_eq!(lock(&first).path, "/D/data.db");
    drive.close(first);
    drive.close(second);
    assert_eq!(drive.read("/D/data.db").unwrap(), b"ONE FILE");
    assert_eq!(drive.read("/D/link.db").unwrap(), b"ONE FILE");
    // Another file, and a file its drive does not tell apart, are
    // copies of their own.
    let (link, plain) = (open(&files, &drive, "/D/link.db"), open(&files, &drive, "/D/plain.db"));
    let fat = files.open("/C/data.db", None, || Some(3)).unwrap();
    assert!(!Arc::ptr_eq(&link, &plain) && !Arc::ptr_eq(&link, &fat));
    assert_eq!(drive.data(&plain), b"plain");
    // Asked about by a name not open, through the file itself.
    assert!(Arc::ptr_eq(&files.get_file("/D/data.db", drive.file("/D/data.db")).unwrap(), &link));
    assert!(files.get("/D/data.db").is_none(), "only asked, not opened by it");
}

#[test]
fn one_name_of_a_file_open_by_two_renamed_or_deleted() {
    let (files, drive) = (OpenFiles::new(), Drive::new());
    let shared = open(&files, &drive, "/D/data.db");
    open(&files, &drive, "/D/link.db");
    // The other name renamed: written back through the first still.
    files.rename("/D/link.db", "/D/moved.db", None);
    assert_eq!(lock(&shared).path, "/D/data.db");
    // Renamed over another of its names: the same file, not replaced.
    files.rename("/D/moved.db", "/D/data.db", None);
    assert!(!lock(&shared).deleted);
    assert!(Arc::ptr_eq(&files.get("/D/data.db").unwrap(), &shared));
    open(&files, &drive, "/D/link.db");
    // The name it is written back by deleted: the other takes over.
    files.remove("/D/data.db", None);
    assert!(!lock(&shared).deleted);
    assert_eq!(lock(&shared).path, "/d/link.db");
    // Its last open name deleted, no other name told: never written
    // back, and the file read again when opened by another name.
    files.remove("/D/link.db", None);
    assert!(lock(&shared).deleted);
    let again = open(&files, &drive, "/D/data.db");
    assert!(!Arc::ptr_eq(&again, &shared));
}

#[test]
fn a_file_whose_open_names_are_deleted_lives_on_through_its_others() {
    // #1240: every name the file is open by deleted while it has
    // another on the disk: Windows' handles keep writing to the file,
    // which lives on through that name.
    let (files, mut drive) = (OpenFiles::new(), Drive::new());
    let shared = open(&files, &drive, "/D/data.db");
    lock(&shared).write_at(&drive, 0, b"ONE", false);
    let remaining = drive.remove("/D/data.db");
    assert_eq!(remaining, Some("/d/link.db"));
    files.remove("/D/data.db", remaining);
    assert!(!lock(&shared).deleted);
    assert_eq!(lock(&shared).path, "/d/link.db");
    lock(&shared).write_at(&drive, 4, b"FILE", false);
    // Opened by that name now, the same copy; not by the name gone.
    assert!(Arc::ptr_eq(&files.open("/D/LINK.DB", drive.file("/D/link.db"), || panic!("looked up again")).unwrap(), &shared));
    assert!(files.get("/D/data.db").is_none());
    drive.close(shared.clone());
    assert_eq!(drive.read("/D/link.db").unwrap(), b"ONE FILE");
    // Its last name deleted too: now its writes are dropped.
    lock(&shared).write_at(&drive, 0, b"one", false);
    let remaining = drive.remove("/D/link.db");
    assert_eq!(remaining, None);
    files.remove("/D/link.db", remaining);
    assert!(lock(&shared).deleted);
    drive.close(shared);
    assert!(drive.records.lock().unwrap().get(&40).is_none());
}

#[test]
fn a_file_of_one_name_deleted_still_drops_its_writes() {
    let (files, mut drive) = (OpenFiles::new(), Drive::new());
    let shared = open(&files, &drive, "/D/plain.db");
    lock(&shared).write_at(&drive, 0, b"PLAIN", false);
    let remaining = drive.remove("/D/plain.db");
    assert_eq!(remaining, None);
    files.remove("/D/plain.db", remaining);
    assert!(lock(&shared).deleted);
    assert!(files.open("/D/plain.db", None, || None).is_none(), "the file is gone");
    drive.close(shared);
    assert!(drive.records.lock().unwrap().get(&41).is_none());
}

#[test]
fn a_file_replaced_by_a_rename_lives_on_through_its_other_names() {
    // Renamed over one name of a file open by it alone: its handles
    // write to its other name from then on.
    let (files, mut drive) = (OpenFiles::new(), Drive::new());
    let replaced = open(&files, &drive, "/D/data.db");
    let moving = open(&files, &drive, "/D/plain.db");
    let remaining = drive.remove("/D/data.db");
    files.rename("/D/plain.db", "/D/data.db", remaining);
    assert!(!lock(&replaced).deleted);
    assert_eq!(lock(&replaced).path, "/d/link.db");
    assert!(Arc::ptr_eq(&files.get("/D/data.db").unwrap(), &moving));
    assert!(Arc::ptr_eq(&files.get("/D/link.db").unwrap(), &replaced));
}

#[test]
fn the_files_due_to_be_written_back_are_found_once_each_and_busy_ones_left() {
    // The kernel's flush task asks every second (#1826).
    const AFTER: u64 = crate::file_pages::WRITE_BACK_AFTER_US;
    let disk = Disk::with(&[("/a.log", b"aaaa"), ("/b.log", b"bbbb"), ("/c.log", b"cccc")]);
    let files = OpenFiles::new();
    // (a kept by its identity too, as a file its drive tells apart: found
    // once all the same.)
    let opened: Vec<Shared> = ["/a.log", "/b.log", "/c.log"]
        .iter()
        .enumerate()
        .map(|(i, path)| files.open(path, (i == 0).then_some((1, 1)), || disk.size(path)).unwrap())
        .collect();
    // a: changed at 0; b: changed at 3 s; c: not changed.
    for (shared, at) in [(&opened[0], 0), (&opened[1], 3_000_000)] {
        let mut contents = lock(shared);
        contents.write_at(&disk, 0, b"x", false).unwrap();
        contents.changed(at);
    }
    let due = files.due(AFTER, Some(AFTER));
    assert_eq!(due.len(), 1);
    assert!(Arc::ptr_eq(&due[0], &opened[0]));
    assert_eq!(files.due(3_000_000 + AFTER, Some(AFTER)).len(), 2);
    // A handle reading b now: left for the next time; stopping, waited for.
    let busy = lock(&opened[1]);
    let due = files.due(3_000_000 + AFTER, Some(AFTER));
    assert_eq!(due.len(), 1);
    assert!(Arc::ptr_eq(&due[0], &opened[0]));
    assert_eq!(files.due(0, None).len(), 2);
    drop(busy);
    // Written back: none due, even stopping.
    for shared in &opened {
        assert!(lock(shared).flush(&disk));
    }
    assert!(files.due(u64::MAX, None).is_empty());
    assert_eq!(disk.0.lock().unwrap()[&key("/a.log")], b"xaaa");
}

/// A drive of one file that says what it was asked to write and to flush,
/// and whether the file's contents were free (not locked) each time.
#[derive(Default)]
struct Counted {
    data: Mutex<Vec<u8>>,
    /// Each write: the size it set and its parts' (offset, length).
    writes: Mutex<Vec<(u64, Vec<(u64, usize)>)>>,
    /// Each flush of the drive's cache: how many writes came before it,
    /// and whether the contents were free meanwhile.
    syncs: Mutex<Vec<(usize, bool)>>,
    /// Writes fail.
    broken: std::sync::atomic::AtomicBool,
    watched: Mutex<Option<Shared>>,
}

impl Counted {
    fn with(data: Vec<u8>) -> Self {
        Self { data: Mutex::new(data), ..Self::default() }
    }
    fn free(&self) -> bool {
        self.watched.lock().unwrap().as_ref().is_none_or(|shared| shared.try_lock().is_ok())
    }
}

impl Store for Counted {
    fn read_at(&self, _: &str, offset: u64, buffer: &mut [u8]) -> Option<usize> {
        let data = self.data.lock().unwrap();
        let start = (offset as usize).min(data.len());
        let n = buffer.len().min(data.len() - start);
        buffer[..n].copy_from_slice(&data[start..start + n]);
        Some(n)
    }
    fn write_whole(&self, _: &str, data: &[u8]) -> bool {
        self.write_parts("", data.len() as u64, &[(0, data)])
    }
    fn write_parts(&self, _: &str, size: u64, parts: &[(u64, &[u8])]) -> bool {
        if self.broken.load(std::sync::atomic::Ordering::SeqCst) {
            return false;
        }
        self.writes.lock().unwrap().push((size, parts.iter().map(|&(at, bytes)| (at, bytes.len())).collect()));
        crate::file_pages::patch(&mut self.data.lock().unwrap(), size, parts)
    }
    fn sync(&self, _: &str) -> bool {
        let free = self.free();
        let writes = self.writes.lock().unwrap().len();
        self.syncs.lock().unwrap().push((writes, free));
        true
    }
}

fn pattern(len: usize, seed: u8) -> Vec<u8> {
    (0..len).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect()
}

#[test]
fn a_sync_writes_back_exactly_the_held_pages_then_flushes_the_drive() {
    // #1833: FlushFileBuffers did nothing, and SQLite's commit (Firefox's
    // places.sqlite) stayed in memory up to 4 s. The pages held are
    // written back, then the drive's cache is flushed, the file's lock
    // let go meanwhile (its other handles go on).
    const SIZE: usize = 1 << 20;
    let drive = Counted::with(pattern(SIZE, 1));
    let files = OpenFiles::new();
    let shared = files.open("/C/places.sqlite", None, || Some(SIZE as u64)).unwrap();
    *drive.watched.lock().unwrap() = Some(shared.clone());
    lock(&shared).write_at(&drive, 3 * 4096 + 10, b"commit", false).unwrap();
    lock(&shared).write_at(&drive, 200 * 4096, &[7; 4096], false).unwrap();
    assert!(files.sync(&shared, &drive));
    assert_eq!(drive.writes.lock().unwrap().as_slice(), [(SIZE as u64, vec![(3 * 4096, 4096), (200 * 4096, 4096)])], "the two pages");
    assert_eq!(drive.syncs.lock().unwrap().as_slice(), [(1, true)], "flushed after, the file free");
    let mut model = pattern(SIZE, 1);
    model[3 * 4096 + 10..3 * 4096 + 16].copy_from_slice(b"commit");
    model[200 * 4096..201 * 4096].fill(7);
    assert_eq!(*drive.data.lock().unwrap(), model);
    assert!(!lock(&shared).dirty);
    // Nothing held: nothing written, the drive flushed all the same.
    assert!(files.sync(&shared, &drive));
    assert_eq!(drive.writes.lock().unwrap().len(), 1);
    assert_eq!(drive.syncs.lock().unwrap().len(), 2);
    // A write-back that fails: the sync fails, the drive is not flushed,
    // the change is kept.
    lock(&shared).write_at(&drive, 0, b"x", false).unwrap();
    drive.broken.store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(!files.sync(&shared, &drive));
    assert_eq!(drive.syncs.lock().unwrap().len(), 2);
    assert!(lock(&shared).dirty);
}

#[test]
fn a_big_write_back_lets_the_program_at_the_file_between_its_steps() {
    // #1837: the lazy writer wrote back all of a file's held changes (up
    // to 8 MiB) with its lock, and a program thread reading it waited
    // for all of it. Now it goes a step (a slice) at a time and lets go
    // between two: another thread's read gets in there, and a page that
    // thread changes after its step was written is simply held again.
    const SIZE: usize = 8 << 20;
    const SLICE: usize = 1 << 20;
    let drive = ::std::sync::Arc::new(Counted::with(pattern(SIZE, 1)));
    let files = OpenFiles::new();
    let shared = files.open("/C/cache2.bin", None, || Some(SIZE as u64)).unwrap();
    // 4 MiB held, in 1024 pages from the start; then the file grown by a
    // page.
    let mut model = pattern(SIZE, 1);
    for index in 0..1024usize {
        lock(&shared).write_at(&*drive, (index * 4096) as u64, &[index as u8; 4096], false).unwrap();
        model[index * 4096..(index + 1) * 4096].fill(index as u8);
    }
    lock(&shared).write_at(&*drive, SIZE as u64, &[0xEE; 4096], false).unwrap();
    model.extend_from_slice(&[0xEE; 4096]);
    // The other thread: at the first stop it reads, at the second it
    // writes a page written back already.
    let (go, told) = ::std::sync::mpsc::channel::<u32>();
    let (done, heard) = ::std::sync::mpsc::channel::<(usize, Vec<u8>)>();
    let program = {
        let (shared, drive) = (shared.clone(), drive.clone());
        ::std::thread::spawn(move || {
            while let Ok(stop) = told.recv() {
                let mut contents = lock(&shared);
                let writes = drive.writes.lock().unwrap().len();
                let mut read = vec![0u8; 8192];
                contents.read_at(&*drive, 4096, &mut read).unwrap();
                if stop == 2 {
                    contents.write_at(&*drive, 0, b"again", false).unwrap();
                }
                done.send((writes, read)).unwrap();
            }
        })
    };
    let mut stops = 0;
    let mut between = || {
        stops += 1;
        if stops <= 2 {
            go.send(stops).unwrap();
            let (writes, read) = heard.recv().unwrap();
            assert_eq!(writes, stops as usize, "it read between two steps");
            assert_eq!(read, model[4096..12288], "what the file holds, half written back");
        }
    };
    assert!(files.write_back(&shared, &*drive, SLICE, None, &mut between));
    drop(between);
    drop(go);
    program.join().unwrap();
    // Steps of 256 pages (page 0, changed after the first, again in the
    // third); the length the handles made only with the last.
    let writes = drive.writes.lock().unwrap().clone();
    let sizes: Vec<u64> = writes.iter().map(|(size, _)| *size).collect();
    assert_eq!(sizes, [SIZE as u64, SIZE as u64, SIZE as u64, SIZE as u64, (SIZE + 4096) as u64]);
    assert_eq!(writes[0].1, [(0, SLICE)]);
    assert_eq!(writes[1].1, [(SLICE as u64, SLICE)]);
    assert_eq!(writes[2].1, [(0, 4096), (2 * SLICE as u64, SLICE - 4096)]);
    assert_eq!(writes[4].1, [(4 * SLICE as u64 - 4096, 4096), (SIZE as u64, 4096)]);
    assert_eq!(stops, 4);
    assert!(!lock(&shared).dirty);
    model[..5].copy_from_slice(b"again");
    assert_eq!(*drive.data.lock().unwrap(), model);
}

#[test]
fn a_write_back_that_goes_on_being_changed_stops_after_what_was_held() {
    // A file changed at every stop: the write-back writes what was held
    // when it started, and leaves the rest for the next time.
    const SIZE: usize = 4 << 20;
    let drive = Counted::with(pattern(SIZE, 2));
    let files = OpenFiles::new();
    let shared = files.open("/C/busy.log", None, || Some(SIZE as u64)).unwrap();
    for index in 0..512u64 {
        lock(&shared).write_at(&drive, index * 4096, &[1; 4096], false).unwrap();
    }
    let mut next = 512u64;
    let mut between = || {
        // 40 pages more each time, past those held.
        for _ in 0..40 {
            lock(&shared).write_at(&drive, next * 4096, &[2; 4096], false).unwrap();
            next += 1;
        }
    };
    assert!(files.write_back(&shared, &drive, 64 * 4096, None, &mut between));
    // 512 pages held: eight steps of 64, then two more (the limit).
    assert_eq!(drive.writes.lock().unwrap().len(), 10);
    assert!(lock(&shared).dirty, "the rest held, for the next time");
}

#[test]
fn the_files_open_now_are_listed_by_path_and_a_closed_one_is_not() {
    // (#2275: what keeps a drive from being closed.)
    let (files, disk) = (OpenFiles::new(), Disk::with(&[("/D/Notes/todo.txt", b"x"), ("/C/a.txt", b"y")]));
    let todo = files.open("/D/Notes/todo.txt", Some((b'D' as u64, 7)), || disk.size("/D/Notes/todo.txt")).unwrap();
    let other = files.open("/C/a.txt", None, || disk.size("/C/a.txt")).unwrap();
    // By name only: not what a file is kept under beside its names.
    assert_eq!(files.paths(), ["/c/a.txt", "/d/notes/todo.txt"]);
    drop(todo);
    assert_eq!(files.paths(), ["/c/a.txt"]);
    drop(other);
    assert!(files.paths().is_empty());
}
