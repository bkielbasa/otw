//! More of the time functions (#2256, #2257), as documented and as
//! Windows answered `crt2256.c` (testdata/crt2256-windows.txt):
//!
//! - `_difftime32(end, start)`: the seconds between them; a time before
//!   1970 is EINVAL and 0. (MSVCRT's `difftime`, `_ftime`, `_mkgmtime`
//!   and `_wctime` have a `time_t` as wide as the program's pointers:
//!   `alias` in `msvcrt` and `msvcrt64`.)
//! - `_ftime32(&timeb)` writes the time, its milliseconds, the zone in
//!   minutes west and whether it has daylight time; `_ftime32_s` answers
//!   0. NULL is EINVAL through the handler.
//! - `_timespec64_get(&spec, 1)` and `_timespec32_get` write the time in
//!   seconds and nanoseconds and answer 1; another base is 0, nothing
//!   written.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_ftime32" | "_ftime32_s" => 1,
        "_difftime32" | "_timespec32_get" | "_timespec64_get" => 2,
        _ => return None,
    })
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    let (seconds, milliseconds) = now();
    match name {
        "_difftime32" => {
            let (end, start) = (arg(0) as u32 as i32, arg(1) as u32 as i32);
            let between = if end < 0 || start < 0 {
                set_errno(ctx, memory, EINVAL);
                0.0
            } else {
                f64::from(end) - f64::from(start)
            };
            memory.set_xmm0(between.to_bits());
            ok(0)
        }
        "_ftime32" | "_ftime32_s" => {
            if arg(0) == 0 {
                invalid::parameter(ctx, memory, EINVAL);
                return ok(if name == "_ftime32" { 0 } else { EINVAL.into() });
            }
            let (timezone, daylight, ..) = crate::win32::clock::api::crt_zone();
            let mut bytes = (seconds as u32).to_le_bytes().to_vec();
            for field in [milliseconds as u16, (timezone / 60) as u16, daylight as u16] {
                bytes.extend(field.to_le_bytes());
            }
            let _ = memory.write_bytes_at(arg(0), &bytes);
            ok(0)
        }
        _ => {
            if arg(0) == 0 || arg(1) as u32 != 1 {
                return ok(0);
            }
            let mut bytes = if name == "_timespec32_get" { (seconds as u32).to_le_bytes().to_vec() } else { seconds.to_le_bytes().to_vec() };
            bytes.extend((milliseconds as u32 * 1_000_000).to_le_bytes());
            let _ = memory.write_bytes_at(arg(0), &bytes);
            ok(1)
        }
    }
}
