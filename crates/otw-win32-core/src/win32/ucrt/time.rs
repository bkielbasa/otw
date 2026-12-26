//! Time: broken-down times, `strftime` and the "C" locale's day and month
//! names.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Time ─────────────────────────────────────────────────────────────────

pub(super) fn now() -> (i64, u32) {
    let us = crate::win32::clock::now_us();
    (us.div_euclid(1_000_000), (us.rem_euclid(1_000_000) / 1000) as u32)
}

/// A time in seconds as a 32-bit time_t (`_time32`): -1 where it does
/// not fit (past 03:14:07 UTC on 19 January 2038, or before 1901).
pub(super) fn time32(secs: i64) -> i32 {
    i32::try_from(secs).unwrap_or(-1)
}

/// struct tm of local time (the machine's zone), tm_isdst set.
pub(super) fn local_broken_down(utc: i64) -> [i32; 9] {
    let (local, daylight) = crate::win32::clock::api::crt_local(utc);
    let mut tm = broken_down(local);
    tm[8] = i32::from(daylight);
    tm
}

/// The C runtime's zone variables (`_timezone`, `_daylight`, `_dstbias`,
/// `_tzname`), as the machine's zone has them now (`_tzset`).
pub(super) fn set_zone_variables(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let (timezone, daylight, dstbias, standard, summer) = crate::win32::clock::api::crt_zone();
    for (key, value) in [("__timezone", timezone), ("__daylight", daylight), ("__dstbias", dstbias)] {
        let va = static_block(ctx, memory, key, 8);
        let _ = memory.write_u32(va, value as u32);
    }
    let size = memory.ptr_size();
    let names = static_block(ctx, memory, "tzname", size * 2);
    for (index, name) in [standard, summer].iter().enumerate() {
        // Each name in a buffer of its own, kept (64 bytes, as the CRT's).
        let buffer = static_block(ctx, memory, if index == 0 { "tzname0" } else { "tzname1" }, 64);
        let mut bytes = crate::win32::unicode::string_to_cp(name);
        bytes.truncate(63);
        bytes.push(0);
        let _ = memory.write_bytes(buffer, &bytes);
        let _ = memory.write_ptr(names + index as u32 * size, buffer as u64);
    }
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// struct tm fields for a Unix time (UTC): sec, min, hour, mday, mon,
/// year-1900, wday, yday, isdst.
pub(super) fn broken_down(secs: i64) -> [i32; 9] {
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    let yday = days - days_from_civil(year, 1, 1);
    [
        (rem % 60) as i32,
        (rem / 60 % 60) as i32,
        (rem / 3600) as i32,
        d as i32,
        (m - 1) as i32,
        (year - 1900) as i32,
        (days + 4).rem_euclid(7) as i32,
        yday as i32,
        0,
    ]
}

/// `tm` as asctime and ctime write it: "Thu Jan  1 00:00:00 1970\n".
pub(super) fn asctime_text(tm: &[i32; 9]) -> String {
    format!(
        "{} {} {:2} {:02}:{:02}:{:02} {}\n",
        &DAYS[tm[6].rem_euclid(7) as usize][..3],
        &MONTHS[tm[4].rem_euclid(12) as usize][..3],
        tm[3],
        tm[2],
        tm[1],
        tm[0],
        tm[5] + 1900
    )
}

pub(super) fn read_tm(memory: &mut dyn GuestMemory, va: u64) -> [i32; 9] {
    let mut tm = [0i32; 9];
    for (index, field) in tm.iter_mut().enumerate() {
        *field = memory.read_u32_at(va + index as u64 * 4).unwrap_or(0) as i32;
    }
    tm
}

/// (`va` whole: a 64-bit program's `tm` may be above 4 GiB, #2028.)
pub(super) fn write_tm(memory: &mut dyn GuestMemory, va: impl Into<u64>, tm: &[i32; 9]) {
    let bytes: Vec<u8> = tm.iter().flat_map(|v| v.to_le_bytes()).collect();
    let _ = memory.write_bytes_at(va.into(), &bytes);
}

pub(super) fn time_of(tm: &[i32; 9]) -> i64 {
    let month = tm[4] as i64;
    let year = tm[5] as i64 + 1900 + month.div_euclid(12);
    let month = month.rem_euclid(12) + 1;
    days_from_civil(year, month, 1) * 86400
        + (tm[3] as i64 - 1) * 86400
        + tm[2] as i64 * 3600
        + tm[1] as i64 * 60
        + tm[0] as i64
}

pub(super) const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
pub(super) const MONTHS: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

pub(super) fn strftime(fmt: &[u16], tm: &[i32; 9]) -> Vec<u16> {
    let mut out = String::new();
    let mut i = 0;
    let day = DAYS[tm[6].rem_euclid(7) as usize];
    let month = MONTHS[tm[4].rem_euclid(12) as usize];
    let year = tm[5] + 1900;
    let hour12 = if tm[2] % 12 == 0 { 12 } else { tm[2] % 12 };
    while i < fmt.len() {
        let unit = fmt[i];
        i += 1;
        if unit != b'%' as u16 {
            out.push(char::from_u32(unit as u32).unwrap_or('?'));
            continue;
        }
        if fmt.get(i) == Some(&(b'#' as u16)) {
            i += 1;
        }
        let Some(&code) = fmt.get(i) else { break };
        i += 1;
        let text = match code as u8 {
            b'a' => day[..3].to_string(),
            b'A' => day.to_string(),
            b'b' | b'h' => month[..3].to_string(),
            b'B' => month.to_string(),
            b'c' => format!("{:02}/{:02}/{:02} {:02}:{:02}:{:02}", tm[4] + 1, tm[3], year % 100, tm[2], tm[1], tm[0]),
            b'C' => format!("{:02}", year / 100),
            b'd' => format!("{:02}", tm[3]),
            b'D' | b'x' => format!("{:02}/{:02}/{:02}", tm[4] + 1, tm[3], year % 100),
            b'e' => format!("{:2}", tm[3]),
            b'F' => format!("{year:04}-{:02}-{:02}", tm[4] + 1, tm[3]),
            b'H' => format!("{:02}", tm[2]),
            b'I' => format!("{hour12:02}"),
            b'j' => format!("{:03}", tm[7] + 1),
            b'm' => format!("{:02}", tm[4] + 1),
            b'M' => format!("{:02}", tm[1]),
            b'n' => "\n".into(),
            b'p' => (if tm[2] < 12 { "AM" } else { "PM" }).into(),
            b'r' => format!("{hour12:02}:{:02}:{:02} {}", tm[1], tm[0], if tm[2] < 12 { "AM" } else { "PM" }),
            b'R' => format!("{:02}:{:02}", tm[2], tm[1]),
            b'S' => format!("{:02}", tm[0]),
            b't' => "\t".into(),
            b'T' | b'X' => format!("{:02}:{:02}:{:02}", tm[2], tm[1], tm[0]),
            b'u' => format!("{}", if tm[6] == 0 { 7 } else { tm[6] }),
            b'w' => format!("{}", tm[6]),
            b'U' => format!("{:02}", (tm[7] + 7 - tm[6]) / 7),
            b'W' => format!("{:02}", (tm[7] + 7 - (tm[6] + 6) % 7) / 7),
            b'y' => format!("{:02}", year % 100),
            b'Y' => format!("{year}"),
            b'z' => "+0000".into(),
            b'Z' => "UTC".into(),
            b'%' => "%".into(),
            _ => String::new(),
        };
        out.push_str(&text);
    }
    out.encode_utf16().collect()
}

// ── Strings for the "C" locale's time names ──────────────────────────────

pub(super) fn time_names() -> String {
    let mut text = String::new();
    for day in DAYS {
        text.push_str(&format!(":{}:{day}", &day[..3]));
    }
    text
}

pub(super) fn month_names() -> String {
    let mut text = String::new();
    for month in MONTHS {
        text.push_str(&format!(":{}:{month}", &month[..3]));
    }
    text
}
