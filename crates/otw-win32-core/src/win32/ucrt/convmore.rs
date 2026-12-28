//! More conversions between wide and multibyte strings (#2256, #2257),
//! as documented and as Windows answered `crt2256.c`:
//!
//! - `wcsrtombs(to, &from, count, state)`: the string in the current
//!   locale's code page, at most `count` bytes and no character cut;
//!   `*from` is NULL when the terminator was written too, else where the
//!   next character is. A NULL `to` asks for the length alone. A
//!   character the locale cannot say is -1 with EILSEQ.
//! - `wcsrtombs_s(&length, to, size, &from, count, state)` and
//!   `mbsrtowcs_s` are `wcstombs_s` and `mbstowcs_s` of `*from`, which is
//!   NULL after a whole string was written.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "wcsrtombs" => 4,
        "wcsrtombs_s" | "mbsrtowcs_s" => 6,
        _ => return None,
    })
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    if name != "wcsrtombs" {
        if arg(3) == 0 {
            return ok(invalid::refused(ctx, memory, EINVAL));
        }
        let from = memory.read_ptr_at(arg(3)).unwrap_or(0);
        let whole = if name == "wcsrtombs_s" { "wcstombs_s" } else { "mbstowcs_s" };
        let answered = answer(ctx, memory, whole, &[arg(0), arg(1), arg(2), from, arg(4)]);
        let length = if from == 0 { 0 } else { units_at(memory, from, name == "wcsrtombs_s").len() as u64 };
        if answered == 0 && arg(1) != 0 && length <= arg(4) {
            let _ = memory.write_ptr_at(arg(3), 0);
        }
        return ok(answered);
    }
    let from = if arg(1) == 0 { 0 } else { memory.read_ptr_at(arg(1)).unwrap_or(0) };
    if from == 0 {
        invalid::parameter(ctx, memory, EINVAL);
        return ok(u64::MAX);
    }
    let text = wstr(memory, from);
    let most = if arg(0) == 0 { usize::MAX } else { usize::try_from(arg(2)).unwrap_or(usize::MAX) };
    let ctype = crt_ctype(ctx, memory);
    let (mut bytes, mut at) = (Vec::new(), 0);
    while at < text.len() {
        let units = if (0xD800..0xDC00).contains(&text[at]) { 2 } else { 1 };
        let next = (at + units).min(text.len());
        let made = ctype.narrowed(&text[at..next], usize::MAX);
        if made.failed {
            set_errno(ctx, memory, EILSEQ);
            return ok(u64::MAX);
        }
        if bytes.len() + made.bytes.len() > most {
            break;
        }
        bytes.extend(made.bytes);
        at = next;
    }
    if arg(0) != 0 {
        let whole = at == text.len() && bytes.len() < most;
        let length = bytes.len() as u64;
        if whole {
            bytes.push(0);
        }
        let _ = memory.write_bytes_at(arg(0), &bytes);
        let _ = memory.write_ptr_at(arg(1), if whole { 0 } else { from + 2 * at as u64 });
        return ok(length);
    }
    ok(bytes.len() as u64)
}
