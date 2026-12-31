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

/// What a crate's unit tests do before `main` (libtest's, which they
/// cannot reach): turn on the core's per-test state
/// ([`testing::enable`]) and then run `$body` (registering the crate's
/// DLL families, as a `Vm` does). Expands to nothing outside `cfg(test)`;
/// callers still write `#[cfg(test)]` before it, which is how
/// `scripts/module-deps.py` knows the references in `$body` are tests'.
///
/// It is a static constructor, placed where each platform's own startup
/// code runs them (#417): `.init_array` on ELF (Linux), `__mod_init_func`
/// on Mach-O (macOS), and `.CRT$XCU` on Windows, whose C runtime (MSVC's
/// and MinGW's alike) calls every pointer between `.CRT$XCA` and
/// `.CRT$XCZ` before `main`. A PE linker keeps a section named
/// `.init_array` as plain data and nothing ever calls it, which is how
/// the Windows tests ran with no DLL families for a while: so a target
/// without a known section is a compile error, and the expansion carries
/// a test that fails when the constructor did not run.
#[macro_export]
macro_rules! before_unit_tests {
    ($($body:tt)*) => {
        #[cfg(test)]
        #[used]
        #[cfg_attr(target_vendor = "apple", link_section = "__DATA,__mod_init_func")]
        #[cfg_attr(windows, link_section = ".CRT$XCU")]
        #[cfg_attr(all(not(target_vendor = "apple"), not(windows), target_family = "unix"), link_section = ".init_array")]
        static BEFORE_UNIT_TESTS: extern "C" fn() = {
            #[cfg(not(any(target_vendor = "apple", windows, target_family = "unix")))]
            compile_error!("before_unit_tests!: no static-constructor section known for this target");
            extern "C" fn start() {
                $crate::testing::enable();
                $($body)*
            }
            start
        };

        #[cfg(test)]
        mod before_unit_tests {
            #[test]
            fn ran_before_main() {
                assert!(
                    $crate::testing::on(),
                    "the unit tests' constructor (before_unit_tests!) did not run before main: \
                     the platform's startup code does not call its section"
                );
            }
        }
    };
}

/// The host files this process has open (#1493), for tests that check a
/// sequence of guest calls gives back every host file it took. The unit
/// tests run side by side in one process, so a test asks after the files
/// of its own folder, not how many descriptors there are.
#[cfg(test)]
pub(crate) mod host_fds {
    /// How many of this process's descriptors are of a file in `folder`
    /// (any depth); None where the host does not say what a descriptor is.
    pub fn open_in(folder: &::std::path::Path) -> Option<usize> {
        let folder = folder.canonicalize().ok()?;
        let fds = if cfg!(target_os = "linux") { "/proc/self/fd" } else { "/dev/fd" };
        let fds: ::std::vec::Vec<i32> = ::std::fs::read_dir(fds).ok()?.flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).collect();
        Some(fds.into_iter().filter_map(path_of).filter(|path| path.starts_with(&folder)).count())
    }

    /// The file descriptor `fd` is of (None: closed meanwhile, or no file).
    #[cfg(target_os = "linux")]
    fn path_of(fd: i32) -> Option<::std::path::PathBuf> {
        ::std::fs::read_link(::std::format!("/proc/self/fd/{fd}")).ok()
    }

    #[cfg(target_vendor = "apple")]
    fn path_of(fd: i32) -> Option<::std::path::PathBuf> {
        use ::std::os::unix::ffi::OsStrExt;
        let mut buf = [0u8; libc::PATH_MAX as usize];
        // SAFETY: F_GETPATH writes at most PATH_MAX bytes, NUL-terminated.
        if unsafe { libc::fcntl(fd, libc::F_GETPATH, buf.as_mut_ptr()) } != 0 {
            return None;
        }
        let len = buf.iter().position(|&b| b == 0)?;
        Some(::std::path::PathBuf::from(::std::ffi::OsStr::from_bytes(&buf[..len])))
    }

    #[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
    fn path_of(_fd: i32) -> Option<::std::path::PathBuf> {
        None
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

// Temporary for #2821 while `controls`, `menu`, and `uxtheme` still live in
// `otw-win32-core` and dispatch through `dlls::registry`.
#[cfg(test)]
before_unit_tests! {
    win32::menu::register_hooks();
    win32::dlls::register(&[&win32::controls::DLL]);
}
