//! The kernel's input decoding that does not touch the hardware (PS/2
//! mouse packets, keys and lock keys), tested here on the host: the kernel crate itself only
//! builds for bare metal. The unit tests are in each file.

#![allow(dead_code)]

extern crate alloc;

#[path = "../baremetal/src/ps2mouse.rs"]
mod ps2mouse;
#[path = "../baremetal/src/keymap.rs"]
mod keymap;
