//! The kernel's USB stack, its pure parts (baremetal/src/usb: descriptors,
//! TRBs and rings, xHCI's contexts and registers, HID keyboards, mice and
//! tablets, hubs, mass storage), tested here on the host: the kernel crate itself only builds
//! for bare metal. Their unit tests are in each file.

#![allow(dead_code)]

extern crate alloc;

#[path = "../baremetal/src/usb/class.rs"]
mod class;
#[path = "../baremetal/src/usb/context.rs"]
mod context;
#[path = "../baremetal/src/usb/descriptor.rs"]
mod descriptor;
#[path = "../baremetal/src/usb/hid.rs"]
mod hid;
#[path = "../baremetal/src/usb/hub.rs"]
mod hub;
#[path = "../baremetal/src/usb/storage.rs"]
mod storage;
#[path = "../baremetal/src/usb/takeback.rs"]
mod takeback;
#[path = "../baremetal/src/usb/trb.rs"]
mod trb;
#[path = "../baremetal/src/usb/uas.rs"]
mod uas;
