//! EnumCalendarInfo and its Ex, ExEx and A forms: the values of a
//! calendar type, one call of the program's callback each, as the Delphi
//! run-time asks them at start (era names, date formats; #1850).
//!
//! As Windows answered (testdata/mui1850-windows.txt): English (United
//! States) has two calendars, 1 (Gregorian) and 2 (Gregorian, US
//! English), and the date formats a user may pick from, the one in use
//! first; ENUM_ALL_CALENDARS goes through both. CAL_RETURN_NUMBER and
//! LOCALE_NOUSEROVERRIDE change nothing; CAL_IYEAROFFSETRANGE and the
//! 13th month have no value in a Gregorian calendar (no call, TRUE). Any
//! other locale OTW knows has calendar 1 and its one value of each type.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::fail;
use crate::win32::{ApiContext, GuestMemory};

pub const ENUM_ALL_CALENDARS: u32 = 0xFFFF_FFFF;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INVALID_FLAGS: u32 = 1004;
/// The flags above a CALTYPE (CAL_NOUSEROVERRIDE, CAL_USE_CP_ACP,
/// CAL_RETURN_NUMBER, CAL_RETURN_GENITIVE_NAMES).
const FLAGS: u32 = 0xF000_0000;

const CAL_SSHORTDATE: u32 = 5;
const CAL_SLONGDATE: u32 = 6;
const CAL_SYEARMONTH: u32 = 47;
const CAL_SMONTHDAY: u32 = 56;
const CAL_ICALINTVALUE: u32 = 1;
const CAL_IYEAROFFSETRANGE: u32 = 3;

/// The program's callback and how it is called.
#[derive(Clone, Copy, Debug)]
pub enum Callback {
    /// EnumCalendarInfoW (text) or A (ANSI text).
    Plain(u64, bool),
    /// EnumCalendarInfoExW or A: (text, calendar).
    Ex(u64, bool),
    /// EnumCalendarInfoExEx: (text, calendar, reserved, lparam).
    ExEx(u64, u64),
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "EnumCalendarInfoW" | "EnumCalendarInfoA" | "EnumCalendarInfoExW" | "EnumCalendarInfoExA" => 4,
        _ => return None,
    })
}

/// Whether `lcid` is English (United States): its own LCID, the user's
/// or the system's default, or LOCALE_NEUTRAL (the user's).
fn is_en_us(lcid: u32) -> bool {
    matches!(lcid, 0x0409 | 0x0400 | 0x0800 | 0)
}

/// The calendars of a locale OTW knows; None for one it does not.
pub fn calendars(lcid: u32) -> Option<&'static [u32]> {
    if is_en_us(lcid) {
        return Some(&[1, 2]);
    }
    let known = lcid == 0x007F || lcid & 0x3FF == 0x09 || FORMATTED.iter().any(|l| l.1 == lcid);
    known.then_some(&[1])
}

/// English (United States)' lists of the types a user picks a format of,
/// by calendar: the one in use first (testdata/mui1850-windows.txt).
fn en_us_list(calendar: u32, caltype: u32) -> Option<&'static [&'static str]> {
    Some(match (calendar, caltype) {
        (1, CAL_SSHORTDATE) => &["M/d/yyyy", "M/d/yy", "MM/dd/yy", "MM/dd/yyyy", "yy/MM/dd", "yyyy-MM-dd", "dd-MMM-yy"],
        (2, CAL_SSHORTDATE) => &["M/d/yyyy", "M/d/yy", "MM/dd/yy", "MM/dd/yyyy"],
        (1, CAL_SLONGDATE) => &["dddd, MMMM d, yyyy", "MMMM d, yyyy", "dddd, d MMMM, yyyy", "d MMMM, yyyy"],
        (2, CAL_SLONGDATE) => &["dddd, MMMM dd, yyyy", "MMMM dd, yyyy"],
        (1, CAL_SYEARMONTH) => &["MMMM yyyy"],
        (2, CAL_SYEARMONTH) => &["MMMM, yyyy"],
        (1, CAL_SMONTHDAY) => &["MMMM d", "M/d", "MMM d"],
        (2, CAL_SMONTHDAY) => &["MMMM dd", "M/d"],
        _ => return None,
    })
}

/// The values of `caltype` in a calendar of a locale: none for a type
/// that has none here, None for one that is no type.
pub fn values(ctx: &ApiContext, memory: &mut dyn GuestMemory, lcid: u32, calendar: u32, caltype: u32) -> Option<Vec<String>> {
    let caltype = caltype & !FLAGS;
    if caltype == CAL_IYEAROFFSETRANGE {
        return Some(Vec::new());
    }
    if is_en_us(lcid) {
        if let Some(list) = en_us_list(calendar, caltype) {
            return Some(list.iter().map(|text| (*text).to_string()).collect());
        }
        if caltype == CAL_ICALINTVALUE {
            return Some(vec![calendar.to_string()]);
        }
    }
    let lcid = if lcid == 0 { crate::win32::modern::LOCALE_USER_DEFAULT } else { lcid };
    let text = super::nls::locale_calendar_text(ctx, memory, lcid, caltype)?;
    // The 13th month: none.
    Some(if text.is_empty() { Vec::new() } else { vec![text] })
}

/// The LCID of a locale name for EnumCalendarInfoExEx: the user's for
/// none, else the locale OTW has by that name (the user's for another).
pub fn lcid_of_name(name: &str) -> u32 {
    if name.is_empty() || name.eq_ignore_ascii_case("en-US") {
        return 0x0409;
    }
    FORMATTED.iter().find(|l| l.0.eq_ignore_ascii_case(name)).map_or(crate::win32::modern::LOCALE_USER_DEFAULT, |l| l.1)
}

/// The locales besides en-US whose calendars OTW answers for (Windows'
/// lists were measured for these, #1850); the rest are the user's.
const FORMATTED: &[(&str, u32)] = &[("pl-PL", 0x0415), ("ru-RU", 0x0419)];

/// Call `callback` with each value of `caltype` in `calendar` (or every
/// calendar of the locale) until it answers FALSE: TRUE, or FALSE with
/// ERROR_INVALID_PARAMETER (no callback, no such locale or calendar) or
/// ERROR_INVALID_FLAGS (no such type).
pub fn enumerate(ctx: &ApiContext, memory: &mut dyn GuestMemory, callback: Callback, lcid: u32, calendar: u32, caltype: u32) -> u64 {
    let (Callback::Plain(func, _) | Callback::Ex(func, _) | Callback::ExEx(func, _)) = callback;
    let Some(all) = calendars(lcid).filter(|_| func != 0) else {
        return fail(ctx, ERROR_INVALID_PARAMETER);
    };
    let chosen: Vec<u32> = if calendar == ENUM_ALL_CALENDARS { all.to_vec() } else { all.iter().copied().filter(|&c| c == calendar).collect() };
    if chosen.is_empty() {
        return fail(ctx, ERROR_INVALID_PARAMETER);
    }
    let mut lists = Vec::new();
    for &calendar in &chosen {
        let Some(list) = values(ctx, memory, lcid, calendar, caltype) else {
            return fail(ctx, ERROR_INVALID_FLAGS);
        };
        lists.push((calendar, list));
    }
    for (calendar, list) in lists {
        for text in list {
            let wide = !matches!(callback, Callback::Plain(_, false) | Callback::Ex(_, false));
            let size = super::text_units(&text, wide) + 1;
            let va = super::alloc(ctx, if wide { size * 2 } else { size });
            super::write_text(memory, va, &text, wide);
            let answer = match callback {
                Callback::Plain(func, _) => memory.call_guest_at(func, &[u64::from(va)]),
                Callback::Ex(func, _) => memory.call_guest_at(func, &[u64::from(va), u64::from(calendar)]),
                Callback::ExEx(func, lparam) => memory.call_guest_at(func, &[u64::from(va), u64::from(calendar), 0, lparam]),
            };
            ctx.shared.borrow_mut().heap.free(va);
            if answer.is_some_and(|value| value as u32 == 0) {
                return 1;
            }
        }
    }
    1
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i] as u32;
    let wide = name.ends_with('W');
    // (callback, locale, calendar, type)
    let callback = match name {
        "EnumCalendarInfoW" | "EnumCalendarInfoA" => Callback::Plain(a[0], wide),
        "EnumCalendarInfoExW" | "EnumCalendarInfoExA" => Callback::Ex(a[0], wide),
        _ => return None,
    };
    Some(enumerate(ctx, memory, callback, p(1), p(2), p(3)))
}

#[cfg(test)]
#[path = "calendar_tests.rs"]
mod tests;
