//! The Realtek driver's receive ring, status and tally counters and its
//! settings by chip version (`baremetal/src/realtek_ring.rs`, #1757),
//! tested here on the host: the kernel crate itself only builds for bare
//! metal. The unit tests are in the file.

extern crate alloc;

#[allow(dead_code)]
#[path = "../baremetal/src/realtek_ring.rs"]
mod realtek_ring;
