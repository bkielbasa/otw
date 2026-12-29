//! Installing OTW onto a computer's disk from the system that runs (a USB
//! stick's), #15: what a disk holds ([`gpt`]) and what an install would
//! do to it ([`plan`]), decided before anything is written; then the
//! install itself ([`run`]): the new partitions formatted ([`mkfs`]), the
//! running system copied and read back ([`copy`]), the partition table
//! last — every write through the guards of [`volume`]. What a power cut
//! leaves of that table is known again in [`half`]. Drives of the
//! running system on a disk to be erased whole are closed first
//! ([`release`]). How the installed system is started is in [`boot`];
//! the firmware's boot entry for it, written by the next kernel to
//! start, in [`boot_entry`].
//!
//! Everything here is plain logic over a [`device::BlockDevice`]: the
//! kernel's disks on a computer, disks in memory in the tests.
//! `docs/install.md` says what the user sees and what is guarded.

pub mod boot;
pub mod boot_entry;
pub mod copy;
pub mod device;
pub mod gpt;
pub mod half;
pub mod mkfs;
pub mod plan;
pub mod release;
pub mod run;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod volume;

#[cfg(test)]
mod boot_entry_tests;
#[cfg(test)]
mod boot_tests;
#[cfg(test)]
mod gpt_tests;
#[cfg(test)]
mod half_tests;
#[cfg(test)]
mod plan_tests;
#[cfg(test)]
mod release_tests;
#[cfg(test)]
mod run_tests;
