//! Which threads a DLL loaded at run time gives its static TLS
//! (`baremetal/src/tls_threads.rs`), tested here on the host: the kernel
//! crate itself only builds for bare metal. The unit tests are in the file.

extern crate alloc;

#[path = "../baremetal/src/tls_threads.rs"]
mod tls_threads;
