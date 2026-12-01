//! When a disk that was written to has its write cache flushed: not after
//! every write (a file made, written, deleted or renamed on drive C:), but
//! once a short while after the first write not yet flushed, as Windows'
//! lazy writer does. Each flush makes the disk (QEMU: the host's file)
//! write out its cache, milliseconds the writing program waited holding
//! its process's lock: Firefox's first run stores hundreds of small files
//! (its remote settings' IndexedDB) and its other threads, the one taking
//! keys among them, waited for that lock (#79). Everything is flushed
//! before the machine is turned off or restarted (`disk::flush_all`).

use core::sync::atomic::{AtomicU64, Ordering};

/// How long written data may stay in a disk's cache, in microseconds.
pub const PERIOD_US: u64 = 1_000_000;

/// Whether a disk has writes not yet flushed, and since when.
#[derive(Default)]
pub struct LazyFlush {
    /// When the first write not yet flushed was made, plus one (0: none).
    since: AtomicU64,
}

impl LazyFlush {
    pub const fn new() -> Self {
        Self { since: AtomicU64::new(0) }
    }

    /// The disk was written to at `now_us` (a flush was asked for).
    pub fn wrote(&self, now_us: u64) {
        let _ = self.since.compare_exchange(0, now_us + 1, Ordering::SeqCst, Ordering::SeqCst);
    }

    /// Whether it should be flushed at `now_us`: it has writes not yet
    /// flushed, made [`PERIOD_US`] ago or more.
    pub fn due(&self, now_us: u64) -> bool {
        let since = self.since.load(Ordering::SeqCst);
        since != 0 && now_us + 1 >= since + PERIOD_US
    }

    /// It is about to be flushed: returns whether there was anything to.
    /// (A write made meanwhile is flushed then, or by the next flush.)
    pub fn take(&self) -> bool {
        self.since.swap(0, Ordering::SeqCst) != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_is_flushed_a_while_later_not_at_once() {
        let flush = LazyFlush::new();
        assert!(!flush.due(5_000_000), "nothing written: nothing to flush");
        flush.wrote(1_000);
        assert!(!flush.due(1_000), "not after each write");
        assert!(!flush.due(1_000 + PERIOD_US - 1));
        assert!(flush.due(1_000 + PERIOD_US));
        assert!(flush.take());
        assert!(!flush.due(10 * PERIOD_US), "flushed: clean again");
        assert!(!flush.take());
    }

    #[test]
    fn later_writes_do_not_put_the_flush_off() {
        // A program writing all the time (Firefox storing hundreds of
        // files) still has its writes flushed within the period.
        let flush = LazyFlush::new();
        flush.wrote(0);
        for at in (0..PERIOD_US).step_by(1000) {
            flush.wrote(at);
        }
        assert!(flush.due(PERIOD_US));
    }
}
