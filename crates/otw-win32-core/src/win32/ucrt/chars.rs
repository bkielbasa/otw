//! Character functions, `wcstok` and the counted collations (#2256,
//! #2257), MSVCRT's and the UCRT's alike, as Windows answered
//! `conf2256.c` (testdata/conf2256-windows-x64.txt and -x86, `chars`):
//!
//! - `_tolower(c)` is c + 0x20 and `_toupper(c)` c - 0x20 whatever the
//!   character ('a' gives 0x81, '1' 0x11).
//! - In the "C" locale (`chartypes` has the others') `isblank(c)`: space
//!   and tab; `_isblank_l(c, NULL)`: space only.
//!   `iswblank(c)`: space, tab and U+3000; `_iswblank_l`: space and tab.
//! - `_isctype(c, mask)`: the character's class bits under the mask
//!   (_UPPER 1, _LOWER 2, _DIGIT 4, _SPACE 8, _PUNCT 0x10, _CONTROL 0x20,
//!   _BLANK 0x40, _HEX 0x80); _ALPHA (0x100) is not a bit of "C"'s table:
//!   a mask of 0x103 gives a letter's 1 or 2.
//! - `_tolower_l(c, NULL)`, `_toupper_l(c, NULL)`: A-Z and a-z only in
//!   the "C" locale.
//! - `_memicmp_l(a, b, count, locale)`, `_strnicmp_l`: the difference of
//!   the first pair of bytes that differ, A-Z as a-z.
//! - `wcstok(string, delimiters, &context)` (the UCRT's): as `wcstok_s`;
//!   MSVCRT's takes no context and keeps its own (`wcstok_static`).
//! - In the "C" locale `_strncoll(a, b, count)` is -1, 0 or 1 by the
//!   bytes; `_strnicoll` the difference of the lower-cased bytes (in a
//!   32-bit program -1, 0 or 1);
//!   `_wcsncoll` the difference of the units, `_wcsnicoll` of the
//!   lower-cased units.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::parse::{ctype, lower_unit};
use super::strings::counted_units;
use super::*;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_tolower" | "_toupper" | "isblank" | "iswblank" => 1,
        "_isblank_l" | "_iswblank_l" | "_isctype" | "_tolower_l" | "_toupper_l" => 2,
        "_strncoll" | "_strnicoll" | "_wcsncoll" | "_wcsnicoll" | "wcstok" => 3,
        "_memicmp_l" | "_strnicmp_l" | "_strncoll_l" | "_strnicoll_l" | "_wcsncoll_l" | "_wcsnicoll_l" => 4,
        _ => return None,
    })
}

/// `_isctype(c, mask)` in the "C" locale.
pub(super) fn isctype(c: u32, mask: u32) -> u32 {
    // (Windows' table marks only the space _BLANK, not the tab.)
    let blank = if c == 9 { 0x40 } else { 0 };
    u32::from(ctype(c) & !blank) & mask
}

/// The counted comparisons: the first `count` units of two strings, each
/// ending at its NUL; `fold` lower-cases, `sign` gives -1, 0 or 1.
pub(super) fn compare(a: &[u16], b: &[u16], fold: bool, sign: bool) -> i32 {
    let map = |u: u16| if fold { lower_unit(u) } else { u };
    for index in 0..a.len().max(b.len()) {
        let (x, y) = (i32::from(map(a.get(index).copied().unwrap_or(0))), i32::from(map(b.get(index).copied().unwrap_or(0))));
        if x != y {
            return if sign { (x - y).signum() } else { x - y };
        }
    }
    0
}

/// MSVCRT's `wcstok(string, delimiters)`: `wcstok_s` with a context the
/// runtime keeps.
pub(crate) fn wcstok_static(ctx: &ApiContext, memory: &mut dyn GuestMemory, string: u64, delimiters: u64) -> u64 {
    let slot = static_block(ctx, memory, "wcstok", 8);
    super::call(ctx, memory, "wcstok_s", &[string, delimiters, u64::from(slot)]).and_then(|o| o.wide).unwrap_or(0)
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let c = arg(0) as u32;
    let value = match name {
        "_tolower" => u64::from(c.wrapping_add(0x20)),
        "_toupper" => u64::from(c.wrapping_sub(0x20)),
        "isblank" => u64::from(chartypes::narrow(ctx, memory, name, c).unwrap_or(0)),
        "_isblank_l" => u64::from(chartypes::types(ctx, memory, c, arg(1)) & wctype::BLANK),
        "_iswblank_l" => u64::from(c == 0x20 || c == 9),
        "iswblank" => u64::from(matches!(c & 0xFFFF, 0x20 | 9 | 0x3000)),
        "_isctype" => u64::from(u32::from(chartypes::types(ctx, memory, c, 0)) & arg(1) as u32),
        // (The letters of the locale's code page, #2256.)
        "_tolower_l" => u64::from(chartypes::cased(ctx, memory, c, arg(1), true)),
        "_toupper_l" => u64::from(chartypes::cased(ctx, memory, c, arg(1), false)),
        "_memicmp_l" => {
            let length = arg(2) as usize;
            if length == 0 {
                0
            } else if arg(0) == 0 || arg(1) == 0 {
                set_errno(ctx, memory, EINVAL);
                0x7FFF_FFFF
            } else {
                let x = memory.read_bytes_at(arg(0), length).unwrap_or_default();
                let y = memory.read_bytes_at(arg(1), length).unwrap_or_default();
                makepath::memicmp(&x, &y, false) as i64 as u64
            }
        }
        "_strnicmp_l" | "_strncoll" | "_strnicoll" | "_wcsncoll" | "_wcsnicoll" | "_strncoll_l" | "_strnicoll_l"
        | "_wcsncoll_l" | "_wcsnicoll_l" => {
            if arg(2) == 0 {
                return Some(ApiOutcome::wide(0, count));
            }
            if arg(0) == 0 || arg(1) == 0 {
                set_errno(ctx, memory, EINVAL);
                return Some(ApiOutcome::wide(0x7FFF_FFFF, count));
            }
            let wide = name.starts_with("_wcs");
            let x = counted_units(memory, arg(0), arg(2), wide);
            let y = counted_units(memory, arg(1), arg(2), wide);
            let fold = name.contains("ni");
            // (A 32-bit program's `_strnicoll` gives -1, 0 or 1 too.)
            let sign = name.starts_with("_strncoll") || (name.starts_with("_strnicoll") && memory.ptr_size() == 4);
            compare(&x, &y, fold, sign) as i64 as u64
        }
        "wcstok" => {
            if arg(2) == 0 {
                wcstok_static(ctx, memory, arg(0), arg(1))
            } else {
                super::call(ctx, memory, "wcstok_s", &[arg(0), arg(1), arg(2)]).and_then(|o| o.wide).unwrap_or(0)
            }
        }
        _ => return None,
    };
    Some(ApiOutcome::wide(value, count))
}
