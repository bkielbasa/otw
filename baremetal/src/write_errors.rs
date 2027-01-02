//! What was written to a volume and may not be on its disk (#2872). A
//! write that failed is told to who made it; but the volume is no longer
//! known to be whole, and must not be marked as put away properly when the
//! machine goes off. A disk is flushed by the lazy writer (`lazy_flush`), a
//! while after the writes: when that fails nobody waits for it, so the next
//! one who asks for a flush of a volume on it (a program's
//! FlushFileBuffers) is told, though his own worked: a disk may drop what
//! it could not write, and the next flush then has nothing to complain of.
//!
//! Pure: tested on the host (tests/baremetal_disk.rs).

use alloc::string::String;
use alloc::sync::Arc;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// A disk's flushes that failed since the kernel started.
#[derive(Default)]
pub struct DiskErrors(AtomicU32);

impl DiskErrors {
    pub fn flush_failed(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }

    fn flushes(&self) -> u32 {
        self.0.load(Ordering::SeqCst)
    }
}

/// What failed of a volume's, since it was opened.
pub struct VolumeErrors {
    disk: Arc<DiskErrors>,
    /// The disk's failed flushes when the volume was opened, and when one
    /// who flushed it was last told.
    opened: u32,
    told: AtomicU32,
    write: AtomicBool,
}

impl VolumeErrors {
    pub fn new(disk: Arc<DiskErrors>) -> Self {
        let opened = disk.flushes();
        Self { disk, opened, told: AtomicU32::new(opened), write: AtomicBool::new(false) }
    }

    /// A write failed: whether it is the first.
    pub fn write_failed(&self) -> bool {
        !self.write.swap(true, Ordering::SeqCst)
    }

    /// Whether something written may not be on the disk.
    pub fn lost(&self) -> bool {
        self.write.load(Ordering::SeqCst) || self.disk.flushes() != self.opened
    }

    /// The volume was flushed for one who waits, as `flushed`: what he is
    /// told. A failure is the disk's other volumes' too; one from before
    /// that nobody was told of is told now, once.
    pub fn flushed(&self, flushed: Result<(), &'static str>) -> Result<(), &'static str> {
        if flushed.is_err() {
            self.disk.flush_failed();
        }
        let now = self.disk.flushes();
        let untold = self.told.swap(now, Ordering::SeqCst) != now;
        flushed?;
        if untold {
            return Err("the disk could not be flushed a while ago: what was written may be lost");
        }
        Ok(())
    }
}

/// A lazy flush of `disk_name` ran as `flushed`: when it failed, remember
/// the loss, mark the disk's NTFS drives dirty as far as it still takes
/// writes (`flush` pushes the mark out), and give the lines for the log.
pub fn after_lazy_flush(
    disk_name: &str,
    errors: &DiskErrors,
    drives: &[(u8, otw_vm::ntfs::NtfsFileSystem)],
    flushed: Result<(), &'static str>,
    flush: impl FnOnce() -> Result<(), &'static str>,
    mut log: impl FnMut(String),
) {
    if let Err(error) = flushed {
        errors.flush_failed();
        log(alloc::format!("OTW kernel: disk {disk_name} cannot be flushed: {error}"));
        mark_ntfs_dirty(drives, flush, &mut log);
    }
}

/// Put `disk_name` away at shutdown: flush it, and if that failed or an
/// earlier write or flush did, mark its NTFS drives dirty as far as it
/// still takes writes.
pub fn put_disk_away(
    disk_name: &str,
    errors: &DiskErrors,
    drives: &[(u8, otw_vm::ntfs::NtfsFileSystem)],
    mut flush: impl FnMut() -> Result<(), &'static str>,
    mut log: impl FnMut(String),
) {
    match flush() {
        Ok(()) => log(alloc::format!("OTW kernel: disk {disk_name} flushed")),
        Err(error) => {
            errors.flush_failed();
            log(alloc::format!("OTW kernel: disk {disk_name} cannot be flushed: {error}"));
        }
    }
    mark_ntfs_dirty(drives, || flush(), &mut log);
}

fn mark_ntfs_dirty(
    drives: &[(u8, otw_vm::ntfs::NtfsFileSystem)],
    flush: impl FnOnce() -> Result<(), &'static str>,
    log: &mut impl FnMut(String),
) {
    let mut wrote = false;
    for (letter, fs) in drives {
        match fs.mark_dirty_after_loss() {
            Some(Ok(())) => {
                wrote = true;
                log(alloc::format!("OTW kernel: drive {}: marked dirty", *letter as char));
            }
            Some(Err(error)) => {
                wrote = true;
                log(alloc::format!("OTW kernel: drive {}: cannot be marked dirty: {error}", *letter as char));
            }
            None => {}
        }
    }
    if wrote {
        let _ = flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_write_stays_known_to_its_volume_alone() {
        let disk = Arc::new(DiskErrors::default());
        let (volume, other) = (VolumeErrors::new(disk.clone()), VolumeErrors::new(disk));
        assert!(!volume.lost());
        assert!(volume.write_failed());
        assert!(!volume.write_failed(), "not the first");
        assert_eq!(volume.flushed(Ok(())), Ok(()), "its writer was told");
        assert!(volume.lost() && !other.lost());
    }

    #[test]
    fn a_lazy_flush_that_failed_is_told_to_each_volume_once_and_stays_known() {
        let disk = Arc::new(DiskErrors::default());
        let (volume, other) = (VolumeErrors::new(disk.clone()), VolumeErrors::new(disk.clone()));
        disk.flush_failed();
        assert!(volume.lost() && other.lost());
        assert!(volume.flushed(Ok(())).is_err());
        assert_eq!(volume.flushed(Ok(())), Ok(()), "told");
        assert!(other.flushed(Ok(())).is_err());
        assert!(volume.lost(), "a flush that works does not bring it back");
        // A volume opened after it has lost nothing.
        let later = VolumeErrors::new(disk);
        assert!(!later.lost());
        assert_eq!(later.flushed(Ok(())), Ok(()));
    }

    #[test]
    fn a_flush_that_failed_is_told_as_it_was_and_to_the_other_volumes() {
        let disk = Arc::new(DiskErrors::default());
        let (volume, other) = (VolumeErrors::new(disk.clone()), VolumeErrors::new(disk));
        assert_eq!(volume.flushed(Err("why")), Err("why"));
        assert_eq!(volume.flushed(Ok(())), Ok(()), "not told twice");
        assert!(volume.lost() && other.lost());
        assert!(other.flushed(Ok(())).is_err());
    }

    struct FakeDisk {
        errors: Arc<DiskErrors>,
        fail_writes: AtomicBool,
        fail_flush: AtomicU32,
        flushes: AtomicU32,
        unsynced: AtomicU32,
    }

    impl FakeDisk {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                errors: Arc::new(DiskErrors::default()),
                fail_writes: AtomicBool::new(false),
                fail_flush: AtomicU32::new(0),
                flushes: AtomicU32::new(0),
                unsynced: AtomicU32::new(0),
            })
        }

        fn flush(&self) -> Result<(), &'static str> {
            let n = self.flushes.fetch_add(1, Ordering::SeqCst) + 1;
            let fail = self.fail_flush.load(Ordering::SeqCst);
            if fail == u32::MAX || fail == n {
                return Err("controller timeout");
            }
            self.unsynced.store(0, Ordering::SeqCst);
            Ok(())
        }
    }

    struct FakePartition {
        disk: Arc<FakeDisk>,
        image: Arc<otw_vm::fat32::MemoryVolume>,
        errors: VolumeErrors,
    }

    impl otw_vm::fat32::Volume for FakePartition {
        fn size(&self) -> u64 {
            self.image.size()
        }
        fn read_at(&self, offset: u64, buffer: &mut [u8]) -> Result<(), otw_vm::fat32::Fat32Error> {
            self.image.read_at(offset, buffer)
        }
        fn writable(&self) -> bool {
            true
        }
        fn write_at(&self, offset: u64, data: &[u8]) -> Result<(), otw_vm::fat32::Fat32Error> {
            if self.disk.fail_writes.load(Ordering::SeqCst) {
                self.errors.write_failed();
                return Err(otw_vm::fat32::Fat32Error::Io("media write protected"));
            }
            self.disk.unsynced.fetch_add(data.len() as u32, Ordering::SeqCst);
            self.image.write_at(offset, data)
        }
        fn sync(&self) -> Result<(), otw_vm::fat32::Fat32Error> {
            self.errors.flushed(self.disk.flush()).map_err(otw_vm::fat32::Fat32Error::Io)
        }
        fn lost_writes(&self) -> bool {
            self.errors.lost()
        }
    }

    fn mount_ntfs(disk: &Arc<FakeDisk>, bytes: alloc::vec::Vec<u8>) -> (Arc<otw_vm::fat32::MemoryVolume>, otw_vm::ntfs::NtfsFileSystem) {
        let image = Arc::new(otw_vm::fat32::MemoryVolume::new(bytes));
        let partition = FakePartition {
            disk: disk.clone(),
            image: image.clone(),
            errors: VolumeErrors::new(disk.errors.clone()),
        };
        let gate = otw_vm::install::release::Gate::new();
        let cached = otw_vm::fat32::CachedVolume::new(otw_vm::install::release::Gated::new(partition, gate), 512, |_| 1 << 20);
        let fs = otw_vm::ntfs::NtfsFileSystem::from_volume(Arc::new(cached)).unwrap();
        (image, fs)
    }

    fn is_dirty_on_disk(image: &otw_vm::fat32::MemoryVolume) -> bool {
        let reopened = otw_vm::ntfs::NtfsFileSystem::from_volume(Arc::new(otw_vm::fat32::MemoryVolume::new(image.image()))).unwrap();
        let dirty = reopened.volume_flags() & otw_vm::ntfs::VOLUME_DIRTY != 0;
        assert_eq!(!reopened.writable(), dirty);
        dirty
    }

    #[test]
    fn a_failed_lazy_flush_marks_written_ntfs_drives_dirty_and_logs_them() {
        let disk = FakeDisk::new();
        let c_img = Arc::new(otw_vm::fat32::MemoryVolume::new(otw_vm::fat32::format(40 * 2048, 1, "OTW-C")));
        let c_part = FakePartition { disk: disk.clone(), image: c_img.clone(), errors: VolumeErrors::new(disk.errors.clone()) };
        let drive_c = otw_vm::fat32::Fat32FileSystem::from_volume(Arc::new(c_part)).unwrap();
        drive_c.mark_clean(false).unwrap();
        drive_c.write_file("/c.txt", b"c").unwrap();

        let (d_img, d_fs) = mount_ntfs(&disk, otw_vm::ntfs::testing::empty_image());
        let (e_img, e_fs) = mount_ntfs(&disk, otw_vm::ntfs::testing::empty_image());
        let (_, f_ro) = mount_ntfs(&disk, otw_vm::ntfs::testing::dirty_image());
        let drives = alloc::vec![(b'D', d_fs.clone()), (b'E', e_fs), (b'F', f_ro)];

        // Drive D: changes and finishes (marked clean before lazy flush); E: is untouched.
        d_fs.write_file("/last.txt", b"payload").unwrap();
        assert!(!is_dirty_on_disk(&d_img));

        // The lazy flush fails (flush #1 fails; flush #2 for the dirty mark works).
        disk.fail_flush.store(1, Ordering::SeqCst);
        let mut logs = alloc::vec::Vec::new();
        let flushed = disk.flush();
        after_lazy_flush("nvme0", &disk.errors, &drives, flushed, || disk.flush(), |line| logs.push(line));

        assert!(is_dirty_on_disk(&d_img), "D: stayed marked clean after lazy flush failed");
        assert!(!is_dirty_on_disk(&e_img), "untouched E: was dirtied");
        assert_eq!(disk.unsynced.load(Ordering::SeqCst), 0, "dirty mark was not flushed out");
        assert_eq!(
            logs,
            alloc::vec![
                String::from("OTW kernel: disk nvme0 cannot be flushed: controller timeout"),
                String::from("OTW kernel: drive D: marked dirty"),
            ]
        );

        // Drive C: (FAT32) refuses its clean mark at shutdown; D: is not logged twice.
        assert!(drive_c.mark_clean(true).is_err());
        assert!(!otw_vm::fat32::Fat32FileSystem::from_volume(Arc::new(c_img.image())).unwrap().cleanly_shut_down().unwrap());
        logs.clear();
        put_disk_away("nvme0", &disk.errors, &drives, || disk.flush(), |line| logs.push(line));
        assert_eq!(logs, alloc::vec![String::from("OTW kernel: disk nvme0 flushed")]);
    }

    #[test]
    fn shutdown_marks_ntfs_drives_dirty_when_flush_fails_or_writes_were_lost() {
        // 1. Shutdown's own flush fails (lazy flush had not run yet).
        let disk = FakeDisk::new();
        let (d_img, d_fs) = mount_ntfs(&disk, otw_vm::ntfs::testing::empty_image());
        let drives = alloc::vec![(b'D', d_fs.clone())];
        d_fs.write_file("/copy.txt", b"data").unwrap();
        assert!(!is_dirty_on_disk(&d_img));

        disk.fail_flush.store(1, Ordering::SeqCst);
        let mut logs = alloc::vec::Vec::new();
        put_disk_away("usb0", &disk.errors, &drives, || disk.flush(), |line| logs.push(line));

        assert!(is_dirty_on_disk(&d_img));
        assert_eq!(disk.unsynced.load(Ordering::SeqCst), 0);
        assert_eq!(
            logs,
            alloc::vec![
                String::from("OTW kernel: disk usb0 cannot be flushed: controller timeout"),
                String::from("OTW kernel: drive D: marked dirty"),
            ]
        );

        // 2. An earlier sync failed, then shutdown's flush succeeds: D: is still marked dirty.
        let disk = FakeDisk::new();
        let (d_img, d_fs) = mount_ntfs(&disk, otw_vm::ntfs::testing::empty_image());
        let drives = alloc::vec![(b'D', d_fs.clone())];
        d_fs.write_file("/copy.txt", b"data").unwrap();
        disk.errors.flush_failed();
        let mut logs = alloc::vec::Vec::new();
        put_disk_away("sata0", &disk.errors, &drives, || disk.flush(), |line| logs.push(line));

        assert!(is_dirty_on_disk(&d_img));
        assert_eq!(disk.unsynced.load(Ordering::SeqCst), 0);
        assert_eq!(
            logs,
            alloc::vec![
                String::from("OTW kernel: disk sata0 flushed"),
                String::from("OTW kernel: drive D: marked dirty"),
            ]
        );

        // 3. The disk refuses the dirty-mark write too: logged cleanly, no panic.
        let disk = FakeDisk::new();
        let (_, d_fs) = mount_ntfs(&disk, otw_vm::ntfs::testing::empty_image());
        let drives = alloc::vec![(b'D', d_fs.clone())];
        d_fs.write_file("/copy.txt", b"data").unwrap();
        disk.fail_flush.store(u32::MAX, Ordering::SeqCst);
        disk.fail_writes.store(true, Ordering::SeqCst);
        let mut logs = alloc::vec::Vec::new();
        put_disk_away("usb1", &disk.errors, &drives, || disk.flush(), |line| logs.push(line));

        assert_eq!(
            logs,
            alloc::vec![
                String::from("OTW kernel: disk usb1 cannot be flushed: controller timeout"),
                String::from("OTW kernel: drive D: cannot be marked dirty: disk error: media write protected"),
            ]
        );
    }
}
