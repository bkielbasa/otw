//! `_access_s`, `_waccess_s` and `_chdrive` (#2480), as Windows answered
//! `inv2424.c` and `crt2480.c` (testdata/inv2424-windows.txt,
//! crt2480-windows.txt):
//!
//! - `_access_s(path, mode)` is `_access` answering the error itself: 0,
//!   or what errno became (ENOENT for a file that is not there, EACCES
//!   for a read-only one asked for writing, EINVAL through the
//!   invalid-parameter handler for a NULL path or a mode that is none).
//! - `_chdrive(drive)` makes drive 1 (A:) to 26 the current one, its own
//!   current folder the current directory: 0. A number that is no
//!   drive's (0, 27, -1) is EACCES, `_doserrno` ERROR_INVALID_DRIVE,
//!   through the handler, and -1; a letter the machine has no drive for
//!   is ENOENT (ERROR_PATH_NOT_FOUND), -1 and nothing called.
//! - `_wmakepath_s(path, size, drive, dir, name, ext)` composes a path as
//!   `_wmakepath` does: 0. One that does not fit is ERANGE through the
//!   handler, what fitted left behind an emptied first unit.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const ERROR_PATH_NOT_FOUND: u32 = 3;
const ERROR_INVALID_DRIVE: u32 = 15;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_chdrive" => 1,
        "_access" | "_waccess" | "_access_s" | "_waccess_s" => 2,
        "_wmakepath_s" => 6,
        _ => return None,
    })
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let value = match name {
        "_chdrive" => {
            let drive = arg(0) as u32;
            if !(1..=26).contains(&drive) {
                let block = errno_block(ctx, memory);
                let _ = memory.write_u32(block + 4, ERROR_INVALID_DRIVE);
                invalid::parameter(ctx, memory, EACCES);
                u64::from(u32::MAX)
            } else if crt::drive_letters() & 1 << (drive - 1) == 0 {
                // (A letter no drive has: ERROR_PATH_NOT_FOUND, ENOENT,
                // and nothing called.)
                set_dos_error(ctx, memory, ERROR_PATH_NOT_FOUND);
                u64::from(u32::MAX)
            } else {
                // (The drive's own current folder, "X:".)
                let letter = b'A' + drive as u8 - 1;
                let folder = static_cstr(ctx, memory, &[letter, b':']);
                answer(ctx, memory, "_chdir", &[u64::from(folder)])
            }
        }
        "_wmakepath_s" => {
            let parts: Vec<Vec<u16>> = (2..6).map(|i| if arg(i) == 0 { Vec::new() } else { units_at(memory, arg(i), true) }).collect();
            let text = makepath::compose([&parts[0], &parts[1], &parts[2], &parts[3]]);
            let answer = secure_copy(memory, arg(0), arg(1), &text, true, false);
            invalid::copied(ctx, memory, answer)
        }
        _ => {
            let wide = name.starts_with("_w");
            let path = path_arg(ctx, memory, arg(0), wide);
            let host = crt::host_path_in(ctx, &path).filter(|host| host.exists());
            let error = match host {
                // (No name at all is a path that is not there.)
                _ if path.is_empty() => ERROR_PATH_NOT_FOUND,
                None => 2, // ERROR_FILE_NOT_FOUND
                // A read-only file asked for writing (a folder is
                // always writable).
                Some(host) if arg(1) & 2 != 0 && !host.is_dir() && crate::win32::fileattr::read_only(&host) => 5,
                Some(_) => 0,
            };
            let errno = if error == 0 { 0 } else { set_dos_error(ctx, memory, error) };
            match name {
                "_access_s" | "_waccess_s" => u64::from(errno),
                _ if errno == 0 => 0,
                _ => u64::MAX,
            }
        }
    };
    Some(ApiOutcome::wide(value, count))
}
