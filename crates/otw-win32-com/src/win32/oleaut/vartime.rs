//! SystemTimeToVariantTime and VariantTimeToSystemTime (#2229): a
//! SYSTEMTIME as an OLE date and back, as Windows answered `conf2229.c`
//! (testdata/conf2229-windows-x64.txt in otw-win32-core; x86 the same):
//!
//! - SystemTimeToVariantTime: the milliseconds are not counted, the day
//!   of the week not read. A month past 12, a day past 31, an hour past
//!   23, a minute or second past 59 fail (FALSE, nothing written); month
//!   0, day 0 and a day past the month's end roll into the month before
//!   or after. A year below 50 is 20xx, 50-99 19xx; 100 and later as
//!   they are. A date before 1899-12-30 keeps its time counting forward
//!   from its day (12:00 of 1899-12-29 is -1.5).
//! - VariantTimeToSystemTime: the date rounded to the second (half a
//!   second up), the day of the week set, milliseconds 0; outside
//!   100-01-01..9999-12-31 FALSE and nothing written.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::abi::Mem;
use super::date;

pub fn signature(name: &str) -> Option<&'static str> {
    Some(match name {
        "SystemTimeToVariantTime" => "pp",
        "VariantTimeToSystemTime" => "dp",
        _ => return None,
    })
}

/// The OLE date of a SYSTEMTIME's fields (year, month, day, hour,
/// minute, second), or None where Windows fails.
pub fn from_fields(year: u16, month: u16, day: u16, hour: u16, minute: u16, second: u16) -> Option<f64> {
    if month > 12 || day > 31 || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let year = match i64::from(year) {
        y if y < 50 => 2000 + y,
        y if y < 100 => 1900 + y,
        y => y,
    };
    // Month 0 is the December before; day 0 the month's day before its
    // first; past the month's end, into the next.
    let (year, month) = if month == 0 { (year - 1, 12) } else { (year, u32::from(month)) };
    let days = date::serial(year, month, 1) + i64::from(day) - 1;
    let time = f64::from(u32::from(hour) * 3600 + u32::from(minute) * 60 + u32::from(second)) / 86400.0;
    Some(if days < 0 { days as f64 - time } else { days as f64 + time })
}

/// A date's SYSTEMTIME fields (year, month, day of week, day, hour,
/// minute, second, milliseconds), or None outside the dates it holds.
pub fn to_fields(d: f64) -> Option<[u16; 8]> {
    if !date::in_range(d) {
        return None;
    }
    let parts = date::split(d);
    let days = date::serial(parts.year, parts.month, parts.day);
    // 30 December 1899 was a Saturday (6).
    let weekday = (days + 6).rem_euclid(7) as u16;
    let s = parts.second;
    Some([parts.year as u16, parts.month as u16, weekday, parts.day as u16, (s / 3600) as u16, (s / 60 % 60) as u16, (s % 60) as u16, 0])
}

pub fn call(mem: &mut Mem, name: &str, a: &[u64]) -> Option<u64> {
    Some(match name {
        // (&system time, &date)
        "SystemTimeToVariantTime" => {
            let field = |mem: &mut Mem, i: u64| mem.u16(a[0] + 2 * i);
            let fields = [field(mem, 0), field(mem, 1), field(mem, 3), field(mem, 4), field(mem, 5), field(mem, 6)];
            match from_fields(fields[0], fields[1], fields[2], fields[3], fields[4], fields[5]) {
                Some(value) if a[1] != 0 => {
                    mem.write(a[1], &value.to_bits().to_le_bytes());
                    1
                }
                _ => 0,
            }
        }
        // (date by value, &system time)
        "VariantTimeToSystemTime" => match to_fields(f64::from_bits(a[0])) {
            Some(fields) if a[1] != 0 => {
                let bytes: Vec<u8> = fields.iter().flat_map(|v| v.to_le_bytes()).collect();
                mem.write(a[1], &bytes);
                1
            }
            _ => 0,
        },
        _ => return None,
    })
}

#[cfg(test)]
#[path = "vartime_tests.rs"]
mod tests;
