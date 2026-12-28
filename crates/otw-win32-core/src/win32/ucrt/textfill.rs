//! Strings filled and turned round where they are (#2256, #2257), as
//! documented and as Windows answered `crt2256.c`
//! (testdata/crt2256-windows.txt):
//!
//! - `_strset(string, c)`, `_strnset(string, c, count)` and the wide
//!   `_wcsset`, `_wcsnset` write `c` over the characters before the NUL,
//!   at most `count`; `_strrev` and `_wcsrev` turn them round. Each
//!   answers the string.
//! - `__wcsncnt(string, count)` is `wcsnlen`.
//! - `_memccpy(to, from, c, count)` copies up to and with the first `c`
//!   and answers the place after it, NULL when `count` bytes had none.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_strrev" | "_wcsrev" => 1,
        "_strset" | "_wcsset" | "__wcsncnt" => 2,
        "_strnset" | "_wcsnset" => 3,
        "_memccpy" => 4,
        _ => return None,
    })
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let wide = name.starts_with("_wcs");
    let value = match name {
        "__wcsncnt" => answer(ctx, memory, "wcsnlen", a),
        "_strrev" | "_wcsrev" => {
            // (A NULL string faults on Windows; OTW answers NULL.)
            if arg(0) != 0 {
                let mut text = units_at(memory, arg(0), wide);
                text.reverse();
                write_units(memory, arg(0), &text, wide, false);
            }
            arg(0)
        }
        "_strset" | "_wcsset" | "_strnset" | "_wcsnset" => {
            let most = if count == 3 { arg(2) } else { u64::MAX };
            if arg(0) != 0 {
                let unit = if wide { arg(1) as u16 } else { u16::from(arg(1) as u8) };
                let length = units_at(memory, arg(0), wide).len().min(usize::try_from(most).unwrap_or(usize::MAX));
                write_units(memory, arg(0), &vec![unit; length], wide, false);
            }
            arg(0)
        }
        _ => {
            let (to, from, stop, most) = (arg(0), arg(1), arg(2) as u8, arg(3));
            let mut found = 0;
            for index in 0..most {
                let Some(byte) = memory.read_bytes_at(from + index, 1).and_then(|bytes| bytes.first().copied()) else { break };
                if memory.write_bytes_at(to + index, &[byte]).is_none() {
                    break;
                }
                if byte == stop {
                    found = to + index + 1;
                    break;
                }
            }
            found
        }
    };
    Some(ApiOutcome::wide(value, count))
}
