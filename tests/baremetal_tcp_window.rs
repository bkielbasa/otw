//! The receive windows smoltcp advertised and the segments past them
//! (`baremetal/src/tcp_window.rs`, #1755), tested here on the host: the
//! kernel crate itself only builds for bare metal. The unit tests are in
//! the file.

extern crate alloc;

#[path = "../baremetal/src/tcp_window.rs"]
mod tcp_window;
