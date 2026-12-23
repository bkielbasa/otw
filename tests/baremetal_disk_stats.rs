//! What the disk costs: files read and written back whole, the disk's
//! reads, writes and flushes, and the About page's text of them
//! (`baremetal/src/disk_stats.rs`, #1785), tested here on the host: the
//! kernel crate itself only builds for bare metal. The unit tests are in
//! the file.

extern crate alloc;

#[allow(dead_code)]
#[path = "../baremetal/src/disk_stats.rs"]
mod disk_stats;
