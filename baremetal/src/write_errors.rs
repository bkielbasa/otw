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
}
