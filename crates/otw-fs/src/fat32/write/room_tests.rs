//! Room on the volume promised to files that grow in memory (#1834):
//! `Fat32FileSystem::promise`, and an open file's contents
//! (`file_pages::Contents`, as the bare-metal kernel keeps them) over a
//! volume with little room left.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::platform::file_pages::{Contents, Refused, Store};
use alloc::sync::Arc;

/// A volume of one-sector (512-byte) clusters with `free` of them free.
fn volume(free: u32) -> Fat32FileSystem {
    let fs = Fat32FileSystem::from_volume(Arc::new(MemoryVolume::new(super::super::format(600, 1, "OTW-C")))).unwrap();
    let all = fs.free_cluster_count().unwrap();
    fs.write_file("/filler.bin", &vec![9; (all - free) as usize * 512]).unwrap();
    assert_eq!(fs.free_cluster_count().unwrap(), free);
    fs
}

/// The volume as an open file's drive (the kernel's `Drives`).
struct Drive<'a>(&'a Fat32FileSystem);

impl Store for Drive<'_> {
    fn read_at(&self, path: &str, offset: u64, buffer: &mut [u8]) -> Option<usize> {
        self.0.read_at(path, offset, buffer).ok()
    }
    fn write_whole(&self, path: &str, data: &[u8]) -> bool {
        self.0.write_back_file(path, data).is_ok()
    }
    fn write_parts(&self, path: &str, size: u64, parts: &[(u64, &[u8])]) -> bool {
        self.0.write_parts(path, size, parts).is_ok()
    }
    fn can_hold(&self, _: &str, from: u64, to: u64) -> bool {
        self.0.can_grow(from, to).unwrap()
    }
    fn promise(&self, _: &str, from: u64, to: u64) -> Option<u64> {
        self.0.promise(from, to).unwrap()
    }
    fn unpromise(&self, _: &str, from: u64, to: u64) {
        self.0.unpromise(from, to)
    }
}

/// #1848: what no promise kept room for (a file written whole while no
/// handle holds it, one replaced so, a directory that grows, a new
/// folder) takes no cluster promised to the files held in memory: it
/// fails with Full and changes nothing; the held files' write-backs (whole
/// and in parts) then get the room they were promised.
#[test]
fn what_no_promise_kept_room_for_leaves_the_promised_clusters_free() {
    let fs = volume(10);
    fs.write_file("/held1.bin", b"").unwrap();
    fs.write_file("/held2.bin", b"").unwrap();
    assert_eq!(fs.promise(0, 3 * 512), Ok(Some(3 * 512)));
    assert_eq!(fs.promise(0, 3 * 512), Ok(Some(3 * 512)));
    // Four clusters beyond the six promised: a file of five does not fit
    // (nor beside them, nor in its own clusters), one of four does.
    assert_eq!(fs.write_file("/big.bin", &[1; 5 * 512]), Err(Fat32Error::Full));
    assert_eq!(fs.free_cluster_count().unwrap(), 10);
    fs.write_file("/b.bin", &[2; 4 * 512]).unwrap();
    assert_eq!(fs.free_cluster_count().unwrap(), 6);
    assert_eq!(fs.write_file("/b.bin", &[3; 5 * 512]), Err(Fat32Error::Full), "replaced in place, it needs one more");
    assert_eq!(fs.read_file("/b.bin").unwrap(), vec![2; 4 * 512]);
    assert_eq!(fs.create_dir("/Folder"), Err(Fat32Error::Full));
    // The root directory's cluster filled with entries: the one that
    // needs another cluster is refused.
    let refused = (0..64).map(|i| fs.write_file(&alloc::format!("/e{i}"), b"")).find(|r| r.is_err());
    assert_eq!(refused, Some(Err(Fat32Error::Full)));
    assert_eq!(fs.free_cluster_count().unwrap(), 6);
    assert_eq!(fs.promised_clusters(), 6);
    // The write-backs take what was kept for them.
    fs.write_back_file("/held1.bin", &[4; 3 * 512]).unwrap();
    fs.unpromise(0, 3 * 512);
    fs.write_parts("/held2.bin", 3 * 512, &[(0, &[5; 3 * 512])]).unwrap();
    fs.unpromise(0, 3 * 512);
    assert_eq!(fs.free_cluster_count().unwrap(), 0);
    assert_eq!(fs.read_file("/held1.bin").unwrap(), vec![4; 3 * 512]);
    assert_eq!(fs.read_file("/held2.bin").unwrap(), vec![5; 3 * 512]);
    assert_eq!(fs.promised_clusters(), 0);
}

/// With nothing promised, a file written whole takes the last free
/// clusters as before (#1848 counts only promises).
#[test]
fn with_nothing_promised_the_last_clusters_are_anyones() {
    let fs = volume(3);
    fs.write_file("/a.bin", &[1; 3 * 512]).unwrap();
    assert_eq!(fs.free_cluster_count().unwrap(), 0);
}

#[test]
fn free_clusters_are_promised_once() {
    let fs = volume(10);
    // Six clusters for one file (rounded up: where it may grow to without
    // asking again), then the four left; not a fifth.
    assert_eq!(fs.promise(0, 5 * 512 + 1), Ok(Some(6 * 512)));
    assert_eq!(fs.promise(100, 4 * 512), Ok(Some(4 * 512)), "within its first cluster: three more");
    assert_eq!(fs.promised_clusters(), 9);
    assert_eq!(fs.promise(0, 2 * 512), Ok(None));
    assert_eq!(fs.can_grow(0, 512), Ok(true), "one is left");
    assert_eq!(fs.can_grow(0, 1024), Ok(false));
    assert_eq!(fs.promise(512, 1024), Ok(Some(1024)));
    assert_eq!(fs.can_grow(0, 1), Ok(false), "all promised");
    // Promising nothing more always holds; 4 GiB never does.
    assert_eq!(fs.promise(1024, 1000), Ok(Some(1024)));
    assert_eq!(fs.promise(0, 1 << 32), Ok(None));
    // Given back a span at a time, as it was promised.
    fs.unpromise(0, 3 * 512);
    fs.unpromise(3 * 512, 6 * 512);
    assert_eq!(fs.promised_clusters(), 4);
    assert_eq!(fs.promise(0, 6 * 512), Ok(Some(6 * 512)));
    assert_eq!(fs.free_cluster_count().unwrap(), 10, "nothing taken by a promise");
}

#[test]
fn open_files_on_a_nearly_full_volume_fail_at_the_write_not_at_the_write_back() {
    // #1834: two downloads growing at once on a drive with 8 clusters
    // free. Each write that needs clusters is promised them or refused
    // (ERROR_DISK_FULL), nothing written; both write back whole.
    let fs = volume(8);
    fs.write_file("/a.part", b"").unwrap();
    fs.write_file("/b.part", b"").unwrap();
    let drive = Drive(&fs);
    let mut a = Contents::on_drive("/a.part", None, 0);
    let mut b = Contents::on_drive("/b.part", None, 0);
    assert_eq!(a.write(&drive, 0, &[1; 5 * 512], false), Ok(5 * 512));
    assert_eq!(b.write(&drive, 0, &[2; 4 * 512], false), Err(Refused::Full), "three left");
    assert_eq!(b.len(), 0);
    assert_eq!(b.write(&drive, 0, &[2; 3 * 512], false), Ok(3 * 512));
    assert_eq!(a.write(&drive, 5 * 512, b"!", false), Err(Refused::Full));
    assert_eq!(fs.promised_clusters(), 8);
    assert_eq!(fs.free_cluster_count().unwrap(), 8, "held, not yet written");
    assert!(b.flush(&drive));
    assert!(a.flush(&drive));
    assert_eq!(fs.promised_clusters(), 0);
    assert_eq!(fs.free_cluster_count().unwrap(), 0);
    assert_eq!(fs.read_file("/a.part").unwrap(), vec![1; 5 * 512]);
    assert_eq!(fs.read_file("/b.part").unwrap(), vec![2; 3 * 512]);
    assert!(fs.check().unwrap().clean());
    // Cut, its clusters free again: another file may have them.
    assert!(a.resize(&drive, 512));
    assert!(a.flush(&drive));
    assert_eq!(fs.free_cluster_count().unwrap(), 4);
    assert_eq!(b.write(&drive, 3 * 512, &[3; 4 * 512], false), Ok(7 * 512));
    assert_eq!(fs.promised_clusters(), 4);
}

/// A volume whose power goes after `budget` sectors written, a sector at
/// a time in order.
struct Cut {
    image: MemoryVolume,
    budget: core::sync::atomic::AtomicU64,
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
        use core::sync::atomic::Ordering::SeqCst;
        let mut done = 0;
        while done < data.len() {
            let at = offset + done as u64;
            let n = ((512 - at % 512) as usize).min(data.len() - done);
            if self.budget.load(SeqCst) == 0 {
                return Err(Fat32Error::Io("the power went"));
            }
            self.budget.fetch_sub(1, SeqCst);
            self.image.write_at(at, &data[done..done + n])?;
            done += n;
        }
        Ok(())
    }
}

#[test]
fn a_cut_after_any_sector_of_a_write_back_in_steps_leaves_a_sound_volume() {
    // #1837: the lazy writer writes a big file back a step at a time (a
    // page here). Wherever the power goes, the volume is sound, the file
    // is as long as before, after, or a step's length, and each byte of
    // it is the old one or the new.
    const PAGE: usize = 4096;
    let old: Vec<u8> = (0..75 * PAGE).map(|i| (i % 251) as u8).collect();
    let image = Arc::new(MemoryVolume::new(super::super::format(2048, 8, "OTW-C")));
    Fat32FileSystem::from_volume(image.clone()).unwrap().write_file("/big.bin", &old).unwrap();
    let base = image.image();
    let changes: [(usize, Vec<u8>); 4] = [(3 * PAGE + 10, vec![1; 100]), (40 * PAGE, vec![2; PAGE]), (70 * PAGE - 7, vec![3; 20]), (75 * PAGE, vec![4; PAGE + 300])];
    let mut new = old.clone();
    for (at, data) in &changes {
        new.resize(new.len().max(at + data.len()), 0);
        new[*at..at + data.len()].copy_from_slice(data);
    }
    let mut cut = 0;
    loop {
        let volume = Arc::new(Cut { image: MemoryVolume::new(base.clone()), budget: core::sync::atomic::AtomicU64::new(cut) });
        let fs = Fat32FileSystem::from_volume(volume.clone()).unwrap();
        let drive = Drive(&fs);
        let mut contents = Contents::on_drive("/big.bin", None, old.len() as u64);
        for (at, data) in &changes {
            assert!(contents.write(&drive, *at as u64, data, false).is_ok());
        }
        let mut steps = 0;
        let done = loop {
            steps += 1;
            match contents.write_back(&drive, PAGE) {
                Some(false) => continue,
                Some(true) => break true,
                None => break false,
            }
        };
        let after = Fat32FileSystem::from_volume(Arc::new(MemoryVolume::new(volume.image.image()))).unwrap();
        let report = after.check().unwrap();
        let problems: Vec<_> = report.problems.iter().filter(|p| !p.starts_with("FAT copy 1 differs")).collect();
        assert!(problems.is_empty(), "cut {cut}: {problems:?}");
        let data = after.read_file("/big.bin").unwrap();
        assert!([old.len(), 76 * PAGE, new.len()].contains(&data.len()), "cut {cut}: {} bytes", data.len());
        for (i, &byte) in data.iter().enumerate() {
            let was = old.get(i).copied().unwrap_or(0);
            assert!(byte == was || byte == new[i], "cut {cut}: byte {i}");
        }
        if done {
            // Pages 3, 40, 69 and 70, 75 and 76 (grown).
            assert_eq!(steps, 6, "a step a page");
            assert_eq!(data, new);
            break;
        }
        cut += 1;
    }
    assert!(cut > 10, "the write-back took {cut} sectors");
}
