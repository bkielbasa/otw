//! The disk an install reads and writes: whole sectors, nothing else.
//! The kernel's drivers stand behind it on a computer, a disk in memory
//! in the tests ([`super::testing`]).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// A disk, by its sectors.
pub trait BlockDevice: Send + Sync {
    /// The bytes of a sector (512 or 4096).
    fn sector_size(&self) -> u32;
    /// How many sectors it has.
    fn sectors(&self) -> u64;
    /// Fill `buffer` (whole sectors) from sector `lba`.
    fn read(&self, lba: u64, buffer: &mut [u8]) -> Result<(), &'static str>;
    /// Put `data` (whole sectors) at sector `lba`.
    fn write(&self, lba: u64, data: &[u8]) -> Result<(), &'static str>;
    /// Have what was written reach the medium.
    fn flush(&self) -> Result<(), &'static str>;
}

/// Whether `count` sectors from `lba` are all on a disk of `sectors`.
pub fn within(lba: u64, count: u64, sectors: u64) -> bool {
    lba.checked_add(count).is_some_and(|end| end <= sectors)
}
