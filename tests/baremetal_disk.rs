//! When the kernel flushes a disk's write cache (`lazy_flush`) and what it
//! remembers of a write or flush that failed (`write_errors`), and which
//! disk it takes as the one it was started from (`boot_disk`), and what a
//! SATA disk says of itself (`ata_identify`), and what the NVMe and
//! SATA drivers do with a command that does not complete in time
//! (`nvme_core`, `ahci_port`), tested here on the host: the kernel crate
//! itself only builds for bare metal. The unit tests are in the files, or
//! beside them.

extern crate alloc;

#[path = "../baremetal/src/ata_identify.rs"]
mod ata_identify;

#[path = "../baremetal/src/lazy_flush.rs"]
mod lazy_flush;
#[path = "../baremetal/src/boot_disk.rs"]
mod boot_disk;
#[path = "../baremetal/src/write_errors.rs"]
mod write_errors;

#[path = "../baremetal/src/disk_device.rs"]
mod disk_device;
#[path = "../baremetal/src/ahci_port.rs"]
mod ahci_port;
#[path = "../baremetal/src/nvme_core.rs"]
mod nvme_core;
