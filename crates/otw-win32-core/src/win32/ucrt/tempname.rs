//! `_tempnam`, `tmpnam`, `_searchenv`, `_creat` and `_getw` (#2256,
//! #2257), MSVCRT's and the UCRT's alike, as Windows answered
//! `conf2256.c` (testdata/conf2256-windows-x64.txt and -x86, `temps`):
//!
//! - `_tempnam(folder, prefix)`: a name in the folder the TMP variable
//!   names if it is one; else in `folder` if it is one; else in "\"
//!   (P_tmpdir). The name is the folder, a '\', the prefix (none for
//!   NULL) and a number, of a file that does not exist; in memory the
//!   caller frees. `_wtempnam` the same.
//! - `tmpnam(buffer)`: "s", the process's number in base 32, "." and a
//!   count, in the folder for temporary files (the UCRT's; MSVCRT's is in
//!   "\"), written to the buffer, or to the runtime's own for NULL.
//! - `_searchenv(file, variable, out)`: the file's full path when it is
//!   in the current folder, else the first of the variable's folders
//!   (split at ';') that has it, joined with a '\' unless the folder ends
//!   in one; an empty string and errno ENOENT when none has, or the
//!   variable is not set. `_searchenv_s` takes the buffer's size too.
//! - `_splitpath(path, drive, folder, name, extension)` is `_splitpath_s`
//!   with buffers of _MAX_DRIVE, _MAX_DIR, _MAX_FNAME and _MAX_EXT
//!   (documented); a 64-bit MSVCRT lacked it.
//! - `_creat(name, mode)` is `_open` with _O_CREAT | _O_TRUNC | _O_RDWR
//!   (documented); `_getw(stream)` the next four bytes as an int, EOF at
//!   the end (documented).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::format::write_units;
use super::stream::path_arg;
use super::*;

const ENOENT: u32 = 2;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "tmpnam" | "_wtmpnam" | "_getw" => 1,
        "_tempnam" | "_wtempnam" | "_creat" | "_wcreat" => 2,
        "_searchenv" | "_wsearchenv" => 3,
        "_searchenv_s" | "_wsearchenv_s" => 4,
        "_splitpath" | "_wsplitpath" => 5,
        _ => return None,
    })
}

/// `folder` and `name` as one path: a '\' between unless the folder ends
/// in '\', '/' or ':'.
pub(super) fn join(folder: &str, name: &str) -> String {
    if folder.ends_with(['\\', '/', ':']) {
        format!("{folder}{name}")
    } else {
        format!("{folder}\\{name}")
    }
}

/// `value` in base 32 (0-9, a-v), as the runtimes write a process's
/// number in a temporary name.
pub(super) fn base32(mut value: u32) -> String {
    let mut digits = Vec::new();
    loop {
        digits.push(char::from_digit(value % 32, 32).unwrap_or('0'));
        value /= 32;
        if value == 0 {
            break;
        }
    }
    digits.iter().rev().collect()
}

fn exists(ctx: &ApiContext, path: &str) -> bool {
    crt::host_path_in(ctx, path.as_bytes()).is_some_and(|host| host.exists())
}

fn is_folder(ctx: &ApiContext, path: &str) -> bool {
    !path.is_empty() && crt::host_path_in(ctx, path.as_bytes()).is_some_and(|host| host.is_dir())
}

fn text_arg(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64, wide: bool) -> String {
    if va == 0 {
        return String::new();
    }
    String::from_utf8_lossy(&path_arg(ctx, memory, va, wide)).into_owned()
}

fn units_of(text: &str, wide: bool) -> Vec<u16> {
    if wide {
        text.encode_utf16().collect()
    } else {
        unicode::string_to_cp(text).into_iter().map(u16::from).collect()
    }
}

/// The folder `_tempnam` puts its name in.
fn temp_folder(ctx: &ApiContext, asked: &str) -> String {
    match crate::win32::env::get_for_crt(ctx, "TMP") {
        Some(folder) if is_folder(ctx, &folder) => folder,
        _ if is_folder(ctx, asked) => asked.to_owned(),
        _ => "\\".to_owned(),
    }
}

/// MSVCRT's `tmpnam(buffer)` and `_wtmpnam` (#2328): `\s`, the process's
/// number in base 32 and a '.', then nothing the first time and the
/// count of the calls before in base 32 after (`\s284.`, `\s284.1`, ...
/// `\s284.v`, `\s284.10`: `cxx2327.c`, `temporary`), in the buffer or in
/// the runtime's own.
pub(crate) fn msvcrt_tmpnam(ctx: &ApiContext, memory: &mut dyn GuestMemory, buffer: u64, wide: bool) -> u64 {
    let calls = static_block(ctx, memory, "msvcrt tmpnam calls", 4);
    let before = memory.read_u32(calls).unwrap_or(0);
    let _ = memory.write_u32(calls, before.wrapping_add(1));
    let pid = ctx.shared.borrow().pid;
    let number = if before == 0 { String::new() } else { base32(before) };
    let units = units_of(&format!("\\s{}.{number}", base32(pid)), wide);
    let at = if buffer != 0 { buffer } else { u64::from(static_block(ctx, memory, if wide { "wtmpnam" } else { "tmpnam" }, 600)) };
    write_units(memory, at, &units, wide, true);
    at
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let wide = name.starts_with("_w");
    let value: u64 = match name {
        "_tempnam" | "_wtempnam" => {
            let asked = text_arg(ctx, memory, arg(0), wide);
            let prefix = text_arg(ctx, memory, arg(1), wide);
            let folder = temp_folder(ctx, &asked);
            let path = loop {
                let number = state(ctx, |s| {
                    s.temp_names += 1;
                    s.temp_names
                });
                let path = join(&folder, &format!("{prefix}{number}"));
                if !exists(ctx, &path) || number > 0xFFFF {
                    break path;
                }
            };
            let units = units_of(&path, wide);
            let block = alloc_grow(ctx, memory, (units.len() as u64 + 1) * if wide { 2 } else { 1 });
            if block != 0 {
                write_units(memory, block, &units, wide, true);
            }
            u64::from(block)
        }
        "tmpnam" | "_wtmpnam" => {
            let folder = ["TMP", "TEMP", "USERPROFILE"]
                .iter()
                .find_map(|variable| crate::win32::env::get_for_crt(ctx, variable))
                .unwrap_or_else(|| "C:\\WINDOWS".to_owned());
            let number = state(ctx, |s| {
                s.temp_names += 1;
                s.temp_names
            });
            let pid = ctx.shared.borrow().pid;
            let path = join(&folder, &format!("s{}.{}", base32(pid), base32(number)));
            let units = units_of(&path, wide);
            let at = if arg(0) != 0 { arg(0) } else { u64::from(static_block(ctx, memory, if wide { "wtmpnam" } else { "tmpnam" }, 600)) };
            write_units(memory, at, &units, wide, true);
            at
        }
        "_searchenv" | "_wsearchenv" | "_searchenv_s" | "_wsearchenv_s" => {
            let secure = name.ends_with("_s");
            if arg(0) == 0 || arg(2) == 0 || (secure && arg(3) == 0) {
                set_errno(ctx, memory, EINVAL);
                return Some(ApiOutcome::wide(if secure { u64::from(EINVAL) } else { 0 }, count));
            }
            let file = text_arg(ctx, memory, arg(0), wide);
            let variable = text_arg(ctx, memory, arg(1), wide);
            let found = if !file.is_empty() && exists(ctx, &file) {
                // (Its full path, as `_fullpath` makes it.)
                let size = if secure { arg(3) } else { 260 };
                let full = super::call(ctx, memory, if wide { "_wfullpath" } else { "_fullpath" }, &[arg(2), arg(0), size]);
                if secure && full.and_then(|outcome| outcome.wide).unwrap_or(0) == 0 {
                    // (No room for it: ERANGE, the buffer emptied; #2479.)
                    write_units(memory, arg(2), &[], wide, true);
                    set_errno(ctx, memory, 34);
                    return Some(ApiOutcome::wide(34, count));
                }
                return Some(ApiOutcome::wide(0, count));
            } else if arg(1) == 0 && !invalid::is_msvcrt(ctx, memory) {
                // (No variable's name and the file not in the current
                // folder: the UCRT ends the program, a handler set or
                // not; MSVCRT.DLL finds nothing. #2479.)
                return Some(ApiOutcome { exit_code: Some(invalid::FAST_FAIL), ..ApiOutcome::wide(0, count) });
            } else {
                crate::win32::env::get_for_crt(ctx, &variable).and_then(|folders| {
                    folders.split(';').filter(|folder| !folder.is_empty()).map(|folder| join(folder, &file)).find(|path| exists(ctx, path))
                })
            };
            match found.filter(|_| !file.is_empty()) {
                Some(path) => {
                    let units = units_of(&path, wide);
                    if secure && units.len() as u64 >= arg(3) {
                        write_units(memory, arg(2), &[], wide, true);
                        set_errno(ctx, memory, 34);
                        return Some(ApiOutcome::wide(34, count));
                    }
                    write_units(memory, arg(2), &units, wide, true);
                    0
                }
                None => {
                    write_units(memory, arg(2), &[], wide, true);
                    set_errno(ctx, memory, ENOENT);
                    if secure {
                        u64::from(ENOENT)
                    } else {
                        0
                    }
                }
            }
        }
        // (path, drive, folder, name, extension): `_splitpath_s` with the
        // buffers' documented sizes (_MAX_DRIVE 3, the others 256).
        "_splitpath" | "_wsplitpath" => {
            let size = |buffer: u64, size: u64| if buffer == 0 { 0 } else { size };
            let args = [arg(0), arg(1), size(arg(1), 3), arg(2), size(arg(2), 256), arg(3), size(arg(3), 256), arg(4), size(arg(4), 256)];
            super::call(ctx, memory, if wide { "_wsplitpath_s" } else { "_splitpath_s" }, &args);
            0
        }
        "_creat" | "_wcreat" => {
            // _O_CREAT | _O_TRUNC | _O_RDWR.
            return super::call(ctx, memory, if wide { "_wopen" } else { "_open" }, &[arg(0), 0x302, arg(1)])
                .map(|o| ApiOutcome { arg_count: count, ..o });
        }
        "_getw" => {
            let buffer = static_block(ctx, memory, "getw", 8);
            let read = super::call(ctx, memory, "fread", &[u64::from(buffer), 1, 4, arg(0)]).and_then(|o| o.wide).unwrap_or(0);
            if read == 4 {
                u64::from(memory.read_u32(buffer).unwrap_or(0))
            } else {
                u64::from(u32::MAX)
            }
        }
        _ => return None,
    };
    Some(ApiOutcome::wide(value, count))
}
