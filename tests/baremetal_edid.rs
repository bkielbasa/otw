//! The display's EDID (`baremetal/src/edid.rs`) and the boot's choice of
//! the firmware's screen mode (`baremetal/src/display_mode.rs`), #1764,
//! tested here on the host: the kernel crate itself only builds for bare
//! metal. The unit tests are in the files.

extern crate alloc;

#[allow(dead_code)]
#[path = "../baremetal/src/display_mode.rs"]
mod display_mode;
#[allow(dead_code)]
#[path = "../baremetal/src/edid.rs"]
mod edid;
