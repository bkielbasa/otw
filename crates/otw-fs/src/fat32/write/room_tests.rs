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
        self.0.write_file(path, data).is_ok()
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
