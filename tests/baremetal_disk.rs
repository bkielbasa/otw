//! When the kernel flushes a disk's write cache (`lazy_flush`), and which
//! disk it takes as the one it was started from (`boot_disk`), and what a
//! SATA disk says of itself (`ata_identify`), and what the NVMe driver
//! does with a command that does not complete in time (`nvme_core`),
//! tested here on the host: the kernel crate itself only builds for bare
//! metal. The unit tests are in the files, or beside them.

extern crate alloc;

#[path = "../baremetal/src/ata_identify.rs"]
mod ata_identify;

#[path = "../baremetal/src/lazy_flush.rs"]
mod lazy_flush;
#[path = "../baremetal/src/boot_disk.rs"]
mod boot_disk;

#[path = "../baremetal/src/disk_device.rs"]
mod disk_device;
#[path = "../baremetal/src/nvme_core.rs"]
mod nvme_core;
