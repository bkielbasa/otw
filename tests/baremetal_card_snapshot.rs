//! The card's status as the desktop reads it without waiting for the
//! stack (`baremetal/src/card_snapshot.rs`, #1778), tested here on the
//! host: the kernel crate itself only builds for bare metal. The unit
//! tests are in the file.

#[allow(dead_code)]
#[path = "../baremetal/src/card_snapshot.rs"]
mod card_snapshot;
