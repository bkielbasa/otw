//! Installing OTW onto a computer's disk from the system that runs (a USB
//! stick's), #15: what a disk holds ([`gpt`]) and what an install would
//! do to it ([`plan`]), decided before anything is written.
//!
//! Everything here is plain logic over a [`device::BlockDevice`]: the
//! kernel's disks on a computer, disks in memory in the tests.
//! `docs/install.md` says what the user sees and what is guarded.

pub mod device;
pub mod gpt;
pub mod plan;
#[cfg(any(test, feature = "testing"))]
pub mod testing;

#[cfg(test)]
mod gpt_tests;
#[cfg(test)]
mod plan_tests;
