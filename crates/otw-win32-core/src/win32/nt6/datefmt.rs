//! GetDateFormat and GetTimeFormat, A, W and Ex (#2711): a date or a time
//! in a locale's format or a program's own picture ("d MMM", "HH:mm").
//!
//! The pictures, flags, refusals and buffer rules are Windows Server
//! 2025's (scripts/windows-oracle/date2711.c; testdata/date2711-windows.txt).
//! The formats and names are the locale's as GetLocaleInfo answers them;
//! OTW has en-US's and the invariant locale's, so the others' dates come
//! in en-US's (as their GetLocaleInfo formats do).

#[cfg(test)]
#[path = "datefmt_tests.rs"]
mod tests;

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::locales::{self, Named};
use crate::win32::{modern, unicode, ApiContext, GuestMemory};

const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_INVALID_FLAGS: u32 = 1004;

/// LOCALE_INVARIANT.
const INVARIANT: u32 = 0x7F;
/// Both functions' flags: the locale's own format, not the user's changed
/// one; the A functions' text in the ANSI code page.
const LOCALE_NOUSEROVERRIDE: u32 = 0x8000_0000;
const LOCALE_USE_CP_ACP: u32 = 0x4000_0000;

const DATE_SHORTDATE: u32 = 0x1;
const DATE_LONGDATE: u32 = 0x2;
const DATE_USE_ALT_CALENDAR: u32 = 0x4;
const DATE_YEARMONTH: u32 = 0x8;
const DATE_LTRREADING: u32 = 0x10;
const DATE_RTLREADING: u32 = 0x20;
const DATE_AUTOLAYOUT: u32 = 0x40;

const TIME_NOMINUTESORSECONDS: u32 = 0x1;
const TIME_NOSECONDS: u32 = 0x2;
const TIME_NOTIMEMARKER: u32 = 0x4;
const TIME_FORCE24HOURFORMAT: u32 = 0x8;

const LOCALE_SSHORTDATE: u32 = 0x1F;
const LOCALE_SLONGDATE: u32 = 0x20;
const LOCALE_S1159: u32 = 0x28;
const LOCALE_S2359: u32 = 0x29;
const LOCALE_SDAYNAME1: u32 = 0x2A;
const LOCALE_SABBREVDAYNAME1: u32 = 0x31;
const LOCALE_SMONTHNAME1: u32 = 0x38;
const LOCALE_SABBREVMONTHNAME1: u32 = 0x44;
const LOCALE_STIMEFORMAT: u32 = 0x1003;
const LOCALE_SYEARMONTH: u32 = 0x1006;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetDateFormatA" | "GetDateFormatW" | "GetTimeFormatA" | "GetTimeFormatW" | "GetTimeFormatEx" => 6,
        "GetDateFormatEx" => 7,
        _ => return None,
    })
}

/// The invariant locale's date and time values where they are not en-US's.
pub fn invariant_value(lctype: u32) -> Option<&'static str> {
    Some(match lctype {
        LOCALE_SSHORTDATE => "MM/dd/yyyy",
        LOCALE_SLONGDATE => "dddd, dd MMMM yyyy",
        // LOCALE_ILDATE, ITIME, ICENTURY, ITLZERO, IDAYLZERO, IMONLZERO.
        0x22..=0x27 => "1",
        0x78 => "MMMM dd",
        0x79 => "HH:mm",
        LOCALE_STIMEFORMAT => "HH:mm:ss",
        LOCALE_SYEARMONTH => "yyyy MMMM",
        0x100A => "9",
        0x100B => "0",
        _ => return None,
    })
}

/// SYSTEMTIME.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Time {
    pub year: u16,
    pub month: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub millisecond: u16,
}

impl Time {
    /// From a SYSTEMTIME's words; the day of the week in it is not looked
    /// at.
    pub fn from_words(w: [u16; 8]) -> Self {
        Self { year: w[0], month: w[1], day: w[3], hour: w[4], minute: w[5], second: w[6], millisecond: w[7] }
    }

    fn is_date(&self) -> bool {
        let leap = self.year % 4 == 0 && (self.year % 100 != 0 || self.year % 400 == 0);
        let days = match self.month {
            2 if leap => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        };
        (1601..=30827).contains(&self.year) && (1..=12).contains(&self.month) && (1..=days).contains(&self.day)
    }

    /// (A leap second's 60 is a time.)
    fn is_time(&self) -> bool {
        self.hour <= 23 && self.minute <= 59 && self.second <= 60 && self.millisecond <= 999
    }

    /// 0 Monday to 6 Sunday, as the LOCALE_SDAYNAME values go.
    fn weekday(&self) -> u32 {
        // Days from 1 March of year 0, a Wednesday.
        let (y, m) = if self.month > 2 { (u32::from(self.year), u32::from(self.month) - 3) } else { (u32::from(self.year) - 1, u32::from(self.month) + 9) };
        let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + u32::from(self.day) - 1;
        (days + 2) % 7
    }
}

/// A picture's parts.
enum Part {
    /// A letter this function knows, `count` times.
    Field(u8, usize),
    /// A character as it is; whether it was in quotes.
    Text(u16, bool),
}

/// The parts of `picture`: runs of the `letters`, and the rest. Text
/// between quotes is as it is, two quotes in it are one; the last quote
/// may be missing.
fn parts(picture: &[u16], letters: &[u8]) -> Vec<Part> {
    const QUOTE: u16 = b'\'' as u16;
    let mut out = Vec::new();
    let mut at = 0;
    let mut quoted = false;
    while let Some(&unit) = picture.get(at) {
        at += 1;
        if unit == QUOTE {
            if quoted && picture.get(at) == Some(&QUOTE) {
                out.push(Part::Text(QUOTE, true));
                at += 1;
            } else {
                quoted = !quoted;
            }
            continue;
        }
        match letters.iter().find(|&&l| u16::from(l) == unit) {
            Some(&letter) if !quoted => {
                let more = picture[at..].iter().take_while(|&&u| u == unit).count();
                at += more;
                out.push(Part::Field(letter, more + 1));
            }
            _ => out.push(Part::Text(unit, quoted)),
        }
    }
    out
}

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// A number, of two digits when the letter is there more than once.
fn number(value: u16, count: usize) -> Vec<u16> {
    units(&if count > 1 { format!("{value:02}") } else { format!("{value}") })
}

/// The date in `picture`, `mark` before each of its fields. `name` gives a
/// LOCALE_* value.
fn date_text(date: &Time, picture: &[u16], mark: Option<u16>, name: &dyn Fn(u32) -> String) -> Vec<u16> {
    let mut out = Vec::new();
    for part in parts(picture, b"dMyg") {
        let (letter, count) = match part {
            Part::Text(unit, _) => {
                out.push(unit);
                continue;
            }
            Part::Field(letter, count) => (letter, count),
        };
        out.extend(mark);
        let month = u32::from(date.month) - 1;
        out.extend(match (letter, count) {
            (b'd', 1 | 2) => number(date.day, count),
            (b'd', 3) => units(&name(LOCALE_SABBREVDAYNAME1 + date.weekday())),
            (b'd', _) => units(&name(LOCALE_SDAYNAME1 + date.weekday())),
            (b'M', 1 | 2) => number(date.month, count),
            (b'M', 3) => units(&name(LOCALE_SABBREVMONTHNAME1 + month)),
            (b'M', _) => units(&name(LOCALE_SMONTHNAME1 + month)),
            (b'y', 1 | 2) => number(date.year % 100, count),
            (b'y', _) => units(&format!("{}", date.year)),
            // The era.
            _ => units("A.D."),
        });
    }
    out
}

/// What becomes of the text up to the next field after a field that is
/// left out.
#[derive(PartialEq, Eq)]
enum After {
    Kept,
    /// Only the spaces that are not in quotes are kept.
    Spaces,
    Dropped,
}

/// The time in `picture`. A field `flags` leave out takes the text around
/// it along: the minutes and the seconds that before them but for what is
/// in quotes, and that after them but for the spaces; the AM/PM marker all
/// of it.
fn time_text(time: &Time, picture: &[u16], flags: u32, name: &dyn Fn(u32) -> String) -> Vec<u16> {
    let mut out: Vec<(u16, bool)> = Vec::new();
    let mut after = After::Kept;
    // Where the text since the last field starts.
    let mut since = 0;
    for part in parts(picture, b"hHmst") {
        let (letter, count) = match part {
            Part::Text(unit, quoted) => {
                let kept = match after {
                    After::Kept => true,
                    After::Spaces => unit == u16::from(b' ') && !quoted,
                    After::Dropped => false,
                };
                if kept {
                    out.push((unit, quoted));
                }
                continue;
            }
            Part::Field(letter, count) => (letter, count),
        };
        let no_minutes = flags & TIME_NOMINUTESORSECONDS != 0;
        match letter {
            b'm' | b's' if no_minutes || (letter == b's' && flags & TIME_NOSECONDS != 0) => {
                if letter == b'm' || after != After::Spaces {
                    let between = out.split_off(since);
                    out.extend(between.into_iter().filter(|&(_, quoted)| quoted));
                    since = out.len();
                }
                after = After::Spaces;
                continue;
            }
            b't' if flags & TIME_NOTIMEMARKER != 0 => {
                out.truncate(since);
                after = After::Dropped;
                continue;
            }
            _ => {}
        }
        let text = match letter {
            b'h' if flags & TIME_FORCE24HOURFORMAT == 0 => number((time.hour + 11) % 12 + 1, count),
            b'h' | b'H' => number(time.hour, count),
            b'm' => number(time.minute, count),
            b's' => number(time.second, count),
            _ => {
                let marker = name(if time.hour < 12 { LOCALE_S1159 } else { LOCALE_S2359 });
                match count {
                    1 => units(&marker).into_iter().take(1).collect(),
                    3 => units(&marker.to_lowercase()).into_iter().take(1).collect(),
                    _ => units(&marker),
                }
            }
        };
        out.extend(text.into_iter().map(|unit| (unit, false)));
        since = out.len();
        after = After::Kept;
    }
    out.into_iter().map(|(unit, _)| unit).collect()
}

/// The date's or the time's text: `lcid` a locale's identifier, `picture`
/// the program's, else the locale's (`hkcu` the user's registry, whose
/// changes count for theirs). Else the error.
pub fn text(hkcu: &str, date: bool, lcid: u32, flags: u32, time: &Time, picture: Option<&[u16]>) -> Result<Vec<u16>, u32> {
    let row = locales::by_lcid(lcid, false).ok_or(ERROR_INVALID_PARAMETER)?;
    let both = LOCALE_NOUSEROVERRIDE | LOCALE_USE_CP_ACP;
    let formats = [DATE_SHORTDATE, DATE_LONGDATE, DATE_YEARMONTH].iter().filter(|&&f| flags & f != 0).count();
    let allowed = if date {
        let layouts = [DATE_LTRREADING, DATE_RTLREADING].iter().filter(|&&f| flags & f != 0).count();
        let known = DATE_SHORTDATE | DATE_LONGDATE | DATE_USE_ALT_CALENDAR | DATE_YEARMONTH | DATE_LTRREADING | DATE_RTLREADING | DATE_AUTOLAYOUT;
        flags & !(known | both) == 0 && formats <= 1 && layouts <= 1 && (picture.is_none() || formats == 0)
    } else {
        flags & !(TIME_NOMINUTESORSECONDS | TIME_NOSECONDS | TIME_NOTIMEMARKER | TIME_FORCE24HOURFORMAT | both) == 0
    };
    if !allowed || (picture.is_some() && flags & LOCALE_NOUSEROVERRIDE != 0) {
        return Err(ERROR_INVALID_FLAGS);
    }
    if !(if date { time.is_date() } else { time.is_time() }) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let hkcu = if flags & LOCALE_NOUSEROVERRIDE != 0 { "" } else { hkcu };
    let value = |lctype: u32| modern::lcid_value(hkcu, lcid, lctype).unwrap_or_default();
    let own;
    let picture = match picture {
        Some(picture) => picture,
        None => {
            own = units(&value(match (date, flags) {
                (false, _) => LOCALE_STIMEFORMAT,
                (_, f) if f & DATE_LONGDATE != 0 => LOCALE_SLONGDATE,
                (_, f) if f & DATE_YEARMONTH != 0 => LOCALE_SYEARMONTH,
                _ => LOCALE_SSHORTDATE,
            }));
            &own
        }
    };
    if !date {
        return Ok(time_text(time, picture, flags, &value));
    }
    // The left-to-right or the right-to-left mark; Arabic's own is the
    // latter.
    const LTR: u16 = 0x200E;
    const RTL: u16 = 0x200F;
    let mark = match flags {
        f if f & DATE_LTRREADING != 0 => Some(LTR),
        f if f & DATE_RTLREADING != 0 => Some(RTL),
        f if f & DATE_AUTOLAYOUT != 0 => Some(if row.lcid & 0x3FF == 0x01 { RTL } else { LTR }),
        _ => None,
    };
    Ok(date_text(time, picture, mark, &value))
}

/// The SYSTEMTIME at `at`; the local time for NULL.
fn read_time(memory: &mut dyn GuestMemory, at: u64) -> Option<Time> {
    let bytes = if at == 0 { crate::win32::clock::local_now().to_bytes().to_vec() } else { memory.read_bytes_at(at, 16)? };
    Some(Time::from_words(std::array::from_fn(|i| u16::from_le_bytes([bytes[2 * i], bytes[2 * i + 1]]))))
}

/// The identifier of the locale an Ex function names.
fn named_lcid(memory: &mut dyn GuestMemory, at: u64) -> Option<u32> {
    let name = (at != 0).then(|| String::from_utf16_lossy(&unicode::read_wstr_at(memory, at)));
    Some(match locales::named(name.as_deref())? {
        Named::User => modern::LOCALE_USER_DEFAULT,
        Named::Known(row) => row.lcid,
        Named::Other => INVARIANT,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let done = format(ctx, memory, name, a);
    Some(done.map_or_else(
        |error| {
            ctx.shared.borrow_mut().last_error = error;
            0
        },
        u64::from,
    ))
}

/// (locale, flags, &SYSTEMTIME, picture, buffer, characters): the
/// characters with the NUL, those needed for a buffer of none.
fn format(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Result<u32, u32> {
    let (date, wide) = (name.starts_with("GetDate"), !name.ends_with('A'));
    let (flags, buffer, capacity) = (a[1] as u32, a[4], a[5] as i32);
    if capacity < 0 || (capacity > 0 && buffer == 0) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    // (GetDateFormatEx's calendar is there for later: NULL.)
    if name == "GetDateFormatEx" && a[6] != 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let lcid = if name.ends_with("Ex") { named_lcid(memory, a[0]).ok_or(ERROR_INVALID_PARAMETER)? } else { a[0] as u32 };
    let code_page = match locales::by_lcid(lcid, false) {
        Some(row) if flags & LOCALE_USE_CP_ACP == 0 && row.ansi != 0 => u32::from(row.ansi),
        Some(row) if flags & LOCALE_USE_CP_ACP == 0 => unicode::code_page_of_language(row.lcid & 0xFFFF),
        _ => unicode::ACP,
    };
    let time = read_time(memory, a[2]).ok_or(ERROR_INVALID_PARAMETER)?;
    let picture = (a[3] != 0).then(|| match wide {
        true => unicode::read_wstr_at(memory, a[3]),
        false => {
            let bytes = crate::win32::read_cstr_at(memory, a[3]);
            unicode::dbcs(code_page).map_or_else(|| unicode::cp_to_wide(code_page, &bytes), |table| table.to_wide(&bytes).0)
        }
    });
    let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
    let text = text(&hkcu, date, lcid, flags, &time, picture.as_deref())?;
    let capacity = capacity as usize;
    if wide {
        if capacity > text.len() {
            unicode::write_wide_at(memory, buffer, &text, true);
        }
        return fitted(text.len(), capacity);
    }
    // (The start of a text that does not fit is written.)
    let mut bytes = unicode::wide_to_multibyte(code_page, 0, &text, None).map_or_else(|_| unicode::wide_to_cp(code_page, &text), |(b, _)| b);
    bytes.push(0);
    let _ = memory.write_bytes_at(buffer, &bytes[..bytes.len().min(capacity)]);
    fitted(bytes.len() - 1, capacity)
}

fn fitted(length: usize, capacity: usize) -> Result<u32, u32> {
    match capacity {
        0 => Ok(length as u32 + 1),
        _ if capacity > length => Ok(length as u32 + 1),
        _ => Err(ERROR_INSUFFICIENT_BUFFER),
    }
}
