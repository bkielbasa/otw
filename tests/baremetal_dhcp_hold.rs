//! When a card may ask DHCP for a lease (`baremetal/src/dhcp_hold.rs`),
//! tested here on the host: the kernel crate itself only builds for bare
//! metal. The unit tests are in the file.

#[path = "../baremetal/src/dhcp_hold.rs"]
mod dhcp_hold;
