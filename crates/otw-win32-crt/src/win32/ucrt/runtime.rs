//! The UCRT's run-time odds and ends that Python and Git's MinGW runtime
//! call at start-up: signal handlers (`signal`), the rounding mode
//! (`__fpe_flt_rounds`), the error message table (`__sys_errlist`), the
//! per-thread invalid-parameter handler, collation (`wcsxfrm`) and the
//! multibyte conversions (`mbstowcs`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// `SIG_DFL`, `SIG_IGN` and `SIG_ERR`; `SIG_SGE` and `SIG_ACK`, which
/// `signal` refuses.
const SIG_DFL: u64 = 0;
const SIG_IGN: u64 = 1;
const SIG_SGE: u64 = 3;
const SIG_ACK: u64 = 4;
const SIG_ERR: u64 = u64::MAX;

pub const SIGINT: u32 = 2;
pub const SIGILL: u32 = 4;
pub const SIGFPE: u32 = 8;
pub const SIGSEGV: u32 = 11;
pub const SIGBREAK: u32 = 21;
pub const SIGABRT: u32 = 22;
/// SIGABRT's old number, the same signal.
const SIGABRT_COMPAT: u32 = 6;

/// The signals the C library knows: SIGINT, SIGILL, SIGFPE, SIGSEGV,
/// SIGTERM, SIGBREAK, SIGABRT.
const SIGNALS: [u32; 7] = [SIGINT, SIGILL, SIGFPE, SIGSEGV, 15, SIGBREAK, SIGABRT];

/// `_FPE_EXPLICITGEN`: the code a SIGFPE handler gets from `raise`.
const FPE_EXPLICITGEN: u32 = 0x8C;

/// What `_XcptFilter` answers to go on at the exception's context.
const EXCEPTION_CONTINUE_EXECUTION: i32 = -1;

/// Signal `number` as the C library keys it (SIGABRT for its old number),
/// if it is one.
fn known(number: u32) -> Option<u32> {
    let number = if number == SIGABRT_COMPAT { SIGABRT } else { number };
    SIGNALS.contains(&number).then_some(number)
}

/// The signals a CPU exception raises (SIGSEGV, SIGILL, SIGFPE): each
/// thread has its own handlers for them, the others are the process's, as
/// in Windows' C runtimes (MSVCRT's and the UCRT's per-thread copy of the
/// exception-action table; #332).
fn per_thread(number: u32) -> bool {
    matches!(number, SIGILL | SIGFPE | SIGSEGV)
}

/// The handler of signal `number` (a known one) for `thread`.
fn handler_of(ctx: &ApiContext, thread: u32, number: u32) -> u64 {
    state(ctx, |s| {
        (if per_thread(number) { s.thread_signals.get(&(thread, number)) } else { s.signals.get(&number) }).copied()
    })
    .unwrap_or(SIG_DFL)
}

/// Set the handler of signal `number` for `thread`: the one before.
fn set_handler(ctx: &ApiContext, thread: u32, number: u32, handler: u64) -> u64 {
    state(ctx, |s| {
        if per_thread(number) { s.thread_signals.insert((thread, number), handler) } else { s.signals.insert(number, handler) }
    })
    .unwrap_or(SIG_DFL)
}

/// The signal a CPU exception raises, as the C runtime's
/// exception-action table maps it, and for SIGFPE the `_FPE_` code its
/// handler gets: an access violation is SIGSEGV; an illegal or privileged
/// instruction SIGILL; the floating-point faults SIGFPE. An integer
/// division by zero or overflow raises none (the table has no entry for
/// them, in MSVCRT, the UCRT or Wine): it goes to the top-level filter.
pub fn exception_signal(code: u32) -> Option<(u32, Option<u32>)> {
    Some(match code {
        0xC000_0005 => (SIGSEGV, None),
        0xC000_001D | 0xC000_0096 => (SIGILL, None),
        0xC000_008D => (SIGFPE, Some(0x82)), // _FPE_DENORMAL
        0xC000_008E => (SIGFPE, Some(0x83)), // _FPE_ZERODIVIDE
        0xC000_008F => (SIGFPE, Some(0x86)), // _FPE_INEXACT
        0xC000_0090 => (SIGFPE, Some(0x81)), // _FPE_INVALID
        0xC000_0091 => (SIGFPE, Some(0x84)), // _FPE_OVERFLOW
        0xC000_0092 => (SIGFPE, Some(0x8A)), // _FPE_STACKOVERFLOW
        0xC000_0093 => (SIGFPE, Some(0x85)), // _FPE_UNDERFLOW
        0xC000_02B4 => (SIGFPE, Some(0x8E)), // _FPE_MULTIPLE_FAULTS (SSE)
        0xC000_02B5 => (SIGFPE, Some(0x8D)), // _FPE_MULTIPLE_TRAPS (SSE)
        _ => return None,
    })
}

/// The calling thread's `*__pxcptinfoptrs()`: where the pointers of the
/// exception its signal handler runs for are kept; `__fpecode()` 8 bytes on.
pub fn exception_pointers_slot(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    errno_block(ctx, memory) + 8
}

/// Call `handler` for signal `number` as the C runtime does, the thread's
/// `*__pxcptinfoptrs()` set to `pointers` (and its `_fpecode` to `fpe`,
/// passed as the second argument, for SIGFPE) while it runs, and back
/// after (unless the handler went elsewhere, with a longjmp).
fn call_handler(ctx: &ApiContext, memory: &mut dyn GuestMemory, number: u32, handler: u64, pointers: u64, fpe: Option<u32>) {
    let slot = exception_pointers_slot(ctx, memory);
    let saved = memory.read_ptr(slot).unwrap_or(0);
    let saved_fpe = memory.read_u32(slot + 8).unwrap_or(0);
    let _ = memory.write_ptr(slot, pointers);
    let mut args = vec![u64::from(number)];
    if let Some(fpe) = fpe {
        let _ = memory.write_u32(slot + 8, fpe);
        args.push(u64::from(fpe));
    }
    let _ = memory.call_guest_at(handler, &args);
    if memory.resume_pending() || memory.stopping() {
        return;
    }
    let _ = memory.write_ptr(slot, saved);
    let _ = memory.write_u32(slot + 8, saved_fpe);
}

/// The signal part of MSVCRT's `_XcptFilter(code, pointers)` and the
/// UCRT's `_seh_filter_exe`, the filters of the C runtime's `__except`
/// round `main` (#332): for an exception that raises a signal (SIGSEGV,
/// SIGILL, SIGFPE: `exception_signal`) whose handler the thread set, the
/// handler is reset to SIG_DFL and called with `*__pxcptinfoptrs()` the
/// pointers, and the answer is EXCEPTION_CONTINUE_EXECUTION (with
/// SIG_IGN, without a call). `None` with no signal or SIG_DFL: the
/// caller's own answer (MSVCRT's UnhandledExceptionFilter, the UCRT's
/// EXCEPTION_CONTINUE_SEARCH).
pub fn exception_filter(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: u32, pointers: u64) -> Option<i32> {
    let (number, fpe) = exception_signal(code)?;
    let thread = memory.current_thread();
    let handler = handler_of(ctx, thread, number);
    if handler == SIG_DFL {
        return None;
    }
    if handler != SIG_IGN {
        set_handler(ctx, thread, number, SIG_DFL);
        call_handler(ctx, memory, number, handler, pointers, fpe);
    }
    Some(EXCEPTION_CONTINUE_EXECUTION)
}

/// `raise(number)`: the handler called (reset to SIG_DFL first; for
/// SIGSEGV, SIGILL and SIGFPE with no exception's pointers, SIGFPE's with
/// `_FPE_EXPLICITGEN`) and 0; with SIG_IGN, 0; -1 for no such signal.
/// `Err` with SIG_DFL: the process ends with 3.
fn raise(ctx: &ApiContext, memory: &mut dyn GuestMemory, number: u32) -> Result<i32, ()> {
    let Some(number) = known(number) else {
        // (No such signal: the invalid-parameter handler, #2424; errno
        // is EINVAL when it runs, crt2480.)
        invalid::parameter(ctx, memory, EINVAL);
        return Ok(-1);
    };
    let thread = memory.current_thread();
    let handler = handler_of(ctx, thread, number);
    if handler == SIG_DFL {
        return Err(());
    }
    if handler != SIG_IGN {
        set_handler(ctx, thread, number, SIG_DFL);
        if per_thread(number) {
            call_handler(ctx, memory, number, handler, 0, (number == SIGFPE).then_some(FPE_EXPLICITGEN));
        } else {
            let _ = memory.call_guest_at(handler, &[u64::from(number)]);
        }
    }
    Ok(0)
}

/// `abort`'s raise(SIGABRT) before it ends the process: the program's
/// handler, if it set one, is called (and reset).
pub(super) fn abort_signal(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let handler = handler_of(ctx, memory.current_thread(), SIGABRT);
    if handler != SIG_DFL && handler != SIG_IGN {
        let _ = raise(ctx, memory, SIGABRT);
    }
}

/// What the program's `signal` set for signal `number`, for a Ctrl+C
/// the console delivers (SIGINT, SIGBREAK): `None` for the default; a
/// handler given is reset to the default, as C does before calling it
/// (`SIG_IGN`, 1, is given as it is).
pub fn take_signal_handler(ctx: &ApiContext, number: u32) -> Option<u64> {
    let handler = state(ctx, |s| s.signals.get(&number).copied()).filter(|&h| h != SIG_DFL)?;
    if handler != SIG_IGN {
        state(ctx, |s| s.signals.insert(number, SIG_DFL));
    }
    Some(handler)
}

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "__fpe_flt_rounds" | "__sys_errlist" | "__sys_nerr" | "_heapmin" | "_get_thread_local_invalid_parameter_handler"
        | "__threadid" | "__threadhandle" => 0,
        "_set_thread_local_invalid_parameter_handler" | "_get_errno" | "_get_doserrno" | "raise" => 1,
        "__pxcptinfoptrs" | "__fpecode" => 0,
        "signal" => 2,
        "btowc" => 1,
        "_get_current_locale" => 0,
        "___mb_cur_max_l_func" | "_mbstrlen" => 1,
        "mblen" | "wctomb" | "_wcreate_locale" | "_mbstrlen_l" | "_mbstrnlen" => 2,
        "wcsxfrm" | "strxfrm" | "mbstowcs" | "mbtowc" | "_mblen_l" | "_wctomb_l" | "_mbstrnlen_l" => 3,
        "_mbstowcs_l" | "_wcstombs_l" | "_mbtowc_l" | "wctomb_s" => 4,
        "mbstowcs_s" | "wcstombs_s" | "_wctomb_s_l" => 5,
        "_mbstowcs_s_l" | "_wcstombs_s_l" => 6,
        _ => return None,
    })
}

/// An `_l` conversion function (#796): the function it is with the
/// current locale, and which argument its `_locale_t` is (the last).
fn in_a_locale(name: &str) -> Option<(&'static str, usize)> {
    Some(match name {
        "_mbstowcs_l" => ("mbstowcs", 3),
        "_mbstowcs_s_l" => ("mbstowcs_s", 5),
        "_wcstombs_s_l" => ("wcstombs_s", 5),
        "_mbtowc_l" => ("mbtowc", 3),
        "_mblen_l" => ("mblen", 2),
        "_wctomb_l" => ("wctomb", 2),
        "_wctomb_s_l" => ("wctomb_s", 4),
        "_mbstrlen_l" => ("_mbstrlen", 1),
        "_mbstrnlen_l" => ("_mbstrnlen", 2),
        _ => return None,
    })
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    // The locale the conversions go by: setlocale's, or the one given.
    let (name, ctype) = match in_a_locale(name) {
        Some((base, locale)) => (base, ctype_of(ctx, memory, arg(locale))),
        None => (name, crt_ctype(ctx, memory)),
    };
    let p = |i: usize| arg(i) as u32;
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    let size = memory.ptr_size();
    match name {
        "signal" => {
            // SIG_ERR, SIG_SGE and SIG_ACK are no handlers (SIG_ERR as a
            // 32-bit program passes it too).
            let (number, handler) = (known(p(0)), arg(1));
            let refused = handler == SIG_ERR || (size == 4 && handler == u64::from(u32::MAX)) || handler == SIG_SGE || handler == SIG_ACK;
            let Some(number) = number.filter(|_| !refused) else {
                set_errno(ctx, memory, EINVAL);
                return ok(SIG_ERR);
            };
            ok(set_handler(ctx, memory.current_thread(), number, handler))
        }
        "raise" => match raise(ctx, memory, p(0)) {
            Ok(value) => {
                if value != 0 {
                    set_errno(ctx, memory, EINVAL);
                }
                ok(value as i64 as u64)
            }
            Err(()) => {
                eprintln!("[ucrt] raise({})", p(0));
                Some(ApiOutcome { value: 3, wide: None, arg_count: count, exit_code: Some(3) })
            }
        },
        "__pxcptinfoptrs" => ok(u64::from(exception_pointers_slot(ctx, memory))),
        "__fpecode" => ok(u64::from(exception_pointers_slot(ctx, memory) + 8)),
        // FLT_ROUNDS: to nearest, as programs start.
        "__fpe_flt_rounds" => ok(1),
        "__sys_nerr" => {
            let slot = static_block(ctx, memory, "sys_nerr", 4);
            let _ = memory.write_u32(slot, ERRORS.len() as u32);
            ok(slot as u64)
        }
        "__sys_errlist" => {
            // char *_sys_errlist[]: the messages strerror gives.
            if let Some(&table) = state(ctx, |s| s.statics.get("sys_errlist").copied()).as_ref() {
                return ok(table as u64);
            }
            let table = alloc(ctx, ERRORS.len() as u64 * size as u64);
            for (index, text) in ERRORS.iter().enumerate() {
                let va = static_cstr(ctx, memory, text.as_bytes());
                let _ = memory.write_ptr(table + index as u32 * size, va as u64);
            }
            state(ctx, |s| s.statics.insert("sys_errlist".into(), table));
            ok(table as u64)
        }
        "_get_errno" | "_get_doserrno" => {
            let block = errno_block(ctx, memory) + if name == "_get_errno" { 0 } else { 4 };
            let value = memory.read_u32(block).unwrap_or(0);
            if arg(0) == 0 {
                return ok(EINVAL as u64);
            }
            let _ = memory.write_u32_at(arg(0), value);
            ok(0)
        }
        "__threadid" => ok(memory.current_thread() as u64),
        "__threadhandle" => ok(crate::kernel::syscall::widen(0xFFFF_FFFE)),
        "_heapmin" => ok(0),
        "mbtowc" | "mblen" => {
            // (destination or NULL, bytes, most) / (bytes, most): how many
            // bytes the first character takes, 0 for the terminator or no
            // bytes, -1 for what is no character in the locale (EILSEQ)
            // and for the start of one that needs more bytes than `most`
            // (errno left alone); #785, and in a locale given, #796.
            // (The buffers whole, #2028.)
            let (destination, source, most) = if name == "mbtowc" { (arg(0), arg(1), arg(2)) } else { (0, arg(0), arg(1)) };
            if source == 0 || most == 0 {
                return ok(0);
            }
            let bytes = memory.read_bytes_at(source, most.min(u64::from(ctype.max_bytes())) as usize).unwrap_or_default();
            if bytes.first() == Some(&0) {
                if destination != 0 {
                    let _ = memory.write_bytes_at(destination, &[0, 0]);
                }
                return ok(0);
            }
            let mut first = ctype.first(&bytes);
            // The UCRT's mbtowc (not its mblen) with exactly two bytes to
            // look at refuses a UTF-8 character of more than one, whole
            // or not: EILSEQ (measured: "\xC5\xBC" and "\xE2\x82" with
            // 2, against 1, 3 and 4).
            if name == "mbtowc" && most == 2 && ctype == locale::Ctype::Utf8 && bytes[0] >= 0x80 {
                first = locale::First::Invalid;
            }
            match first {
                locale::First::Character(c, length) => {
                    if destination != 0 {
                        // (One past U+FFFF does not fit: U+FFFD.)
                        let unit = u16::try_from(u32::from(c)).unwrap_or(0xFFFD);
                        let _ = memory.write_bytes_at(destination, &unit.to_le_bytes());
                    }
                    ok(length as u64)
                }
                locale::First::Incomplete => Some(ApiOutcome::wide(u64::MAX, count)),
                // In a code page: mbtowc writes what MultiByteToWideChar
                // makes of a byte that is no character before it fails
                // ("mbtowc_l loc=.1253 src=aa ... out=f8f9"), and mblen
                // leaves errno alone (#963).
                locale::First::Invalid if matches!(ctype, locale::Ctype::CodePage(_)) => {
                    if name == "mbtowc" {
                        if let (Some(unit), true) = (ctype.refused_unit(&bytes), destination != 0) {
                            let _ = memory.write_bytes_at(destination, &unit.to_le_bytes());
                        }
                        set_errno(ctx, memory, EILSEQ);
                    }
                    Some(ApiOutcome::wide(u64::MAX, count))
                }
                locale::First::Invalid => {
                    set_errno(ctx, memory, EILSEQ);
                    Some(ApiOutcome::wide(u64::MAX, count))
                }
            }
        }
        "wctomb" | "wctomb_s" => {
            // wctomb(destination, character): how many bytes it wrote, -1
            // and EILSEQ for a character the locale cannot say (a zero
            // left in "C", '?' in a code page). wctomb_s(&written,
            // destination, size, character): 0, or EILSEQ with -1 written
            // (the whole buffer zeroed in "C").
            let secure = name == "wctomb_s";
            // (The buffers whole, #2028.)
            let (destination, unit) = if secure { (arg(1), p(3) as u16) } else { (arg(0), p(1) as u16) };
            if destination == 0 {
                // (No shift states. With a size of 0 too it counts the
                // character's bytes: "wctomb_s(ip, NULL, Z(0), 65) =>
                // ret=0 ip=1" beside "(ip, NULL, Z(4), 65) => ip=0",
                // crt2480 and inv2424.)
                if secure && arg(0) != 0 {
                    let counted = if arg(2) == 0 { ctype.one(unit).map_or(0, |bytes| bytes.len() as u32) } else { 0 };
                    let _ = memory.write_u32_at(arg(0), counted);
                }
                return ok(0);
            }
            match ctype.one(unit) {
                Ok(bytes) => {
                    // A size of 0 only counts; one too small for all of
                    // the character's bytes is ERANGE, its first byte
                    // zeroed ("wctomb_s_l loc=.932 wc=4e2d size=0 =>
                    // ret=0 written=2", "size=1 => ret=34 written=-1
                    // out=00cc...", #963).
                    // (In "C", where a character is one byte, a size of
                    // 0 is too small as any other: "wctomb_s(ip, buf,
                    // Z(0), 65) => ret=34 invalid=1 eih=0 ip=-1" beside
                    // "_wctomb_s_l(ip, buf, Z(0), 65, loc932) => ret=0
                    // ip=1", crt2480; the handler runs for both, before
                    // errno is set, #2479.)
                    let counts = secure && arg(2) == 0 && !matches!(ctype, locale::Ctype::C);
                    if counts {
                        if arg(0) != 0 {
                            let _ = memory.write_u32_at(arg(0), bytes.len() as u32);
                        }
                        return ok(0);
                    }
                    if secure && bytes.len() as u64 > arg(2) {
                        if arg(2) != 0 {
                            let _ = memory.write_bytes_at(destination, &[0]);
                        }
                        if arg(0) != 0 {
                            let _ = memory.write_u32_at(arg(0), u32::MAX);
                        }
                        invalid::parameter_first(ctx, memory, ERANGE);
                        return ok(u64::from(ERANGE));
                    }
                    let _ = memory.write_bytes_at(destination, &bytes);
                    if !secure {
                        return ok(bytes.len() as u64);
                    }
                    if arg(0) != 0 {
                        let _ = memory.write_u32_at(arg(0), bytes.len() as u32);
                    }
                    ok(0)
                }
                Err(left) => {
                    set_errno(ctx, memory, EILSEQ);
                    if !secure {
                        let _ = memory.write_bytes_at(destination, &left);
                        return Some(ApiOutcome::wide(u64::MAX, count));
                    }
                    let left = if ctype == locale::Ctype::C { vec![0; arg(2).min(64) as usize] } else { left };
                    let _ = memory.write_bytes_at(destination, &left);
                    if arg(0) != 0 {
                        let _ = memory.write_u32_at(arg(0), u32::MAX);
                    }
                    ok(u64::from(EILSEQ))
                }
            }
        }
        "_mbstrlen" | "_mbstrnlen" => {
            // (bytes[, most]): the characters of a string; -1 and EILSEQ
            // for bytes that are none (UTF-8).
            let most = if name == "_mbstrnlen" { arg(1) as usize } else { usize::MAX };
            match ctype.characters(&cstr(memory, arg(0)), most) {
                Some(characters) => ok(characters as u64),
                None => {
                    set_errno(ctx, memory, EILSEQ);
                    Some(ApiOutcome::wide(u64::MAX, count))
                }
            }
        }
        "btowc" => {
            // A byte as a one-byte character (WEOF for EOF and for what
            // is not one in the locale).
            const WEOF: u64 = 0xFFFF;
            let c = p(0) as i32;
            if !(0..256).contains(&c) {
                return ok(WEOF);
            }
            match ctype.character(&[c as u8]) {
                Some((c, 1)) => ok(u64::from(c as u32)),
                _ => ok(WEOF),
            }
        }
        "wcsxfrm" | "strxfrm" => {
            // The "C" locale collates by code: the string as it is. The
            // length it needs back; written as strncpy does, what fits
            // and zeros to the buffer's end (#2256). (A size that is no
            // buffer's: a megabyte of them.)
            let wide = name == "wcsxfrm";
            let mut text = units_at(memory, arg(1), wide);
            let length = text.len();
            if arg(0) != 0 {
                text.resize(usize::try_from(arg(2)).unwrap_or(usize::MAX).min(length + (1 << 20)), 0);
                write_units(memory, arg(0), &text, wide, false);
            }
            ok(length as u64)
        }
        "mbstowcs" => {
            // (destination or NULL, source, most units): units converted,
            // the terminator written only when there is room for it. In
            // the C locale (#785) or the one given (#796): a byte
            // sequence that is no character before `most` units is -1
            // and EILSEQ, with what came before it written.
            let source = cstr(memory, arg(1));
            let units = match ctype.widen(&source) {
                Ok(units) => units,
                Err(before) if arg(0) != 0 && before.len() as u64 >= arg(2) => before,
                Err(before) => {
                    if arg(0) != 0 {
                        // (In a code page, what MultiByteToWideChar makes
                        // of the byte that is no character too, and then
                        // the first unit is a terminator all the same,
                        // what came after it left: ".932" of B3 80 E6
                        // leaves "units=0000,0080,cccc", #915; ".1253"
                        // of 61 AA 62 "out=0000,f8f9,cccc", #963.)
                        let mut written = before;
                        if matches!(ctype, locale::Ctype::CodePage(_)) {
                            written.extend(ctype.widen_failure(&source));
                            write_units(memory, arg(0), &written, true, written.is_empty());
                            let _ = memory.write_bytes_at(arg(0), &[0, 0]);
                        } else {
                            // (With nothing before it, a terminator.)
                            write_units(memory, arg(0), &written, true, written.is_empty());
                        }
                    }
                    set_errno(ctx, memory, EILSEQ);
                    return Some(ApiOutcome::wide(u64::MAX, count));
                }
            };
            if arg(0) == 0 {
                return ok(units.len() as u64);
            }
            let n = units.len().min(arg(2) as usize);
            write_units(memory, arg(0), &units[..n], true, n < arg(2) as usize);
            ok(n as u64)
        }
        "mbstowcs_s" => {
            // (&converted, destination, size, source, most): converted
            // counts the terminator; errno values back. In the C locale
            // (#785) or the one given (#796): a byte sequence that is no
            // character before `most` units is EILSEQ, the destination
            // emptied.
            let (out, destination, capacity, limit) = (arg(0), arg(1), arg(2), arg(4));
            let counted = !truncating(limit) && destination != 0;
            let source = cstr(memory, arg(3));
            let mut text: Vec<u16> = match ctype.widen(&source) {
                Ok(units) => units,
                Err(before) if counted && before.len() as u64 >= limit => before,
                Err(mut before) => {
                    // (In a code page with the unit of the byte that is
                    // no character, as mbstowcs, #963.)
                    if matches!(ctype, locale::Ctype::CodePage(_)) {
                        before.extend(ctype.widen_failure(&source));
                    }
                    if destination != 0 && capacity > 0 {
                        let kept = before.len().min(capacity as usize);
                        write_units(memory, destination, &before[..kept], true, false);
                        write_units(memory, destination, &[], true, true);
                    }
                    if out != 0 {
                        let _ = memory.write_ptr_at(out, 0);
                    }
                    set_errno(ctx, memory, EILSEQ);
                    return ok(u64::from(EILSEQ));
                }
            };
            if destination == 0 {
                // (The whole of it, whatever `most` is.)
                if out != 0 {
                    let _ = memory.write_ptr_at(out, text.len() as u64 + 1);
                }
                return ok(0);
            }
            if counted {
                text.truncate(limit as usize);
            }
            let mut result = 0;
            if text.len() as u64 >= capacity {
                if counted || capacity == 0 {
                    // (What fits, then the destination emptied, and the
                    // invalid-parameter handler before errno; #2424.)
                    if capacity > 0 {
                        write_units(memory, destination, &text[..capacity as usize], true, false);
                        write_units(memory, destination, &[], true, true);
                    }
                    if out != 0 {
                        let _ = memory.write_ptr_at(out, 0);
                    }
                    invalid::parameter_first(ctx, memory, ERANGE);
                    return ok(ERANGE as u64);
                }
                text.truncate(capacity as usize - 1);
                result = STRUNCATE;
            }
            write_units(memory, destination, &text, true, true);
            if out != 0 {
                let _ = memory.write_ptr_at(out, text.len() as u64 + 1);
            }
            ok(result as u64)
        }
        "wcstombs_s" => {
            // (&converted, destination, size, source, most): as
            // mbstowcs_s, the other way (#782, #796). With `_TRUNCATE`
            // the whole text is converted before it is cut to the size;
            // a character the locale cannot say is EILSEQ, the
            // destination emptied (its first byte: what `narrowed` wrote
            // stays behind it).
            let (out, destination, capacity, limit) = (arg(0), arg(1), arg(2), arg(4));
            let units = wstr(memory, arg(3));
            let counted = !truncating(limit) && destination != 0;
            let made = ctype.narrowed(&units, if counted { limit as usize } else { usize::MAX });
            if made.failed {
                if destination != 0 && capacity > 0 {
                    let mut bytes = made.bytes.clone();
                    if made.terminated {
                        bytes.push(0);
                    }
                    bytes.truncate(capacity as usize);
                    let _ = memory.write_bytes_at(destination, &bytes);
                    let _ = memory.write_bytes_at(destination, &[0]);
                }
                if out != 0 {
                    let _ = memory.write_ptr_at(out, 0);
                }
                set_errno(ctx, memory, EILSEQ);
                return ok(u64::from(EILSEQ));
            }
            let mut text = made.bytes;
            if destination == 0 {
                if out != 0 {
                    let _ = memory.write_ptr_at(out, text.len() as u64 + 1);
                }
                return ok(0);
            }
            let mut result = 0;
            if text.len() as u64 >= capacity {
                if counted || capacity == 0 {
                    if capacity > 0 {
                        let _ = memory.write_bytes_at(destination, &text[..capacity as usize]);
                        let _ = memory.write_bytes_at(destination, &[0]);
                    }
                    if out != 0 {
                        let _ = memory.write_ptr_at(out, 0);
                    }
                    invalid::parameter_first(ctx, memory, ERANGE);
                    return ok(ERANGE as u64);
                }
                text.truncate(capacity as usize - 1);
                result = STRUNCATE;
            }
            text.push(0);
            let _ = memory.write_bytes_at(destination, &text);
            if out != 0 {
                let _ = memory.write_ptr_at(out, text.len() as u64);
            }
            ok(result as u64)
        }
        _ => None,
    }
}

// ── For MSVCRT (`msvcrt64`) ─────────────────────────────────────────────

/// How one of MSVCRT.DLL's printf functions that take a `_locale_t`
/// (#796) takes its arguments; the locale follows the format, then the
/// values or a `va_list`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LocaleForm {
    /// (buffer, format, locale, ...)
    Buffer,
    /// (buffer, count, format, locale, ...): no terminator when full.
    Counted,
    /// (buffer, size, format, locale, ...): the `_s` forms.
    Secure,
    /// (buffer, size, most, format, locale, ...): `_snprintf_s_l`.
    SecureMost,
    /// (format, locale, ...): the length only.
    Count,
    /// (stream, format, locale, ...)
    Stream,
    /// One of the rest, with a locale or none (#2256).
    Own(msvcrtio::Form),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LocalePrintf {
    pub wide: bool,
    pub form: LocaleForm,
    /// The values follow the locale (else a `va_list` does).
    pub variadic: bool,
}

impl LocalePrintf {
    /// The arguments up to and including the locale.
    pub(crate) fn fixed(self) -> usize {
        match self.form {
            LocaleForm::Own(form) => form.fixed(),
            LocaleForm::Count => 2,
            LocaleForm::Buffer | LocaleForm::Stream => 3,
            LocaleForm::Counted | LocaleForm::Secure => 4,
            LocaleForm::SecureMost => 5,
        }
    }
}

/// MSVCRT.DLL's `_l` printf functions (the UCRT has none: its headers
/// pass the locale to `__stdio_common_v*printf`), and the rest of its
/// printf and scanf functions (`msvcrtio`).
pub(crate) fn locale_printf(name: &str) -> Option<LocalePrintf> {
    use LocaleForm::*;
    let f = |wide, form, variadic| Some(LocalePrintf { wide, form, variadic });
    match name {
        "_sprintf_l" => f(false, Buffer, true),
        "_vsprintf_l" => f(false, Buffer, false),
        "_snprintf_l" => f(false, Counted, true),
        "_vsnprintf_l" => f(false, Counted, false),
        "_sprintf_s_l" => f(false, Secure, true),
        "_vsprintf_s_l" => f(false, Secure, false),
        "_snprintf_s_l" => f(false, SecureMost, true),
        "_vsnprintf_s_l" => f(false, SecureMost, false),
        "_scprintf_l" => f(false, Count, true),
        "_vscprintf_l" => f(false, Count, false),
        "_fprintf_l" => f(false, Stream, true),
        "_vfprintf_l" => f(false, Stream, false),
        // (MSVCRT's `_vswprintf_l` takes no count.)
        "_vswprintf_l" => f(true, Buffer, false),
        "_snwprintf_l" => f(true, Counted, true),
        "_vsnwprintf_l" => f(true, Counted, false),
        "_swprintf_s_l" => f(true, Secure, true),
        "_vswprintf_s_l" => f(true, Secure, false),
        "_snwprintf_s_l" => f(true, SecureMost, true),
        "_vsnwprintf_s_l" => f(true, SecureMost, false),
        "_scwprintf_l" => f(true, Count, true),
        "_vscwprintf_l" => f(true, Count, false),
        "_fwprintf_l" => f(true, Stream, true),
        "_vfwprintf_l" => f(true, Stream, false),
        _ => msvcrtio::form(name),
    }
}

/// One of MSVCRT.DLL's `_l` printf functions: `fixed` its arguments up
/// to the locale, `list` its values as a `va_list`. Narrow text in wide
/// output (`%hs`, `%S`, `%hc`, `%C`) is read in the locale given; wide
/// text in narrow output (`%ls`, `%S`, `%lc`, `%C`) is converted in
/// setlocale's locale whatever the one given is (measured on Windows
/// 10.0.26100's MSVCRT.DLL; the UCRT converts both in the one given).
pub(crate) fn locale_printf_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, f: LocalePrintf, fixed: &[u64], list: u64) -> Option<u64> {
    // _CRT_INTERNAL_PRINTF_LEGACY_VSPRINTF_NULL_TERMINATION and
    // _CRT_INTERNAL_PRINTF_LEGACY_WIDE_SPECIFIERS: MSVCRT's behaviour.
    const LEGACY_TERMINATION: u64 = 1;
    let options = if f.wide { 4 } else { 0 };
    let arg = |i: usize| fixed.get(i).copied().unwrap_or(0);
    let locale = |at: usize| if f.wide { arg(at) } else { 0 };
    let w = |narrow: &'static str, wide: &'static str| if f.wide { wide } else { narrow };
    let (function, args): (&str, Vec<u64>) = match f.form {
        LocaleForm::Own(form) => return Some(msvcrtio::msvcrt_call(ctx, memory, form, fixed, list)),
        LocaleForm::Buffer => (
            w("__stdio_common_vsprintf", "__stdio_common_vswprintf"),
            vec![options | LEGACY_TERMINATION, arg(0), i32::MAX as u64, arg(1), locale(2), list],
        ),
        LocaleForm::Counted => (
            w("__stdio_common_vsprintf", "__stdio_common_vswprintf"),
            vec![options | LEGACY_TERMINATION, arg(0), arg(1), arg(2), locale(3), list],
        ),
        LocaleForm::Secure => (
            w("__stdio_common_vsprintf_s", "__stdio_common_vswprintf_s"),
            vec![options, arg(0), arg(1), arg(2), locale(3), list],
        ),
        LocaleForm::SecureMost => (
            w("__stdio_common_vsnprintf_s", "__stdio_common_vsnwprintf_s"),
            vec![options, arg(0), arg(1), arg(2), arg(3), locale(4), list],
        ),
        LocaleForm::Count => {
            (w("__stdio_common_vsprintf", "__stdio_common_vswprintf"), vec![options, 0, 0, arg(0), locale(1), list])
        }
        LocaleForm::Stream => (
            w("__stdio_common_vfprintf", "__stdio_common_vfwprintf"),
            vec![options | super::MSVCRT_STREAM, arg(0), arg(1), locale(2), list],
        ),
    };
    super::call(ctx, memory, function, &args).and_then(|o| o.wide)
}

/// MSVCRT.DLL's `wcstombs`, `_wcstombs_l`, `wcstombs_s` and
/// `_wcstombs_s_l` asked for the length alone (no destination) in a "C"
/// locale: the text's length in characters, whatever they are; a
/// character "C" cannot say is no error there, as it is in the UCRT and
/// in MSVCRT too once there is a destination. None: any other call.
/// Measured on Windows 10.0.26100's MSVCRT.DLL (windows-oracle runs
/// 50469138429 and 50481356412, testdata/crtlocale-msvcrt.txt's
/// "wcstombs_l loc=C src=0061,0436,007a n=0 dst=0 => ret=3"), #915.
pub(crate) fn msvcrt_length(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    // (Where the destination, the source and the locale are.)
    let (secure, destination, source, locale) = match name {
        "wcstombs" => (false, arg(0), arg(1), 0),
        "_wcstombs_l" => (false, arg(0), arg(1), arg(3)),
        "wcstombs_s" => (true, arg(1), arg(3), 0),
        "_wcstombs_s_l" => (true, arg(1), arg(3), arg(5)),
        _ => return None,
    };
    if destination != 0 || source == 0 || ctype_of(ctx, memory, locale) != locale::Ctype::C {
        return None;
    }
    let length = wstr(memory, source).len() as u64;
    if !secure {
        return Some(length);
    }
    if arg(0) != 0 {
        // (The count's place whole, #2247.)
        let _ = memory.write_ptr_at(arg(0), length + 1);
    }
    Some(0)
}

/// A block of `size` bytes from the heap, for a while.
pub(crate) fn scratch(ctx: &ApiContext, size: u64) -> u32 {
    alloc(ctx, size.max(8))
}

pub(crate) fn release_scratch(ctx: &ApiContext, va: u32) {
    release(ctx, va);
}

/// A string made once and kept, narrow or wide: the narrow one in the
/// ANSI code page, a best fit or '?' for what it lacks, as Windows gives a
/// program its text (`_acmdln`, `_pgmptr`; #707, #777).
pub(crate) fn static_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, units: &[u16], wide: bool) -> u32 {
    if wide { static_wstr(ctx, memory, units) } else { static_cstr(ctx, memory, &unicode::wide_to_cp(unicode::ACP, units)) }
}

/// A pointer-sized variable made once (named `key`), holding `value`.
pub(crate) fn static_slot(ctx: &ApiContext, memory: &mut dyn GuestMemory, key: &str, value: u64) -> u32 {
    let slot = static_block(ctx, memory, key, 8);
    let _ = memory.write_ptr(slot, value);
    slot
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::super::tests::Sparse;
    use super::*;

    fn value(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u64]) -> u64 {
        super::super::call(ctx, memory, name, args).unwrap().wide.unwrap()
    }

    #[test]
    fn signal_gives_back_the_handler_before() {
        // Python sets SIGINT's handler at start-up and reads the old one.
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        assert_eq!(value(&ctx, &mut m, "signal", &[2, 0x1234]), SIG_DFL);
        assert_eq!(value(&ctx, &mut m, "signal", &[2, 1]), 0x1234);
        assert_eq!(value(&ctx, &mut m, "signal", &[99, 1]), SIG_ERR, "no such signal");
    }

    #[test]
    fn main_gets_the_process_environment() {
        // Git (MinGW) builds its environment from __wgetmainargs' list.
        let ctx = ApiContext::default();
        crate::win32::env::set(&ctx, "GIT_TRACE", Some("1"));
        let mut m = Sparse::default();
        let slot = value(&ctx, &mut m, "__p__wenviron", &[]) as u32;
        // (NULL until the start-up makes the wide list, #2329.)
        assert_eq!(m.read_ptr(slot), Some(0));
        assert_eq!(value(&ctx, &mut m, "_initialize_wide_environment", &[]), 0);
        let table = m.read_ptr(slot).unwrap() as u32;
        let mut variables = Vec::new();
        for index in 0..200 {
            let text = m.read_ptr(table + 8 * index).unwrap();
            if text == 0 {
                break;
            }
            variables.push(String::from_utf16_lossy(&wstr(&mut m, text)));
        }
        assert!(variables.iter().any(|v| v == "GIT_TRACE=1"), "{variables:?}");
        assert!(variables.iter().any(|v| v.starts_with("windir=")));
    }

    #[test]
    fn start_up_queries() {
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        assert_eq!(value(&ctx, &mut m, "__fpe_flt_rounds", &[]), 1);
        let nerr = value(&ctx, &mut m, "__sys_nerr", &[]) as u32;
        assert_eq!(m.read_u32(nerr), Some(ERRORS.len() as u32));
        let list = value(&ctx, &mut m, "__sys_errlist", &[]) as u32;
        let second = m.read_ptr(list + 2 * 8).unwrap();
        assert_eq!(cstr(&mut m, second), b"No such file or directory");
        assert_eq!(value(&ctx, &mut m, "_set_thread_local_invalid_parameter_handler", &[0x99]), 0);
        assert_eq!(value(&ctx, &mut m, "_set_thread_local_invalid_parameter_handler", &[0]), 0x99);
    }

    #[test]
    fn multibyte_to_wide_and_collation() {
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        m.write_bytes(0x1000, b"abc\0").unwrap();
        assert_eq!(value(&ctx, &mut m, "mbstowcs", &[0, 0x1000, 0]), 3, "the length it needs");
        assert_eq!(value(&ctx, &mut m, "mbstowcs", &[0x2000, 0x1000, 8]), 3);
        assert_eq!(wstr(&mut m, 0x2000), "abc".encode_utf16().collect::<Vec<_>>());
        // Too small: no terminator.
        m.write_bytes(0x3000, &[0xFF; 8]).unwrap();
        assert_eq!(value(&ctx, &mut m, "mbstowcs", &[0x3000, 0x1000, 2]), 2);
        assert_eq!(m.read_bytes(0x3000, 6).unwrap(), vec![b'a', 0, b'b', 0, 0xFF, 0xFF]);
        assert_eq!(value(&ctx, &mut m, "mbstowcs_s", &[0x4000, 0x5000, 8, 0x1000, TRUNCATE]), 0);
        assert_eq!(m.read_ptr(0x4000), Some(4), "the terminator counts");
        assert_eq!(value(&ctx, &mut m, "mbstowcs_s", &[0x4000, 0x5000, 2, 0x1000, TRUNCATE]), STRUNCATE as u64);
        assert_eq!(wstr(&mut m, 0x5000), vec![b'a' as u16]);
        let wide: Vec<u8> = "zy\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        m.write_bytes(0x6000, &wide).unwrap();
        assert_eq!(value(&ctx, &mut m, "wcsxfrm", &[0x7000, 0x6000, 8]), 2);
        assert_eq!(wstr(&mut m, 0x7000), "zy".encode_utf16().collect::<Vec<_>>());
        assert_eq!(value(&ctx, &mut m, "wcsxfrm", &[0, 0x6000, 0]), 2);
    }

    fn put_wide(m: &mut Sparse, va: u32, text: &str) -> u64 {
        unicode::write_wide(m, va, &text.encode_utf16().collect::<Vec<_>>(), true);
        u64::from(va)
    }

    fn errno(ctx: &ApiContext, m: &mut Sparse) -> u32 {
        let block = value(ctx, m, "_errno", &[]) as u32;
        m.read_u32(block).unwrap()
    }

    /// `name(args)` after `setlocale(LC_ALL, locale)`: what setlocale gave.
    fn set_locale(ctx: &ApiContext, m: &mut Sparse, locale: &[u8]) -> Vec<u8> {
        m.write_bytes(0x9000, &[locale, &[0]].concat()).unwrap();
        let name = value(ctx, m, "setlocale", &[0, 0x9000]);
        assert_ne!(name, 0, "{locale:?}");
        cstr(m, name)
    }

    /// #782: wcstombs, wcstombs_s and `%ls` in a narrow printf convert in
    /// the C locale's LC_CTYPE, as Microsoft's C run-time does: in "C" a
    /// character past U+00FF fails (-1, EILSEQ), in a code page locale it
    /// is its best fit, and one with none fails.
    #[test]
    fn wide_text_goes_narrow_in_the_c_locale() {
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        let turtle = put_wide(&mut m, 0x1000, "\u{17B}\u{F3}\u{142}w");
        let beetle = put_wide(&mut m, 0x1100, "\u{436}\u{443}\u{43A}");
        let latin = put_wide(&mut m, 0x1200, "caf\u{E9}");
        let name = value(&ctx, &mut m, "setlocale", &[0, 0]);
        assert_eq!(cstr(&mut m, name), b"C");
        // "C": Latin-1 passes, Ż fails.
        assert_eq!(value(&ctx, &mut m, "wcstombs", &[0x2000, latin, 64]), 4);
        assert_eq!(cstr(&mut m, 0x2000), b"caf\xE9");
        assert_eq!(value(&ctx, &mut m, "wcstombs", &[0x2000, turtle, 64]), u64::MAX);
        assert_eq!(errno(&ctx, &mut m), EILSEQ);
        assert_eq!(value(&ctx, &mut m, "wcstombs", &[0, turtle, 0]), u64::MAX, "the length it needs: none");
        assert_eq!(value(&ctx, &mut m, "wcstombs_s", &[0x3000, 0x2000, 64, turtle, TRUNCATE]), u64::from(EILSEQ));
        assert_eq!(cstr(&mut m, 0x2000), b"", "the destination emptied");
        // `%ls`: -1, the buffer with what came before.
        m.write_bytes(0x4000, b"[%ls]\0").unwrap();
        m.write_ptr(0x5000, turtle).unwrap();
        assert_eq!(value(&ctx, &mut m, "__stdio_common_vsprintf", &[0, 0x6000, 64, 0x4000, 0, 0x5000]), u64::MAX);
        assert_eq!(cstr(&mut m, 0x6000), b"[");
        assert_eq!(value(&ctx, &mut m, "___mb_cur_max_func", &[]), 1);

        // The user's code page: best fits.
        assert_eq!(set_locale(&ctx, &mut m, b".ACP"), b"English_United States.1252");
        assert_eq!(value(&ctx, &mut m, "wcstombs", &[0, turtle, 0]), 4);
        assert_eq!(value(&ctx, &mut m, "wcstombs", &[0x2000, turtle, 64]), 4);
        assert_eq!(cstr(&mut m, 0x2000), b"Z\xF3lw");
        assert_eq!(value(&ctx, &mut m, "wcstombs_s", &[0x3000, 0x2000, 64, turtle, TRUNCATE]), 0);
        assert_eq!(m.read_ptr(0x3000), Some(5));
        assert_eq!(value(&ctx, &mut m, "__stdio_common_vsprintf", &[0, 0x6000, 64, 0x4000, 0, 0x5000]), 6);
        assert_eq!(cstr(&mut m, 0x6000), b"[Z\xF3lw]");
        // Cyrillic has no best fit in 1252.
        assert_eq!(value(&ctx, &mut m, "wcstombs", &[0x2000, beetle, 64]), u64::MAX);
        m.write_ptr(0x5000, beetle).unwrap();
        assert_eq!(value(&ctx, &mut m, "__stdio_common_vsprintf", &[0, 0x6000, 64, 0x4000, 0, 0x5000]), u64::MAX);

        // Another code page: its own bytes.
        assert_eq!(set_locale(&ctx, &mut m, b".1251"), b"English_United States.1251");
        assert_eq!(value(&ctx, &mut m, "__stdio_common_vsprintf", &[0, 0x6000, 64, 0x4000, 0, 0x5000]), 5);
        assert_eq!(cstr(&mut m, 0x6000), b"[\xE6\xF3\xEA]");
        assert_eq!(set_locale(&ctx, &mut m, b"Polish"), b"Polish_Poland.1250");
        assert_eq!(value(&ctx, &mut m, "wcstombs", &[0x2000, turtle, 64]), 4);
        assert_eq!(cstr(&mut m, 0x2000), b"\xAF\xF3\xB3w");
        assert_eq!(set_locale(&ctx, &mut m, b".UTF8"), b"English_United States.utf8");
        assert_eq!(value(&ctx, &mut m, "___mb_cur_max_func", &[]), 4);
        assert_eq!(value(&ctx, &mut m, "wcstombs", &[0x2000, turtle, 64]), 7);
        // Back to "C".
        assert_eq!(set_locale(&ctx, &mut m, b"C"), b"C");
        assert_eq!(value(&ctx, &mut m, "wcstombs", &[0x2000, turtle, 64]), u64::MAX);
        // A name it does not know: NULL.
        m.write_bytes(0x9000, b"Klingon\0").unwrap();
        assert_eq!(value(&ctx, &mut m, "setlocale", &[0, 0x9000]), 0);
    }

    fn units(m: &mut Sparse, va: u64) -> Vec<u16> {
        wstr(m, va)
    }

    /// #785: mbstowcs, mbstowcs_s, mbsrtowcs, mbtowc, mblen, btowc and
    /// `%s` in a wide printf convert in the C locale's LC_CTYPE, as
    /// Microsoft's C run-time does: in "C" a byte is the character of the
    /// same number, in a code page locale MultiByteToWideChar's, and in
    /// ".UTF8" a bad sequence fails (-1, EILSEQ).
    #[test]
    fn narrow_text_goes_wide_in_the_c_locale() {
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        m.write_bytes(0x1000, b"\x80\xB3\0").unwrap();
        m.write_bytes(0x1100, "\u{17C}a\0".as_bytes()).unwrap();
        m.write_bytes(0x1200, b"a\x80\0").unwrap();
        let format = put_wide(&mut m, 0x1300, "[%hs|%s|%c]");
        // "C".
        assert_eq!(value(&ctx, &mut m, "mbstowcs", &[0x2000, 0x1000, 8]), 2);
        assert_eq!(units(&mut m, 0x2000), [0x80, 0xB3], "not the euro sign");
        assert_eq!(value(&ctx, &mut m, "mbtowc", &[0x2100, 0x1000, 4]), 1);
        assert_eq!(m.read_bytes(0x2100, 2).unwrap(), 0x80u16.to_le_bytes());
        assert_eq!(value(&ctx, &mut m, "btowc", &[0x80]), 0x80);
        // `%hs` and (legacy off) `%s` of a wide printf, `%c` too.
        m.write_ptr(0x5000, 0x1000).unwrap();
        m.write_ptr(0x5008, 0x1000).unwrap();
        m.write_ptr(0x5010, 0xB3).unwrap();
        assert_eq!(value(&ctx, &mut m, "__stdio_common_vswprintf", &[0, 0x6000, 64, format, 0, 0x5000]), 9);
        assert_eq!(units(&mut m, 0x6000), [0x5B, 0x80, 0xB3, 0x7C, 0x80, 0xB3, 0x7C, 0xB3, 0x5D]);

        // ".1250": 0xB3 is ł.
        assert_eq!(set_locale(&ctx, &mut m, b".1250"), b"English_United States.1250");
        assert_eq!(value(&ctx, &mut m, "mbstowcs", &[0x2000, 0x1000, 8]), 2);
        assert_eq!(units(&mut m, 0x2000), [0x20AC, 0x0142]);
        assert_eq!(value(&ctx, &mut m, "mbstowcs_s", &[0x3000, 0x2000, 8, 0x1000, TRUNCATE]), 0);
        assert_eq!(units(&mut m, 0x2000), [0x20AC, 0x0142]);
        assert_eq!(value(&ctx, &mut m, "btowc", &[0xB3]), 0x0142);
        assert_eq!(value(&ctx, &mut m, "__stdio_common_vswprintf", &[0, 0x6000, 64, format, 0, 0x5000]), 9);
        assert_eq!(units(&mut m, 0x6000), "[\u{20AC}\u{142}|\u{20AC}\u{142}|\u{142}]".encode_utf16().collect::<Vec<_>>());
        // The OEM code page (#787): 0x82 is é.
        assert_eq!(set_locale(&ctx, &mut m, b".OCP"), b"English_United States.437");
        m.write_bytes(0x1400, b"\x82\xC9\0").unwrap();
        assert_eq!(value(&ctx, &mut m, "mbstowcs", &[0x2000, 0x1400, 8]), 2);
        assert_eq!(units(&mut m, 0x2000), [0x00E9, 0x2554]);

        // ".UTF8": a character's bytes, a stray 0x80 fails.
        assert_eq!(set_locale(&ctx, &mut m, b".UTF8"), b"English_United States.utf8");
        assert_eq!(value(&ctx, &mut m, "mbstowcs", &[0x2000, 0x1100, 8]), 2);
        assert_eq!(units(&mut m, 0x2000), [0x017C, 0x61]);
        assert_eq!(value(&ctx, &mut m, "mbtowc", &[0x2100, 0x1100, 4]), 2);
        assert_eq!(m.read_bytes(0x2100, 2).unwrap(), 0x017Cu16.to_le_bytes());
        assert_eq!(value(&ctx, &mut m, "mblen", &[0x1100, 1]), u64::MAX, "only the start of ż");
        assert_eq!(value(&ctx, &mut m, "mblen", &[0x1100 + 2, 4]), 1);
        assert_eq!(value(&ctx, &mut m, "mbtowc", &[0, 0, 0]), 0, "no shift states");
        assert_eq!(value(&ctx, &mut m, "btowc", &[0x80]), 0xFFFF, "WEOF");
        assert_eq!(value(&ctx, &mut m, "mbstowcs", &[0x2000, 0x1200, 8]), u64::MAX);
        assert_eq!(errno(&ctx, &mut m), EILSEQ);
        assert_eq!(value(&ctx, &mut m, "mbstowcs", &[0, 0x1200, 0]), u64::MAX);
        assert_eq!(value(&ctx, &mut m, "mbstowcs_s", &[0x3000, 0x2000, 8, 0x1200, TRUNCATE]), u64::from(EILSEQ));
        assert_eq!(units(&mut m, 0x2000), [], "the destination emptied");
        m.write_ptr(0x7000, 0x1200).unwrap();
        assert_eq!(value(&ctx, &mut m, "mbsrtowcs", &[0x2000, 0x7000, 8, 0]), u64::MAX);
        m.write_ptr(0x5000, 0x1200).unwrap();
        assert_eq!(value(&ctx, &mut m, "__stdio_common_vswprintf", &[0, 0x6000, 64, format, 0, 0x5000]), u64::MAX);
        assert_eq!(units(&mut m, 0x6000), [0x5B, 0x61], "what came before");
    }
}

/// `signal`, `raise` and the C runtime's exception filters (#332), as
/// MSVCRT, the UCRT and Wine's msvcrt (dlls/msvcrt/except.c, its tests in
/// tests/signal.c) behave.
#[cfg(test)]
mod signal_tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::kernel::pe::ImportName;

    /// Memory anywhere, of one width, on one thread; each guest call made,
    /// with what `*__pxcptinfoptrs()` and `__fpecode` held during it.
    #[derive(Default)]
    struct Guest {
        bytes: std::collections::BTreeMap<u32, u8>,
        narrow: bool,
        thread: u32,
        /// The thread's `__pxcptinfoptrs` slot, read during each call.
        slot: u32,
        /// (function, arguments, *slot, fpecode) of each call.
        calls: Vec<(u64, Vec<u64>, u64, u32)>,
    }

    impl GuestMemory for Guest {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.bytes.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn ptr_size(&self) -> u32 {
            if self.narrow { 4 } else { 8 }
        }
        fn current_thread(&self) -> u32 {
            self.thread.max(1)
        }
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            let (slot, fpe) = if self.slot != 0 {
                (self.read_ptr(self.slot).unwrap_or(0), self.read_u32(self.slot + 8).unwrap_or(0))
            } else {
                (0, 0)
            };
            self.calls.push((func, args.to_vec(), slot, fpe));
            Some(0)
        }
    }

    const HANDLER: u64 = 0x1_2345_6780;
    const OTHER: u64 = 0x40_2000;
    const POINTERS: u64 = 0x1800;

    fn call(ctx: &ApiContext, memory: &mut Guest, name: &str, args: &[u64]) -> ApiOutcome {
        super::super::call(ctx, memory, name, args).unwrap()
    }

    fn value(ctx: &ApiContext, memory: &mut Guest, name: &str, args: &[u64]) -> u64 {
        call(ctx, memory, name, args).wide.unwrap()
    }

    /// A 64-bit process with its `__pxcptinfoptrs` slot known, holding
    /// `held` (as Wine's test leaves 0xdeadbeef in it).
    fn process(ctx: &ApiContext, held: u64) -> Guest {
        let mut memory = Guest::default();
        memory.slot = value(ctx, &mut memory, "__pxcptinfoptrs", &[]) as u32;
        memory.write_ptr(memory.slot, held).unwrap();
        memory
    }

    fn errno(ctx: &ApiContext, memory: &mut Guest) -> u32 {
        let block = value(ctx, memory, "_errno", &[]) as u32;
        memory.read_u32(block).unwrap()
    }

    fn filter(ctx: &ApiContext, memory: &mut Guest, code: u32) -> i32 {
        crate::win32::cxx::xcpt_filter(ctx, memory, code, POINTERS) as i32
    }

    #[test]
    fn signal_gives_back_the_handler_before_and_refuses_what_is_no_handler() {
        let ctx = ApiContext::default();
        let mut m = process(&ctx, 0);
        assert_eq!(value(&ctx, &mut m, "signal", &[SIGSEGV as u64, HANDLER]), SIG_DFL);
        assert_eq!(value(&ctx, &mut m, "signal", &[SIGSEGV as u64, SIG_IGN]), HANDLER, "kept whole above 4 GiB");
        // SIGABRT_COMPAT (6) is SIGABRT.
        assert_eq!(value(&ctx, &mut m, "signal", &[6, OTHER]), SIG_DFL);
        assert_eq!(value(&ctx, &mut m, "signal", &[SIGABRT as u64, SIG_DFL]), OTHER);
        for refused in [SIG_ERR, SIG_SGE, SIG_ACK] {
            assert_eq!(value(&ctx, &mut m, "signal", &[SIGINT as u64, refused]), SIG_ERR, "{refused:#x}");
            assert_eq!(errno(&ctx, &mut m), EINVAL);
        }
        assert_eq!(value(&ctx, &mut m, "signal", &[99, OTHER]), SIG_ERR, "no such signal");
        assert_eq!(value(&ctx, &mut m, "signal", &[SIGINT as u64, OTHER]), SIG_DFL, "nothing refused was set");
        // A 32-bit program's SIG_ERR.
        m.narrow = true;
        assert_eq!(value(&ctx, &mut m, "signal", &[SIGINT as u64, 0xFFFF_FFFF]) as u32, u32::MAX);
        assert_eq!(value(&ctx, &mut m, "signal", &[SIGINT as u64, SIG_DFL]), OTHER);
    }

    #[test]
    fn the_exception_signals_are_each_threads_the_others_the_process() {
        // MSVCRT and the UCRT keep SIGSEGV, SIGILL and SIGFPE in a table
        // of each thread's (copied from the defaults on its first signal()).
        let ctx = ApiContext::default();
        let mut m = process(&ctx, 0);
        for number in [SIGSEGV, SIGILL, SIGFPE, SIGINT, SIGBREAK, SIGABRT, 15] {
            value(&ctx, &mut m, "signal", &[number as u64, HANDLER]);
        }
        m.thread = 2;
        for number in [SIGSEGV, SIGILL, SIGFPE] {
            assert_eq!(value(&ctx, &mut m, "signal", &[number as u64, OTHER]), SIG_DFL, "thread 2's own {number}");
        }
        for number in [SIGINT, SIGBREAK, SIGABRT, 15] {
            assert_eq!(value(&ctx, &mut m, "signal", &[number as u64, HANDLER]), HANDLER, "the process's {number}");
        }
        // A fault on thread 2 calls thread 2's handler.
        assert_eq!(filter(&ctx, &mut m, 0xC000_0005), -1);
        assert_eq!(m.calls[0].0, OTHER);
        m.thread = 1;
        assert_eq!(value(&ctx, &mut m, "signal", &[SIGSEGV as u64, SIG_DFL]), HANDLER, "thread 1's untouched");
        // A thread that ends takes its handlers with it.
        crate::win32::ucrt::thread_exited(&ctx, 2);
        m.thread = 2;
        assert_eq!(value(&ctx, &mut m, "signal", &[SIGILL as u64, SIG_DFL]), SIG_DFL);
    }

    #[test]
    fn xcpt_filter_calls_the_sigsegv_handler_with_the_pointers_and_continues() {
        // _XcptFilter round `main`: an access violation with a SIGSEGV
        // handler. The handler, reset to SIG_DFL first, is called with
        // *__pxcptinfoptrs() the exception's pointers (back as they were
        // after), and the answer is EXCEPTION_CONTINUE_EXECUTION.
        let ctx = ApiContext::default();
        let mut m = process(&ctx, 0xDEAD_BEEF);
        value(&ctx, &mut m, "signal", &[SIGSEGV as u64, HANDLER]);
        assert_eq!(filter(&ctx, &mut m, 0xC000_0005), -1);
        assert_eq!(m.calls, vec![(HANDLER, vec![SIGSEGV as u64], POINTERS, 0)]);
        assert_eq!(m.read_ptr(m.slot), Some(0xDEAD_BEEF));
        assert_eq!(value(&ctx, &mut m, "signal", &[SIGSEGV as u64, SIG_DFL]), SIG_DFL, "reset before the call");
        // Again, now SIG_DFL: UnhandledExceptionFilter's answer (no
        // top-level filter: EXCEPTION_EXECUTE_HANDLER), no handler called.
        assert_eq!(filter(&ctx, &mut m, 0xC000_0005), 1);
        assert_eq!(m.calls.len(), 1);
    }

    #[test]
    fn xcpt_filter_falls_through_to_the_top_level_filter_without_a_handler() {
        let ctx = ApiContext::default();
        let mut m = process(&ctx, 0);
        ctx.shared.borrow_mut().unhandled_filter = OTHER;
        // The top-level filter's answer (0, searching on: no debugger, so
        // EXCEPTION_EXECUTE_HANDLER), called with the pointers.
        assert_eq!(filter(&ctx, &mut m, 0xC000_0005), 1);
        assert_eq!(m.calls, vec![(OTHER, vec![POINTERS], 0, 0)]);
    }

    #[test]
    fn sigfpe_handlers_get_the_fpe_code_and_integer_division_raises_no_signal() {
        let ctx = ApiContext::default();
        let mut m = process(&ctx, 0);
        value(&ctx, &mut m, "signal", &[SIGFPE as u64, HANDLER]);
        // An integer division by zero (or overflow) is in no C runtime's
        // table: the top-level filter's answer, the handler left set.
        for code in [0xC000_0094, 0xC000_0095] {
            assert_eq!(filter(&ctx, &mut m, code), 1);
        }
        assert!(m.calls.is_empty());
        let fpecode = value(&ctx, &mut m, "__fpecode", &[]) as u32;
        assert_eq!(fpecode, m.slot + 8);
        for (code, fpe) in [
            (0xC000_008D, 0x82),
            (0xC000_008E, 0x83),
            (0xC000_008F, 0x86),
            (0xC000_0090, 0x81),
            (0xC000_0091, 0x84),
            (0xC000_0092, 0x8A),
            (0xC000_0093, 0x85),
            (0xC000_02B4, 0x8E),
            (0xC000_02B5, 0x8D),
        ] {
            m.calls.clear();
            value(&ctx, &mut m, "signal", &[SIGFPE as u64, HANDLER]);
            assert_eq!(filter(&ctx, &mut m, code), -1, "{code:#x}");
            assert_eq!(m.calls, vec![(HANDLER, vec![SIGFPE as u64, fpe], POINTERS, fpe as u32)], "{code:#x}");
            assert_eq!(m.read_u32(fpecode), Some(0), "back after");
        }
    }

    #[test]
    fn illegal_and_privileged_instructions_are_sigill_and_sig_ign_continues() {
        let ctx = ApiContext::default();
        let mut m = process(&ctx, 0);
        for code in [0xC000_001D, 0xC000_0096] {
            value(&ctx, &mut m, "signal", &[SIGILL as u64, HANDLER]);
            assert_eq!(filter(&ctx, &mut m, code), -1);
        }
        assert_eq!(m.calls.len(), 2);
        // SIG_IGN: EXCEPTION_CONTINUE_EXECUTION, nothing called, still SIG_IGN.
        value(&ctx, &mut m, "signal", &[SIGILL as u64, SIG_IGN]);
        assert_eq!(filter(&ctx, &mut m, 0xC000_001D), -1);
        assert_eq!(m.calls.len(), 2);
        assert_eq!(value(&ctx, &mut m, "signal", &[SIGILL as u64, SIG_DFL]), SIG_IGN);
        // A breakpoint, a C++ exception: no signal.
        assert_eq!(exception_signal(0x8000_0003), None);
        assert_eq!(exception_signal(0xE06D_7363), None);
    }

    #[test]
    fn seh_filter_exe_searches_on_without_a_handler() {
        // The UCRT's filter round `main`: the same signals, but with
        // SIG_DFL EXCEPTION_CONTINUE_SEARCH (the dispatcher calls the
        // top-level filter itself); _seh_filter_dll always searches on.
        let ctx = ApiContext::default();
        let mut m = process(&ctx, 0);
        ctx.shared.borrow_mut().unhandled_filter = OTHER;
        assert_eq!(value(&ctx, &mut m, "_seh_filter_exe", &[0xC000_0005, POINTERS]), 0);
        value(&ctx, &mut m, "signal", &[SIGSEGV as u64, HANDLER]);
        assert_eq!(value(&ctx, &mut m, "_seh_filter_exe", &[0xC000_0005, POINTERS]) as u32, 0xFFFF_FFFF);
        assert_eq!(m.calls, vec![(HANDLER, vec![SIGSEGV as u64], POINTERS, 0)], "the top-level filter never asked");
        value(&ctx, &mut m, "signal", &[SIGSEGV as u64, HANDLER]);
        assert_eq!(value(&ctx, &mut m, "_seh_filter_dll", &[0xC000_0005, POINTERS]), 0);
    }

    #[test]
    fn raise_calls_the_handler_once_and_ends_the_process_by_default() {
        // As Wine's tests/signal.c: raise(SIGBREAK) calls the handler and
        // gives 0; SIGSEGV's handler sees *__pxcptinfoptrs() NULL,
        // SIGABRT's what was there; both back as they were after.
        let ctx = ApiContext::default();
        let mut m = process(&ctx, 0xDEAD_BEEF);
        for number in [SIGBREAK, SIGSEGV, SIGABRT, SIGFPE] {
            value(&ctx, &mut m, "signal", &[number as u64, HANDLER]);
        }
        assert_eq!(value(&ctx, &mut m, "raise", &[SIGBREAK as u64]), 0);
        assert_eq!(value(&ctx, &mut m, "raise", &[SIGSEGV as u64]), 0);
        assert_eq!(value(&ctx, &mut m, "raise", &[6]), 0, "SIGABRT_COMPAT");
        assert_eq!(value(&ctx, &mut m, "raise", &[SIGFPE as u64]), 0);
        assert_eq!(
            m.calls,
            vec![
                (HANDLER, vec![SIGBREAK as u64], 0xDEAD_BEEF, 0),
                (HANDLER, vec![SIGSEGV as u64], 0, 0),
                (HANDLER, vec![SIGABRT as u64], 0xDEAD_BEEF, 0),
                (HANDLER, vec![SIGFPE as u64, 0x8C], 0, 0x8C),
            ]
        );
        assert_eq!(m.read_ptr(m.slot), Some(0xDEAD_BEEF));
        // SIG_IGN: 0, nothing called.
        value(&ctx, &mut m, "signal", &[15, SIG_IGN]);
        assert_eq!(value(&ctx, &mut m, "raise", &[15]), 0);
        assert_eq!(m.calls.len(), 4);
        // No such signal: -1, errno EINVAL.
        assert_eq!(value(&ctx, &mut m, "raise", &[99]) as i32, -1);
        assert_eq!(errno(&ctx, &mut m), EINVAL);
        // Each handler was reset: SIG_DFL now ends the process with 3.
        assert_eq!(call(&ctx, &mut m, "raise", &[SIGBREAK as u64]).exit_code, Some(3));
        assert_eq!(call(&ctx, &mut m, "raise", &[SIGSEGV as u64]).exit_code, Some(3));
        assert_eq!(m.calls.len(), 4);
    }

    #[test]
    fn abort_calls_the_sigabrt_handler_then_ends() {
        let ctx = ApiContext::default();
        let mut m = process(&ctx, 0);
        assert_eq!(call(&ctx, &mut m, "abort", &[]).exit_code, Some(0xC000_0409));
        assert!(m.calls.is_empty());
        value(&ctx, &mut m, "signal", &[SIGABRT as u64, HANDLER]);
        assert_eq!(call(&ctx, &mut m, "abort", &[]).exit_code, Some(0xC000_0409));
        assert_eq!(m.calls, vec![(HANDLER, vec![SIGABRT as u64], 0, 0)]);
        // With fault reports off (nana2588.cpp's `abort2` and `abort6`).
        assert_eq!(value(&ctx, &mut m, "_set_abort_behavior", &[0, 2]), 2);
        assert_eq!(value(&ctx, &mut m, "_set_abort_behavior", &[1, 1]), 0);
        assert_eq!(call(&ctx, &mut m, "abort", &[]).exit_code, Some(3));
        assert_eq!(call(&ctx, &mut m, "terminate", &[]).exit_code, Some(3));
        assert_eq!(value(&ctx, &mut m, "_set_abort_behavior", &[2, 3]), 1);
        assert_eq!(call(&ctx, &mut m, "terminate", &[]).exit_code, Some(0xC000_0409));
        // MSVCRT's.
        assert_eq!(crate::win32::msvcrt64::call(&ctx, &mut m, "abort", &[]).unwrap().exit_code, Some(3));
    }

    #[test]
    fn msvcrt_of_either_width_reaches_the_same_handlers() {
        // A 32-bit program's MSVCRT signal and _XcptFilter (MSVCRT20's
        // entry point) share the table; the 64-bit MSVCRT has _XcptFilter.
        let ctx = ApiContext::default();
        let mut m = Guest { narrow: true, ..Guest::default() };
        let msvcrt = |m: &mut Guest, name: &str, args: &[u32]| {
            crate::win32::msvcrt::call(&ctx, m, &ImportName::ByName(name.into()), args).unwrap()
        };
        assert_eq!(msvcrt(&mut m, "signal", &[SIGSEGV, 0x40_1000]).value, 0);
        m.slot = msvcrt(&mut m, "__pxcptinfoptrs", &[]).value;
        let outcome = msvcrt(&mut m, "_XcptFilter", &[0xC000_0005, 0x1800]);
        assert_eq!((outcome.value, outcome.arg_count), (0xFFFF_FFFF, 0), "cdecl");
        assert_eq!(m.calls, vec![(0x40_1000, vec![SIGSEGV as u64], 0x1800, 0)]);
        assert_eq!(msvcrt(&mut m, "raise", &[SIGSEGV]).exit_code, Some(3));

        let mut m = process(&ctx, 0);
        assert_eq!(crate::win32::msvcrt64::arg_count("_XcptFilter"), Some(2));
        crate::win32::msvcrt64::call(&ctx, &mut m, "signal", &[SIGILL as u64, HANDLER]).unwrap();
        let verdict = crate::win32::msvcrt64::call(&ctx, &mut m, "_XcptFilter", &[0xC000_001D, POINTERS]).unwrap();
        assert_eq!(verdict.wide, Some(0xFFFF_FFFF));
        assert_eq!(m.calls, vec![(HANDLER, vec![SIGILL as u64], POINTERS, 0)]);
    }
}
