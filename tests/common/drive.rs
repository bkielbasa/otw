//! A drive C: of the test process's own (#182).
//!
//! Without `OTW_DRIVE_C`, OTW's drive C: is `~/.otw/C`: every test process
//! on the machine (both job slots of a build host, other checkouts) and the
//! developer's own installed programs would share it, `C:\TEMP` and
//! `C:\WINDOWS\REGISTRY.REG` included. With four copies of the GDI+ tests
//! at once, 75 of 100 processes failed that way (#180).
//!
//! [`own`] makes `$TMPDIR/otw-TAG-PID`, empty, points `OTW_DRIVE_C` at it
//! and removes it when the process exits. `OTW_DRIVE_C` is the process's,
//! so the tests of one test binary share the drive: call [`own`] at the
//! start of each of them (the first call makes it, the others wait for it).
//!
//! Include it with `#[path = "common/drive.rs"] mod drive;`.

#![allow(dead_code)]

use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
};

static DRIVE: OnceLock<PathBuf> = OnceLock::new();

/// This process's drive C:, made on the first call (named after `tag`, the
/// test file) and set as `OTW_DRIVE_C`.
pub fn own(tag: &str) -> &'static Path {
    DRIVE.get_or_init(|| {
        let drive = path(tag, std::process::id());
        // A process with the same id may have left one (killed by a
        // timeout before it could remove it).
        let _ = std::fs::remove_dir_all(&drive);
        std::fs::create_dir_all(&drive).unwrap_or_else(|e| panic!("make {}: {e}", drive.display()));
        std::env::set_var("OTW_DRIVE_C", &drive);
        extern "C" {
            fn atexit(callback: extern "C" fn()) -> std::os::raw::c_int;
        }
        // SAFETY: atexit is the C library's; `remove` does not unwind.
        unsafe { atexit(remove) };
        drive
    })
}

/// Where the drive of test file `tag` in process `pid` is.
pub fn path(tag: &str, pid: u32) -> PathBuf {
    std::env::temp_dir().join(format!("otw-{tag}-{pid}"))
}

/// Remove the drive (as the process exits: libtest's `exit`, or `main`
/// returning, runs the C library's exit handlers).
extern "C" fn remove() {
    if let Some(drive) = DRIVE.get() {
        let _ = std::fs::remove_dir_all(drive);
    }
}
