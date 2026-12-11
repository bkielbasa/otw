//! How an x86_64 CPU of the bare-metal kernel finds its own index
//! (`baremetal/src/arch/x86_64/index_source.rs`), tested here on the host:
//! the kernel crate itself only builds for bare metal. The unit tests are
//! in the file.

#[path = "../baremetal/src/arch/x86_64/index_source.rs"]
#[allow(dead_code)]
mod index_source;
