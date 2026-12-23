//! Message-signalled interrupts' pure part (`baremetal/src/msi.rs`,
//! #1768): finding the MSI and MSI-X capabilities, the writes that turn
//! them on, the local APIC's message, and when the network task looks at
//! its card. Tested here on the host: the kernel crate itself only builds
//! for bare metal. The unit tests are in the file.

extern crate alloc;

#[allow(dead_code)]
#[path = "../baremetal/src/msi.rs"]
mod msi;
