//! The UCRT's descriptor and stream functions beyond the everyday ones
//! (`ucrt`): the character macros' functions (`getc`, `putc` and their
//! wide forms), wide lines (`fputws`, `fgetws`), `clearerr`, descriptors
//! made to point where another does (`_dup2`), 64-bit positions, sizes and
//! flushing (`_lseeki64`, `_chsize`, `_chsize_s`, `_commit`), the file-creation mask
//! and the narrow path functions. Python, Git (MinGW's MSVCRT) and the
//! .NET host use them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// `WEOF`, as the wide character functions return it.
const WEOF: u64 = 0xFFFF;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "getchar" | "getwchar" | "_fgetchar" | "_fgetwchar" | "_flushall" | "_fcloseall" | "_getmaxstdio" => 0,
        "_setmaxstdio" => 1,
        "getc" | "getwc" | "_putchar_nolock" | "putwchar" | "_fputchar" | "_fputwchar" | "clearerr" | "_telli64"
        | "_tell" | "_commit" | "_eof" | "_filelength" | "_filelengthi64" | "_umask" | "_unlink" | "_wunlink"
        | "_rmdir" | "_wmkdir" | "_mktemp" | "_wmktemp" | "_putws" | "_get_fmode" | "_fgetc_nolock"
        | "_getc_nolock" | "_fflush_nolock" => 1,
        "putc" | "putwc" | "fputws" | "_dup2" | "_chsize" | "_chsize_s" | "_umask_s" | "rename" | "_fputc_nolock"
        | "_putc_nolock" | "_ungetc_nolock" => 2,
        "fgetws" | "_lseeki64" | "_locking" => 3,
        _ => return None,
    })
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    let signed = |value: i64| Some(ApiOutcome::wide(value as u64, count));
    // The same function as the main part's under another name.
    let same = |memory: &mut dyn GuestMemory, function: &str, args: &[u64]| {
        // (Under the stream's lock, which the `_nolock` ones do not take.)
        let call = if name.ends_with("_nolock") { super::dispatch::call_nolock } else { super::call };
        call(ctx, memory, function, args).map(|o| ApiOutcome { arg_count: count, ..o })
    };
    let stdin = |memory: &mut dyn GuestMemory| standard_stream(ctx, memory, 0) as u64;
    let stdout = |memory: &mut dyn GuestMemory| standard_stream(ctx, memory, 1) as u64;
    match name {
        // ── Characters ──
        "getc" | "_getc_nolock" | "_fgetc_nolock" => same(memory, "fgetc", &[arg(0)]),
        "getwc" => same(memory, "fgetwc", &[arg(0)]),
        "putc" | "_putc_nolock" | "_fputc_nolock" => same(memory, "fputc", &[arg(0), arg(1)]),
        "putwc" => same(memory, "fputwc", &[arg(0), arg(1)]),
        "_ungetc_nolock" => same(memory, "ungetc", &[arg(0), arg(1)]),
        "getchar" | "_fgetchar" => {
            let file = stdin(memory);
            same(memory, "fgetc", &[file])
        }
        "getwchar" | "_fgetwchar" => {
            let file = stdin(memory);
            same(memory, "fgetwc", &[file])
        }
        "_putchar_nolock" | "_fputchar" => {
            let file = stdout(memory);
            same(memory, "fputc", &[arg(0), file])
        }
        "putwchar" | "_fputwchar" => {
            let file = stdout(memory);
            same(memory, "fputwc", &[arg(0), file])
        }
        // ── Wide lines ──
        "fputws" | "_putws" => {
            let mut text = wstr(memory, arg(0));
            let file = if name == "_putws" {
                text.push(b'\n' as u16);
                stdout(memory)
            } else {
                arg(1)
            };
            // In the C locale: a character it cannot convert ends it,
            // what came before written, WEOF and EILSEQ (#782). To a
            // stream in another mode than text: the units (#942).
            let (bytes, failed) = if stream_mode(ctx, file) != textmode::Mode::Text {
                (text.iter().flat_map(|u| u.to_le_bytes()).collect(), false)
            } else {
                match crt_ctype(ctx, memory).narrow(&text) {
                    Ok(bytes) => (bytes, false),
                    Err(before) => (before, true),
                }
            };
            // (fputws's failure is -1 as an int, crtlocale.c's streams,
            // #942.)
            let failure = if name == "fputws" { u64::MAX } else { WEOF };
            match stream_write(ctx, memory, file, &bytes) {
                Some(_) if !failed => ok(0),
                Some(_) => {
                    set_errno(ctx, memory, EILSEQ);
                    ok(failure)
                }
                None => ok(failure),
            }
        }
        "fgetws" => {
            // fgetws(buffer, units, stream): a line, its newline kept.
            // (The buffer whole: above 4 GiB the line went to its low
            // half, #2247.)
            let (buffer, capacity, file) = (arg(0), arg(1), arg(2));
            // A stream in another mode than text: its units (#942).
            let mode = stream_mode(ctx, file);
            if mode != textmode::Mode::Text {
                let mut units = Vec::new();
                while (units.len() as u64) + 1 < capacity {
                    let Some(unit) = wide_unit(ctx, memory, file, mode) else { break };
                    units.push(unit);
                    if unit == 0x0A {
                        break;
                    }
                }
                if units.is_empty() || console_read::is_off(ctx, memory) {
                    return ok(0);
                }
                put_w(memory, buffer, &units);
                return ok(buffer);
            }
            let line = read_line(ctx, memory, file, capacity.saturating_sub(1) as usize);
            if line.is_empty() || capacity == 0 || console_read::is_off(ctx, memory) {
                return ok(0);
            }
            // In the C locale (#785): a line with bytes that are no
            // character in it is NULL and EILSEQ.
            let Ok(units) = crt_ctype(ctx, memory).widen(&line) else {
                set_errno(ctx, memory, EILSEQ);
                return ok(0);
            };
            put_w(memory, buffer, &units);
            ok(buffer)
        }
        "clearerr" => {
            update_stream(ctx, arg(0), |s| {
                s.eof = false;
                s.error = false;
            });
            ok(0)
        }
        "_fflush_nolock" => {
            if arg(0) == 0 {
                flush_streams(ctx, memory);
                return ok(0);
            }
            if flush_stream(ctx, memory, arg(0)) {
                ok(0)
            } else {
                signed(-1)
            }
        }
        // Every stream's buffer written (#999); how many streams are open,
        // the standard three among them (Windows: 4 with one file open).
        "_flushall" => {
            flush_streams(ctx, memory);
            let standard: Vec<u32> = (0..3).filter_map(|i| state(ctx, |s| s.statics.get(&format!("iob{i}")).copied())).collect();
            let others = state(ctx, |s| s.streams.keys().filter(|va| !standard.contains(va)).count());
            ok(3 + others as u64)
        }
        "_fcloseall" => {
            // The streams the program opened (not the standard three).
            let standard: Vec<u32> = (0..3).filter_map(|i| state(ctx, |s| s.statics.get(&format!("iob{i}")).copied())).collect();
            let open: Vec<(u32, i32)> = state(ctx, |s| {
                s.streams.iter().filter(|(va, st)| st.fd > 2 && !standard.contains(va)).map(|(&va, st)| (va, st.fd)).collect()
            });
            for (va, fd) in &open {
                flush_stream(ctx, memory, u64::from(*va));
                state(ctx, |s| {
                    s.buffers.remove(va);
                    s.streams.remove(va)
                });
                close_fd(ctx, *fd);
            }
            ok(open.len() as u64)
        }
        // ── Descriptors ──
        "_dup2" => {
            let (from, to) = (p(0) as i32, p(1) as i32);
            let Some(fd) = fd_of(ctx, from) else {
                set_errno(ctx, memory, EBADF);
                return signed(-1);
            };
            if to < 0 {
                set_errno(ctx, memory, EBADF);
                return signed(-1);
            }
            if from == to {
                return ok(0);
            }
            let copy = duplicate(ctx, memory, fd);
            if state(ctx, |s| s.fds.contains_key(&to)) {
                close_fd_handle(ctx, memory, to);
            }
            state(ctx, |s| s.fds.insert(to, copy));
            // In its mode, appending if it did; inheritable (#2145).
            set_fd_mode(ctx, to, fd_mode(ctx, from));
            let kept = state(ctx, |s| s.fd_text.get(&from).map_or(0, |t| t.flags));
            set_fd_flags(ctx, to, kept & !inherit::FNOINHERIT);
            ok(0)
        }
        "_lseeki64" => match fd_of(ctx, p(0) as i32) {
            Some(Fd::File(handle)) => match crt::seek_file(ctx, handle, arg(1) as i64, p(2)) {
                Some(position) => ok(position),
                None => {
                    set_errno(ctx, memory, EINVAL);
                    signed(-1)
                }
            },
            // A console or pipe cannot be positioned (ESPIPE is EINVAL here).
            Some(Fd::Std(_)) => {
                set_errno(ctx, memory, EINVAL);
                signed(-1)
            }
            None => {
                set_errno(ctx, memory, EBADF);
                signed(-1)
            }
        },
        "_telli64" | "_tell" => match fd_of(ctx, p(0) as i32) {
            Some(Fd::File(handle)) => match crt::seek_file(ctx, handle, 0, 1) {
                Some(position) => ok(if name == "_tell" { position.min(i32::MAX as u64) } else { position }),
                None => signed(-1),
            },
            _ => {
                set_errno(ctx, memory, EBADF);
                signed(-1)
            }
        },
        "_commit" => match fd_of(ctx, p(0) as i32) {
            // FlushFileBuffers of the descriptor's handle (#1833): failed
            // (a descriptor not open to write), -1 with errno EBADF and
            // _doserrno its error, as the C runtime's _commit leaves them.
            Some(Fd::File(handle)) => {
                let refused = crate::win32::sync::access::file_denies(ctx, handle, crate::win32::sync::access::FILE_WRITE_DATA | crate::win32::sync::access::FILE_APPEND_DATA);
                match if refused { Err(5) } else { crt::flush_file(ctx, handle) } {
                    Ok(()) => ok(0),
                    Err(code) => {
                        set_errno(ctx, memory, EBADF);
                        let block = super::errno_block(ctx, memory);
                        let _ = memory.write_u32(block + 4, code);
                        signed(-1)
                    }
                }
            }
            Some(Fd::Std(_)) => ok(0),
            None => {
                set_errno(ctx, memory, EBADF);
                signed(-1)
            }
        },
        // Byte-range locks: one program has its files to itself here.
        "_locking" => match fd_of(ctx, p(0) as i32) {
            Some(_) => ok(0),
            None => {
                set_errno(ctx, memory, EBADF);
                signed(-1)
            }
        },
        // (fd, size): _chsize's size is a long and it gives 0 or -1;
        // _chsize_s's a 64-bit one and it gives the errno.
        "_chsize" => match change_size(ctx, memory, p(0) as i32, p(1) as i32 as i64) {
            0 => ok(0),
            _ => signed(-1),
        },
        "_chsize_s" => ok(change_size(ctx, memory, p(0) as i32, arg(1) as i64) as u64),
        "_eof" => match fd_of(ctx, p(0) as i32) {
            Some(Fd::File(handle)) => {
                let at = crt::seek_file(ctx, handle, 0, 1).unwrap_or(0);
                ok(u64::from(at >= crt::file_size(ctx, handle).unwrap_or(0)))
            }
            Some(Fd::Std(_)) => ok(0),
            None => {
                set_errno(ctx, memory, EBADF);
                signed(-1)
            }
        },
        "_filelength" | "_filelengthi64" => match fd_of(ctx, p(0) as i32).and_then(|fd| match fd {
            Fd::File(handle) => crt::file_size(ctx, handle),
            Fd::Std(_) => None,
        }) {
            Some(size) => ok(size),
            None => {
                set_errno(ctx, memory, EBADF);
                signed(-1)
            }
        },
        // ── The file-creation mask ──
        "_umask" => {
            let previous = state(ctx, |s| std::mem::replace(&mut s.umask, p(0) & 0x180));
            ok(previous as u64)
        }
        "_umask_s" => {
            // (No place for the mask before, or bits that are none: the
            // invalid-parameter handler, and the mask before reads 0.)
            if arg(1) == 0 || p(0) & !0x180 != 0 {
                if arg(1) != 0 {
                    let _ = memory.write_u32_at(arg(1), 0);
                }
                return ok(invalid::refused(ctx, memory, EINVAL));
            }
            let previous = state(ctx, |s| std::mem::replace(&mut s.umask, p(0)));
            if arg(1) != 0 {
                let _ = memory.write_u32_at(arg(1), previous);
            }
            ok(0)
        }
        "_get_fmode" => {
            // (The UCRT's starts as _O_TEXT, MSVCRT's as 0: `msvcrt64`.)
            let mode = static_block(ctx, memory, "fmode", 4);
            let value = match memory.read_u32(mode).unwrap_or(0) {
                0 => textmode::O_TEXT,
                value => value,
            };
            if arg(0) != 0 {
                let _ = memory.write_u32_at(arg(0), value);
            }
            ok(0)
        }
        // ── Paths ──
        "_unlink" => same(memory, "remove", &[arg(0)]),
        "_wunlink" => same(memory, "_wremove", &[arg(0)]),
        "_rmdir" | "_wmkdir" => {
            let wide = name == "_wmkdir";
            let path = path_arg(ctx, memory, arg(0), wide);
            let op = if wide { FileOp::CreateFolder } else { FileOp::Delete };
            let result = crt::resolve(ctx, &path, op).map(|host| {
                if wide {
                    std::fs::create_dir(host)
                } else {
                    std::fs::remove_dir(&host).inspect(|()| crt::note_deleted(&host))
                }
            });
            match result {
                Ok(Ok(())) => ok(0),
                Ok(Err(error)) => {
                    set_dos_error(ctx, memory, win32_error_of(&error));
                    signed(-1)
                }
                Err(error) => {
                    set_dos_error(ctx, memory, error);
                    signed(-1)
                }
            }
        }
        "rename" => {
            let (from, to) = (path_arg(ctx, memory, arg(0), false), path_arg(ctx, memory, arg(1), false));
            match super::rename(ctx, &from, &to) {
                Ok(()) => ok(0),
                Err(error) => {
                    set_dos_error(ctx, memory, error);
                    signed(-1)
                }
            }
        }
        "_mktemp" | "_wmktemp" => {
            // The template's trailing XXXXXX made into a name not in use.
            let wide = name == "_wmktemp";
            let template = units_at(memory, arg(0), wide);
            let pid = ctx.shared.borrow().pid;
            let utf8 = crt::paths_utf8(ctx, memory);
            let Some(name) = temporary_name(&template, pid, |candidate| {
                // (A path: whole, or from the code page, #706.)
                let bytes: Vec<u8> = candidate.iter().map(|&unit| unit as u8).collect();
                let path = if wide { crt::wide_path(candidate) } else if utf8 { bytes } else { crt::ansi_path(&bytes) };
                crt::host_path_in(ctx, &path).is_some_and(|host| host.exists())
            }) else {
                // (No XXXXXX to fill: the template emptied and the
                // invalid-parameter handler, #2424.)
                write_units(memory, arg(0), &[], wide, true);
                invalid::parameter(ctx, memory, EINVAL);
                return ok(0);
            };
            write_units(memory, arg(0), &name, wide, true);
            ok(arg(0))
        }
        // ── The limit of streams (#1885, tbird1885.c) ──
        "_getmaxstdio" => ok(u64::from(max_streams(ctx))),
        "_setmaxstdio" => match set_max_streams(ctx, p(0) as i32) {
            Ok(limit) => ok(u64::from(limit)),
            Err(errno) => {
                // (A limit that is none goes to the invalid-parameter
                // handler, #2424.)
                if let Some(errno) = errno {
                    invalid::parameter(ctx, memory, errno);
                }
                signed(-1)
            }
        },
        _ => None,
    }
}

/// MSVCRT's `_iob` (`__iob_func`): its three standard streams as one
/// array of `FILE`s (48 bytes each in x64, 32 in 32-bit code), which
/// MinGW's `stdout` (`&__iob_func()[1]`) indexes. Each is a stream of
/// its own on the standard descriptor, `_file` where MSVCRT keeps it.
pub(crate) fn msvcrt_iob(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    if let Some(va) = state(ctx, |s| s.statics.get("msvcrt_iob").copied()) {
        return va;
    }
    let base = alloc(ctx, 3 * 48);
    let _ = memory.write_bytes(base, &[0u8; 3 * 48]);
    adopt_iob(ctx, memory, base);
    base
}

/// The block at `base`, zeroed, is `_iob` (`msvcrt_iob`) from now on.
pub(super) fn adopt_iob(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: u32) {
    let (size, file_at) = if memory.ptr_size() == 8 { (48, 0x1C) } else { (32, 0x10) };
    for index in 0..3u32 {
        let file = base + index * size;
        let _ = memory.write_u32(file + file_at, index);
        state(ctx, |s| s.streams.insert(file, Stream { fd: index as i32, msvcrt: true, standard: Some(index), ..Stream::default() }));
    }
    state(ctx, |s| s.statics.insert("msvcrt_iob".into(), base));
}

/// A line of at most `limit` bytes from a stream, its newline kept.
fn read_line(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u64, limit: usize) -> Vec<u8> {
    let mut line = Vec::new();
    while line.len() < limit {
        let byte = stream_read(ctx, memory, file, 1);
        let Some(&b) = byte.first() else { break };
        line.push(b);
        if b == b'\n' {
            break;
        }
    }
    line
}

/// `_chsize` and `_chsize_s` (#1190, chsize1190.c): set descriptor `fd`'s
/// file to `size` bytes, cutting it off or growing it with zeros (in text
/// mode too, and over byte-range locks). The descriptor's position stays
/// where it was, also past the new end. A negative size is EINVAL, a
/// descriptor not open EBADF (`_doserrno` left alone); a descriptor that
/// cannot write EACCES with `_doserrno` ERROR_ACCESS_DENIED, unless the
/// size is already the one asked. Gives the errno (0 when done).
fn change_size(ctx: &ApiContext, memory: &mut dyn GuestMemory, fd: i32, size: i64) -> u32 {
    const ERROR_ACCESS_DENIED: u32 = 5;
    if size < 0 {
        set_errno(ctx, memory, EINVAL);
        return EINVAL;
    }
    let Some(Fd::File(handle)) = fd_of(ctx, fd) else {
        set_errno(ctx, memory, EBADF);
        return EBADF;
    };
    if crt::file_size(ctx, handle) == Some(size as u64) {
        return 0;
    }
    let done = ctx.shared.borrow().files.get(&handle).is_some_and(|f| f.set_len(size as u64).is_ok());
    if !done {
        return set_dos_error(ctx, memory, ERROR_ACCESS_DENIED);
    }
    crate::win32::kernel32::after_handle_write(ctx, handle);
    0
}

/// The UCRT's limit of streams open at once: 512 until `_setmaxstdio`
/// changes it.
fn max_streams(ctx: &ApiContext) -> u32 {
    match state(ctx, |s| s.max_streams) {
        0 => 512,
        limit => limit,
    }
}

/// `_setmaxstdio(limit)`, as Windows' UCRT has it (#1885, tbird1885.c,
/// 32- and 64-bit alike): any limit from 3 (the standard streams,
/// `_IOB_ENTRIES`) to 8192 is taken and given back; one outside that is
/// EINVAL (`Err(Some)`). One below the streams open (the three standard
/// ones always count) is refused with errno left alone (`Err(None)`):
/// with 40 more streams open, 30 failed, 50 was taken.
fn set_max_streams(ctx: &ApiContext, limit: i32) -> Result<u32, Option<u32>> {
    if !(3..=8192).contains(&limit) {
        return Err(Some(EINVAL));
    }
    let open = state(ctx, |s| {
        let standard: Vec<u32> = (0..3).filter_map(|i| s.statics.get(&format!("iob{i}")).copied()).collect();
        3 + s.streams.iter().filter(|(va, stream)| !stream.msvcrt && !standard.contains(va)).count()
    });
    if (limit as usize) < open {
        return Err(None);
    }
    state(ctx, |s| s.max_streams = limit as u32);
    Ok(limit as u32)
}

/// What another descriptor for `fd` has: a handle of its own to the same
/// file or pipe, as DuplicateHandle makes it. Closing the one leaves the
/// other: GCC's driver hands each program it starts copies of its standard
/// output and error and closes them, and with one handle for both a pipe
/// was gone after the first: an IDE never saw the linker's errors (#2963).
/// (Inheritable, as the C runtime duplicates it: a child it starts gets
/// the descriptor, #2145.)
pub(super) fn duplicate(ctx: &ApiContext, memory: &mut dyn GuestMemory, fd: Fd) -> Fd {
    let Fd::File(handle) = fd else { return fd };
    let out = static_block(ctx, memory, "duplicate", 8);
    let args = [u32::MAX, handle, u32::MAX, out, 0, 1, 2];
    let made = match crate::win32::ipc::call(ctx, memory, "DuplicateHandle", &args.map(u64::from)) {
        Some(outcome) => outcome.value,
        None => win32(ctx, memory, "KERNEL32.dll", "DuplicateHandle", &args),
    };
    // (Every handle value in use, #1466: the same handle.)
    match memory.read_u32(out) {
        Some(copy) if made != 0 && copy != 0 => Fd::File(copy),
        _ => fd,
    }
}

/// `_mktemp`'s name: the template's six trailing X's become a letter and
/// the process's number, the first letter from 'a' whose name `taken`
/// says is free.
fn temporary_name(template: &[u16], pid: u32, taken: impl Fn(&[u16]) -> bool) -> Option<Vec<u16>> {
    let x = b'X' as u16;
    if template.len() < 6 || template[template.len() - 6..].iter().any(|&u| u != x) {
        return None;
    }
    let stem = &template[..template.len() - 6];
    let number: Vec<u16> = format!("{:05}", pid % 100_000).encode_utf16().collect();
    (b'a'..=b'z').map(|letter| {
        let mut name = stem.to_vec();
        name.push(letter as u16);
        name.extend_from_slice(&number);
        name
    }).find(|name| !taken(name))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    use super::super::tests::Sparse;

    fn value(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u64]) -> u64 {
        super::super::call(ctx, memory, name, args).unwrap().wide.unwrap()
    }

    #[test]
    fn characters_come_back_and_errors_clear() {
        // Python reads with getc after ungetc; clearerr resets the flags.
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        let file = value(&ctx, &mut m, "__acrt_iob_func", &[0]);
        assert_eq!(value(&ctx, &mut m, "ungetc", &[b'x' as u64, file]), b'x' as u64);
        assert_eq!(value(&ctx, &mut m, "getc", &[file]), b'x' as u64);
        update_stream(&ctx, file, |s| {
            s.eof = true;
            s.error = true;
        });
        assert_eq!(value(&ctx, &mut m, "feof", &[file]), 1);
        value(&ctx, &mut m, "clearerr", &[file]);
        assert_eq!((value(&ctx, &mut m, "feof", &[file]), value(&ctx, &mut m, "ferror", &[file])), (0, 0));
    }

    #[test]
    fn dup2_points_a_descriptor_where_another_is() {
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        assert_eq!(value(&ctx, &mut m, "_dup2", &[2, 7]), 0);
        assert!(matches!(fd_of(&ctx, 7), Some(Fd::Std(2))));
        assert_eq!(value(&ctx, &mut m, "_dup2", &[40, 7]) as i64, -1, "no such descriptor");
        assert_eq!(value(&ctx, &mut m, "_lseeki64", &[1, 0, 1]) as i64, -1, "the console has no position");
        assert_eq!(value(&ctx, &mut m, "_lseeki64", &[41, 0, 1]) as i64, -1);
        assert_eq!(value(&ctx, &mut m, "_commit", &[1]), 0);
        assert_eq!(value(&ctx, &mut m, "_locking", &[1, 0, 10]), 0);
    }

    #[test]
    fn the_file_creation_mask() {
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        assert_eq!(value(&ctx, &mut m, "_umask", &[0x80]), 0);
        assert_eq!(value(&ctx, &mut m, "_umask", &[0]), 0x80);
        assert_eq!(value(&ctx, &mut m, "_umask_s", &[0x100, 0x500]), 0);
        assert_eq!(m.read_u32(0x500), Some(0));
    }

    #[test]
    fn msvcrt_streams_are_one_array() {
        // MinGW's stdout is &__iob_func()[1]: 48 bytes on in x64.
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        let base = msvcrt_iob(&ctx, &mut m);
        assert_eq!(msvcrt_iob(&ctx, &mut m), base, "made once");
        for index in 0..3u32 {
            let file = base + 48 * index;
            assert_eq!(m.read_u32(file + 0x1C), Some(index), "_file");
            assert_eq!(value(&ctx, &mut m, "_fileno", &[file as u64]), index as u64);
        }
    }

    /// Windows' answers (tbird1885.c, Server 2022 and 2025, 32- and 64-bit
    /// alike): `_setmaxstdio(n)`'s result and errno, `_getmaxstdio` after.
    #[test]
    fn setmaxstdio_takes_3_to_8192_as_windows_does() {
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        assert_eq!(value(&ctx, &mut m, "_getmaxstdio", &[]), 512);
        for (limit, ret, errno, max) in [
            (2048i64, 2048i64, 0u32, 2048u64), (8192, 8192, 0, 8192), (8193, -1, 22, 8192), (512, 512, 0, 512),
            (20, 20, 0, 20), (19, 19, 0, 19), (4, 4, 0, 4), (3, 3, 0, 3), (2, -1, 22, 3), (0, -1, 22, 3),
            (-1, -1, 22, 3), (600, 600, 0, 600), (513, 513, 0, 513), (100_000, -1, 22, 513),
        ] {
            let errno_at = errno_block(&ctx, &mut m);
            m.write_u32(errno_at, 0);
            // A 32-bit caller's -1 is 0xFFFFFFFF in its slot.
            let got = value(&ctx, &mut m, "_setmaxstdio", &[limit as u32 as u64]);
            assert_eq!(got as u32 as i32 as i64, ret, "_setmaxstdio({limit})");
            assert_eq!(m.read_u32(errno_at), Some(errno), "errno of _setmaxstdio({limit})");
            assert_eq!(value(&ctx, &mut m, "_getmaxstdio", &[]), max, "after _setmaxstdio({limit})");
        }
    }

    #[test]
    fn setmaxstdio_keeps_a_limit_above_the_streams_open() {
        // With 40 streams open besides the standard ones, Windows refused
        // 20 and 30 (errno left alone) and took 50; closed again, 20.
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        let stdout = value(&ctx, &mut m, "__acrt_iob_func", &[1]);
        assert_ne!(stdout, 0);
        let opened: Vec<u32> = (0..40).map(|_| new_stream(&ctx, &mut m, 1)).collect();
        let errno_at = errno_block(&ctx, &mut m);
        for (limit, ret) in [(20i64, -1i64), (30, -1), (50, 50)] {
            m.write_u32(errno_at, 0);
            assert_eq!(value(&ctx, &mut m, "_setmaxstdio", &[limit as u64]) as u32 as i32 as i64, ret, "{limit}");
            assert_eq!(m.read_u32(errno_at), Some(0));
        }
        assert_eq!(value(&ctx, &mut m, "_getmaxstdio", &[]), 50);
        state(&ctx, |s| opened.iter().for_each(|va| { s.streams.remove(va); }));
        assert_eq!(value(&ctx, &mut m, "_setmaxstdio", &[20]), 20);
    }

    #[test]
    fn mktemp_fills_the_six_xs_with_a_free_name() {
        let template: Vec<u16> = "tmpXXXXXX".encode_utf16().collect();
        let first = temporary_name(&template, 7, |_| false).unwrap();
        assert_eq!(first.len(), template.len());
        assert_eq!(String::from_utf16_lossy(&first[..4]), "tmpa");
        // 'a' taken: the next letter.
        let second = temporary_name(&template, 7, |name| name[3] == b'a' as u16).unwrap();
        assert_eq!(second[3], b'b' as u16);
        assert_eq!(temporary_name(&"tmpXX".encode_utf16().collect::<Vec<_>>(), 7, |_| false), None);
    }
}
