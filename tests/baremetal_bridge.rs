//! The test bridge's protocol (`baremetal/src/bridge/`, #1787): the
//! request parser, the MACs and the replay guard, the routes, the keys
//! and what it sends (the log ring, the screen's runs, the process
//! table), tested here on the host: the kernel crate itself only builds
//! for bare metal. The unit tests are in the files.

extern crate alloc;

#[allow(dead_code)]
#[path = "../baremetal/src/bridge/encode.rs"]
mod encode;
#[allow(dead_code)]
#[path = "../baremetal/src/bridge/keys.rs"]
mod keys;
#[allow(dead_code)]
#[path = "../baremetal/src/bridge/proto.rs"]
mod proto;
