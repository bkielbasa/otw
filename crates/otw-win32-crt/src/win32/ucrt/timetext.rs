//! Times as text (#2480, #2479): `asctime`, `asctime_s`, `_wasctime`,
//! `_wasctime_s`, `_ctime64`, `_ctime64_s`, `_ctime32_s`, `_wctime64`,
//! `_wctime64_s`, `strftime` and `wcsftime`, and `_ftime64_s` and
//! `_get_tzname`, as Windows answered `inv2424.c` and `crt2480.c`
//! (testdata/inv2424-windows.txt, crt2480-windows.txt):
//!
//! - `asctime` writes "Sat Jan  1 00:00:00 2000\n" (MSVCRT.DLL the day as
//!   "01"), 25 characters, into the runtime's own buffer. A `struct tm`
//!   it cannot write is EINVAL through the invalid-parameter handler and
//!   NULL: a month, a day of the week, an hour or a minute out of range,
//!   a second above 60 (MSVCRT.DLL: above 59), a day the month does not
//!   have (31 February; 29 February was not measured and is taken), a
//!   year before 1900. The day of the year is not looked at. The year's
//!   thousands are one character: 10000 is ":000".
//! - `_ctime64` is that of the local time; a time before 1970 or after
//!   3000 is EINVAL with nothing called.
//! - The `_s` forms write into the program's buffer, which must hold 26
//!   characters: 0. A NULL buffer or a size of 0 is EINVAL through the
//!   handler; then the buffer is emptied, and a NULL time or structure,
//!   a smaller size and a structure `asctime` refuses are EINVAL through
//!   the handler, a time out of range EINVAL with nothing called.
//! - `strftime` and `wcsftime`: the UCRT's letters are a A b B c C d D e
//!   F g G h H I j m M n p r R S t T u U V w W x X y Y z Z and %, with
//!   `#` before the letter (no leading zeros; the long date for c and x)
//!   or `E` or `O`; MSVCRT.DLL has neither C D e F g G h n r R t T u V
//!   nor E and O. Another letter, or a format that ends after `%`, is
//!   EINVAL through the handler, the buffer emptied and 0. A field out
//!   of range that a letter of the format needs (the day of the week for
//!   %a, the year, 0 to 9999, for %Y; %y takes any) is EINVAL with the
//!   handler called twice. The UCRT's %c is asctime's text, MSVCRT.DLL's
//!   "01/01/00 00:00:00".
//! - `_ftime64_s(&time)` is `_ftime64` answering 0; NULL is EINVAL
//!   through the handler.
//! - `_get_tzname(&length, buffer, size, index)`: the standard (0) or
//!   daylight (1) zone name and its length with the NUL: 0. A NULL
//!   buffer with a size of 0 only asks for the length. A NULL buffer
//!   with a size, or a buffer with none, is EINVAL through the handler;
//!   then the buffer is emptied, and a NULL length or another index is
//!   EINVAL through the handler; a buffer too small is ERANGE answered
//!   with errno left alone and nothing called.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The last second local time has: 23:59:59 on 31 December 3000.
const LOCAL_MAX: i64 = 0x7_9358_2AFF;
/// The characters of asctime's text and its NUL.
const TEXT_SIZE: u64 = 26;
/// The names counted elsewhere, answered here.
const MOVED: [&str; 8] = ["asctime", "_ctime64", "strftime", "wcsftime", "_Strftime", "_Wcsftime", "_strftime_l", "_wcsftime_l"];

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_wasctime" | "_wctime64" | "_wctime32" | "_ftime64_s" => 1,
        "asctime_s" | "_wasctime_s" | "_ctime64_s" | "_ctime32_s" | "_wctime64_s" | "_wctime32_s" => 3,
        "_get_tzname" => 4,
        _ => return None,
    })
}

/// Whether asctime writes `tm`.
fn writable(tm: &[i32; 9], msvcrt: bool) -> bool {
    const DAYS_IN: [i32; 12] = [31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let seconds = if msvcrt { 59 } else { 60 };
    tm[5] >= 0
        && (0..12).contains(&tm[4])
        && (0..7).contains(&tm[6])
        && (0..24).contains(&tm[2])
        && (0..60).contains(&tm[1])
        && (0..=seconds).contains(&tm[0])
        && (1..=DAYS_IN[tm[4] as usize]).contains(&tm[3])
}

/// asctime's text of a `tm` it writes.
fn text(tm: &[i32; 9], msvcrt: bool) -> Vec<u8> {
    let year = tm[5] + 1900;
    let day = if msvcrt { format!("{:02}", tm[3]) } else { format!("{:2}", tm[3]) };
    let mut out = format!("{} {} {day} {:02}:{:02}:{:02} ", &DAYS[tm[6] as usize][..3], &MONTHS[tm[4] as usize][..3], tm[2], tm[1], tm[0]).into_bytes();
    // (The thousands are one character, whatever they are.)
    out.push((i32::from(b'0') + year / 1000) as u8);
    out.extend_from_slice(format!("{:03}\n", year % 1000).as_bytes());
    out
}

/// The time at `va` (a 32-bit one for `narrow`) if local time has it.
fn local_time(memory: &mut dyn GuestMemory, va: u64, narrow: bool) -> Option<i64> {
    let secs = if narrow { i64::from(memory.read_u32_at(va)? as i32) } else { memory.read_u64_at(va)? as i64 };
    (0..=LOCAL_MAX).contains(&secs).then_some(secs)
}

/// A format's failure: how often the handler is called for it.
type Calls = u32;

fn hour12(hour: i32) -> i32 {
    if hour % 12 == 0 { 12 } else { hour % 12 }
}

/// The ISO 8601 week of `tm` and the year it belongs to.
fn iso_week(tm: &[i32; 9]) -> (i32, i32) {
    let weeks_in = |year: i32| {
        let p = |y: i32| (y + y / 4 - y / 100 + y / 400).rem_euclid(7);
        if p(year) == 4 || p(year - 1) == 3 { 53 } else { 52 }
    };
    let year = tm[5] + 1900;
    let week = (tm[7] - (tm[6] + 6) % 7 + 10) / 7;
    if week < 1 {
        (weeks_in(year - 1), year - 1)
    } else if week > weeks_in(year) {
        (1, year + 1)
    } else {
        (week, year)
    }
}

/// The zone's name (`%Z`) and its offset as "+hhmm" (`%z`) for `tm`.
fn zone(tm: &[i32; 9]) -> (String, String) {
    let (timezone, _, dstbias, standard, summer) = crate::win32::clock::api::crt_zone();
    let daylight = tm[8] > 0;
    let east = -(timezone + if daylight { dstbias } else { 0 }) / 60;
    let offset = format!("{}{:02}{:02}", if east < 0 { '-' } else { '+' }, east.abs() / 60, east.abs() % 60);
    (if daylight { summer } else { standard }, offset)
}

/// Format a Win32 date or time picture (`M/d/yyyy`, `dddd, d MMMM yyyy`,
/// `yyyy'年'M'月'd'日'`, `H:mm:ss`, `h:mm:ss tt`) using `names`.
fn picture(
    pic: &str,
    tm: &[i32; 9],
    names: &crate::win32::nt6::time_names::TimeNames,
    need: &dyn Fn(&[u8]) -> Result<(), Calls>,
    tm_null: bool,
) -> Result<String, Calls> {
    let mut out = String::new();
    let mut chars = pic.chars().peekable();
    let year = tm[5] + 1900;
    while let Some(ch) = chars.next() {
        if ch == '\'' {
            if chars.peek() == Some(&'\'') {
                chars.next();
                out.push('\'');
                continue;
            }
            for inner in chars.by_ref() {
                if inner == '\'' {
                    break;
                }
                out.push(inner);
            }
            continue;
        }
        if !matches!(ch, 'd' | 'M' | 'y' | 'H' | 'h' | 'm' | 's' | 't') {
            out.push(ch);
            continue;
        }
        let mut count = 1usize;
        while chars.peek() == Some(&ch) {
            chars.next();
            count += 1;
        }
        match (ch, count) {
            ('d', 4..) => {
                need(b"w")?;
                out.push_str(names.days[tm[6] as usize]);
            }
            ('d', 3) => {
                need(b"w")?;
                out.push_str(names.short_days[tm[6] as usize]);
            }
            ('d', 2) => {
                need(b"d")?;
                out.push_str(&format!("{:02}", tm[3]));
            }
            ('d', _) => {
                need(b"d")?;
                out.push_str(&format!("{}", tm[3]));
            }
            ('M', 4..) => {
                need(b"M")?;
                out.push_str(names.months[tm[4] as usize]);
            }
            ('M', 3) => {
                need(b"M")?;
                out.push_str(names.short_months[tm[4] as usize]);
            }
            ('M', 2) => {
                need(b"M")?;
                out.push_str(&format!("{:02}", tm[4] + 1));
            }
            ('M', _) => {
                need(b"M")?;
                out.push_str(&format!("{}", tm[4] + 1));
            }
            ('y', 3..) => {
                need(b"y")?;
                out.push_str(&format!("{year:04}"));
            }
            ('y', _) => {
                if tm_null {
                    return Err(1);
                }
                out.push_str(&format!("{:02}", year.rem_euclid(100)));
            }
            ('H', 2..) => {
                need(b"h")?;
                out.push_str(&format!("{:02}", tm[2]));
            }
            ('H', _) => {
                need(b"h")?;
                out.push_str(&format!("{}", tm[2]));
            }
            ('h', 2..) => {
                need(b"h")?;
                out.push_str(&format!("{:02}", hour12(tm[2])));
            }
            ('h', _) => {
                need(b"h")?;
                out.push_str(&format!("{}", hour12(tm[2])));
            }
            ('m', 2..) => {
                need(b"m")?;
                out.push_str(&format!("{:02}", tm[1]));
            }
            ('m', _) => {
                need(b"m")?;
                out.push_str(&format!("{}", tm[1]));
            }
            ('s', 2..) => {
                need(b"s")?;
                out.push_str(&format!("{:02}", tm[0]));
            }
            ('s', _) => {
                need(b"s")?;
                out.push_str(&format!("{}", tm[0]));
            }
            ('t', 2..) => {
                need(b"h")?;
                out.push_str(names.am_pm[usize::from(tm[2] >= 12)]);
            }
            ('t', _) => {
                need(b"h")?;
                if let Some(first) = names.am_pm[usize::from(tm[2] >= 12)].chars().next() {
                    out.push(first);
                }
            }
            _ => unreachable!(),
        }
    }
    Ok(out)
}

/// `strftime`'s units (narrow bytes as `u16`s when `!wide`, UTF-16 units
/// when `wide`), or how often the handler is called for a format or a
/// `tm` it refuses.
fn formatted(
    fmt: &[u16],
    tm: &[i32; 9],
    tm_null: bool,
    msvcrt: bool,
    wide: bool,
    time_name: &str,
    narrow_ctype: locale::Ctype,
) -> Result<Vec<u16>, Calls> {
    let mut out: Vec<u16> = Vec::new();
    let mut at = 0;
    let year = tm[5] + 1900;
    let langid = locale::langid_of(time_name);
    let names = crate::win32::nt6::time_names::of_language(langid);
    // The fields a letter needs, each in its range.
    let seconds = if msvcrt { 59 } else { 60 };
    let field = |name: u8| match name {
        b's' => (0..=seconds).contains(&tm[0]),
        b'm' => (0..60).contains(&tm[1]),
        b'h' => (0..24).contains(&tm[2]),
        b'd' => (1..=31).contains(&tm[3]),
        b'M' => (0..12).contains(&tm[4]),
        b'y' => (-1900..=8099).contains(&tm[5]),
        b'w' => (0..7).contains(&tm[6]),
        _ => (0..=365).contains(&tm[7]),
    };
    let need = |fields: &[u8]| -> Result<(), Calls> {
        if tm_null {
            return Err(1);
        }
        if fields.iter().all(|&name| field(name)) { Ok(()) } else { Err(2) }
    };
    let narrow_page = crtdata::page(narrow_ctype);
    while at < fmt.len() {
        let unit = fmt[at];
        at += 1;
        if !wide && mbcs::lead(narrow_page, unit as u8) {
            out.push(unit);
            if let Some(&trail) = fmt.get(at) {
                at += 1;
                out.push(trail);
            }
            continue;
        }
        if unit != u16::from(b'%') {
            out.push(unit);
            continue;
        }
        let mut next = || {
            let code = fmt.get(at).and_then(|&unit| u8::try_from(unit).ok());
            at += 1;
            code.ok_or::<Calls>(1)
        };
        let mut code = next()?;
        let plain = code == b'#';
        if plain {
            code = next()?;
        } else if !msvcrt && (code == b'E' || code == b'O') {
            code = next()?;
        }
        if msvcrt && b"CDeFgGhnrRtTuV".contains(&code) {
            return Err(1);
        }
        let date = || format!("{:02}/{:02}/{:02}", tm[4] + 1, tm[3], year.rem_euclid(100));
        let clock = || format!("{:02}:{:02}:{:02}", tm[2], tm[1], tm[0]);
        let half = || names.am_pm[usize::from(tm[2] >= 12)];
        let (text, number) = match code {
            b'a' => (need(b"w").map(|()| names.short_days[tm[6] as usize].to_string())?, false),
            b'A' => (need(b"w").map(|()| names.days[tm[6] as usize].to_string())?, false),
            b'b' | b'h' => (need(b"M").map(|()| names.short_months[tm[4] as usize].to_string())?, false),
            b'B' => (need(b"M").map(|()| names.months[tm[4] as usize].to_string())?, false),
            b'c' => {
                if plain {
                    let d = picture(names.formats[1], tm, names, &need, tm_null)?;
                    let t = picture(names.formats[2], tm, names, &need, tm_null)?;
                    (format!("{d} {t}"), false)
                } else if langid.is_none() && !msvcrt {
                    need(b"wMdhmsy")?;
                    let (day, month) = (names.short_days[tm[6] as usize], names.short_months[tm[4] as usize]);
                    (format!("{day} {month} {:2} {} {year}", tm[3], clock()), false)
                } else if langid.is_none() {
                    need(b"wMdhmsy")?;
                    (format!("{} {}", date(), clock()), false)
                } else {
                    let d = picture(names.formats[0], tm, names, &need, tm_null)?;
                    let t = picture(names.formats[2], tm, names, &need, tm_null)?;
                    (format!("{d} {t}"), false)
                }
            }
            b'C' => (need(b"y").map(|()| format!("{:02}", year / 100))?, true),
            b'd' => (need(b"d").map(|()| format!("{:02}", tm[3]))?, true),
            b'e' => (need(b"d").map(|()| format!("{:2}", tm[3]))?, false),
            b'D' => (need(b"Md").map(|()| date())?, false),
            b'x' if plain => (picture(names.formats[1], tm, names, &need, tm_null)?, false),
            b'x' => (picture(names.formats[0], tm, names, &need, tm_null)?, false),
            b'F' => (need(b"yMd").map(|()| format!("{year:04}-{:02}-{:02}", tm[4] + 1, tm[3]))?, false),
            b'g' => (need(b"ywY").map(|()| format!("{:02}", iso_week(tm).1.rem_euclid(100)))?, true),
            b'G' => (need(b"ywY").map(|()| format!("{:04}", iso_week(tm).1))?, true),
            b'V' => (need(b"ywY").map(|()| format!("{:02}", iso_week(tm).0))?, true),
            b'H' => (need(b"h").map(|()| format!("{:02}", tm[2]))?, true),
            b'I' => (need(b"h").map(|()| format!("{:02}", hour12(tm[2])))?, true),
            b'j' => (need(b"Y").map(|()| format!("{:03}", tm[7] + 1))?, true),
            b'm' => (need(b"M").map(|()| format!("{:02}", tm[4] + 1))?, true),
            b'M' => (need(b"m").map(|()| format!("{:02}", tm[1]))?, true),
            b'n' => ("\n".to_string(), false),
            b'p' => (need(b"h").map(|()| half().to_string())?, false),
            b'r' => (need(b"hms").map(|()| format!("{:02}:{:02}:{:02} {}", hour12(tm[2]), tm[1], tm[0], half()))?, false),
            b'R' => (need(b"hm").map(|()| format!("{:02}:{:02}", tm[2], tm[1]))?, false),
            b'S' => (need(b"s").map(|()| format!("{:02}", tm[0]))?, true),
            b't' => ("\t".to_string(), false),
            b'T' => (need(b"hms").map(|()| clock())?, false),
            b'X' => (picture(names.formats[2], tm, names, &need, tm_null)?, false),
            b'u' => (need(b"w").map(|()| format!("{}", if tm[6] == 0 { 7 } else { tm[6] }))?, false),
            b'w' => (need(b"w").map(|()| format!("{}", tm[6]))?, false),
            b'U' => (need(b"wY").map(|()| format!("{:02}", (tm[7] + 7 - tm[6]) / 7))?, true),
            b'W' => (need(b"wY").map(|()| format!("{:02}", (tm[7] + 7 - (tm[6] + 6) % 7) / 7))?, true),
            b'y' => {
                if tm_null {
                    return Err(1);
                }
                (format!("{:02}", year.rem_euclid(100)), true)
            }
            b'Y' => (need(b"y").map(|()| format!("{year:04}"))?, true),
            b'z' if !msvcrt => {
                if tm_null {
                    return Err(1);
                }
                (zone(tm).1, false)
            }
            b'z' | b'Z' => {
                if tm_null {
                    return Err(1);
                }
                (zone(tm).0, false)
            }
            b'%' => ("%".to_string(), false),
            _ => return Err(1),
        };
        let piece = match (plain && number, text.trim_start_matches('0')) {
            (true, "") => "0",
            (true, digits) => digits,
            _ => text.as_str(),
        };
        let piece_units: Vec<u16> = piece.encode_utf16().collect();
        if wide {
            out.extend(piece_units);
        } else {
            out.extend(narrow_ctype.narrowed(&piece_units, usize::MAX).bytes.into_iter().map(u16::from));
        }
    }
    Ok(out)
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = match arg_count(name) {
        Some(count) => count,
        None if MOVED.contains(&name) => super::arg_count(name)?,
        None => return None,
    };
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let msvcrt = invalid::is_msvcrt(ctx, memory);
    let wide = name.starts_with("_w") || name.contains("cs");
    let refuse = |memory: &mut dyn GuestMemory, answer: u64| {
        invalid::parameter(ctx, memory, EINVAL);
        Some(ApiOutcome::wide(answer, count))
    };
    let units = |bytes: &[u8]| bytes.iter().map(|&byte| u16::from(byte)).collect::<Vec<u16>>();
    match name {
        "_ftime64_s" => {
            if arg(0) == 0 {
                return refuse(memory, u64::from(EINVAL));
            }
            answer(ctx, memory, "_ftime64", a);
            Some(ApiOutcome::wide(0, count))
        }
        "_get_tzname" => {
            let (length_at, buffer, size, index) = (arg(0), arg(1), arg(2), arg(3) as u32);
            if (buffer == 0) != (size == 0) {
                return refuse(memory, u64::from(EINVAL));
            }
            if buffer != 0 {
                let _ = memory.write_bytes_at(buffer, &[0]);
            }
            if length_at == 0 || index > 1 {
                return refuse(memory, u64::from(EINVAL));
            }
            let (_, _, _, standard, summer) = crate::win32::clock::api::crt_zone();
            let mut bytes = crate::win32::unicode::string_to_cp(if index == 0 { &standard } else { &summer });
            bytes.truncate(63);
            let _ = memory.write_ptr_at(length_at, bytes.len() as u64 + 1);
            let answer = if buffer == 0 {
                0
            } else if bytes.len() as u64 >= size {
                ERANGE
            } else {
                put_c(memory, buffer, &bytes);
                0
            };
            Some(ApiOutcome::wide(u64::from(answer), count))
        }
        "strftime" | "wcsftime" | "_Strftime" | "_Wcsftime" | "_strftime_l" | "_wcsftime_l" => {
            let empty = |memory: &mut dyn GuestMemory| {
                if arg(0) != 0 && arg(1) != 0 {
                    write_units(memory, arg(0), &[], wide, true);
                }
            };
            if arg(0) == 0 || arg(1) == 0 {
                return refuse(memory, 0);
            }
            if arg(2) == 0 || (!msvcrt && arg(3) == 0) {
                empty(memory);
                return refuse(memory, 0);
            }
            let fmt = units_at(memory, arg(2), wide);
            let tm_null = arg(3) == 0;
            let tm = if tm_null { [0; 9] } else { read_tm(memory, arg(3)) };
            let (time_name, ctype) = if name.ends_with("_l") && arg(4) != 0 {
                (localedata::time_at(ctx, arg(4)).unwrap_or_else(|| crt_time(ctx, memory)), ctype_of(ctx, memory, arg(4)))
            } else {
                (crt_time(ctx, memory), crt_ctype(ctx, memory))
            };
            let narrow_ctype = if ctype == locale::Ctype::C { locale::create(0, &time_name).unwrap_or(ctype) } else { ctype };
            let text = match formatted(&fmt, &tm, tm_null, msvcrt, wide, &time_name, narrow_ctype) {
                Ok(text) => text,
                Err(calls) => {
                    empty(memory);
                    for _ in 0..calls {
                        invalid::parameter(ctx, memory, EINVAL);
                    }
                    return Some(ApiOutcome::wide(0, count));
                }
            };
            if (text.len() as u64) < arg(1) {
                write_units(memory, arg(0), &text, wide, true);
                Some(ApiOutcome::wide(text.len() as u64, count))
            } else {
                // (No room: the buffer emptied, ERANGE, no handler;
                // #2424.)
                empty(memory);
                set_errno(ctx, memory, ERANGE);
                Some(ApiOutcome::wide(0, count))
            }
        }
        "asctime" | "_wasctime" | "_ctime64" | "_wctime64" | "_wctime32" => {
            if arg(0) == 0 {
                return refuse(memory, 0);
            }
            let tm = if name.contains("asctime") {
                let tm = read_tm(memory, arg(0));
                if !writable(&tm, msvcrt) {
                    return refuse(memory, 0);
                }
                tm
            } else {
                let Some(secs) = local_time(memory, arg(0), name.ends_with("32")) else {
                    // (A time before 1970 or after 3000: EINVAL, no
                    // handler; #2424.)
                    set_errno(ctx, memory, EINVAL);
                    return Some(ApiOutcome::wide(0, count));
                };
                local_broken_down(secs)
            };
            let block = if wide { static_block(ctx, memory, "wasctime", 64) } else { static_block(ctx, memory, "asctime", 32) };
            write_units(memory, block, &units(&text(&tm, msvcrt)), wide, true);
            Some(ApiOutcome::wide(u64::from(block), count))
        }
        _ => {
            // The `_s` forms: (buffer, size, &time or &tm).
            let (buffer, size, from) = (arg(0), arg(1), arg(2));
            if buffer == 0 || size == 0 {
                return refuse(memory, u64::from(EINVAL));
            }
            write_units(memory, buffer, &[], wide, true);
            if from == 0 || size < TEXT_SIZE {
                return refuse(memory, u64::from(EINVAL));
            }
            let tm = if name.contains("asctime") {
                let tm = read_tm(memory, from);
                if !writable(&tm, msvcrt) {
                    return refuse(memory, u64::from(EINVAL));
                }
                tm
            } else {
                let Some(secs) = local_time(memory, from, name.ends_with("32_s")) else {
                    set_errno(ctx, memory, EINVAL);
                    return Some(ApiOutcome::wide(u64::from(EINVAL), count));
                };
                local_broken_down(secs)
            };
            write_units(memory, buffer, &units(&text(&tm, msvcrt)), wide, true);
            Some(ApiOutcome::wide(0, count))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{formatted, iso_week, text, writable};

    const SATURDAY: [i32; 9] = [0, 0, 0, 1, 0, 100, 6, 0, 0];

    fn format(fmt: &str, tm: &[i32; 9], msvcrt: bool) -> Result<String, u32> {
        let fmt: Vec<u16> = fmt.encode_utf16().collect();
        formatted(&fmt, tm, false, msvcrt, true, "C", super::locale::Ctype::C).map(|text| String::from_utf16(&text).unwrap())
    }

    #[test]
    fn asctime_pads_the_day_with_a_space_and_msvcrt_with_a_zero() {
        assert_eq!(text(&SATURDAY, false), b"Sat Jan  1 00:00:00 2000\n");
        assert_eq!(text(&SATURDAY, true), b"Sat Jan 01 00:00:00 2000\n");
        assert_eq!(text(&[0, 0, 0, 1, 0, 8100, 6, 0, 0], false), b"Sat Jan  1 00:00:00 :000\n");
    }

    #[test]
    fn asctime_refuses_what_it_cannot_write() {
        assert!(writable(&SATURDAY, false));
        assert!(writable(&[60, 0, 0, 1, 0, 100, 6, 0, 0], false), "a leap second");
        assert!(!writable(&[60, 0, 0, 1, 0, 100, 6, 0, 0], true), "not in MSVCRT.DLL");
        assert!(writable(&[0, 0, 0, 1, 0, 100, 6, 366, 0], false), "the day of the year is not looked at");
        assert!(writable(&[0, 0, 0, 1, 0, 0, 6, 0, 0], false), "1900");
        for bad in [[0, 0, 0, 1, 12, 100, 6, 0, 0], [0, 0, 0, 1, 0, 100, 7, 0, 0], [0, 0, 0, 31, 1, 100, 6, 0, 0], [0, 0, 24, 1, 0, 100, 6, 0, 0], [0, 0, 0, 1, 0, -1, 6, 0, 0]] {
            assert!(!writable(&bad, false), "{bad:?}");
        }
    }

    #[test]
    fn strftime_knows_the_ucrts_letters_and_msvcrt_fewer() {
        assert_eq!(format("%c", &SATURDAY, false).unwrap(), "Sat Jan  1 00:00:00 2000");
        assert_eq!(format("%c", &SATURDAY, true).unwrap(), "01/01/00 00:00:00");
        assert_eq!(format("%#c", &SATURDAY, false).unwrap(), "Saturday, January 01, 2000 00:00:00");
        assert_eq!(format("%#x|%#d|%Ey|%OY", &SATURDAY, false).unwrap(), "Saturday, January 01, 2000|1|00|2000");
        assert_eq!(format("%g %G %V %u %r", &SATURDAY, false).unwrap(), "99 1999 52 6 12:00:00 AM");
        assert_eq!(format("%F %T", &SATURDAY, true), Err(1));
        for bad in ["%Q", "%", "a%", "%#", "%##d", "%E", "%-d", "%1"] {
            assert_eq!(format(bad, &SATURDAY, false), Err(1), "{bad}");
        }
    }

    #[test]
    fn strftime_refuses_only_the_fields_its_letters_need() {
        let odd = [0, 0, 24, 1, 12, 100, 7, 0, 0];
        assert_eq!(format("%Y abc", &odd, false).unwrap(), "2000 abc");
        assert_eq!(format("%A", &odd, false), Err(2));
        assert_eq!(format("%B", &odd, false), Err(2));
        assert_eq!(format("%X", &odd, false), Err(2));
        assert_eq!(format("%y", &[0, 0, 0, 1, 0, -1, 6, 0, 0], false).unwrap(), "99");
        assert_eq!(format("%Y", &[0, 0, 0, 1, 0, -1900, 6, 0, 0], false).unwrap(), "0000");
        assert_eq!(format("%Y", &[0, 0, 0, 1, 0, 8100, 6, 0, 0], false), Err(2));
        assert_eq!(format("%S", &[60, 0, 0, 1, 0, 100, 6, 0, 0], false).unwrap(), "60");
        assert_eq!(format("%S", &[60, 0, 0, 1, 0, 100, 6, 0, 0], true), Err(2));
    }

    #[test]
    fn the_iso_week_of_a_years_first_days_is_the_last_years() {
        assert_eq!(iso_week(&SATURDAY), (52, 1999));
        assert_eq!(iso_week(&[0, 0, 0, 3, 0, 100, 1, 2, 0]), (1, 2000), "Monday 3 January 2000");
        assert_eq!(iso_week(&[0, 0, 0, 31, 11, 108, 3, 365, 0]), (1, 2009), "Wednesday 31 December 2008");
    }
}
