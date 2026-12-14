//! Library surface of the Windows 95 compatibility VM.
//!
//! With the `std` feature (the default) it runs on Linux. Without it, it
//! builds for bare metal: `platform` stands in for `std`, served by the
//! kernel in `baremetal/`.

#![cfg_attr(not(feature = "std"), no_std)]

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

extern crate alloc;

// The macros of what `platform` stands for (`format!`, `vec!`, ...: std's
// with std, `alloc`'s without), and without std its printing and
// thread-local macros (`eprintln!`, `println!`, `print!`,
// `thread_local!`), all from `otw-platform`'s root.
#[allow(unused_imports)]
#[macro_use]
extern crate otw_platform as otw_platform_macros;

/// What the library needs from the system it runs on: `std` on Linux, the
/// bare-metal kernel's services otherwise (the crate `otw-platform`).
/// Every module names it `std`.
pub use ::otw_platform as platform;

// The layers, from the bottom up. Each may use only the layers above it in
// this list; `tests/layering.rs` checks the rule.

/// The OTW kernel: processes and their CPU, scheduling, the guest address
/// space, PE loading and structured exception dispatch (the crate
/// `otw-kernel`).
pub use ::otw_kernel as kernel;
/// A desktop session: several programs running side by side.
#[cfg(feature = "emulator")]
pub mod session;
/// The desktop shell: Start menu, folder windows, launching programs.
pub mod shell;
/// A runnable program: a kernel process bound to the Win32 subsystem.
pub mod vm;
/// The system's list of the DLL families outside the Win32 core, which
/// it registers with the core (#401).
pub mod leaves;
/// The Win32 environment subsystem: the API DLLs programs call (the core
/// is the crate `otw-win32-core`, the DLL families crates of their own,
/// `otw-win32-*`: all re-exported here where they were).
pub mod win32;

// Below the kernel and the Win32 layers, beside them (the crate `otw-fs`):
/// ACPI: the power hardware's tables and an AML interpreter for them.
pub use ::otw_fs::acpi;
/// Deflate, CRC-32 and ZIP files.
pub use ::otw_fs::archive;
/// Sound: the mixer of every program's streams, sample formats, WAV
/// files, and the HD Audio codec commands the kernel's driver sends.
pub use ::otw_fs::audio;
/// Read-only FAT32 disk image reader.
pub use ::otw_fs::fat32;
/// Updates of OTW's own parts from its releases: the signed manifest, the
/// kernel's staging and rollback, when to look.
pub use ::otw_fs::update;
/// NTFS volumes: read, and written when that is safe.
pub use ::otw_fs::ntfs;
/// A drive's file system, FAT32 or NTFS, behind one interface.
pub use ::otw_fs::filesystem;
/// Bare-metal PC machine for boot sectors (separate from the process VM).
#[cfg(feature = "emulator")]
pub mod machine;

/// The library's tests run on a heap that, like the bare-metal kernel's,
/// refuses a block too large to give (Linux would promise it): #348.
#[cfg(test)]
#[global_allocator]
static TEST_HEAP: platform::sized::TestHeap = platform::sized::TestHeap;

/// Unit tests reach the subsystem without a `Vm`, which is what registers
/// the DLL families with the core, and the core's `cfg(test)` is its own
/// crate's: before `main`, as a constructor, these tests register the
/// leaves and turn on the core's per-test state (each test thread its own
/// drive C:, adapter, session, prompts: `otw_win32_core::testing`), as
/// when the core was a module of this crate (#405).
#[cfg(test)]
#[used]
#[cfg_attr(target_vendor = "apple", link_section = "__DATA,__mod_init_func")]
#[cfg_attr(not(target_vendor = "apple"), link_section = ".init_array")]
static UNIT_TESTS: extern "C" fn() = {
    extern "C" fn start() {
        otw_win32_core::testing::enable();
        leaves::register();
    }
    start
};

/// Test support: a file under `binaries/`, or `None` (with a note) when it
/// is not in the checkout. Windows 95 files are not distributed with the
/// source, so tests that need them skip without them.
#[cfg(test)]
pub(crate) fn test_binary(path: &str) -> Option<Vec<u8>> {
    let full = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("binaries")
        .join(path);
    match std::fs::read(&full) {
        Ok(bytes) => Some(bytes),
        Err(_) => {
            eprintln!("skipping: missing binaries/{path} (Windows 95 files are not distributed; see the README)");
            None
        }
    }
}

/// Self-contained guest artifacts for packaged builds.
#[cfg(feature = "embedded-target")]
pub mod assets {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    /// Genuine Windows 95 RTM NOTEPAD.EXE (SHA-256
    /// `0c90f92bedb3e437d0d9339219cb1f2898f44ed8172d88cf4bb62d29e9796f06`).
    pub const NOTEPAD_EXE: &[u8] = include_bytes!("../binaries/win95/NOTEPAD.EXE");

    /// Hand-built Win32 console guest used as the first execution test.
    pub const HELLO_EXE: &[u8] = include_bytes!("../binaries/guests/HELLO.EXE");

    /// Hand-encoded freestanding x86 kernel used to exercise the machine layer.
    pub const HELLO_KERNEL: &[u8] = include_bytes!("../binaries/kernels/HELLO.BIN");

    /// Hand-built 512-byte real-mode boot sector using BIOS INT 10h teletype.
    pub const BOOT_BIN: &[u8] = include_bytes!("../binaries/boot/OTWBOOT.BIN");

    /// Hand-built 512-byte boot sector that exercises VGA mode 13h.
    pub const VGA_BOOT_BIN: &[u8] = include_bytes!("../binaries/boot/OTWVGA.BIN");
}
