//! Formatted output into a buffer (`__stdio_common_vsprintf` and its
//! kin, which `sprintf`, `_snprintf`, `sprintf_s`, `_snprintf_s` and
//! `_sprintf_p` are inline calls of) and `__stdio_common_vfprintf_p`
//! (#2479, #2480), as Windows answered `inv2424.c` and `crt2480.c`
//! (testdata/inv2424-windows.txt, crt2480-windows.txt). The text and a
//! buffer of `size` units:
//!
//! - `vsprintf` and `vsprintf_p` (numbered parameters, `%2$s`; Audacity
//!   4's startup formats with them), text that fits with its NUL: its
//!   length. Text that does not, by the options (`_CRT_INTERNAL_*`):
//!   - legacy termination (1, `_vsnprintf`): `size` units and no NUL;
//!     the length when it is `size`, else -1;
//!   - standard behaviour (2, C99 `snprintf`): `size - 1` units and a
//!     NUL, and the whole length;
//!   - neither (`vsprintf_s`'s inline kin without the check): `size - 1`
//!     units and a NUL, and -2 (-1 for a size of 0).
//!   A NULL buffer with a size of 0 only counts.
//! - `vsprintf_s`: text that does not fit is ERANGE through the
//!   invalid-parameter handler and -1; what fitted stays behind the
//!   emptied first unit.
//! - `vsnprintf_s(.., size, count, ..)`: at most `count` units
//!   (`_TRUNCATE`: what fits). Cut by `count` or by `_TRUNCATE`: -1 and
//!   no error. Text that does not fit with a count that is no smaller
//!   than the buffer: ERANGE through the handler, as `vsprintf_s`.
//! - `%n` (the UCRT has it off unless the program turns it on, which OTW
//!   has no call for): what came before it is written and terminated
//!   (emptied by the `_s` forms), EINVAL through the handler and -1.
//! - `__stdio_common_vfprintf_p(options, stream, format, locale, list)`
//!   writes to a stream with numbered parameters.
//!
//! The handler is called before errno is set.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The names the main part counts the arguments of, answered here.
const MOVED: [&str; 8] = [
    "__stdio_common_vsprintf",
    "__stdio_common_vswprintf",
    "__stdio_common_vsprintf_s",
    "__stdio_common_vswprintf_s",
    "__stdio_common_vsnprintf_s",
    "__stdio_common_vsnwprintf_s",
    "__stdio_common_vsprintf_p",
    "__stdio_common_vswprintf_p",
];

pub(super) fn arg_count(name: &str) -> Option<usize> {
    (name == "__stdio_common_vfprintf_p").then_some(5)
}

/// Where a format's first `%n` starts, if it has one.
pub(super) fn count_output(fmt: &[u16]) -> Option<usize> {
    let is = |unit: u16, set: &[u8]| u8::try_from(unit).is_ok_and(|byte| set.contains(&byte));
    let mut at = 0;
    while at < fmt.len() {
        if fmt[at] != u16::from(b'%') {
            at += 1;
            continue;
        }
        let start = at;
        at += 1;
        if fmt.get(at) == Some(&u16::from(b'%')) {
            at += 1;
            continue;
        }
        // (Flags, a width, a precision, a parameter's number and the
        // size prefixes.)
        while fmt.get(at).is_some_and(|&unit| is(unit, b"-+ #0123456789$*.hlLjztwI")) {
            at += 1;
        }
        if fmt.get(at) == Some(&u16::from(b'n')) {
            return Some(start);
        }
        at += 1;
    }
    None
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = match arg_count(name) {
        Some(count) => count,
        None if MOVED.contains(&name) => super::arg_count(name)?,
        None => return None,
    };
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    let signed = |value: i64| Some(ApiOutcome::wide(value as u64, count));
    let msvcrt = invalid::is_msvcrt(ctx, memory);
    if name == "__stdio_common_vfprintf_p" {
        if arg(1) == 0 || arg(2) == 0 {
            invalid::parameter_first(ctx, memory, EINVAL);
            return signed(-1);
        }
        let fmt = read_format(memory, arg(2), false);
        let ctype = ctype_of(ctx, memory, arg(3));
        let point = numtext::point_of(ctx, memory, arg(3));
        let mut lost = false;
        let (text, failed) = match format::format_for(memory, &fmt, arg(4), false, arg(0) & 4 != 0, ctype, point, &mut lost, true, msvcrt) {
            Ok(text) => (text, false),
            Err(before) => (before, true),
        };
        let written = stream_write(ctx, memory, arg(1), &unicode::wide_to_ansi(&text));
        if lost || failed {
            set_errno(ctx, memory, EILSEQ);
        }
        return if failed || written.is_none() { signed(-1) } else { ok(text.len() as u64) };
    }
    let wide = name.contains("vsw") || name.contains("vsnw");
    let positional = name.ends_with("_p");
    let options = arg(0);
    // (The buffer and the `va_list` whole, #2247.)
    let (buffer, capacity) = (arg(1), arg(2));
    let snprintf_s = name.contains("vsn");
    let secure = name.ends_with("printf_s");
    let (max_count, fmt_at, va_at) = if snprintf_s { (arg(3), 4, 6) } else { (TRUNCATE, 3, 5) };
    let mut fmt = read_format(memory, arg(fmt_at), wide);
    // (`%n`: what comes before it, then the refusal.)
    let counting = if msvcrt { None } else { count_output(&fmt) };
    if let Some(start) = counting {
        fmt.truncate(start);
    }
    // (A wide character the locale cannot convert: -1, and the
    // buffer with what came before it, #782.)
    // (In the locale given, the current one for NULL: #796.)
    let ctype = ctype_of(ctx, memory, arg(fmt_at + 1));
    let point = numtext::point_of(ctx, memory, arg(fmt_at + 1));
    let mut lost = false;
    let (text, failed) = match format::format_for(memory, &fmt, arg(va_at), wide, options & 4 != 0, ctype, point, &mut lost, positional, msvcrt) {
        Ok(text) => (output_for(&text, wide), false),
        Err(before) => (output_for(&before, wide), true),
    };
    if lost {
        set_errno(ctx, memory, EILSEQ);
    }
    if failed || counting.is_some() {
        if buffer != 0 && capacity > 0 {
            let kept = text.len().min(capacity as usize - 1);
            write_units(memory, buffer, &text[..kept], wide, true);
            if counting.is_some() && secure {
                write_units(memory, buffer, &[], wide, true);
            }
        }
        if counting.is_some() {
            invalid::parameter_first(ctx, memory, EINVAL);
        } else {
            set_errno(ctx, memory, EILSEQ);
        }
        return signed(-1);
    }
    let n = text.len() as u64;
    if trace_printf() {
        eprintln!("[printf] {name} cap {capacity} fmt {:?} -> {:?}", String::from_utf16_lossy(&fmt), String::from_utf16_lossy(&text));
    }
    if buffer == 0 {
        return ok(n);
    }
    // Text that does not fit a checked buffer: what fitted behind an
    // emptied first unit, ERANGE through the handler.
    let overrun = |memory: &mut dyn GuestMemory| {
        if capacity > 0 {
            write_units(memory, buffer, &text[..capacity as usize - 1], wide, true);
            write_units(memory, buffer, &[], wide, true);
        }
        invalid::parameter_first(ctx, memory, ERANGE);
        signed(-1)
    };
    if secure && !snprintf_s {
        if n >= capacity {
            return overrun(memory);
        }
        write_units(memory, buffer, &text, wide, true);
        return ok(n);
    }
    if snprintf_s {
        let limit = if truncating(max_count) { capacity.saturating_sub(1) } else { max_count.min(capacity.saturating_sub(1)) };
        if n <= limit {
            write_units(memory, buffer, &text, wide, true);
            return ok(n);
        }
        if truncating(max_count) || max_count < capacity {
            write_units(memory, buffer, &text[..limit as usize], wide, true);
            return signed(-1);
        }
        return overrun(memory);
    }
    if n < capacity {
        write_units(memory, buffer, &text, wide, true);
        return ok(n);
    }
    if options & 1 != 0 {
        // Legacy termination: the buffer full and no NUL.
        write_units(memory, buffer, &text[..capacity as usize], wide, false);
        return if n == capacity { ok(n) } else { signed(-1) };
    }
    if capacity > 0 {
        write_units(memory, buffer, &text[..capacity as usize - 1], wide, true);
    }
    if options & 2 != 0 {
        // C99 snprintf: truncate, terminate, report the full length.
        return ok(n);
    }
    signed(if capacity > 0 { -2 } else { -1 })
}

#[cfg(test)]
mod tests {
    use super::count_output;

    fn at(fmt: &str) -> Option<usize> {
        count_output(&fmt.encode_utf16().collect::<Vec<u16>>())
    }

    #[test]
    fn a_formats_count_conversion_is_found_behind_its_prefixes() {
        assert_eq!(at("a%n"), Some(1));
        assert_eq!(at("%d %s%hhn."), Some(5));
        assert_eq!(at("a%1$n"), Some(1));
        assert_eq!(at("%lln"), Some(0));
        assert_eq!(at("100%% not\n"), None, "a percent sign and a newline");
        assert_eq!(at("%d items in %s, n"), None);
        assert_eq!(at("%"), None);
    }
}
