//! The last error as text (#2256, #2257), as documented and as Windows
//! answered `crt2256.c`:
//!
//! - `_strerror(message)`: "message: text of errno" and a newline, the
//!   text alone for a NULL message, in a buffer the runtime keeps;
//!   `__wcserror` the wide form. `_wcserror(number)` is `strerror` in wide
//!   characters.
//! - `_strerror_s(buffer, size, message)` and `__wcserror_s`: the same
//!   without the newline, cut to the size. A NULL buffer or a size of 0
//!   is EINVAL through the handler.
//! - `_wperror(message)` is `perror` with a wide message.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_strerror" | "_wcserror" | "__wcserror" | "_wperror" => 1,
        "_strerror_s" | "__wcserror_s" => 3,
        _ => return None,
    })
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let wide = name.contains("wcs");
    let kept = |memory: &mut dyn GuestMemory, text: &[u16]| {
        let block = static_block(ctx, memory, if wide { "wcserror" } else { "_strerror" }, 1024);
        write_units(memory, block, &text[..text.len().min(511)], wide, true);
        u64::from(block)
    };
    if name == "_wcserror" {
        let text = ascii(error_text(arg(0) as u32));
        return Some(ApiOutcome::wide(kept(memory, &text), count));
    }
    let errno = errno_block(ctx, memory);
    let error = ascii(error_text(memory.read_u32(errno).unwrap_or(0)));
    let secure = count == 3;
    if secure && (arg(0) == 0 || arg(1) == 0) {
        return Some(ApiOutcome::wide(invalid::refused(ctx, memory, EINVAL), count));
    }
    let message = arg(count - 1);
    if name == "_wperror" {
        eprintln!("{}: {}", String::from_utf16_lossy(&wstr(memory, message)), String::from_utf16_lossy(&error));
        return Some(ApiOutcome::wide(0, count));
    }
    let mut text = if message == 0 { Vec::new() } else { units_at(memory, message, wide) };
    if !text.is_empty() {
        text.extend([u16::from(b':'), u16::from(b' ')]);
    }
    text.extend(error);
    let value = if secure {
        secure_copy(memory, arg(0), arg(1), &text, wide, true);
        0
    } else {
        text.push(u16::from(b'\n'));
        kept(memory, &text)
    };
    Some(ApiOutcome::wide(value, count))
}
