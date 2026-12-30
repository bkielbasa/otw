//! Character classes of the "C" locale, numbers parsed (`strtol`, `strtod`)
//! and formatted input (`scanf`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Character classes of the "C" locale ──────────────────────────────────

pub(super) const UPPER: u16 = 0x1;
pub(super) const LOWER: u16 = 0x2;
pub(super) const DIGIT: u16 = 0x4;
pub(super) const SPACE: u16 = 0x8;
const PUNCT: u16 = 0x10;
const CONTROL: u16 = 0x20;
const BLANK: u16 = 0x40;
pub(super) const HEX: u16 = 0x80;
pub(super) const ALPHA: u16 = 0x100;

pub(super) fn ctype(c: u32) -> u16 {
    let Ok(b) = u8::try_from(c) else { return 0 };
    let mut flags = 0;
    if b.is_ascii_uppercase() {
        flags |= UPPER;
    }
    if b.is_ascii_lowercase() {
        flags |= LOWER;
    }
    if b.is_ascii_digit() {
        flags |= DIGIT;
    }
    if b.is_ascii_hexdigit() {
        flags |= HEX;
    }
    if matches!(b, b' ' | b'\t'..=b'\r') {
        flags |= SPACE;
    }
    if matches!(b, b' ' | b'\t') {
        flags |= BLANK;
    }
    if b < 0x20 || b == 0x7F {
        flags |= CONTROL;
    }
    if b.is_ascii_punctuation() {
        flags |= PUNCT;
    }
    flags
}

pub(super) fn lower_unit(unit: u16) -> u16 {
    char::from_u32(unit as u32)
        .map(|c| {
            let mut l = c.to_lowercase();
            if l.len() == 1 { l.next().unwrap_or(c) as u32 as u16 } else { unit }
        })
        .unwrap_or(unit)
}

pub(in crate::win32) fn upper_unit(unit: u16) -> u16 {
    char::from_u32(unit as u32)
        .map(|c| {
            let mut u = c.to_uppercase();
            if u.len() == 1 { u.next().unwrap_or(c) as u32 as u16 } else { unit }
        })
        .unwrap_or(unit)
}

// ── Number parsing ───────────────────────────────────────────────────────

/// Parse an integer as strtol does: (magnitude, negative, consumed,
/// overflowed past u64).
pub(crate) fn parse_integer(text: &[u16], base: u32) -> (u64, bool, usize, bool) {
    let mut i = 0;
    while i < text.len() && is_space(text[i]) {
        i += 1;
    }
    let mut negative = false;
    if i < text.len() && (text[i] == b'-' as u16 || text[i] == b'+' as u16) {
        negative = text[i] == b'-' as u16;
        i += 1;
    }
    let mut base = base;
    let at = |k: usize| text.get(k).copied().unwrap_or(0);
    if (base == 0 || base == 16) && at(i) == b'0' as u16 && (at(i + 1) | 0x20) == b'x' as u16 && digit(at(i + 2), 16).is_some() {
        i += 2;
        base = 16;
    } else if base == 0 && at(i) == b'0' as u16 {
        base = 8;
    } else if base == 0 {
        base = 10;
    }
    if !(2..=36).contains(&base) {
        return (0, false, 0, false);
    }
    let start = i;
    let mut value: u64 = 0;
    let mut overflow = false;
    while let Some(d) = digit(at(i), base) {
        match value.checked_mul(base as u64).and_then(|v| v.checked_add(d as u64)) {
            Some(v) => value = v,
            None => overflow = true,
        }
        i += 1;
    }
    if i == start {
        return (0, false, 0, false);
    }
    (value, negative, i, overflow)
}

fn digit(unit: u16, base: u32) -> Option<u32> {
    char::from_u32(unit as u32)?.to_digit(base)
}

fn is_space(unit: u16) -> bool {
    matches!(unit, 0x20 | 0x09..=0x0D)
}

/// Parse a floating-point number as strtod does: (value, consumed).
pub(super) fn parse_float(text: &[u16]) -> (f64, usize) {
    let (value, used, _) = parse_float_ranged(text);
    (value, used)
}

/// [`parse_float`], and whether the value is out of range (ERANGE): an
/// infinity or a zero the digits did not say (`api1884.c` `wcstod-*`:
/// `1e400` inf, `-1e-400` -0, both ERANGE; `4.9e-324`, the least
/// denormal, not).
pub(super) fn parse_float_ranged(text: &[u16]) -> (f64, usize, bool) {
    let (value, used) = parse_float_text(text);
    let lower: String = text[..used]
        .iter()
        .map(|&u| if u < 0x80 { (u as u8 as char).to_ascii_lowercase() } else { unicode_digit(u).map_or('\u{80}', |d| char::from(b'0' + d)) })
        .collect();
    let infinity = lower.contains("inf");
    let nan = lower.contains("nan");
    let digits_zero = {
        // The mantissa's digits (a hex one's after its 0x), up to the exponent.
        let body = lower.trim_start().trim_start_matches(['+', '-']);
        let (body, hex) = match body.strip_prefix("0x") {
            Some(rest) => (rest, true),
            None => (body, false),
        };
        let mantissa: String = body.chars().take_while(|&c| if hex { c != 'p' } else { c != 'e' }).collect();
        mantissa.chars().all(|c| c == '0' || c == '.')
    };
    let range = !nan && ((value.is_infinite() && !infinity) || (value == 0.0 && !digits_zero));
    (value, used, range)
}

/// A hexadecimal number's value after its `0x` at `i` (sign `negative`):
/// (value, consumed up to), or None when no hex digit follows.
fn parse_hex_float(at: &dyn Fn(usize) -> char, mut i: usize, negative: bool) -> Option<(f64, usize)> {
    let mut mantissa: u64 = 0;
    let mut exponent: i64 = 0;
    let mut digits = 0;
    let mut point = false;
    loop {
        let c = at(i);
        if c == '.' && !point {
            point = true;
            i += 1;
            continue;
        }
        let Some(d) = c.to_digit(16) else { break };
        if mantissa >> 56 == 0 {
            mantissa = mantissa * 16 + u64::from(d);
            if point {
                exponent -= 4;
            }
        } else if !point {
            exponent += 4;
        }
        digits += 1;
        i += 1;
    }
    if digits == 0 {
        return None;
    }
    if at(i) == 'p' {
        let mut j = i + 1;
        let minus = at(j) == '-';
        if at(j) == '+' || at(j) == '-' {
            j += 1;
        }
        if at(j).is_ascii_digit() {
            let mut e: i64 = 0;
            while at(j).is_ascii_digit() {
                e = (e * 10 + i64::from(at(j).to_digit(10).unwrap_or(0))).min(100_000);
                j += 1;
            }
            exponent += if minus { -e } else { e };
            i = j;
        }
    }
    let value = mantissa as f64 * 2f64.powi(exponent.clamp(-2000, 2000) as i32);
    Some((if negative { -value } else { value }, i))
}

/// The value of a digit of another script wcstod reads as its digit
/// (`api1884.c` `r2-wcstod`: Arabic-Indic, Extended Arabic-Indic,
/// Devanagari, Bengali, Thai and fullwidth ones, also in an exponent and
/// after `0x`); only those measured.
fn unicode_digit(unit: u16) -> Option<u8> {
    [0x0660u16, 0x06F0, 0x0966, 0x09E6, 0x0E50, 0xFF10]
        .iter()
        .find(|&&zero| (zero..zero + 10).contains(&unit))
        .map(|&zero| (unit - zero) as u8)
}

fn parse_float_text(text: &[u16]) -> (f64, usize) {
    let mut i = 0;
    while i < text.len() && is_space(text[i]) {
        i += 1;
    }
    let start = i;
    let mut s = String::new();
    // (A unit beyond ASCII is none of the characters looked for, unless a
    // digit: U+0130 was a '0' cut to its low byte.)
    let at = |k: usize| {
        text.get(k)
            .map(|&u| match (u < 0x80, unicode_digit(u)) {
                (true, _) => (u as u8 as char).to_ascii_lowercase(),
                (false, Some(d)) => char::from(b'0' + d),
                (false, None) => '\u{80}',
            })
            .unwrap_or('\0')
    };
    if at(i) == '+' || at(i) == '-' {
        s.push(at(i));
        i += 1;
    }
    let word = |i: usize, w: &str| w.chars().enumerate().all(|(k, c)| at(i + k) == c);
    if word(i, "infinity") {
        return (if s == "-" { f64::NEG_INFINITY } else { f64::INFINITY }, i + 8);
    }
    if word(i, "inf") {
        return (if s == "-" { f64::NEG_INFINITY } else { f64::INFINITY }, i + 3);
    }
    if word(i, "nan") {
        // `nan(chars)`: the characters taken too (`api1884.c` `nan(123)`).
        let mut j = i + 3;
        if at(j) == '(' {
            j += 1;
            while at(j).is_ascii_alphanumeric() || at(j) == '_' {
                j += 1;
            }
            if at(j) == ')' {
                return (f64::NAN, j + 1);
            }
        }
        return (f64::NAN, i + 3);
    }
    // Hexadecimal (`0x1p3` 8, `0x1.8P-1` 0.75); `0x` and no digit is the
    // 0 before it.
    if at(i) == '0' && at(i + 1) == 'x' {
        return parse_hex_float(&at, i + 2, s == "-").unwrap_or((if s == "-" { -0.0 } else { 0.0 }, i + 1));
    }
    let mut digits = 0;
    while at(i).is_ascii_digit() {
        s.push(at(i));
        i += 1;
        digits += 1;
    }
    if at(i) == '.' {
        s.push('.');
        i += 1;
        while at(i).is_ascii_digit() {
            s.push(at(i));
            i += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return (0.0, 0);
    }
    if at(i) == 'e' {
        let mut j = i + 1;
        let mut exponent = String::from("e");
        if at(j) == '+' || at(j) == '-' {
            exponent.push(at(j));
            j += 1;
        }
        if at(j).is_ascii_digit() {
            while at(j).is_ascii_digit() {
                exponent.push(at(j));
                j += 1;
            }
            s.push_str(&exponent);
            i = j;
        }
    }
    let _ = start;
    (s.parse().unwrap_or(0.0), i)
}

// ── Formatted input ──────────────────────────────────────────────────────

/// Scan `input` by `fmt`, storing through pointers from `va`. Returns
/// (fields assigned, units consumed), or None at end of input before any.
///
/// `sized` (`scanf_s`): each buffer's size in characters follows it, and
/// text that does not fit ends the scan: what fitted is left behind an
/// emptied first character, and the last answer is true (ENOMEM,
/// testdata/crt2256-windows.txt).
///
/// `point`: the decimal point the floating-point fields are read with.
pub(super) fn scan(memory: &mut dyn GuestMemory, input: &[u16], fmt: &[u16], va: impl Into<u64>, wide: bool, sized: bool, point: u8) -> (i32, usize, bool) {
    scan_on(memory, input, fmt, va, wide, sized, point, &mut false)
}

/// Whether `text` is no more than what may stand before a number's first
/// digit: a sign, the decimal point or both.
fn starts_a_number(text: &[u16]) -> bool {
    let after_sign = match text.first() {
        Some(&c) if c == u16::from(b'+') || c == u16::from(b'-') => &text[1..],
        _ => text,
    };
    !text.is_empty() && matches!(after_sign, [] | [0x2E])
}

/// Whether a number read as `text[..used]` may go on with what comes after
/// `text`: at its end, or in the middle of a sign, a `0x` or an exponent.
fn number_may_go_on(text: &[u16], used: usize) -> bool {
    let Some(text) = text.iter().map(|&u| u8::try_from(u).ok().map(|b| b.to_ascii_lowercase() as char)).collect::<Option<String>>() else {
        return used == text.len();
    };
    let rest = &text[used..];
    let digits = |s: &str| s.ends_with(|c: char| c.is_ascii_digit() || c == '.');
    match used {
        0 => matches!(rest, "" | "+" | "-" | "." | "+." | "-."),
        _ => rest.is_empty() || (rest == "x" && matches!(&text[..used], "0" | "+0" | "-0")) || (matches!(rest, "e" | "e+" | "e-") && digits(&text[..used])),
    }
}

/// [`scan`]; `starved`: whether it came to the end of `input` where more of
/// it would be read on (white space, the rest of a number or a word, the
/// next field), so that what it answers holds only at the input's end.
pub(super) fn scan_on(memory: &mut dyn GuestMemory, input: &[u16], fmt: &[u16], va: impl Into<u64>, wide: bool, sized: bool, point: u8, starved: &mut bool) -> (i32, usize, bool) {
    // (The list and each place it points at whole: a 64-bit program's
    // may be above 4 GiB, #2247.)
    let slot = memory.ptr_size();
    let mut args = VaList { at: va.into(), slot };
    let (mut i, mut k, mut assigned) = (0usize, 0usize, 0i32);
    let at = |k: usize| fmt.get(k).copied().unwrap_or(0);
    let mut any_input = false;
    while i < fmt.len() {
        let unit = fmt[i];
        if is_space(unit) {
            while k < input.len() && is_space(input[k]) {
                k += 1;
            }
            *starved |= k >= input.len();
            i += 1;
            continue;
        }
        if unit != b'%' as u16 || at(i + 1) == b'%' as u16 {
            let expected = if unit == b'%' as u16 { i += 1; b'%' as u16 } else { unit };
            if input.get(k) != Some(&expected) {
                *starved |= k >= input.len();
                break;
            }
            k += 1;
            i += 1;
            continue;
        }
        i += 1;
        let suppress = at(i) == b'*' as u16;
        if suppress {
            i += 1;
        }
        let mut width = 0usize;
        while (b'0' as u16..=b'9' as u16).contains(&at(i)) {
            width = width * 10 + (at(i) - b'0' as u16) as usize;
            i += 1;
        }
        let mut size = 4u32;
        let mut long = false;
        loop {
            match at(i) as u8 {
                b'h' => size = if at(i + 1) == b'h' as u16 { i += 1; 1 } else { 2 },
                b'l' => {
                    if at(i + 1) == b'l' as u16 {
                        i += 1;
                        size = 8;
                    } else {
                        long = true;
                    }
                }
                b'L' | b'j' => size = 8,
                b'z' | b't' => size = slot,
                b'I' => {
                    if at(i + 1) == b'6' as u16 {
                        i += 2;
                        size = 8;
                    } else {
                        size = slot;
                    }
                }
                b'w' => long = true,
                _ => break,
            }
            i += 1;
        }
        let conversion = at(i) as u8;
        i += 1;
        if conversion != b'c' && conversion != b'[' && conversion != b'n' {
            while k < input.len() && is_space(input[k]) {
                k += 1;
            }
        }
        if k >= input.len() && conversion != b'n' {
            *starved = true;
            if !any_input {
                return (-1, k, false);
            }
            break;
        }
        let limit = if width == 0 { usize::MAX } else { width };
        let rest = &input[k..input.len().min(k.saturating_add(limit))];
        match conversion {
            b'd' | b'i' | b'u' | b'x' | b'X' | b'o' | b'p' => {
                let base = match conversion {
                    b'd' | b'u' => 10,
                    b'x' | b'X' | b'p' => 16,
                    b'o' => 8,
                    _ => 0,
                };
                let (value, negative, used, _) = parse_integer(rest, base);
                *starved |= rest.len() < limit && number_may_go_on(rest, used);
                if used == 0 {
                    break;
                }
                k += used;
                any_input = true;
                if !suppress {
                    let value = if negative { value.wrapping_neg() } else { value };
                    let target = args.next(memory, slot);
                    let size = if conversion == b'p' { slot } else { size };
                    let bytes = value.to_le_bytes();
                    let _ = memory.write_bytes_at(target, &bytes[..size as usize]);
                    assigned += 1;
                }
            }
            b'e' | b'E' | b'f' | b'g' | b'G' | b'a' => {
                let rest = &*numtext::as_c(rest, point);
                let (value, used) = parse_float(rest);
                *starved |= rest.len() < limit && number_may_go_on(rest, used);
                if used == 0 {
                    // (A sign or the decimal point and then the end is the
                    // end of the input, not a mismatch: `locale2924n.cpp`.)
                    if !any_input && k + rest.len() == input.len() && starts_a_number(rest) {
                        return (-1, input.len(), false);
                    }
                    break;
                }
                k += used;
                any_input = true;
                if !suppress {
                    let target = args.next(memory, slot);
                    if long || size == 8 {
                        let _ = memory.write_u64_at(target, value.to_bits());
                    } else {
                        let _ = memory.write_u32_at(target, (value as f32).to_bits());
                    }
                    assigned += 1;
                }
            }
            b's' | b'c' | b'[' => {
                let mut set: Vec<u16> = Vec::new();
                let mut negate = false;
                if conversion == b'[' {
                    if at(i) == b'^' as u16 {
                        negate = true;
                        i += 1;
                    }
                    if at(i) == b']' as u16 {
                        set.push(b']' as u16);
                        i += 1;
                    }
                    while i < fmt.len() && at(i) != b']' as u16 {
                        if at(i + 1) == b'-' as u16 && at(i + 2) != b']' as u16 && at(i + 2) != 0 {
                            for c in at(i)..=at(i + 2) {
                                set.push(c);
                            }
                            i += 3;
                        } else {
                            set.push(at(i));
                            i += 1;
                        }
                    }
                    i += 1;
                }
                let count = match conversion {
                    b'c' => rest.len().min(if width == 0 { 1 } else { width }),
                    b's' => rest.iter().position(|&u| is_space(u)).unwrap_or(rest.len()),
                    _ => rest.iter().position(|u| set.contains(u) == negate).unwrap_or(rest.len()),
                };
                // (`%c` waits for all its characters, a word for its end.)
                *starved |= count == rest.len() && rest.len() < if conversion == b'c' { width.max(1) } else { limit };
                if count == 0 {
                    break;
                }
                let taken = &rest[..count];
                k += count;
                any_input = true;
                if !suppress {
                    let target = args.next(memory, slot);
                    let is_wide = long || (wide && !matches!(size, 1 | 2));
                    let text = output_for(taken, is_wide);
                    if sized {
                        let room = args.next(memory, 4) as u32 as usize;
                        if text.len() + usize::from(conversion != b'c') > room {
                            if room > 0 {
                                write_units(memory, target, &text[..room - 1], is_wide, false);
                                write_units(memory, target, &[0], is_wide, false);
                            }
                            *starved = false;
                            return (assigned, k, true);
                        }
                    }
                    write_units(memory, target, &text, is_wide, conversion != b'c');
                    assigned += 1;
                }
            }
            b'n' => {
                if !suppress {
                    let target = args.next(memory, slot);
                    let _ = memory.write_u32_at(target, k as u32);
                }
            }
            _ => break,
        }
    }
    (assigned, k, false)
}
