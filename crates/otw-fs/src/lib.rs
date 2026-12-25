//! What OTW keeps on and reads from disks and devices, below the kernel
//! and the Win32 layers (#404): the file systems (FAT32, NTFS, one
//! interface over both), Deflate and ZIP, the ACPI tables and their AML,
//! sound formats and the mixer, and the updater of OTW's own parts. It
//! uses nothing of OTW but `otw-platform`.
//!
//! `otw-vm` re-exports each module where it was (`otw_vm::fat32`,
//! `crate::update`, ...), so no code above changed its paths.

#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;
// `format!`, `vec!`, ... and without std `eprintln!` and the like: the
// macros `otw-platform` exports at its root.
#[allow(unused_imports)]
#[macro_use]
extern crate otw_platform as otw_platform_macros;

/// What OTW needs from the system it runs on; every module names it `std`.
pub use ::otw_platform as platform;

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// ACPI: the power hardware's tables and an AML interpreter for them.
pub mod acpi;
/// Deflate, CRC-32 and ZIP files.
pub mod archive;
/// Sound: the mixer of every program's streams, sample formats, WAV
/// files, and the HD Audio codec commands the kernel's driver sends.
pub mod audio;
/// Read-only FAT32 disk image reader.
pub mod fat32;
/// A drive's file system, FAT32 or NTFS, behind one interface.
pub mod filesystem;
/// Installing OTW onto a computer's disk: what a disk holds, the plan,
/// the copy (#15).
pub mod install;
/// NTFS volumes: read, and written when that is safe.
pub mod ntfs;
/// Updates of OTW's own parts from its releases: the signed manifest, the
/// kernel's staging and rollback, when to look.
pub mod update;

/// The tests run on a heap that, like the bare-metal kernel's, refuses a
/// block too large to give, and counts a thread's allocations (#348).
#[cfg(test)]
#[global_allocator]
static TEST_HEAP: otw_platform::sized::TestHeap = otw_platform::sized::TestHeap;

/// Test support: a file under the repository's `binaries/`, or `None`
/// (with a note) when it is not in the checkout.
#[cfg(test)]
pub(crate) fn test_binary(path: &str) -> Option<Vec<u8>> {
    let full = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../binaries")
        .join(path);
    match std::fs::read(&full) {
        Ok(bytes) => Some(bytes),
        Err(_) => {
            eprintln!("skipping: missing binaries/{path} (see the README)");
            None
        }
    }
}
