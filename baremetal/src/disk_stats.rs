//! What the disk costs (#1785): files read whole and written back whole,
//! and the reads, writes and flushes that reached the disk, each counted
//! with its bytes and time since the start. Shown on Settings' About page
//! ("Disk activity") and in the profile report, so that a photo of a slow
//! machine booted from a USB stick says how much its programs' files cost.
//! Pure: the clock is read by the callers.

use alloc::string::String;
use core::sync::atomic::{AtomicU64, Ordering};

/// Things done, their bytes and time (microseconds), and the longest one
/// (its time and bytes).
pub struct Counter {
    count: AtomicU64,
    bytes: AtomicU64,
    us: AtomicU64,
    worst_us: AtomicU64,
    worst_bytes: AtomicU64,
}

/// A counter's totals.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub count: u64,
    pub bytes: u64,
    pub us: u64,
    pub worst_us: u64,
    pub worst_bytes: u64,
}

impl Counter {
    pub const fn new() -> Self {
        Self { count: AtomicU64::new(0), bytes: AtomicU64::new(0), us: AtomicU64::new(0), worst_us: AtomicU64::new(0), worst_bytes: AtomicU64::new(0) }
    }

    /// One more, of `bytes` that took `us`.
    pub fn add(&self, bytes: u64, us: u64) {
        self.count.fetch_add(1, Ordering::Relaxed);
        self.bytes.fetch_add(bytes, Ordering::Relaxed);
        self.us.fetch_add(us, Ordering::Relaxed);
        // (The longest's bytes go with it; two at once may mix them, which
        // a photo's numbers can bear.)
        if self.worst_us.fetch_max(us, Ordering::Relaxed) < us {
            self.worst_bytes.store(bytes, Ordering::Relaxed);
        }
    }

    pub fn totals(&self) -> Totals {
        Totals {
            count: self.count.load(Ordering::Relaxed),
            bytes: self.bytes.load(Ordering::Relaxed),
            us: self.us.load(Ordering::Relaxed),
            worst_us: self.worst_us.load(Ordering::Relaxed),
            worst_bytes: self.worst_bytes.load(Ordering::Relaxed),
        }
    }
}

impl Default for Counter {
    fn default() -> Self {
        Self::new()
    }
}

/// Files read whole from a drive (the loader's DLLs, a file copied; an
/// open handle reads parts, `PART_READS`).
pub static FILE_READS: Counter = Counter::new();
/// Files written back whole to a drive (each flush and last close of a
/// file changed writes all of it again).
pub static FILE_WRITES: Counter = Counter::new();
/// Reads that reached the disk (the partition cache's misses).
pub static DISK_READS: Counter = Counter::new();
/// Writes that reached the disk.
pub static DISK_WRITES: Counter = Counter::new();
/// The disk's own cache flushed to its medium.
pub static FLUSHES: Counter = Counter::new();
/// Parts of open files read from a drive (#1806: what a handle reads).
pub static PART_READS: Counter = Counter::new();
/// Open files written back in parts (#1806: what handles changed, its
/// bytes).
pub static PART_WRITES: Counter = Counter::new();

/// All seven, in the order above.
pub fn all() -> [Totals; 7] {
    [FILE_READS.totals(), FILE_WRITES.totals(), DISK_READS.totals(), DISK_WRITES.totals(), FLUSHES.totals(), PART_READS.totals(), PART_WRITES.totals()]
}

/// Bytes as MB with one decimal.
fn mb(bytes: u64) -> String {
    let tenths = (bytes * 10 + 524_288) / 1_048_576;
    alloc::format!("{}.{} MB", tenths / 10, tenths % 10)
}

/// Microseconds as seconds with one decimal, or milliseconds under one.
fn time(us: u64) -> String {
    if us < 1_000_000 {
        alloc::format!("{} ms", us / 1000)
    } else {
        let tenths = (us + 50_000) / 100_000;
        alloc::format!("{}.{} s", tenths / 10, tenths % 10)
    }
}

/// MB a second, of bytes that took `us` (none for no time).
fn rate(bytes: u64, us: u64) -> String {
    if us == 0 {
        return String::from("-");
    }
    let tenths = bytes * 10 * 1_000_000 / us / 1_048_576;
    alloc::format!("{}.{} MB/s", tenths / 10, tenths % 10)
}

/// The About page's "Disk activity" text (and the profile report's line),
/// from `all()`.
pub fn describe(t: &[Totals; 7]) -> String {
    let [file_reads, file_writes, disk_reads, disk_writes, flushes, part_reads, part_writes] = t;
    let mut text = alloc::format!(
        "files read whole: {} ({} in {}); written back whole: {} ({} in {}",
        file_reads.count,
        mb(file_reads.bytes),
        time(file_reads.us),
        file_writes.count,
        mb(file_writes.bytes),
        time(file_writes.us)
    );
    if file_writes.count > 0 {
        text += &alloc::format!("; longest {} for {}", time(file_writes.worst_us), mb(file_writes.worst_bytes));
    }
    text += &alloc::format!(
        ")\nparts read: {} ({} in {}); written back in parts: {} ({} in {})",
        part_reads.count,
        mb(part_reads.bytes),
        time(part_reads.us),
        part_writes.count,
        mb(part_writes.bytes),
        time(part_writes.us)
    );
    text += &alloc::format!(
        "\ndisk: read {} in {} ({}, {} reads), written {} in {} ({}, {} writes), {} flushes in {}",
        mb(disk_reads.bytes),
        time(disk_reads.us),
        rate(disk_reads.bytes, disk_reads.us),
        disk_reads.count,
        mb(disk_writes.bytes),
        time(disk_writes.us),
        rate(disk_writes.bytes, disk_writes.us),
        disk_writes.count,
        flushes.count,
        time(flushes.us)
    );
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_counter_sums_and_keeps_the_longest() {
        let c = Counter::new();
        c.add(4096, 300);
        c.add(10 << 20, 900_000);
        c.add(512, 20);
        assert_eq!(c.totals(), Totals { count: 3, bytes: 4096 + (10 << 20) + 512, us: 900_320, worst_us: 900_000, worst_bytes: 10 << 20 });
    }

    #[test]
    fn the_text_says_counts_sizes_times_and_rates() {
        let t = [
            Totals { count: 120, bytes: 52 << 20, us: 2_340_000, ..Totals::default() },
            Totals { count: 37, bytes: 210 << 20, us: 14_000_000, worst_us: 1_250_000, worst_bytes: 12 << 20 },
            Totals { count: 900, bytes: 60 << 20, us: 3_000_000, ..Totals::default() },
            Totals { count: 4000, bytes: 220 << 20, us: 11_000_000, ..Totals::default() },
            Totals { count: 12, bytes: 0, us: 450_000, ..Totals::default() },
            Totals { count: 5000, bytes: 40 << 20, us: 1_500_000, ..Totals::default() },
            Totals { count: 80, bytes: 3 << 20, us: 200_000, ..Totals::default() },
        ];
        assert_eq!(
            describe(&t),
            "files read whole: 120 (52.0 MB in 2.3 s); written back whole: 37 (210.0 MB in 14.0 s; longest 1.3 s for 12.0 MB)\n\
             parts read: 5000 (40.0 MB in 1.5 s); written back in parts: 80 (3.0 MB in 200 ms)\n\
             disk: read 60.0 MB in 3.0 s (20.0 MB/s, 900 reads), written 220.0 MB in 11.0 s (20.0 MB/s, 4000 writes), 12 flushes in 450 ms"
        );
    }

    #[test]
    fn nothing_yet_reads_as_zeros() {
        assert_eq!(
            describe(&[Totals::default(); 7]),
            "files read whole: 0 (0.0 MB in 0 ms); written back whole: 0 (0.0 MB in 0 ms)\n\
             parts read: 0 (0.0 MB in 0 ms); written back in parts: 0 (0.0 MB in 0 ms)\n\
             disk: read 0.0 MB in 0 ms (-, 0 reads), written 0.0 MB in 0 ms (-, 0 writes), 0 flushes in 0 ms"
        );
    }
}
