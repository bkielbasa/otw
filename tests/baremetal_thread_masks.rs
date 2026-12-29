//! Which CPUs the scheduler runs a program's threads on
//! (`baremetal/src/thread_masks.rs`, #2588), tested here on the host: the
//! kernel crate itself only builds for bare metal. The unit tests are in
//! the file.

extern crate alloc;

#[path = "../baremetal/src/thread_masks.rs"]
mod thread_masks;
