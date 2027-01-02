//! Volumes whose disk fails a write or a flush (#2872): nothing is given
//! as written that may not be, and none is marked clean.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::fat32::CachedVolume;
use crate::install::release::{Gate, Gated};
use crate::ntfs::NtfsFileSystem;
use alloc::sync::Arc;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// A disk that fails what it is told to. Its lazy flush always "works".
struct Disk {
    image: MemoryVolume,
    fail_writes: AtomicBool,
    /// The sync with this number (1 on) fails.
    fail_sync: AtomicU32,
    syncs: AtomicU32,
    lost: AtomicBool,
    /// Bytes written since the last sync that worked.
    unsynced: AtomicU32,
}

fn disk(image: Vec<u8>) -> Arc<Disk> {
    let (no, none) = (|| AtomicBool::new(false), || AtomicU32::new(0));
    Arc::new(Disk { image: MemoryVolume::new(image), fail_writes: no(), fail_sync: none(), syncs: none(), lost: no(), unsynced: none() })
}

struct Open(Arc<Disk>);

impl Volume for Open {
    fn size(&self) -> u64 {
        self.0.image.size()
    }
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> Result<(), Fat32Error> {
        self.0.image.read_at(offset, buffer)
    }
    fn writable(&self) -> bool {
        true
    }
    fn write_at(&self, offset: u64, data: &[u8]) -> Result<(), Fat32Error> {
        if self.0.fail_writes.load(Ordering::SeqCst) {
            // Its first half made it.
            self.0.image.write_at(offset, &data[..data.len() / 2])?;
            self.0.lost.store(true, Ordering::SeqCst);
            return Err(Fat32Error::Io("the write failed"));
        }
        self.0.unsynced.fetch_add(data.len() as u32, Ordering::SeqCst);
        self.0.image.write_at(offset, data)
    }
    fn sync(&self) -> Result<(), Fat32Error> {
        if self.0.syncs.fetch_add(1, Ordering::SeqCst) + 1 == self.0.fail_sync.load(Ordering::SeqCst) {
            self.0.lost.store(true, Ordering::SeqCst);
            return Err(Fat32Error::Io("the flush failed"));
        }
        self.0.unsynced.store(0, Ordering::SeqCst);
        Ok(())
    }
    fn lost_writes(&self) -> bool {
        self.0.lost.load(Ordering::SeqCst)
    }
}

/// Drive C: as the kernel has it: through the cache and the gate.
fn drive() -> (Arc<Disk>, Fat32FileSystem) {
    let disk = disk(crate::fat32::format(40 * 2048, 1, "OTW-C"));
    let volume = CachedVolume::new(Gated::new(Open(disk.clone()), Gate::new()), 512, |_| 1 << 20);
    let fs = Fat32FileSystem::from_volume(Arc::new(volume)).unwrap();
    fs.mark_clean(false).unwrap();
    (disk, fs)
}

fn marked_clean(disk: &Disk) -> bool {
    Fat32FileSystem::from_volume(Arc::new(disk.image.image())).unwrap().cleanly_shut_down().unwrap()
}

#[test]
fn the_clean_mark_waits_for_what_was_written_and_is_flushed_itself() {
    let (disk, fs) = drive();
    fs.write_file("/a.txt", b"a").unwrap();
    assert!(disk.unsynced.load(Ordering::SeqCst) > 0);
    // The flush before the mark fails: no mark, then or later.
    disk.fail_sync.store(1, Ordering::SeqCst);
    assert_eq!(fs.mark_clean(true), Err(Fat32Error::Io("the flush failed")));
    assert!(!marked_clean(&disk));
    assert!(fs.mark_clean(true).is_err() && !marked_clean(&disk));

    let (disk, fs) = drive();
    fs.write_file("/a.txt", b"a").unwrap();
    fs.mark_clean(true).unwrap();
    assert!(marked_clean(&disk));
    assert_eq!(disk.unsynced.load(Ordering::SeqCst), 0, "the mark is on the medium");
}

#[test]
fn a_volume_that_lost_a_write_is_not_marked_clean() {
    let (disk, fs) = drive();
    disk.fail_writes.store(true, Ordering::SeqCst);
    assert!(fs.write_file("/a.txt", b"a").is_err(), "told to who wrote it");
    disk.fail_writes.store(false, Ordering::SeqCst);
    // (Later writes work.)
    let _ = fs.write_file("/b.txt", b"b");
    assert!(fs.mark_clean(true).is_err());
    assert!(!marked_clean(&disk));
    // Nor after a lazy flush that failed, which nobody saw.
    let (disk, fs) = drive();
    fs.write_file("/a.txt", b"a").unwrap();
    disk.lost.store(true, Ordering::SeqCst);
    assert!(fs.mark_clean(true).is_err());
    assert!(!marked_clean(&disk));
}

#[test]
fn a_block_whose_write_failed_is_read_from_the_disk_again() {
    let disk = disk(vec![7; 1 << 20]);
    let cached = CachedVolume::new(Open(disk.clone()), 512, |_| 1 << 20);
    let mut kept = [0; 512];
    cached.read_at(0, &mut kept).unwrap();
    disk.fail_writes.store(true, Ordering::SeqCst);
    assert!(cached.write_at(0, &[1; 512]).is_err());
    // What is there: neither the old bytes nor the new ones.
    cached.read_at(0, &mut kept).unwrap();
    assert_eq!((kept[0], kept[511]), (1, 7));
}

#[test]
fn an_ntfs_volume_that_lost_a_write_is_left_dirty_and_written_no_more() {
    let (image, _) = crate::ntfs::tests::mounted(Default::default());
    let disk = disk(image.image());
    let fs = NtfsFileSystem::from_volume(Arc::new(Open(disk.clone()))).unwrap();
    fs.write_file("/a.txt", b"a").unwrap();
    let writable = |disk: &Disk| NtfsFileSystem::from_volume(Arc::new(MemoryVolume::new(disk.image.image()))).unwrap().writable();
    assert!(writable(&disk));
    // The disk could not flush what `write_file` took as done.
    disk.lost.store(true, Ordering::SeqCst);
    assert!(fs.write_file("/b.txt", b"b").is_err());
    assert!(!writable(&disk), "not marked dirty");
    disk.lost.store(false, Ordering::SeqCst);
    assert!(fs.write_file("/b.txt", b"b").is_err(), "written after it");
}

#[test]
fn an_ntfs_volume_with_no_later_change_is_marked_dirty_after_a_lost_flush() {
    let disk = disk(crate::ntfs::testing::empty_image());
    let volume = CachedVolume::new(Gated::new(Open(disk.clone()), Gate::new()), 512, |_| 1 << 20);
    let fs = NtfsFileSystem::from_volume(Arc::new(volume)).unwrap();
    fs.write_file("/a.txt", b"a").unwrap();
    let on_disk_clean = |disk: &Disk| {
        let reopened = NtfsFileSystem::from_volume(Arc::new(MemoryVolume::new(disk.image.image()))).unwrap();
        assert_eq!(reopened.writable(), reopened.volume_flags() & crate::ntfs::VOLUME_DIRTY == 0);
        reopened.writable()
    };
    assert!(on_disk_clean(&disk), "change cleared the dirty mark before the lazy flush");
    assert_eq!(fs.mark_dirty_after_loss(), None, "nothing lost yet");

    // Lazy flush failed after the change, with no next change.
    disk.lost.store(true, Ordering::SeqCst);
    assert_eq!(fs.mark_dirty_after_loss(), Some(Ok(())));
    assert!(!on_disk_clean(&disk), "left marked clean after a failed flush");
    assert_eq!(fs.mark_dirty_after_loss(), None, "already marked");
    disk.lost.store(false, Ordering::SeqCst);
    assert!(fs.write_file("/b.txt", b"b").is_err(), "written after it");
}

#[test]
fn an_untouched_or_read_only_ntfs_volume_is_not_written_after_a_loss() {
    let untouched = disk(crate::ntfs::testing::empty_image());
    let fs = NtfsFileSystem::from_volume(Arc::new(Open(untouched.clone()))).unwrap();
    untouched.lost.store(true, Ordering::SeqCst);
    assert_eq!(fs.mark_dirty_after_loss(), None);
    assert_eq!(untouched.unsynced.load(Ordering::SeqCst), 0, "untouched volume written to");

    let dirty = disk(crate::ntfs::testing::dirty_image());
    let ro = NtfsFileSystem::from_volume(Arc::new(Open(dirty.clone()))).unwrap();
    assert!(!ro.writable());
    dirty.lost.store(true, Ordering::SeqCst);
    assert_eq!(ro.mark_dirty_after_loss(), None);
    assert_eq!(dirty.unsynced.load(Ordering::SeqCst), 0, "read-only volume written to");
}

#[test]
fn an_ntfs_volume_whose_dirty_mark_cannot_be_written_reports_once_and_stops() {
    let disk = disk(crate::ntfs::testing::empty_image());
    let fs = NtfsFileSystem::from_volume(Arc::new(Open(disk.clone()))).unwrap();
    fs.write_file("/a.txt", b"a").unwrap();
    disk.lost.store(true, Ordering::SeqCst);
    disk.fail_writes.store(true, Ordering::SeqCst);
    assert!(matches!(fs.mark_dirty_after_loss(), Some(Err(_))));
    assert_eq!(fs.mark_dirty_after_loss(), None, "reported twice while still failing");
    // Even if the disk takes writes again, no new file change is allowed,
    // and shutdown can still finish writing the dirty mark.
    disk.fail_writes.store(false, Ordering::SeqCst);
    assert!(fs.write_file("/b.txt", b"b").is_err(), "written after loss");
    assert_eq!(fs.mark_dirty_after_loss(), Some(Ok(())));
    assert!(!NtfsFileSystem::from_volume(Arc::new(MemoryVolume::new(disk.image.image()))).unwrap().writable());
}
