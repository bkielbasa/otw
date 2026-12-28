//! Time fields, the timer resolution and the counters' native names, as
//! Windows answered `conf2255 time`:
//!
//! - RtlTimeToTimeFields: a time in 100 ns since 1601 as year, month,
//!   day, hour, minute, second, milliseconds and weekday (0 Sunday).
//! - RtlTimeFieldsToTime: FALSE, the time untouched, for a field out of
//!   range (a year outside 1601..=30827, a day the month does not have).
//! - NtQueryTimerResolution: the coarsest (156250), the finest (5000) and
//!   the current one, in 100 ns. NtSetTimerResolution(wanted, set, &now):
//!   setting takes the wanted one within those bounds; releasing one the
//!   process never set is STATUS_TIMER_RESOLUTION_NOT_SET. OTW's timers
//!   are as fine as asked either way; only the answer is kept.
//! - NtQueryPerformanceCounter(&counter, &frequency): no counter pointer
//!   is STATUS_ACCESS_VIOLATION, the frequency is optional.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const COARSEST: u32 = 156_250;
const FINEST: u32 = 5_000;
const TICKS_PER_DAY: u64 = 864_000_000_000;
const LAST_YEAR: i64 = 30_827;

/// The resolution the process asked for, if it did.
#[derive(Default)]
struct Resolution(Option<u32>);

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "NtGetTickCount" => 0,
        "RtlQueryUnbiasedInterruptTime" | "RtlQueryPerformanceFrequency" => 1,
        "RtlTimeToTimeFields" | "RtlTimeFieldsToTime" | "NtQueryPerformanceCounter" => 2,
        "NtQueryTimerResolution" | "NtSetTimerResolution" => 3,
        _ => return None,
    })
}

fn leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn month_days(year: i64, month: i64) -> i64 {
    match month {
        2 => 28 + i64::from(leap(year)),
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The days from 1601-01-01 to the first day of `year`.
fn days_before_year(year: i64) -> i64 {
    let y = year - 1601;
    y * 365 + y / 4 - y / 100 + y / 400
}

/// Year, month, day, hour, minute, second, milliseconds, weekday.
pub fn fields_of(time: u64) -> [i16; 8] {
    let days = (time / TICKS_PER_DAY) as i64;
    let in_day = time % TICKS_PER_DAY / 10_000;
    let mut year = 1601 + days / 366;
    while days_before_year(year + 1) <= days {
        year += 1;
    }
    let mut rest = days - days_before_year(year);
    let mut month = 1;
    while rest >= month_days(year, month) {
        rest -= month_days(year, month);
        month += 1;
    }
    [
        year as i16,
        month as i16,
        (rest + 1) as i16,
        (in_day / 3_600_000) as i16,
        (in_day / 60_000 % 60) as i16,
        (in_day / 1000 % 60) as i16,
        (in_day % 1000) as i16,
        // (1601-01-01 was a Monday.)
        ((days + 1) % 7) as i16,
    ]
}

/// The time of the fields (the weekday not read), if they are a time.
pub fn time_of(fields: &[i16]) -> Option<u64> {
    let [year, month, day, hour, minute, second, milliseconds] = [0, 1, 2, 3, 4, 5, 6].map(|i| i64::from(fields[i]));
    let valid = (1601..=LAST_YEAR).contains(&year)
        && (1..=12).contains(&month)
        && day >= 1
        && day <= month_days(year, month.clamp(1, 12))
        && (0..24).contains(&hour)
        && (0..60).contains(&minute)
        && (0..60).contains(&second)
        && (0..1000).contains(&milliseconds);
    if !valid {
        return None;
    }
    let days = days_before_year(year) + (1..month).map(|m| month_days(year, m)).sum::<i64>() + day - 1;
    let in_day = ((hour * 60 + minute) * 60 + second) * 1000 + milliseconds;
    Some(days as u64 * TICKS_PER_DAY + in_day as u64 * 10_000)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let arg = |i: usize| super::arg(a, i);
    Some(match name {
        "RtlTimeToTimeFields" => {
            let time = memory.read_u64_at(arg(0)).unwrap_or(0);
            let bytes: Vec<u8> = fields_of(time).iter().flat_map(|f| f.to_le_bytes()).collect();
            let _ = memory.write_bytes_at(arg(1), &bytes);
            0
        }
        "RtlTimeFieldsToTime" => {
            let bytes = memory.read_bytes_at(arg(0), 14).unwrap_or_else(|| vec![0; 14]);
            let fields: Vec<i16> = bytes.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
            match time_of(&fields) {
                Some(time) => {
                    let _ = memory.write_u64_at(arg(1), time);
                    1
                }
                None => 0,
            }
        }
        "NtQueryTimerResolution" => {
            let current = ctx.shared.borrow_mut().ext.get_mut::<Resolution>().0.unwrap_or(COARSEST);
            for (index, value) in [COARSEST, FINEST, current].into_iter().enumerate() {
                if arg(index) == 0 {
                    return Some(u64::from(STATUS_ACCESS_VIOLATION));
                }
                let _ = memory.write_u32_at(arg(index), value);
            }
            u64::from(STATUS_SUCCESS)
        }
        "NtSetTimerResolution" => {
            if arg(2) == 0 {
                return Some(u64::from(STATUS_ACCESS_VIOLATION));
            }
            let (status, now) = {
                let mut shared = ctx.shared.borrow_mut();
                let kept = shared.ext.get_mut::<Resolution>();
                if arg(1) as u8 != 0 {
                    let wanted = (arg(0) as u32).clamp(FINEST, COARSEST);
                    kept.0 = Some(wanted);
                    (STATUS_SUCCESS, wanted)
                } else if kept.0.take().is_some() {
                    (STATUS_SUCCESS, COARSEST)
                } else {
                    (STATUS_TIMER_RESOLUTION_NOT_SET, COARSEST)
                }
            };
            let _ = memory.write_u32_at(arg(2), now);
            u64::from(status)
        }
        "NtQueryPerformanceCounter" => {
            if arg(0) == 0 {
                return Some(u64::from(STATUS_ACCESS_VIOLATION));
            }
            win32(ctx, memory, "KERNEL32.dll", "QueryPerformanceCounter", &[arg(0)]);
            if arg(1) != 0 {
                win32(ctx, memory, "KERNEL32.dll", "QueryPerformanceFrequency", &[arg(1)]);
            }
            u64::from(STATUS_SUCCESS)
        }
        // QueryPerformanceFrequency's native name (a 32-bit and an ARM64
        // program's; a 64-bit x86 one's is its own code, #2485).
        "RtlQueryPerformanceFrequency" => win32(ctx, memory, "KERNEL32.dll", "QueryPerformanceFrequency", &[arg(0)]) & 0xFFFF_FFFF,
        "RtlQueryUnbiasedInterruptTime" => win32(ctx, memory, "KERNEL32.dll", "QueryUnbiasedInterruptTime", &[arg(0)]) & 0xFF,
        "NtGetTickCount" => win32(ctx, memory, "KERNEL32.dll", "GetTickCount", &[]) & 0xFFFF_FFFF,
        _ => return None,
    })
}

#[cfg(test)]
#[path = "timefields_tests.rs"]
mod tests;
