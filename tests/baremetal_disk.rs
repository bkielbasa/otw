//! When the kernel flushes a disk's write cache (`lazy_flush`), tested here
//! on the host: the kernel crate itself only builds for bare metal. The
//! unit tests are in the file.

#[path = "../baremetal/src/lazy_flush.rs"]
mod lazy_flush;
