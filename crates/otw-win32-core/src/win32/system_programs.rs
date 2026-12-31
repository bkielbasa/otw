//! Programs of Windows' system folder that programs ask about and OTW
//! does not carry out (#2741): bcdboot.exe. And reg.exe's start (#2848),
//! which it does (`reg`, `registry::reg_exe`).
//!
//! Rufus 4.16 asks the version of `System32\bcdboot.exe` as it starts and
//! reads through the null pointer it gets without one. So the system
//! folders have a file of OTW's own for it, made as `system_files` makes
//! one for a built-in DLL (#2349): a small PE with OTW's version
//! resource and the mark. It touches no disk and pretends no success:
//! run, it says so on its standard error and ends with
//! ERROR_NOT_SUPPORTED. (`spawn::builtin_program` starts it.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::unicode::OsVersion;
use crate::win32::{system_files, ApiContext, ApiOutcome, GuestMemory, ImportName};



/// The function bcdboot.exe's stub runs.
pub const BCDBOOT: &str = "OTW_BcdBoot";

/// The function reg.exe's stub runs.
const REG: &str = "OTW_Reg";

/// The programs, by file name.
pub const PROGRAMS: [&str; 1] = ["bcdboot.exe"];

/// What bcdboot.exe says, on its standard error.
pub const REFUSAL: &str = "bcdboot: OTW does not support bcdboot.exe; no disk was changed.\r\n";

/// ERROR_NOT_SUPPORTED, its exit code.
pub const EXIT_CODE: u32 = 50;

/// Whether `name` (a file's, no folder) is one of [`PROGRAMS`].
pub fn is_one(name: &str) -> bool {
    PROGRAMS.iter().any(|program| program.eq_ignore_ascii_case(name))
}

/// Put the programs' files into `SYSTEM` (System32) of drive C: (`root`:
/// its folder), the 64-bit kind: Windows has no bcdboot.exe in SysWOW64
/// (`bcdboot2741.c`, testdata/bcdboot2741-windows.txt), so a 32-bit
/// program finds none. A file that is there and not OTW's own stays.
pub fn install(root: &std::path::Path) {
    // What a program for Windows NT is told (`unicode::os_version`); no
    // process asks here.
    let os = OsVersion { major: 10, minor: 0, build: 19045, platform: 2, service_pack: 0 };
    let machine = if cfg!(all(not(feature = "std"), target_arch = "aarch64")) {
        crate::kernel::pe::IMAGE_FILE_MACHINE_ARM64
    } else {
        crate::kernel::pe::IMAGE_FILE_MACHINE_AMD64
    };
    let folder = crate::win32::crt::drive_file(root, "WINDOWS/SYSTEM");
    for name in PROGRAMS {
        let path = crate::win32::crt::drive_file(&folder, name);
        if !system_files::kept(&path, machine) {
            let _ = std::fs::write(&path, system_files::program_image(name, machine, &crate::win32::version::block_for(os, name)));
        }
    }
}

pub fn arg_count(name: &str) -> Option<usize> {
    (name == BCDBOOT || name == REG).then_some(0)
}

/// A program's entry: reg.exe's run, or the refusal on its standard error
/// and its exit code.
pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, _args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if name == REG {
        let code = crate::win32::dlls::registry::system_program_call(ctx, memory, REG).unwrap_or(EXIT_CODE);
        return Some(ApiOutcome { value: 0, wide: None, arg_count: count, exit_code: Some(code) });
    }
    let call = |memory: &mut dyn GuestMemory, function: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &ImportName::ByName(function.into()), args, 0).map_or(0, |o| o.value)
    };
    // STD_ERROR_HANDLE. A console's handle is the console layer's; a file
    // or a pipe it was given is written as one.
    let err = call(memory, "GetStdHandle", &[(-12i32) as u32]);
    if crate::win32::dlls::registry::console().is_console(ctx, err) {
        crate::win32::dlls::registry::console().write_bytes(ctx, memory, err, REFUSAL.as_bytes());
    } else {
        let length = REFUSAL.len() as u32;
        let buffer = ctx.shared.borrow_mut().heap.alloc(length + 8).unwrap_or(0);
        if buffer != 0 {
            let _ = memory.write_bytes(buffer, REFUSAL.as_bytes());
            call(memory, "WriteFile", &[err, buffer, length, buffer + length, 0]);
            ctx.shared.borrow_mut().heap.free(buffer);
        }
    }
    Some(ApiOutcome { value: 0, wide: None, arg_count: count, exit_code: Some(EXIT_CODE) })
}

#[cfg(all(test, feature = "std"))]
#[path = "system_programs_tests.rs"]
mod tests;
