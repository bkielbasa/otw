//! A new drive C: has `C:\Program Files` and `C:\Program Files (x86)`,
//! as every 64-bit Windows (#2212). Git for Windows' installer (Inno
//! Setup's `IsDirWritable`, build-extra's installer/helpers.inc.iss)
//! finds the first folder of its target that exists, makes the rest,
//! writes and deletes a file there, and removes the first folder it
//! made: with no `C:\Program Files` that was `C:\Program Files` itself,
//! whose RemoveDirectory failed (its `Git` still in it), and the
//! installer chose the user's own Programs folder over `/DIR`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{guest_string, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const PATH: u32 = 0x0002_0000;

fn call(ctx: &ApiContext, m: &mut Sparse, x64: bool, name: &str, args: &[u64]) -> (u64, u32) {
    ctx.shared.borrow_mut().last_error = 0;
    let import = crate::win32::ImportName::ByName(name.into());
    let outcome = SystemCalls::call(ctx, m, "KERNEL32.dll", &import, &Args::from_wide(args, x64), 0).unwrap_or_else(|| panic!("{name}"));
    let value = if x64 { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) };
    (value, ctx.shared.borrow().last_error)
}

/// A process of an NT program (the installer is one).
fn process(x64: bool) -> (ApiContext, Sparse) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = x64;
    ctx.shared.borrow_mut().needs_nt = true;
    (ctx, Sparse::new(if x64 { 8 } else { 4 }))
}

fn path(m: &mut Sparse, text: &str) -> u64 {
    m.write_bytes(PATH, &guest_string("W", text)).unwrap();
    u64::from(PATH)
}

/// IsDirWritable(`dir`) as the installer runs it (KERNEL32's calls),
/// `first` the first folder it has to make (`dir` or its parent).
fn is_dir_writable(ctx: &ApiContext, m: &mut Sparse, x64: bool, dir: &str, first: &str) -> bool {
    if first != dir {
        let at = path(m, first);
        assert_eq!(call(ctx, m, x64, "CreateDirectoryW", &[at, 0]).0, 1, "{first}");
    }
    let at = path(m, dir);
    assert_eq!(call(ctx, m, x64, "CreateDirectoryW", &[at, 0]).0, 1, "{dir}");
    let file = path(m, &format!("{dir}\\is-TEST.txt"));
    let (handle, _) = call(ctx, m, x64, "CreateFileW", &[file, 0x4000_0000, 0, 0, 2, 0x80, 0]);
    assert_ne!(handle as u32, u32::MAX);
    assert_eq!(call(ctx, m, x64, "CloseHandle", &[handle]).0, 1);
    let file = path(m, &format!("{dir}\\is-TEST.txt"));
    assert_eq!(call(ctx, m, x64, "DeleteFileW", &[file]).0, 1);
    let at = path(m, first);
    call(ctx, m, x64, "RemoveDirectoryW", &[at]).0 == 1
}

#[test]
fn a_new_drive_has_the_program_files_folders_an_installer_tests_writing_in() {
    let drive = crate::win32::crt::TestDir::drive("progfiles2212");
    crate::win32::crt::prepare_drive();
    assert!(drive.join("Program Files").is_dir() && drive.join("Program Files (x86)").is_dir());
    for x64 in [false, true] {
        let (ctx, mut m) = process(x64);
        let at = path(&mut m, "C:\\Program Files");
        assert_eq!(call(&ctx, &mut m, x64, "GetFileAttributesW", &[at]).0 as u32, 0x10, "a folder");
        let git = "C:\\Program Files\\Git";
        assert!(is_dir_writable(&ctx, &mut m, x64, git, git), "x64 {x64}");
        assert!(!drive.join("Program Files/Git").exists());
    }
    // Without the folder (the drive as it was): what the installer made
    // first is not empty, and Windows keeps a folder that is not empty.
    let _ = std::fs::remove_dir_all(drive.join("Program Files"));
    let (ctx, mut m) = process(false);
    assert!(!is_dir_writable(&ctx, &mut m, false, "C:\\Program Files\\Git", "C:\\Program Files"));
    assert!(drive.join("Program Files/Git").is_dir(), "nothing was removed");
}
