//! The Realtek driver's receive descriptors, status and tally counters and
//! its settings by chip version (`baremetal/src/realtek_ring.rs`, #1757),
//! and the receive ring's drain they share with the Intel driver
//! (`baremetal/src/rx_ring.rs`, #1767), tested here on the host: the
//! kernel crate itself only builds for bare metal. The unit tests are in
//! the files.

extern crate alloc;

#[allow(dead_code)]
#[path = "../baremetal/src/realtek_ring.rs"]
mod realtek_ring;
#[allow(dead_code)]
#[path = "../baremetal/src/rx_ring.rs"]
mod rx_ring;
