//! The network stack's poll counters (`baremetal/src/net_stats.rs`,
//! #1757), tested here on the host: the kernel crate itself only builds
//! for bare metal. The unit tests are in the file.

extern crate alloc;

#[allow(dead_code)]
#[path = "../baremetal/src/net_stats.rs"]
mod net_stats;
