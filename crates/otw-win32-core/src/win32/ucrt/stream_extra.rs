//! The stream functions #2480 added, as Windows answered `inv2424.c` and
//! `crt2480.c` (testdata/inv2424-windows.txt, crt2480-windows.txt):
//!
//! - `_fclose_nolock`, `_fread_nolock` and `_fwrite_nolock` are `fclose`,
//!   `fread` and `fwrite` without the stream's lock (`stream_lock`), with
//!   their refusals.
//! - `fread_s(buffer, size, unit, count, stream)` is `fread` into a
//!   buffer of `size` bytes: nothing asked for (`unit` or `count` 0)
//!   answers 0; a NULL buffer is EINVAL through the invalid-parameter
//!   handler; a NULL stream too, the buffer zeroed; more data there than
//!   the buffer holds is ERANGE through the handler, the buffer zeroed
//!   (a buffer too small for what was asked is no error at the stream's
//!   end).
//! - `freopen_s(&stream, name, mode, old)` is `freopen` answering the
//!   error: 0 with the stream stored, or errno with NULL stored. A NULL
//!   place for it, mode or old stream is EINVAL through the handler; a
//!   NULL name EBADF with nothing called.
//! - `tmpfile_s(&stream)` opens a file of `tmpnam`'s name for reading and
//!   writing; `tmpnam_s(buffer, size)` and `_wtmpnam_s` put such a name
//!   in the buffer: 0. A NULL pointer is EINVAL through the handler; a
//!   buffer too small ERANGE with nothing called, the buffer emptied.
//! - `clearerr_s(stream)` is `clearerr` answering 0; `_putw(value,
//!   stream)` writes the int's four bytes and answers it. A NULL stream
//!   is EINVAL through the handler (22, and -1).
//! - `_wfdopen(descriptor, mode)` is `_fdopen` with a wide mode.
//! - `gets_s(buffer, size)` reads a line of the standard input without
//!   its newline. A line that does not fit is read to its end and is
//!   ERANGE through the handler, what fitted left behind an emptied
//!   first byte, and NULL; the end of
//!   the input with nothing read is NULL.
//! - `_cgets_s(buffer, size, &read)` reads a line from the console, at
//!   most `size - 1` characters, and stores how many.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_fclose_nolock" | "clearerr_s" | "tmpfile_s" => 1,
        "_putw" | "_wfdopen" | "gets_s" | "tmpnam_s" | "_wtmpnam_s" => 2,
        "_cgets_s" => 3,
        "_fread_nolock" | "_fwrite_nolock" | "freopen_s" => 4,
        "fread_s" => 5,
        _ => return None,
    })
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let value = match name {
        "_fclose_nolock" | "_fread_nolock" | "_fwrite_nolock" => {
            let locking = name.trim_start_matches('_').trim_end_matches("_nolock");
            dispatch::call_nolock(ctx, memory, locking, a).and_then(|outcome| outcome.wide).unwrap_or(0)
        }
        "fread_s" => {
            let (buffer, size, unit, items, file) = (arg(0), arg(1), arg(2), arg(3), arg(4));
            if unit == 0 || items == 0 {
                0
            } else if buffer == 0 {
                invalid::parameter(ctx, memory, EINVAL);
                0
            } else if file == 0 {
                let _ = memory.fill_bytes_at(buffer, 0, size.min(1 << 20) as usize);
                invalid::parameter(ctx, memory, EINVAL);
                0
            } else {
                // (Read first: only data that is there and does not fit
                // is an error, one byte past the buffer shows it.)
                let most = unit.saturating_mul(items).min(size.saturating_add(1)).min(1 << 26) as usize;
                let data = stream_read(ctx, memory, file, most);
                if console_read::is_off(ctx, memory) {
                    0
                } else if data.len() as u64 > size {
                    let _ = memory.fill_bytes_at(buffer, 0, size.min(1 << 20) as usize);
                    invalid::parameter(ctx, memory, ERANGE);
                    0
                } else {
                    let _ = memory.write_bytes_at(buffer, &data);
                    data.len() as u64 / unit
                }
            }
        }
        "clearerr_s" => {
            if arg(0) == 0 {
                invalid::refused(ctx, memory, EINVAL)
            } else {
                answer(ctx, memory, "clearerr", a);
                0
            }
        }
        "_putw" => {
            if arg(1) == 0 {
                invalid::parameter(ctx, memory, EINVAL);
                u64::from(u32::MAX)
            } else {
                let block = static_block(ctx, memory, "putw", 8);
                let _ = memory.write_u32(block, arg(0) as u32);
                match answer(ctx, memory, "fwrite", &[u64::from(block), 1, 4, arg(1)]) {
                    4 => arg(0) as u32 as u64,
                    _ => u64::from(u32::MAX),
                }
            }
        }
        "_wfdopen" => {
            // (The mode's letters are ASCII.)
            let mode: Vec<u8> = wstr(memory, arg(1)).into_iter().map(|unit| u8::try_from(unit).unwrap_or(b'?')).collect();
            let narrow = static_cstr(ctx, memory, &mode);
            answer(ctx, memory, "_fdopen", &[arg(0), u64::from(narrow)])
        }
        "freopen_s" => {
            if arg(0) == 0 {
                invalid::refused(ctx, memory, EINVAL)
            } else {
                let _ = memory.write_ptr_at(arg(0), 0);
                if arg(3) == 0 || arg(2) == 0 {
                    invalid::refused(ctx, memory, EINVAL)
                } else if arg(1) == 0 {
                    // (No name: EBADF, and nothing called.)
                    set_errno(ctx, memory, EBADF);
                    u64::from(EBADF)
                } else {
                    let file = answer(ctx, memory, "freopen", &[arg(1), arg(2), arg(3)]);
                    let _ = memory.write_ptr_at(arg(0), file);
                    if file != 0 {
                        0
                    } else {
                        let block = errno_block(ctx, memory);
                        u64::from(memory.read_u32(block).unwrap_or(EINVAL))
                    }
                }
            }
        }
        "tmpfile_s" => {
            if arg(0) == 0 {
                invalid::refused(ctx, memory, EINVAL)
            } else {
                let name = answer(ctx, memory, "tmpnam", &[0]);
                let mode = static_cstr(ctx, memory, b"w+b");
                let file = answer(ctx, memory, "fopen", &[name, u64::from(mode)]);
                let _ = memory.write_ptr_at(arg(0), file);
                if file != 0 {
                    // (`_rmtmp` deletes them.)
                    let path = cstr(memory, name);
                    state(ctx, |s| s.temporary.push((file, path)));
                    0
                } else {
                    let block = errno_block(ctx, memory);
                    u64::from(memory.read_u32(block).unwrap_or(EINVAL))
                }
            }
        }
        "tmpnam_s" | "_wtmpnam_s" => {
            let wide = name == "_wtmpnam_s";
            if arg(0) == 0 {
                invalid::refused(ctx, memory, EINVAL)
            } else {
                let made = answer(ctx, memory, if wide { "_wtmpnam" } else { "tmpnam" }, &[0]);
                let text = units_at(memory, made, wide);
                if (text.len() as u64) < arg(1) {
                    write_units(memory, arg(0), &text, wide, true);
                    0
                } else {
                    if arg(1) != 0 {
                        write_units(memory, arg(0), &[], wide, true);
                    }
                    set_errno(ctx, memory, ERANGE);
                    u64::from(ERANGE)
                }
            }
        }
        "gets_s" => {
            let (buffer, size) = (arg(0), arg(1));
            if buffer == 0 || size == 0 {
                invalid::parameter(ctx, memory, EINVAL);
                return Some(ApiOutcome::wide(0, count));
            }
            let input = answer(ctx, memory, "__acrt_iob_func", &[0]);
            let mut line = Vec::new();
            let mut ended = false;
            loop {
                match stream_read(ctx, memory, input, 1).first() {
                    None => {
                        ended = true;
                        break;
                    }
                    Some(b'\n') => break,
                    Some(&byte) => line.push(byte),
                }
            }
            if console_read::is_off(ctx, memory) {
                0
            } else if line.len() as u64 >= size {
                // (What fitted stays behind the emptied first byte.)
                let _ = memory.write_bytes_at(buffer, &line[..size as usize]);
                let _ = memory.write_bytes_at(buffer, &[0]);
                invalid::parameter(ctx, memory, ERANGE);
                0
            } else if ended && line.is_empty() {
                let _ = memory.write_bytes_at(buffer, &[0]);
                0
            } else {
                put_c(memory, buffer, &line);
                buffer
            }
        }
        _ => {
            // _cgets_s(buffer, size, &read).
            let (buffer, size, read) = (arg(0), arg(1), arg(2));
            if buffer == 0 || size == 0 || read == 0 {
                invalid::refused(ctx, memory, EINVAL)
            } else {
                let mut line = Vec::new();
                while (line.len() as u64) < size - 1 {
                    match answer(ctx, memory, "_getche", &[]) as u32 {
                        0x0D | 0x0A | u32::MAX => break,
                        unit => line.push(unit as u8),
                    }
                }
                put_c(memory, buffer, &line);
                let _ = memory.write_ptr_at(read, line.len() as u64);
                0
            }
        }
    };
    Some(ApiOutcome::wide(value, count))
}
