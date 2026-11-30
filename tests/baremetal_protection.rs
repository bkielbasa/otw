//! The kernel's page and privilege rules (`baremetal/src/protection.rs`),
//! tested here on the host: the kernel crate itself only builds for bare
//! metal. The unit tests are in the file.

#![allow(dead_code)]

#[path = "../baremetal/src/protection.rs"]
mod protection;
