//! The kernel's Bluetooth host, its pure parts (baremetal/src/bluetooth:
//! HCI and its USB framing, L2CAP, SMP and its crypto, SDP, GATT, HID
//! reports, the key store, vendor firmware files, the host itself), tested
//! here on the host with hand-built packet traces: the kernel crate itself
//! only builds for bare metal. Their unit tests are in each file.
//!
//! The files name each other `super::` (their `bluetooth` module, here the
//! crate) and the USB parts `crate::usb::`.

#![allow(dead_code)]

extern crate alloc;

pub use otw_vm::platform::bluetooth::{Address, DeviceKind, DeviceStatus, Prompt, Request, Status};

#[path = "../baremetal/src/usb/class.rs"]
mod class;
#[path = "../baremetal/src/usb/descriptor.rs"]
mod descriptor;
#[path = "../baremetal/src/usb/hid.rs"]
mod hid;

mod usb {
    pub(crate) use super::{class, hid};
}

#[path = "../baremetal/src/bluetooth/crypto.rs"]
mod crypto;
#[path = "../baremetal/src/bluetooth/firmware.rs"]
mod firmware;
#[path = "../baremetal/src/bluetooth/gatt.rs"]
mod gatt;
#[path = "../baremetal/src/bluetooth/hci.rs"]
mod hci;
#[path = "../baremetal/src/bluetooth/hidp.rs"]
mod hidp;
#[path = "../baremetal/src/bluetooth/host.rs"]
mod host;
#[path = "../baremetal/src/bluetooth/keys.rs"]
mod keys;
#[path = "../baremetal/src/bluetooth/l2cap.rs"]
mod l2cap;
#[path = "../baremetal/src/bluetooth/sdp.rs"]
mod sdp;
#[path = "../baremetal/src/bluetooth/smp.rs"]
mod smp;
