//! More of the stream functions (#2256, #2257), as documented and as
//! Windows answered `crt2256.c` (testdata/crt2256-windows.txt):
//!
//! - The `_nolock` forms of `fgetwc`, `fputwc`, `ungetwc`, `fseek`,
//!   `ftell`, their 64-bit kin and `fread_s` are those functions without
//!   the stream's lock (`stream_lock`).
//! - `gets(buffer)` and `_getws(buffer)` read a line of the standard
//!   input without its newline into a buffer taken to be large enough;
//!   `_getws_s(buffer, size)` is `gets_s` in wide characters. The end of
//!   the input with nothing read is NULL.
//! - `tmpfile()` is `tmpfile_s` answering the stream; `_rmtmp()` closes
//!   and deletes every file those made and answers how many.
//! - `_wfreopen_s` is `freopen_s` with wide names; a NULL name is EBADF,
//!   to MSVCRT.DLL EINVAL.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "tmpfile" | "_rmtmp" => 0,
        "gets" | "_getws" | "_fgetwc_nolock" | "_getwc_nolock" | "_ftell_nolock" | "_ftelli64_nolock" => 1,
        "_getws_s" | "_fputwc_nolock" | "_putwc_nolock" | "_ungetwc_nolock" => 2,
        "_fseek_nolock" | "_fseeki64_nolock" => 3,
        "_wfreopen_s" => 4,
        "_fread_nolock_s" => 5,
        _ => return None,
    })
}

/// The function a `_nolock` one is without the lock.
fn locking(name: &str) -> Option<&'static str> {
    Some(match name {
        "_fgetwc_nolock" | "_getwc_nolock" => "fgetwc",
        "_fputwc_nolock" | "_putwc_nolock" => "fputwc",
        "_ungetwc_nolock" => "ungetwc",
        "_fseek_nolock" => "fseek",
        "_fseeki64_nolock" => "_fseeki64",
        "_ftell_nolock" => "ftell",
        "_ftelli64_nolock" => "_ftelli64",
        "_fread_nolock_s" => "fread_s",
        _ => return None,
    })
}

/// A line of the standard input without its newline; None: the input
/// ended before a character.
fn line(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool) -> Option<Vec<u16>> {
    let input = answer(ctx, memory, "__acrt_iob_func", &[0]);
    let (read, end) = if wide { ("fgetwc", 0xFFFF) } else { ("fgetc", u32::MAX) };
    let mut units = Vec::new();
    loop {
        match dispatch::call_nolock(ctx, memory, read, &[input]).and_then(|outcome| outcome.wide).unwrap_or(u64::MAX) as u32 {
            0x0A => return Some(units),
            unit if unit == end || unit == u32::MAX => return (!units.is_empty()).then_some(units),
            unit => units.push(unit as u16),
        }
    }
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    if let Some(function) = locking(name) {
        return dispatch::call_nolock(ctx, memory, function, a).map(|outcome| ApiOutcome { arg_count: count, ..outcome });
    }
    match name {
        "tmpfile" => {
            let slot = scratch(ctx, 8);
            answer(ctx, memory, "tmpfile_s", &[slot.into()]);
            let file = memory.read_ptr(slot).unwrap_or(0);
            release_scratch(ctx, slot);
            ok(file)
        }
        "_rmtmp" => {
            let made = state(ctx, |s| core::mem::take(&mut s.temporary));
            let mut closed = 0;
            for (file, path) in made {
                // (One the program closed itself: its file goes now.)
                if stream(ctx, file).is_some() && answer(ctx, memory, "fclose", &[file]) == 0 {
                    closed += 1;
                }
                let path = static_cstr(ctx, memory, &path);
                win32(ctx, memory, "KERNEL32.dll", "DeleteFileA", &[path]);
            }
            ok(closed)
        }
        "gets" | "_getws" | "_getws_s" => {
            let wide = name != "gets";
            let size = if count == 2 { arg(1) } else { u64::MAX };
            if arg(0) == 0 || size == 0 {
                invalid::parameter(ctx, memory, EINVAL);
                return ok(0);
            }
            let Some(units) = line(ctx, memory, wide) else {
                if count == 2 && !console_read::is_off(ctx, memory) {
                    write_units(memory, arg(0), &[], wide, true);
                }
                return ok(0);
            };
            if console_read::is_off(ctx, memory) {
                return ok(0);
            }
            if units.len() as u64 >= size {
                write_units(memory, arg(0), &units[..size as usize], wide, false);
                write_units(memory, arg(0), &[], wide, true);
                invalid::parameter(ctx, memory, ERANGE);
                return ok(0);
            }
            write_units(memory, arg(0), &units, wide, true);
            ok(arg(0))
        }
        // _wfreopen_s(&stream, name, mode, old).
        _ => {
            if arg(0) == 0 {
                return ok(invalid::refused(ctx, memory, EINVAL));
            }
            let _ = memory.write_ptr_at(arg(0), 0);
            if arg(3) == 0 || arg(2) == 0 || (arg(1) == 0 && invalid::is_msvcrt(ctx, memory)) {
                return ok(invalid::refused(ctx, memory, EINVAL));
            }
            if arg(1) == 0 {
                set_errno(ctx, memory, EBADF);
                return ok(EBADF.into());
            }
            let file = answer(ctx, memory, "_wfreopen", &[arg(1), arg(2), arg(3)]);
            let _ = memory.write_ptr_at(arg(0), file);
            if file != 0 {
                return ok(0);
            }
            let block = errno_block(ctx, memory);
            ok(memory.read_u32(block).unwrap_or(EINVAL).into())
        }
    }
}
