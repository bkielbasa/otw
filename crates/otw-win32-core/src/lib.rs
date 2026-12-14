//! OTW's Win32 core (#405): the API DLLs every program loads (NTDLL,
//! KERNEL32, USER32, GDI32, ADVAPI32's registry and security, the CRTs,
//! COM's plumbing, shell32/shlwapi's helpers), the per-process state, and
//! the dispatch from a system call to the function that serves it. The
//! DLL families outside it (Direct3D, DirectWrite, GDI+, audio, MSI, the
//! network, ...) register with it (`win32::dlls::registry`); it never
//! names them.
//!
//! `otw-vm` re-exports it where it was (`otw_vm::win32::...`), and its
//! leaves keep their `crate::win32::...` paths through that re-export.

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

/// The kernel below (the crate `otw-kernel`).
pub use ::otw_kernel as kernel;
// The file-system/update layer beside the kernel (the crate `otw-fs`).
pub use ::otw_fs::{acpi, archive, audio, fat32, filesystem, ntfs, update};

/// The Win32 environment subsystem: the API DLLs programs call.
pub mod win32;

/// The tests run on a heap that, like the bare-metal kernel's, refuses a
/// block too large to give, and counts a thread's allocations (#348).
#[cfg(test)]
#[global_allocator]
static TEST_HEAP: otw_platform::sized::TestHeap = otw_platform::sized::TestHeap;

/// Test support for the unit tests of this crate and of the crates above
/// it (`otw-vm`'s DLL families, shell and vm): their helpers (`testing`
/// modules, `crt::TestDir`), and a switch for the state the tests would
/// otherwise share between their threads.
#[cfg(any(test, feature = "testing"))]
pub mod testing {
    use core::sync::atomic::{AtomicBool, Ordering};

    static ON: AtomicBool = AtomicBool::new(false);

    /// The unit tests of a crate above turn on what this crate's own have
    /// (each test thread its own drive C:, adapter, session, prompts...),
    /// before they start. `cfg(test)` cannot: it is this crate's only, and
    /// the feature that builds these helpers is on for every binary of a
    /// `cargo test` run (the runner the integration tests start among
    /// them), which must behave as it ships.
    pub fn enable() {
        ON.store(true, Ordering::SeqCst);
    }

    /// Whether this process runs OTW's unit tests.
    pub fn on() -> bool {
        cfg!(test) || ON.load(Ordering::Relaxed)
    }
}

/// Whether this process runs OTW's unit tests (see [`testing::enable`]).
/// A build without the test helpers has neither the question nor the
/// per-test state it chooses.
#[cfg(any(test, feature = "testing"))]
#[inline(always)]
pub(crate) fn unit_tests() -> bool {
    testing::on()
}
