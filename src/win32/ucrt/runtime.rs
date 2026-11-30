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

/// `SIG_DFL`, `SIG_IGN` and `SIG_ERR`.
const SIG_DFL: u64 = 0;
const SIG_ERR: u64 = u64::MAX;

/// The signals the C library knows: SIGINT, SIGILL, SIGFPE, SIGSEGV,
/// SIGTERM, SIGBREAK, SIGABRT (and its old number, 6).
const SIGNALS: [u32; 8] = [2, 4, 8, 11, 15, 21, 22, 6];

/// What the program's `signal` set for signal `number`, for a Ctrl+C
/// the console delivers (SIGINT, SIGBREAK): `None` for the default; a
/// handler given is reset to the default, as C does before calling it
/// (`SIG_IGN`, 1, is given as it is).
pub fn take_signal_handler(ctx: &ApiContext, number: u32) -> Option<u64> {
    let handler = state(ctx, |s| s.signals.get(&number).copied()).filter(|&h| h != SIG_DFL)?;
    if handler != 1 {
        state(ctx, |s| s.signals.insert(number, SIG_DFL));
    }
    Some(handler)
}

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "__fpe_flt_rounds" | "__sys_errlist" | "__sys_nerr" | "_heapmin" | "_get_thread_local_invalid_parameter_handler"
        | "__threadid" | "__threadhandle" => 0,
        "_set_thread_local_invalid_parameter_handler" | "_get_errno" | "_get_doserrno" => 1,
        "signal" => 2,
        "wcsxfrm" | "strxfrm" | "mbstowcs" => 3,
        "mbstowcs_s" | "wcstombs_s" => 5,
        _ => return None,
    })
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    let size = memory.ptr_size();
    match name {
        "signal" => {
            let (number, handler) = (p(0), arg(1));
            if !SIGNALS.contains(&number) {
                set_errno(ctx, memory, EINVAL);
                return ok(SIG_ERR);
            }
            let previous = state(ctx, |s| s.signals.insert(number, handler)).unwrap_or(SIG_DFL);
            ok(previous)
        }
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
        "_set_thread_local_invalid_parameter_handler" => {
            let previous = state(ctx, |s| std::mem::replace(&mut s.thread_parameter_handler, arg(0)));
            ok(previous)
        }
        "_get_thread_local_invalid_parameter_handler" => ok(state(ctx, |s| s.thread_parameter_handler)),
        "_get_errno" | "_get_doserrno" => {
            let block = static_block(ctx, memory, if name == "_get_errno" { "errno" } else { "doserrno" }, 8);
            let value = memory.read_u32(block).unwrap_or(0);
            if p(0) == 0 {
                return ok(EINVAL as u64);
            }
            let _ = memory.write_u32(p(0), value);
            ok(0)
        }
        "__threadid" => ok(memory.current_thread() as u64),
        "__threadhandle" => ok(crate::kernel::syscall::widen(0xFFFF_FFFE)),
        "_heapmin" => ok(0),
        "wcsxfrm" | "strxfrm" => {
            // The "C" locale collates by code: the string as it is. The
            // length it needs back; written only when it fits.
            let wide = name == "wcsxfrm";
            let text = units_at(memory, arg(1), wide);
            if p(0) != 0 && (text.len() as u64) < arg(2) {
                write_units(memory, p(0), &text, wide, true);
            }
            ok(text.len() as u64)
        }
        "mbstowcs" => {
            // (destination or NULL, source, most units): units converted,
            // the terminator written only when there is room for it.
            let units = unicode::ansi_to_wide(&cstr(memory, arg(1)));
            if p(0) == 0 {
                return ok(units.len() as u64);
            }
            let n = units.len().min(arg(2) as usize);
            write_units(memory, p(0), &units[..n], true, n < arg(2) as usize);
            ok(n as u64)
        }
        "mbstowcs_s" | "wcstombs_s" => {
            // (&converted, destination, size, source, most): converted
            // counts the terminator; errno values back.
            let (out, destination, capacity, limit) = (p(0), p(1), arg(2), arg(4));
            let to_wide = name == "mbstowcs_s";
            let mut text: Vec<u16> = if to_wide {
                unicode::ansi_to_wide(&cstr(memory, arg(3)))
            } else {
                unicode::wide_to_ansi(&wstr(memory, arg(3))).into_iter().map(u16::from).collect()
            };
            if limit != TRUNCATE {
                text.truncate(limit as usize);
            }
            if destination == 0 {
                if out != 0 {
                    let _ = memory.write_ptr(out, text.len() as u64 + 1);
                }
                return ok(0);
            }
            let mut result = 0;
            if text.len() as u64 >= capacity {
                if limit != TRUNCATE || capacity == 0 {
                    if capacity > 0 {
                        write_units(memory, destination, &[], to_wide, true);
                    }
                    if out != 0 {
                        let _ = memory.write_ptr(out, 0);
                    }
                    return ok(ERANGE as u64);
                }
                text.truncate(capacity as usize - 1);
                result = STRUNCATE;
            }
            write_units(memory, destination, &text, to_wide, true);
            if out != 0 {
                let _ = memory.write_ptr(out, text.len() as u64 + 1);
            }
            ok(result as u64)
        }
        _ => None,
    }
}

// ── For MSVCRT (`msvcrt64`) ─────────────────────────────────────────────

/// A block of `size` bytes from the heap, for a while.
pub(crate) fn scratch(ctx: &ApiContext, size: u64) -> u32 {
    alloc(ctx, size.max(8))
}

pub(crate) fn release_scratch(ctx: &ApiContext, va: u32) {
    release(ctx, va);
}

/// A string made once and kept, narrow or wide.
pub(crate) fn static_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, units: &[u16], wide: bool) -> u32 {
    if wide { static_wstr(ctx, memory, units) } else { static_cstr(ctx, memory, &unicode::wide_to_ansi(units)) }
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
}
