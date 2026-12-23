//! Numbers as text the way OLEAUT32 writes and reads them for a locale:
//! 15 significant digits of a DOUBLE and 7 of a FLOAT, the locale's
//! decimal separator, thousands separators skipped, `&H` and `&O`
//! numbers, parentheses and a leading currency sign (sa1609.c, rounds
//! ct and r3).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::value::Decimal;

/// What a conversion needs of a locale.
#[derive(Clone, Debug, PartialEq)]
pub struct Locale {
    pub decimal: String,
    pub thousand: String,
    pub currency: String,
    /// The short date's order: 0 month-day-year, 1 day-month-year, 2
    /// year-month-day.
    pub date_order: u8,
    pub date_separator: String,
    /// The short date and the time as GetLocaleInfo's pictures
    /// (`M/d/yyyy`, `h:mm:ss tt`).
    pub short_date: String,
    pub time_format: String,
    pub am: String,
    pub pm: String,
    /// The words VARIANT_LOCALBOOL and VAR_LOCALBOOL use.
    pub true_name: String,
    pub false_name: String,
}

impl Locale {
    /// English (United States), as Windows has it.
    pub fn en_us() -> Locale {
        Locale {
            decimal: ".".into(),
            thousand: ",".into(),
            currency: "$".into(),
            date_order: 0,
            date_separator: "/".into(),
            short_date: "M/d/yyyy".into(),
            time_format: "h:mm:ss tt".into(),
            am: "AM".into(),
            pm: "PM".into(),
            true_name: "True".into(),
            false_name: "False".into(),
        }
    }

    /// German (Germany), as the conversions measured on Windows show it
    /// (sa1609.c: `1,5`, `23.12.2025 15:04:05`, `Wahr`, `Falsch`).
    pub fn de_de() -> Locale {
        Locale {
            decimal: ",".into(),
            thousand: ".".into(),
            currency: "\u{20AC}".into(),
            date_order: 1,
            date_separator: ".".into(),
            short_date: "dd.MM.yyyy".into(),
            time_format: "HH:mm:ss".into(),
            am: String::new(),
            pm: String::new(),
            true_name: "Wahr".into(),
            false_name: "Falsch".into(),
        }
    }

    /// The locale `lcid` names: German's own; any other the one OTW's
    /// GetLocaleInfo answers (English (United States) and the user's
    /// settings of it), English's words for booleans.
    pub fn of(lcid: u32, hkcu: &str) -> Locale {
        if lcid & 0x3FF == 0x07 {
            return Locale::de_de();
        }
        let mut locale = Locale::en_us();
        let value = |lctype: u32| crate::win32::modern::lcid_value(hkcu, lcid, lctype);
        for (lctype, field) in [
            (0x0E, &mut locale.decimal),
            (0x0F, &mut locale.thousand),
            (0x14, &mut locale.currency),
            (0x1D, &mut locale.date_separator),
            (0x1F, &mut locale.short_date),
            (0x1003, &mut locale.time_format),
            (0x28, &mut locale.am),
            (0x29, &mut locale.pm),
        ] {
            if let Some(text) = value(lctype).filter(|text| !text.is_empty() || lctype >= 0x28) {
                *field = text;
            }
        }
        locale.date_order = date_order(&locale.short_date);
        locale
    }
}

/// The order of the day, month and year in a short date picture.
fn date_order(picture: &str) -> u8 {
    let first = picture.chars().find(|c| matches!(c, 'd' | 'M' | 'y'));
    match first {
        Some('d') => 1,
        Some('y') => 2,
        _ => 0,
    }
}

/// The decimal digits of `x` rounded to `digits` significant ones, and
/// the power of ten of the first (x not 0).
pub fn significant(x: f64, digits: usize) -> (Vec<u8>, i32) {
    let text = format!("{:.*e}", digits - 1, x.abs());
    let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let digits: Vec<u8> = mantissa.bytes().filter(u8::is_ascii_digit).map(|b| b - b'0').collect();
    (digits, exponent.parse().unwrap_or(0))
}

/// The power of ten of `x`'s first digit, exactly (x not 0).
pub fn exponent_of(x: f64) -> i32 {
    significant(x, 40).1
}

/// A DOUBLE (`digits` 15) or a FLOAT's value (7) as VarBstrFromR8 and
/// VarBstrFromR4 write it: fixed, or `1.5E+20` from the power `digits`
/// up and when more than `digits` decimals would be written (sa1609.c
/// round r4); in a 64-bit process a DOUBLE's choice of the big form is
/// made by its power before rounding, and its -0 keeps its sign.
pub fn format_float(x: f64, digits: usize, locale: &Locale, wide: bool) -> String {
    if x == 0.0 {
        return if wide && digits == 15 && x.is_sign_negative() { "-0".into() } else { "0".into() };
    }
    if x.is_nan() {
        return "NaN".into();
    }
    let sign = if x < 0.0 { "-" } else { "" };
    let (mut ds, exponent) = significant(x, digits);
    while ds.len() > 1 && ds.last() == Some(&0) {
        ds.pop();
    }
    let decide = if wide && digits == 15 { exponent_of(x) } else { exponent };
    let text: String = ds.iter().map(|d| char::from(b'0' + d)).collect();
    // Fixed while it has at most `digits` decimals (1E-15 and 1E-07
    // fixed, 1E-16, 1E-08 and 1.23456789E-12 not).
    let decimals = ds.len() as i32 - 1 - exponent;
    if decide >= digits as i32 || decimals > digits as i32 {
        let mut out = String::from(sign);
        out.push_str(&text[..1]);
        if text.len() > 1 {
            out.push_str(&locale.decimal);
            out.push_str(&text[1..]);
        }
        let e = exponent;
        out.push_str(&format!("E{}{:02}", if e < 0 { '-' } else { '+' }, e.unsigned_abs()));
        return out;
    }
    let mut out = String::from(sign);
    if exponent < 0 {
        out.push('0');
        out.push_str(&locale.decimal);
        for _ in 0..(-exponent - 1) {
            out.push('0');
        }
        out.push_str(&text);
    } else {
        let whole = exponent as usize + 1;
        if text.len() <= whole {
            out.push_str(&text);
            for _ in text.len()..whole {
                out.push('0');
            }
        } else {
            out.push_str(&text[..whole]);
            out.push_str(&locale.decimal);
            out.push_str(&text[whole..]);
        }
    }
    out
}

/// A whole number and a fraction of `scale` digits (a CURRENCY's 4, a
/// DECIMAL's) as text: the fraction's trailing zeros left out.
pub fn format_scaled(negative: bool, magnitude: u128, scale: u32, locale: &Locale) -> String {
    let digits = magnitude.to_string();
    let scale = scale as usize;
    let (whole, fraction) = if digits.len() > scale {
        (digits[..digits.len() - scale].to_string(), digits[digits.len() - scale..].to_string())
    } else {
        ("0".to_string(), format!("{}{}", "0".repeat(scale - digits.len()), digits))
    };
    let fraction = fraction.trim_end_matches('0');
    let mut out = String::new();
    if negative && magnitude != 0 {
        out.push('-');
    }
    out.push_str(&whole);
    if !fraction.is_empty() {
        out.push_str(&locale.decimal);
        out.push_str(fraction);
    }
    out
}

/// A number read from text: `digits` (no leading zeros) times ten to
/// `exponent`, or an exact integer of `&H`/`&O` form.
#[derive(Clone, Debug, PartialEq)]
pub struct Parsed {
    pub negative: bool,
    pub digits: Vec<u8>,
    pub exponent: i32,
    /// `&H` or `&O`: the integer as given, and how many bits it was
    /// written in (up to 16, 32 or 64).
    pub radix_bits: Option<u32>,
}

impl Parsed {
    /// Its value as a DOUBLE, rounded once.
    pub fn to_f64(&self) -> f64 {
        if self.digits.is_empty() {
            return if self.negative { -0.0 } else { 0.0 };
        }
        let text: String = self.digits.iter().map(|d| char::from(b'0' + d)).collect();
        let value: f64 = format!("{text}e{}", self.exponent).parse().unwrap_or(f64::INFINITY);
        if self.negative {
            -value
        } else {
            value
        }
    }

    /// Its value as a DECIMAL: 29 significant digits at most, rounded
    /// half to even; None when it does not fit.
    pub fn to_decimal(&self) -> Option<Decimal> {
        let mut digits = self.digits.clone();
        let mut exponent = self.exponent;
        // Below the 28th place: rounded off.
        if exponent < -28 {
            let drop = (-28 - exponent) as usize;
            if drop > digits.len() {
                return Some(Decimal { negative: self.negative, scale: 0, mantissa: 0 });
            }
            let keep = digits.len() - drop;
            digits = round_digits(&digits, keep, &mut exponent);
            exponent = exponent.max(-28);
        }
        while digits.len() > 29 {
            let keep = 29;
            digits = round_digits(&digits, keep, &mut exponent);
        }
        let mut mantissa: u128 = 0;
        for d in &digits {
            mantissa = mantissa * 10 + u128::from(*d);
        }
        let mut scale = -exponent;
        while scale < 0 {
            mantissa = mantissa.checked_mul(10)?;
            scale += 1;
        }
        while scale > 28 {
            mantissa /= 10;
            scale -= 1;
        }
        while mantissa > super::value::DEC_MAX && scale > 0 {
            mantissa = round_div(mantissa, 10);
            scale -= 1;
        }
        if mantissa > super::value::DEC_MAX {
            return None;
        }
        Some(Decimal { negative: self.negative, scale: scale as u8, mantissa })
    }
}

/// The first `keep` of `digits` rounded half to even on the rest; the
/// exponent moved for the digits dropped.
fn round_digits(digits: &[u8], keep: usize, exponent: &mut i32) -> Vec<u8> {
    let (head, tail) = digits.split_at(keep.min(digits.len()));
    *exponent += tail.len() as i32;
    let mut out = head.to_vec();
    let half = tail.first().copied().unwrap_or(0);
    let rest_nonzero = tail.iter().skip(1).any(|&d| d != 0);
    let odd = out.last().is_some_and(|d| d % 2 == 1);
    if half > 5 || half == 5 && (rest_nonzero || odd) {
        let mut i = out.len();
        loop {
            if i == 0 {
                out.insert(0, 1);
                break;
            }
            i -= 1;
            if out[i] == 9 {
                out[i] = 0;
            } else {
                out[i] += 1;
                break;
            }
        }
    }
    out
}

/// `n / d` rounded half to even.
pub fn round_div(n: u128, d: u128) -> u128 {
    let (q, r) = (n / d, n % d);
    if r * 2 > d || r * 2 == d && q % 2 == 1 {
        q + 1
    } else {
        q
    }
}

/// The characters of `text` with the locale's: thousands separators
/// skipped in the whole part, the decimal separator, a leading currency
/// sign, a leading or trailing sign, parentheses, an exponent, `&H` and
/// `&O` numbers; spaces around it. None: no number.
pub fn parse(text: &[u16], locale: &Locale) -> Option<Parsed> {
    let s: String = char::decode_utf16(text.iter().copied()).map(|c| c.unwrap_or('\u{FFFD}')).collect();
    let s = s.trim_matches(|c: char| c == ' ' || c == '\t');
    if s.is_empty() {
        return None;
    }
    if let Some(rest) = s.strip_prefix('&') {
        let (radix, digits) = match rest.chars().next()? {
            'h' | 'H' => (16, &rest[1..]),
            'o' | 'O' => (8, &rest[1..]),
            _ => (8, rest),
        };
        if digits.is_empty() || digits.len() > 16 {
            return None;
        }
        let value = u64::from_str_radix(digits, radix).ok()?;
        let bits = if value <= 0xFFFF { 16 } else if value <= 0xFFFF_FFFF { 32 } else { 64 };
        let digits: Vec<u8> = value.to_string().bytes().map(|b| b - b'0').collect();
        let digits = if value == 0 { Vec::new() } else { digits };
        return Some(Parsed { negative: false, digits, exponent: 0, radix_bits: Some(bits) });
    }
    let mut rest = s;
    let mut negative = false;
    let mut parens = false;
    if let Some(r) = rest.strip_prefix('(') {
        parens = true;
        rest = r.strip_suffix(')')?;
        negative = true;
    }
    if !locale.currency.is_empty() {
        if let Some(r) = rest.strip_prefix(locale.currency.as_str()) {
            rest = r;
        }
    }
    if !parens {
        if let Some(r) = rest.strip_prefix('-') {
            negative = true;
            rest = r;
        } else if let Some(r) = rest.strip_prefix('+') {
            rest = r;
        } else if let Some(r) = rest.strip_suffix('-') {
            negative = true;
            rest = r;
        }
    }
    if !locale.currency.is_empty() {
        if let Some(r) = rest.strip_prefix(locale.currency.as_str()) {
            rest = r;
        }
    }
    let mut digits: Vec<u8> = Vec::new();
    let mut exponent: i32 = 0;
    let mut seen_digit = false;
    let mut fraction = false;
    let mut chars = rest.char_indices().peekable();
    let thousand = locale.thousand.chars().next();
    let decimal = locale.decimal.chars().next();
    while let Some(&(_, c)) = chars.peek() {
        if c.is_ascii_digit() {
            seen_digit = true;
            let d = c as u8 - b'0';
            if !(digits.is_empty() && d == 0) {
                digits.push(d);
            }
            if fraction {
                exponent -= 1;
            }
            chars.next();
        } else if Some(c) == decimal && !fraction {
            fraction = true;
            chars.next();
        } else if Some(c) == thousand && seen_digit {
            chars.next();
        } else {
            break;
        }
    }
    if !seen_digit {
        return None;
    }
    // The currency symbol may follow the number ("1,5 €" in 0x407).
    let currency_after = |at: usize| !locale.currency.is_empty() && rest[at..].trim_start() == locale.currency;
    if let Some(&(at, c)) = chars.peek().filter(|&&(at, _)| !currency_after(at)) {
        if c != 'e' && c != 'E' {
            return None;
        }
        let tail = &rest[at + 1..];
        let (sign, number) = match tail.chars().next() {
            Some('-') => (-1, &tail[1..]),
            Some('+') => (1, &tail[1..]),
            _ => (1, tail),
        };
        if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let e: i32 = number.parse().ok().filter(|e: &i32| *e < 10_000)?;
        exponent += sign * e;
    }
    // Trailing zeros of the digits are a power of ten.
    while digits.last() == Some(&0) {
        digits.pop();
        exponent += 1;
    }
    Some(Parsed { negative, digits, exponent, radix_bits: None })
}
