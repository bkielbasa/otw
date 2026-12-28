//! The date and time as text and the 32-bit time functions (#2256,
//! #2257), MSVCRT's and the UCRT's alike, as Windows answered
//! `conf2256.c` (testdata/conf2256-windows-x64.txt and -x86, `times`):
//!
//! - `_strdate(buffer)` writes "MM/DD/YY" and `_strtime(buffer)`
//!   "HH:MM:SS" of the local time, nine bytes with the NUL, and give the
//!   buffer; `_wstrdate`, `_wstrtime` the same in wide characters.
//!   `_strdate_s(buffer, size)` and `_strtime_s`: a size below 9 is ERANGE
//!   (the result and errno) with an empty string written; a NULL buffer or
//!   size 0 EINVAL (documented).
//! - `_gmtime32(&time)`, `_gmtime32_s(&tm, &time)`: the broken-down UTC
//!   time of a 32-bit time_t; -1 gives 1970-01-01 00:00 with tm_sec -1
//!   (measured; `_gmtime64` of -1 gives 1969-12-31 23:59:59), any other
//!   negative time NULL / EINVAL (documented). `_localtime32`,
//!   `_localtime32_s` the local one.
//! - `_mkgmtime32(&tm)`: the fields normalised (61 minutes carry) and
//!   written back with tm_wday, tm_yday set and tm_isdst 0; before 1970
//!   or past 03:14:07 on 19 January 2038: -1 and the structure as it was.
//!   `_mktime32` the same of a local time.
//! - `_ctime32(&time)`: the local time as `asctime` writes it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::format::write_units;
use super::time::{asctime_text, broken_down, local_broken_down, now, read_tm, time_of, write_tm};
use super::*;

const ERANGE: u64 = 34;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_strdate" | "_strtime" | "_wstrdate" | "_wstrtime" | "_gmtime32" | "_localtime32" | "_mkgmtime32"
        | "_mktime32" | "_ctime32" => 1,
        "_strdate_s" | "_strtime_s" | "_wstrdate_s" | "_wstrtime_s" | "_gmtime32_s" | "_localtime32_s" => 2,
        _ => return None,
    })
}

/// "MM/DD/YY" of a broken-down time.
pub(super) fn date_text(tm: &[i32; 9]) -> String {
    format!("{:02}/{:02}/{:02}", tm[4] + 1, tm[3], tm[5].rem_euclid(100))
}

/// "HH:MM:SS" of a broken-down time.
pub(super) fn time_text(tm: &[i32; 9]) -> String {
    format!("{:02}:{:02}:{:02}", tm[2], tm[1], tm[0])
}

/// The broken-down time of a 32-bit time_t as `_gmtime32` gives it:
/// `None` for a negative one but -1.
pub(super) fn gmtime32(time: i32) -> Option<[i32; 9]> {
    match time {
        -1 => Some([-1, 0, 0, 1, 0, 70, 4, 0, 0]),
        t if t < 0 => None,
        t => Some(broken_down(i64::from(t))),
    }
}

/// `_mkgmtime32` of `tm`: the time and the fields to write back, `None`
/// outside a 32-bit time_t.
pub(super) fn mkgmtime32(tm: &[i32; 9]) -> Option<(i32, [i32; 9])> {
    let secs = time_of(tm);
    let time = i32::try_from(secs).ok().filter(|t| *t >= 0)?;
    Some((time, broken_down(secs)))
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let read_time = |memory: &mut dyn GuestMemory, at: u64| memory.read_u32_at(at).map(|t| t as i32);
    let value = match name {
        "_strdate" | "_strtime" | "_wstrdate" | "_wstrtime" | "_strdate_s" | "_strtime_s" | "_wstrdate_s"
        | "_wstrtime_s" => {
            let wide = name.starts_with("_w");
            let secure = name.ends_with("_s");
            let tm = local_broken_down(now().0);
            let text = if name.contains("date") { date_text(&tm) } else { time_text(&tm) };
            if secure {
                if arg(0) == 0 || arg(1) == 0 {
                    invalid::parameter(ctx, memory, EINVAL);
                    return Some(ApiOutcome::wide(u64::from(EINVAL), count));
                }
                if arg(1) < 9 {
                    write_units(memory, arg(0), &[], wide, true);
                    invalid::parameter(ctx, memory, ERANGE as u32);
                    return Some(ApiOutcome::wide(ERANGE, count));
                }
            }
            if arg(0) != 0 {
                write_units(memory, arg(0), &text.encode_utf16().collect::<Vec<_>>(), wide, true);
            }
            if secure {
                0
            } else {
                arg(0)
            }
        }
        "_gmtime32" | "_localtime32" => {
            let fields = read_time(memory, arg(0)).and_then(|t| {
                if name == "_gmtime32" {
                    gmtime32(t)
                } else {
                    (t >= 0).then(|| local_broken_down(i64::from(t)))
                }
            });
            match fields {
                Some(tm) => {
                    let block = static_block(ctx, memory, "tm", 36);
                    write_tm(memory, block, &tm);
                    u64::from(block)
                }
                None => {
                    set_errno(ctx, memory, EINVAL);
                    0
                }
            }
        }
        "_gmtime32_s" | "_localtime32_s" => {
            if arg(0) == 0 || arg(1) == 0 {
                set_errno(ctx, memory, EINVAL);
                return Some(ApiOutcome::wide(u64::from(EINVAL), count));
            }
            let fields = read_time(memory, arg(1)).and_then(|t| {
                if name == "_gmtime32_s" {
                    gmtime32(t)
                } else {
                    (t >= 0).then(|| local_broken_down(i64::from(t)))
                }
            });
            match fields {
                Some(tm) => {
                    write_tm(memory, arg(0), &tm);
                    0
                }
                None => {
                    // (The structure filled with -1, as documented.)
                    write_tm(memory, arg(0), &[-1; 9]);
                    set_errno(ctx, memory, EINVAL);
                    u64::from(EINVAL)
                }
            }
        }
        "_mkgmtime32" => {
            let tm = read_tm(memory, arg(0));
            match mkgmtime32(&tm) {
                Some((time, fields)) => {
                    write_tm(memory, arg(0), &fields);
                    u64::from(time as u32)
                }
                None => u64::from(u32::MAX),
            }
        }
        "_mktime32" => {
            let tm = read_tm(memory, arg(0));
            let secs = crate::win32::clock::api::crt_utc(time_of(&tm), tm[8]);
            match i32::try_from(secs).ok().filter(|t| *t >= 0) {
                Some(time) => {
                    write_tm(memory, arg(0), &local_broken_down(secs));
                    u64::from(time as u32)
                }
                None => u64::from(u32::MAX),
            }
        }
        "_ctime32" => {
            let Some(time) = read_time(memory, arg(0)).filter(|t| *t >= 0) else {
                set_errno(ctx, memory, EINVAL);
                return Some(ApiOutcome::wide(0, count));
            };
            let text = asctime_text(&local_broken_down(i64::from(time)));
            let block = static_block(ctx, memory, "asctime", 32);
            put_c(memory, block, text.as_bytes());
            u64::from(block)
        }
        _ => return None,
    };
    Some(ApiOutcome::wide(value, count))
}
