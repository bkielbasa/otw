//! The narrow current-directory and mode calls GIMP 3 makes (#2146):
//! `_getdrive`, `_getcwd`, `_getdcwd` and `_chmod`. As measured on
//! Windows (`crt2146.c`, `testdata/crt2146-windows.txt`):
//!
//! - `_getdrive`: the current drive's number, 1 for A: (3 for C:).
//! - `_getcwd(buffer, size)`: the folder with no backslash at its end
//!   (but a root's, "C:\"), and `buffer`; too small (the text and its
//!   terminator need more than `size`): NULL, ERANGE, the buffer's first
//!   byte 0; a size of 0 with a buffer EINVAL. With no buffer one of
//!   `size` bytes is allocated, or as many as the text needs when it is
//!   longer (`size` 0 or 3 for "C:\Windows": 11 bytes), for the caller
//!   to free.
//! - `_chmod(path, mode)`: without _S_IWRITE the file (or folder) is
//!   read-only, with it it is not; a missing one -1, ENOENT and
//!   `_doserrno` ERROR_FILE_NOT_FOUND.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_getdrive" => 0,
        "_getcwd" | "_chmod" => 2,
        "_getdcwd" => 3,
        _ => return None,
    })
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let value = match name {
        "_getdrive" => u64::from(current_drive(&ctx.shared.borrow().current_dir)),
        "_getcwd" => getdcwd(ctx, memory, 0, arg(0), arg(1)),
        "_getdcwd" => getdcwd(ctx, memory, arg(0) as u32, arg(1), arg(2)),
        "_chmod" => chmod(ctx, memory, arg(0), arg(1) as u32),
        _ => return None,
    };
    Some(ApiOutcome::wide(value, count))
}

/// The number of the drive a current directory is on (1 for A:); 0 for
/// one that is no drive's (a UNC path).
pub(super) fn current_drive(current: &[u8]) -> u32 {
    match current {
        [letter, b':', ..] if letter.is_ascii_alphabetic() => u32::from(letter.to_ascii_uppercase() - b'A' + 1),
        _ => 0,
    }
}

/// A folder as `_getcwd` gives it: no backslash at the end but a root's.
pub(super) fn without_end(mut folder: Vec<u8>) -> Vec<u8> {
    while folder.len() > 3 && folder.ends_with(b"\\") {
        folder.pop();
    }
    folder
}

/// `_getdcwd(drive, buffer, size)`: 0 the current drive.
fn getdcwd(ctx: &ApiContext, memory: &mut dyn GuestMemory, drive: u32, buffer: u64, size: u64) -> u64 {
    let folder = if drive == 0 {
        ctx.shared.borrow().current_dir.clone()
    } else {
        if drive > 26 || crt::drive_letters() & 1 << (drive - 1) == 0 {
            set_errno(ctx, memory, EACCES);
            return 0;
        }
        crt::CurrentDirs::of(ctx).of_drive(b'A' + drive as u8 - 1)
    };
    let text = crt::path_out(ctx, memory, &without_end(folder));
    let needed = text.len() as u64 + 1;
    if buffer == 0 {
        let target = alloc_grow(ctx, memory, needed.max(size));
        if target == 0 {
            set_errno(ctx, memory, 12); // ENOMEM
            return 0;
        }
        put_c(memory, u64::from(target), &text);
        return u64::from(target);
    }
    if size == 0 {
        invalid::parameter(ctx, memory, EINVAL);
        return 0;
    }
    if needed > size {
        let _ = memory.write_bytes_at(buffer, &[0]);
        set_errno(ctx, memory, ERANGE);
        return 0;
    }
    put_c(memory, buffer, &text);
    buffer
}

/// `_chmod(path, mode)`: 0, or -1 with errno and `_doserrno`.
fn chmod(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: u64, mode: u32) -> u64 {
    const S_IWRITE: u32 = 0x80;
    let path = path_arg(ctx, memory, path, false);
    let done = crt::resolve_existing(ctx, &path, crate::win32::security::FileOp::Write)
        .and_then(|host| crate::win32::fileattr::of_path(&host).map(|a| (host, a)).ok_or(2))
        .and_then(|(host, attributes)| {
            let read_only = if mode & S_IWRITE == 0 { crate::win32::fileattr::READONLY } else { 0 };
            crate::win32::fileattr::set(&host, (attributes & !crate::win32::fileattr::READONLY) | read_only)
        });
    match done {
        Ok(()) => 0,
        Err(error) => {
            set_dos_error(ctx, memory, error);
            u64::MAX
        }
    }
}
