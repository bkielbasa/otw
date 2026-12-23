//! The Intel driver's descriptors, receive ring length and missed-frame
//! counters (`baremetal/src/intel_ring.rs`, #1767), drained through the
//! shared receive ring (`baremetal/src/rx_ring.rs`), tested here on the
//! host: the kernel crate itself only builds for bare metal. The unit
//! tests are in the files.

extern crate alloc;

#[allow(dead_code)]
#[path = "../baremetal/src/intel_ring.rs"]
mod intel_ring;
#[allow(dead_code)]
#[path = "../baremetal/src/rx_ring.rs"]
mod rx_ring;
