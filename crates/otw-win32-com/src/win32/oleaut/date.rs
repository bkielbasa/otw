//! OLE dates (days since 30 December 1899, the time of day as the
//! fraction, before 1899 the fraction still counted forward) as text and
//! back, for a locale (sa1609.c rounds ct and fn: `3/15/2023 12:00:00
//! PM`, `15.03.2023 12:00:00`, the date alone at midnight, the time alone
//! on day 0).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::number::Locale;

/// The first and last dates a DATE holds: 1 January 100 and the last
/// second of 31 December 9999.
pub const DATE_MIN: f64 = -657434.0;
pub const DATE_MAX: f64 = 2958465.999_988_426;

/// VarBstrFromDate's and VarDateFromStr's flags.
pub const VAR_TIMEVALUEONLY: u32 = 1;
pub const VAR_DATEVALUEONLY: u32 = 2;

/// Whether `d` is a date Windows writes.
pub fn in_range(d: f64) -> bool {
    d.is_finite() && (-657435.0 < d) && d < 2958466.0
}

/// Days since 1 March of year 0 (proleptic Gregorian) of a date.
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (i64::from(m) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// The day number of 30 December 1899.
fn epoch() -> i64 {
    days_from_civil(1899, 12, 30)
}

/// The serial day of a civil date.
pub fn serial(y: i64, m: u32, d: u32) -> i64 {
    days_from_civil(y, m, d) - epoch()
}

/// The civil date of a serial day.
pub fn civil(serial: i64) -> (i64, u32, u32) {
    civil_from_days(serial + epoch())
}

pub fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) {
                29
            } else {
                28
            }
        }
    }
}

/// A DATE split: its civil date, whether its day is 0, and the second
/// of the day (rounded to the nearest).
pub struct Parts {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    pub day_zero: bool,
    pub second: u32,
}

pub fn split(d: f64) -> Parts {
    let whole = d.trunc();
    let mut seconds = ((d - whole).abs() * 86400.0 + 0.5).floor() as i64;
    let mut days = whole as i64;
    if seconds >= 86400 {
        seconds -= 86400;
        days += if d < 0.0 { -1 } else { 1 };
    }
    let (year, month, day) = civil_from_days(days + epoch());
    Parts { year, month, day, day_zero: days == 0, second: seconds as u32 }
}

/// A picture (`M/d/yyyy`, `h:mm:ss tt`) filled in.
fn picture(picture: &str, p: &Parts, locale: &Locale) -> String {
    let (hour, minute, second) = (p.second / 3600, p.second / 60 % 60, p.second % 60);
    let chars: Vec<char> = picture.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let mut n = 1;
        while i + n < chars.len() && chars[i + n] == c {
            n += 1;
        }
        match c {
            'd' => out.push_str(&if n >= 2 { format!("{:02}", p.day) } else { p.day.to_string() }),
            'M' => out.push_str(&if n >= 2 { format!("{:02}", p.month) } else { p.month.to_string() }),
            'y' => out.push_str(&if n >= 3 { format!("{:04}", p.year) } else { format!("{:02}", p.year % 100) }),
            'h' => {
                let h12 = if hour % 12 == 0 { 12 } else { hour % 12 };
                out.push_str(&if n >= 2 { format!("{h12:02}") } else { h12.to_string() });
            }
            'H' => out.push_str(&if n >= 2 { format!("{hour:02}") } else { hour.to_string() }),
            'm' => out.push_str(&if n >= 2 { format!("{minute:02}") } else { minute.to_string() }),
            's' => out.push_str(&if n >= 2 { format!("{second:02}") } else { second.to_string() }),
            't' => {
                let mark = if hour < 12 { &locale.am } else { &locale.pm };
                if n >= 2 {
                    out.push_str(mark);
                } else {
                    out.extend(mark.chars().next());
                }
            }
            '\'' => {
                let mut j = i + 1;
                while j < chars.len() && chars[j] != '\'' {
                    out.push(chars[j]);
                    j += 1;
                }
                i = j + 1;
                continue;
            }
            _ => {
                for _ in 0..n {
                    out.push(c);
                }
            }
        }
        i += n;
    }
    out.trim().to_string()
}

/// A DATE as VarBstrFromDate writes it (E_INVALIDARG's None out of
/// range): the short date and the time, the date alone at midnight, the
/// time alone on day 0; VAR_TIMEVALUEONLY and VAR_DATEVALUEONLY one of
/// them.
pub fn format(d: f64, flags: u32, locale: &Locale) -> Option<String> {
    if !in_range(d) {
        return None;
    }
    let p = split(d);
    let date = picture(&locale.short_date, &p, locale);
    let time = picture(&locale.time_format, &p, locale);
    Some(if flags & VAR_TIMEVALUEONLY != 0 {
        time
    } else if flags & VAR_DATEVALUEONLY != 0 {
        if p.day_zero {
            String::new()
        } else {
            date
        }
    } else if p.day_zero {
        time
    } else if p.second == 0 {
        date
    } else {
        format!("{date} {time}")
    })
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Number(u32, usize),
    Word(String),
    Sep(char),
}

fn tokens(text: &str) -> Option<Vec<Token>> {
    let mut out = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_ascii_digit() {
            let start = i;
            let mut value: u32 = 0;
            while i < chars.len() && chars[i].is_ascii_digit() {
                value = value.checked_mul(10)?.checked_add(chars[i] as u32 - '0' as u32)?;
                i += 1;
            }
            out.push(Token::Number(value, i - start));
        } else if c.is_alphabetic() {
            let start = i;
            while i < chars.len() && chars[i].is_alphabetic() {
                i += 1;
            }
            out.push(Token::Word(chars[start..i].iter().collect::<String>().to_lowercase()));
        } else {
            if c != ' ' && c != '\t' {
                out.push(Token::Sep(c));
            } else if out.last() != Some(&Token::Sep(' ')) {
                out.push(Token::Sep(' '));
            }
            i += 1;
        }
    }
    Some(out)
}

const MONTHS: [&str; 12] = ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];
const MONATE: [&str; 12] = ["januar", "februar", "m\u{e4}rz", "april", "mai", "juni", "juli", "august", "september", "oktober", "november", "dezember"];

fn month_of(word: &str, locale: &Locale) -> Option<u32> {
    let names: &[[&str; 12]] = if locale.date_order == 1 && locale.decimal == "," { &[MONATE] } else { &[MONTHS] };
    for list in names {
        for (index, name) in list.iter().enumerate() {
            if word.len() >= 3 && name.starts_with(word) {
                return Some(index as u32 + 1);
            }
        }
    }
    None
}

/// The DATE text names, as VarDateFromStr reads it (None:
/// DISP_E_TYPEMISMATCH): a date of two or three numbers (or a month's
/// name) in the locale's order, swapped when the month cannot be one, a
/// two-digit year in 1930-2029, a missing one this `year`; a time of
/// hours and minutes (and seconds) with `:` or, where `.` separates no
/// dates, `.`, AM or PM after it.
pub fn parse(text: &[u16], flags: u32, locale: &Locale, year: i64) -> Option<f64> {
    let s: String = char::decode_utf16(text.iter().copied()).map(|c| c.unwrap_or('\u{FFFD}')).collect();
    let tokens = tokens(s.trim())?;
    if tokens.is_empty() {
        return None;
    }
    let dot_is_time = locale.date_separator != ".";
    let is_time_sep = |c: char| c == ':' || (c == '.' && dot_is_time);
    let am = locale.am.to_lowercase();
    let pm = locale.pm.to_lowercase();
    let mut time: Option<(u32, u32, u32)> = None;
    let mut meridiem: Option<bool> = None;
    let mut date_numbers: Vec<(u32, usize)> = Vec::new();
    let mut month_name: Option<u32> = None;
    let mut i = 0;
    let mut last_was_sep = true;
    while i < tokens.len() {
        match &tokens[i] {
            Token::Number(n, len) => {
                // A time: a number with a time separator after it.
                if matches!(tokens.get(i + 1), Some(Token::Sep(c)) if is_time_sep(*c)) {
                    if time.is_some() {
                        return None;
                    }
                    let sep = match tokens[i + 1] {
                        Token::Sep(c) => c,
                        _ => ':',
                    };
                    let mut parts = vec![*n];
                    let mut j = i + 1;
                    while parts.len() < 3 && matches!(tokens.get(j), Some(Token::Sep(c)) if *c == sep) {
                        match tokens.get(j + 1) {
                            Some(Token::Number(m, _)) => {
                                parts.push(*m);
                                j += 2;
                            }
                            _ => return None,
                        }
                    }
                    if parts.len() < 2 || matches!(tokens.get(j), Some(Token::Sep(c)) if is_time_sep(*c)) {
                        return None;
                    }
                    time = Some((parts[0], parts[1], parts.get(2).copied().unwrap_or(0)));
                    i = j;
                    last_was_sep = false;
                    continue;
                }
                if !last_was_sep && !date_numbers.is_empty() {
                    return None;
                }
                date_numbers.push((*n, *len));
                last_was_sep = false;
            }
            Token::Word(word) => {
                if !am.is_empty() && *word == am || word == "am" {
                    meridiem = Some(false);
                } else if !pm.is_empty() && *word == pm || word == "pm" {
                    meridiem = Some(true);
                } else if let Some(month) = month_of(word, locale) {
                    if month_name.is_some() {
                        return None;
                    }
                    month_name = Some(month);
                } else {
                    return None;
                }
                last_was_sep = true;
            }
            Token::Sep(c) => {
                if !matches!(c, '/' | '-' | '.' | ',' | ' ') {
                    return None;
                }
                if i == 0 {
                    return None;
                }
                last_was_sep = true;
            }
        }
        i += 1;
    }
    if meridiem.is_some() && time.is_none() {
        return None;
    }
    let seconds = match time {
        Some((h, m, s)) => {
            let h = match meridiem {
                Some(pm) => {
                    if h == 0 || h > 12 {
                        return None;
                    }
                    h % 12 + if pm { 12 } else { 0 }
                }
                None => h,
            };
            if h > 23 || m > 59 || s > 59 {
                return None;
            }
            h * 3600 + m * 60 + s
        }
        None => 0,
    };
    let full_year = |y: u32, len: usize| -> i64 {
        if len <= 2 && y < 100 {
            if y < 30 {
                2000 + i64::from(y)
            } else {
                1900 + i64::from(y)
            }
        } else {
            i64::from(y)
        }
    };
    let date: Option<(i64, u32, u32)> = match (month_name, date_numbers.as_slice()) {
        (None, []) => None,
        (None, [_]) => return None,
        (Some(month), [d]) => Some((year, month, d.0)),
        (Some(month), [a, b]) => {
            if a.0 > 31 || a.1 > 2 {
                Some((full_year(a.0, a.1), month, b.0))
            } else {
                Some((full_year(b.0, b.1), month, a.0))
            }
        }
        (None, [a, b]) => {
            let (m, d) = if locale.date_order == 1 { (b.0, a.0) } else { (a.0, b.0) };
            let month = |m: u32| (1..=12).contains(&m);
            let day_month = |m: u32, d: u32| month(m) && (1..=31).contains(&d);
            let year_last = d > 31 || (locale.date_order != 1 && b.1 > 2);
            if !year_last && day_month(m, d) {
                Some((year, m, d))
            } else if !year_last && m > 12 && day_month(d, m) {
                Some((year, d, m))
            } else if year_last || month(a.0) {
                // Month and year ("1.234" in 0x407: 1 January 234).
                Some((full_year(b.0, b.1), a.0, 1))
            } else if month(b.0) {
                // Year and month ("0.00001" in 0x407: January 2000).
                Some((full_year(a.0, a.1), b.0, 1))
            } else {
                None
            }
        }
        (None, [a, b, c]) => {
            if a.1 > 2 || a.0 > 31 {
                Some((full_year(a.0, a.1), b.0, c.0))
            } else {
                let (m, d) = if locale.date_order == 1 { (b.0, a.0) } else { (a.0, b.0) };
                let (m, d) = if m > 12 && d <= 12 { (d, m) } else { (m, d) };
                Some((full_year(c.0, c.1), m, d))
            }
        }
        _ => return None,
    };
    let days = match date {
        Some((y, m, d)) => {
            if !(1..=12).contains(&m) || d == 0 || d > days_in_month(y, m) || !(100..=9999).contains(&y) {
                return None;
            }
            serial(y, m, d)
        }
        None => 0,
    };
    if date.is_none() && time.is_none() {
        return None;
    }
    let fraction = f64::from(seconds) / 86400.0;
    let days = if flags & VAR_TIMEVALUEONLY != 0 { 0 } else { days };
    let fraction = if flags & VAR_DATEVALUEONLY != 0 { 0.0 } else { fraction };
    Some(if days < 0 { days as f64 - fraction } else { days as f64 + fraction })
}
