//! Formatted output: the `printf` family's `va_list`, conversions and where
//! the text goes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Formatted output ─────────────────────────────────────────────────────

/// Pointer-sized slots of a `va_list`, which is read where the program
/// has it: a 64-bit program's may be above 4 GiB (#2247).
pub(super) struct VaList {
    pub(super) at: u64,
    pub(super) slot: u32,
}

impl VaList {
    pub(super) fn next(&mut self, memory: &mut dyn GuestMemory, size: u32) -> u64 {
        let value = if size == 8 || self.slot == 8 {
            memory.read_u64_at(self.at).unwrap_or(0)
        } else {
            memory.read_u32_at(self.at).unwrap_or(0) as u64
        };
        self.at += u64::from(size.max(self.slot));
        value
    }
}

pub(super) fn pad(out: &mut Vec<u16>, body: &[u16], width: usize, left: bool, zero_after: Option<usize>) {
    let fill = width.saturating_sub(body.len());
    if left {
        out.extend_from_slice(body);
        out.extend(std::iter::repeat_n(b' ' as u16, fill));
    } else if let Some(prefix) = zero_after {
        out.extend_from_slice(&body[..prefix]);
        out.extend(std::iter::repeat_n(b'0' as u16, fill));
        out.extend_from_slice(&body[prefix..]);
    } else {
        out.extend(std::iter::repeat_n(b' ' as u16, fill));
        out.extend_from_slice(body);
    }
}

pub(super) fn ascii(text: &str) -> Vec<u16> {
    text.bytes().map(u16::from).collect()
}

/// Format a floating-point number for %e, %f, %g, %a in the UCRT.
#[cfg(test)]
pub(super) fn format_float(value: f64, conversion: u8, precision: Option<usize>, alternate: bool) -> String {
    format_float_in(value, conversion, precision, alternate, false)
}

/// Format a floating-point number for %e, %f, %g, %a; `msvcrt` selects
/// MSVCRT.DLL's six-digit default for `%a` (#2957).
pub(super) fn format_float_in(value: f64, conversion: u8, precision: Option<usize>, alternate: bool, msvcrt: bool) -> String {
    // Rust's formatting takes a precision of at most 65535 (a larger one
    // panics); a double has 17 significant digits, the rest are zeros.
    let precision = precision.map(|p| p.min(FLOAT_PRECISION_LARGEST));
    let upper = conversion.is_ascii_uppercase();
    let lowered = conversion.to_ascii_lowercase();
    if value.is_nan() {
        let text = if value.is_sign_negative() { "-nan(ind)" } else { "nan" };
        return if upper { text.to_uppercase() } else { text.into() };
    }
    if value.is_infinite() {
        let text = if value < 0.0 { "-inf" } else { "inf" };
        return if upper { text.to_uppercase() } else { text.into() };
    }
    let exp_form = |v: f64, p: usize| {
        let text = format!("{:.*e}", p, v);
        let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
        let exponent: i32 = exponent.parse().unwrap_or(0);
        let mut mantissa = mantissa.to_string();
        if alternate && p == 0 {
            mantissa.push('.');
        }
        format!("{mantissa}e{}{:02}", if exponent < 0 { '-' } else { '+' }, exponent.abs())
    };
    let text = match lowered {
        b'f' => {
            let mut text = format!("{:.*}", precision.unwrap_or(6), value);
            if alternate && precision == Some(0) {
                text.push('.');
            }
            text
        }
        b'e' => exp_form(value, precision.unwrap_or(6)),
        b'a' => {
            // Hexadecimal: 0x1.hhhp+d. With no precision, the UCRT writes
            // all 13 fraction digits while MSVCRT.DLL writes six (#2957).
            let bits = value.to_bits();
            let negative = bits >> 63 != 0;
            let raw_exp = ((bits >> 52) & 0x7FF) as i32;
            let mantissa = bits & ((1 << 52) - 1);
            let (mut lead, mut exponent) = if raw_exp == 0 {
                (0, if mantissa == 0 { 0 } else { -1022 })
            } else {
                (1, raw_exp - 1023)
            };
            let digits = precision.unwrap_or(if msvcrt { 6 } else { 13 });
            let hex = if digits < 13 {
                let shift = 4 * (13 - digits);
                let sig = (lead << 52) | mantissa;
                let kept = sig >> shift;
                let half = 1u64 << (shift - 1);
                let dropped = sig & ((1u64 << shift) - 1);
                let mut rounded = kept + u64::from(dropped > half || (dropped == half && kept & 1 != 0));
                let frac_bits = 4 * digits;
                lead = rounded >> frac_bits;
                if lead == 2 {
                    lead = 1;
                    exponent += 1;
                    rounded = 0;
                }
                let frac = rounded & ((1u64 << frac_bits) - 1);
                if digits == 0 { String::new() } else { format!("{frac:0digits$x}") }
            } else {
                let mut hex = format!("{mantissa:013x}");
                if digits > 13 {
                    hex.extend(std::iter::repeat_n('0', digits - 13));
                }
                hex
            };
            let dot = if hex.is_empty() && !alternate { "" } else { "." };
            format!("{}0x{lead}{dot}{hex}p{}{}", if negative { "-" } else { "" }, if exponent < 0 { '-' } else { '+' }, exponent.abs())
        }
        _ => {
            // %g: %e or %f by the exponent, trailing zeros removed.
            let p = match precision {
                Some(0) => 1,
                Some(p) => p,
                None => 6,
            };
            if value == 0.0 {
                let mut text = format!("{:.*}", if alternate { p - 1 } else { 0 }, value);
                if alternate && p == 1 {
                    text.push('.');
                }
                return text;
            }
            let probe = format!("{:.*e}", p - 1, value);
            let exponent: i32 = probe.split_once('e').map(|(_, e)| e.parse().unwrap_or(0)).unwrap_or(0);
            let mut text = if exponent < -4 || exponent >= p as i32 {
                exp_form(value, p - 1)
            } else {
                format!("{:.*}", (p as i32 - 1 - exponent).max(0) as usize, value)
            };
            if !alternate {
                let (number, suffix) = match text.find('e') {
                    Some(e) => (text[..e].to_string(), text[e..].to_string()),
                    None => (text.clone(), String::new()),
                };
                let mut number = number;
                if number.contains('.') {
                    while number.ends_with('0') {
                        number.pop();
                    }
                    if number.ends_with('.') {
                        number.pop();
                    }
                }
                text = number + &suffix;
            }
            text
        }
    };
    if upper { text.to_uppercase() } else { text }
}

/// The widest field (`%*d`, `%.*f`) printf makes: a million characters.
/// Microsoft's takes up to INT_MAX and writes the padding as it goes; OTW
/// makes the text first, and a width a program got wrong (2^31) would be
/// gigabytes of it (#348).
pub(super) const PRINTF_LARGEST: usize = 1 << 20;

/// The most digits after the point a float is formatted with.
pub(super) const FLOAT_PRECISION_LARGEST: usize = u16::MAX as usize;

/// Format `format` (code units; `wide` says whether the output is wide)
/// with arguments from `va`. `legacy_wide` makes %s and %c mean wide in a
/// wide format, as in the Microsoft C library by default. Narrow output
/// has a wide string or character (`%ls`, `%lc`) in the C locale's
/// LC_CTYPE (`ctype`): one it cannot convert ends it, Err with what was
/// made until then (printf gives -1, #782). Wide output has a narrow
/// string or character (`%hs`, `%s` in a wide format) in the locale too,
/// bytes that are no character in it end it the same way (#785). The
/// narrow output's units are its bytes as `unicode::ansi_to_wide` gives
/// them.
#[cfg(test)]
pub(super) fn format(memory: &mut dyn GuestMemory, fmt: &[u16], va: u64, wide: bool, legacy_wide: bool, ctype: locale::Ctype) -> Result<Vec<u16>, Vec<u16>> {
    format_noting(memory, fmt, va, wide, legacy_wide, ctype, b'.', &mut false)
}

/// `format`, telling in `lost` of a single character (`%lc`, `%hc`) the
/// locale cannot convert: it is left out and the output goes on; errno
/// alone (EILSEQ) says so (#796).
#[allow(clippy::too_many_arguments)]
#[cfg(test)]
pub(super) fn format_noting(
    memory: &mut dyn GuestMemory,
    fmt: &[u16],
    va: impl Into<u64>,
    wide: bool,
    legacy_wide: bool,
    ctype: locale::Ctype,
    point: u8,
    lost: &mut bool,
) -> Result<Vec<u16>, Vec<u16>> {
    format_from(memory, fmt, va, wide, legacy_wide, ctype, point, lost, false)
}

/// The number of a positional parameter (`2$` of `%2$s` or `*2$`) at
/// `fmt[*i]`, `*i` past it; None (and `*i` as it was) when there is none.
fn take_position(fmt: &[u16], i: &mut usize) -> Option<usize> {
    let mut k = *i;
    let mut n = 0usize;
    while fmt.get(k).is_some_and(|&u| (b'0' as u16..=b'9' as u16).contains(&u)) {
        n = n.saturating_mul(10).saturating_add(usize::from(fmt[k] - b'0' as u16));
        k += 1;
    }
    if k == *i || n == 0 || fmt.get(k) != Some(&(b'$' as u16)) {
        return None;
    }
    *i = k + 1;
    Some(n)
}

/// Where in the `va_list` each positional parameter of `fmt` is (byte
/// offsets, the first parameter's first), from the sizes its conversions
/// give them: the `printf_p` family's `%2$s %1$d` (Microsoft's
/// "printf_p positional parameters"). None when `fmt` has none.
fn positions(fmt: &[u16], slot: u32) -> Option<Vec<u32>> {
    let mut sizes: std::collections::BTreeMap<usize, u32> = std::collections::BTreeMap::new();
    let at = |k: usize| fmt.get(k).copied().unwrap_or(0);
    let mut i = 0;
    while i < fmt.len() {
        if fmt[i] != b'%' as u16 {
            i += 1;
            continue;
        }
        i += 1;
        let number = take_position(fmt, &mut i);
        while matches!(at(i) as u8, b'-' | b'+' | b' ' | b'#' | b'0') && at(i) < 0x80 {
            i += 1;
        }
        for _ in 0..2 {
            if at(i) == b'.' as u16 {
                i += 1;
            }
            if at(i) == b'*' as u16 {
                i += 1;
                if let Some(m) = take_position(fmt, &mut i) {
                    sizes.insert(m, 4);
                }
            }
            while (b'0' as u16..=b'9' as u16).contains(&at(i)) {
                i += 1;
            }
        }
        let mut size = 4;
        loop {
            match at(i) as u8 {
                _ if at(i) >= 0x80 => break,
                b'l' if at(i + 1) == b'l' as u16 => {
                    size = 8;
                    i += 1;
                }
                b'L' | b'q' | b'j' => size = 8,
                b'z' | b't' => size = slot,
                b'I' if at(i + 1) == b'6' as u16 && at(i + 2) == b'4' as u16 => {
                    size = 8;
                    i += 2;
                }
                b'I' if at(i + 1) == b'3' as u16 && at(i + 2) == b'2' as u16 => i += 2,
                b'I' => size = slot,
                b'h' | b'l' | b'w' => {}
                _ => break,
            }
            i += 1;
        }
        let size = match at(i) as u8 {
            b'e' | b'E' | b'f' | b'F' | b'g' | b'G' | b'a' | b'A' => 8,
            b'p' | b's' | b'S' | b'Z' | b'n' => slot,
            b'c' | b'C' => 4,
            _ => size,
        };
        i += 1;
        if let Some(n) = number {
            sizes.insert(n, size);
        }
    }
    let last = *sizes.keys().next_back()?;
    let mut offsets = Vec::with_capacity(last);
    let mut offset = 0;
    for n in 1..=last {
        offsets.push(offset);
        offset += sizes.get(&n).copied().unwrap_or(slot).max(slot);
    }
    Some(offsets)
}

/// [`format_noting`]; `point`: the decimal point of the locale's numbers;
/// `positional`: the `printf_p` family's, whose format
/// may number its parameters ([`positions`]).
#[allow(clippy::too_many_arguments)]
pub(super) fn format_from(
    memory: &mut dyn GuestMemory,
    fmt: &[u16],
    va: impl Into<u64>,
    wide: bool,
    legacy_wide: bool,
    ctype: locale::Ctype,
    point: u8,
    lost: &mut bool,
    positional: bool,
) -> Result<Vec<u16>, Vec<u16>> {
    format_for(memory, fmt, va, wide, legacy_wide, ctype, point, lost, positional, false)
}

/// [`format_from`] for either runtime (`msvcrt`: MSVCRT.DLL).
#[allow(clippy::too_many_arguments)]
pub(super) fn format_for(
    memory: &mut dyn GuestMemory,
    fmt: &[u16],
    va: impl Into<u64>,
    wide: bool,
    legacy_wide: bool,
    ctype: locale::Ctype,
    point: u8,
    lost: &mut bool,
    positional: bool,
    msvcrt: bool,
) -> Result<Vec<u16>, Vec<u16>> {
    // (The list whole, and what `%n` and `%s` point at: #2247.)
    let va: u64 = va.into();
    let slot = memory.ptr_size();
    let offsets = if positional { positions(fmt, slot) } else { None };
    // The parameter numbered `n`'s place.
    let place = |n: usize| va + u64::from(offsets.as_ref().and_then(|o| o.get(n.wrapping_sub(1)).copied()).unwrap_or(0));
    let mut args = VaList { at: va, slot };
    let mut out: Vec<u16> = Vec::new();
    let mut i = 0;
    let at = |k: usize| fmt.get(k).copied().unwrap_or(0);
    while i < fmt.len() {
        let unit = fmt[i];
        if unit != b'%' as u16 {
            out.push(unit);
            i += 1;
            continue;
        }
        i += 1;
        if offsets.is_some() {
            if let Some(n) = take_position(fmt, &mut i) {
                args.at = place(n);
            }
        }
        let (mut left, mut plus, mut space, mut alternate, mut zero) = (false, false, false, false, false);
        loop {
            match at(i) as u8 {
                b'-' => left = true,
                b'+' => plus = true,
                b' ' => space = true,
                b'#' => alternate = true,
                b'0' => zero = true,
                _ => break,
            }
            i += 1;
        }
        let mut width = 0usize;
        // (`*3$`: the width is the third parameter.)
        let star = |i: &mut usize, args: &mut VaList, memory: &mut dyn GuestMemory| {
            *i += 1;
            match offsets.is_some().then(|| take_position(fmt, i)).flatten() {
                Some(m) => VaList { at: place(m), slot }.next(memory, 4) as u32 as i32,
                None => args.next(memory, 4) as u32 as i32,
            }
        };
        if at(i) == b'*' as u16 {
            let w = star(&mut i, &mut args, memory);
            if w < 0 {
                left = true;
            }
            width = w.unsigned_abs() as usize;
        } else {
            while (at(i) as u8).is_ascii_digit() && at(i) < 0x80 {
                width = width.saturating_mul(10).saturating_add((at(i) - b'0' as u16) as usize);
                i += 1;
            }
        }
        let mut precision: Option<usize> = None;
        if at(i) == b'.' as u16 {
            i += 1;
            if at(i) == b'*' as u16 {
                let p = star(&mut i, &mut args, memory);
                precision = if p < 0 { None } else { Some(p as usize) };
            } else {
                let mut p = 0usize;
                while (at(i) as u8).is_ascii_digit() && at(i) < 0x80 {
                    p = p.saturating_mul(10).saturating_add((at(i) - b'0' as u16) as usize);
                    i += 1;
                }
                precision = Some(p);
            }
        }
        // A width or precision is the program's, from its format or its
        // arguments: no more than PRINTF_LARGEST characters of padding or
        // digits are made for it (#348).
        width = width.min(PRINTF_LARGEST);
        precision = precision.map(|p| p.min(PRINTF_LARGEST));
        // Length: size in bytes of an integer argument; `w`ide/`h`narrow
        // for characters and strings.
        let mut size: u32 = 4;
        let mut char_width: Option<bool> = None;
        loop {
            match at(i) as u8 {
                b'h' if at(i) < 0x80 => {
                    if at(i + 1) == b'h' as u16 {
                        size = 1;
                        i += 1;
                    } else {
                        size = 2;
                    }
                    char_width = Some(false);
                }
                b'l' if at(i) < 0x80 => {
                    if at(i + 1) == b'l' as u16 {
                        size = 8;
                        i += 1;
                    } else {
                        size = 4;
                        char_width = Some(true);
                    }
                }
                b'w' => char_width = Some(true),
                b'L' | b'q' => size = 8,
                b'j' => size = 8,
                b'z' | b't' => size = slot,
                b'I' => {
                    if at(i + 1) == b'6' as u16 && at(i + 2) == b'4' as u16 {
                        size = 8;
                        i += 2;
                    } else if at(i + 1) == b'3' as u16 && at(i + 2) == b'2' as u16 {
                        size = 4;
                        i += 2;
                    } else {
                        size = slot;
                    }
                }
                _ => break,
            }
            i += 1;
        }
        let conversion = at(i) as u8;
        i += 1;
        let zero_ok = zero && !left;
        match conversion {
            b'%' => out.push(b'%' as u16),
            b'd' | b'i' | b'u' | b'o' | b'x' | b'X' | b'p' => {
                let size = if conversion == b'p' { slot } else { size };
                let raw = args.next(memory, if size == 8 { 8 } else { 4 });
                let signed = matches!(conversion, b'd' | b'i');
                let (negative, magnitude) = if signed {
                    let v: i64 = match size {
                        1 => raw as i8 as i64,
                        2 => raw as i16 as i64,
                        8 => raw as i64,
                        _ => raw as u32 as i32 as i64,
                    };
                    (v < 0, v.unsigned_abs())
                } else {
                    let v: u64 = match size {
                        1 => raw as u8 as u64,
                        2 => raw as u16 as u64,
                        8 => raw,
                        _ => raw as u32 as u64,
                    };
                    (false, v)
                };
                let mut digits = match conversion {
                    b'o' => format!("{magnitude:o}"),
                    b'x' => format!("{magnitude:x}"),
                    b'X' => format!("{magnitude:X}"),
                    b'p' => format!("{:0width$X}", magnitude, width = slot as usize * 2),
                    _ => magnitude.to_string(),
                };
                if let Some(p) = precision {
                    if p == 0 && magnitude == 0 && conversion != b'p' {
                        digits.clear();
                    }
                    if digits.len() < p {
                        digits = "0".repeat(p - digits.len()) + &digits;
                    }
                }
                let mut prefix = String::new();
                if negative {
                    prefix.push('-');
                } else if signed && plus {
                    prefix.push('+');
                } else if signed && space {
                    prefix.push(' ');
                }
                if alternate && magnitude != 0 {
                    match conversion {
                        b'x' => prefix.push_str("0x"),
                        b'X' => prefix.push_str("0X"),
                        b'o' if !digits.starts_with('0') => prefix.push('0'),
                        _ => {}
                    }
                }
                let body = ascii(&(prefix.clone() + &digits));
                let zero_after = (zero_ok && precision.is_none()).then_some(prefix.len());
                pad(&mut out, &body, width, left, zero_after);
            }
            b'e' | b'E' | b'f' | b'F' | b'g' | b'G' | b'a' | b'A' => {
                let value = f64::from_bits(args.next(memory, 8));
                let mut text = format_float_in(value, conversion, precision, alternate, msvcrt);
                // (The locale's decimal point, in %a too, #2924.)
                if point != b'.' {
                    if let Some(dot) = text.find('.') {
                        text.replace_range(dot..=dot, char::from(point).encode_utf8(&mut [0; 4]));
                    }
                }
                if !text.starts_with('-') {
                    if plus {
                        text.insert(0, '+');
                    } else if space {
                        text.insert(0, ' ');
                    }
                }
                let sign = usize::from(text.starts_with(['-', '+', ' ']));
                let finite = value.is_finite();
                pad(&mut out, &ascii(&text), width, left, (zero_ok && finite).then_some(sign));
            }
            b'c' | b'C' => {
                let value = args.next(memory, 4) as u32;
                let is_wide = match char_width {
                    Some(w) => w,
                    None => (conversion == b'C') != (wide && legacy_wide),
                };
                let units = if !is_wide && wide {
                    match ctype.widen(&[value as u8]) {
                        Ok(units) => units,
                        Err(_) => {
                            *lost = true;
                            continue;
                        }
                    }
                } else if !is_wide {
                    unicode::ansi_to_wide(&[value as u8])
                } else if wide {
                    vec![value as u16]
                } else {
                    match ctype.narrow(&[value as u16]) {
                        Ok(bytes) => unicode::ansi_to_wide(&bytes),
                        Err(_) => {
                            *lost = true;
                            continue;
                        }
                    }
                };
                pad(&mut out, &units, width, left, None);
            }
            b's' | b'S' | b'Z' => {
                let pointer = args.next(memory, slot);
                let is_wide = match char_width {
                    Some(w) => w,
                    None => (conversion == b'S') != (wide && legacy_wide),
                };
                let (mut width, mut precision) = (width, precision);
                let mut text: Vec<u16> = if pointer == 0 {
                    ascii("(null)")
                } else if is_wide && !wide {
                    // The precision and the width count the wide
                    // characters, not their bytes (".UTF8": `%.2ls` of
                    // "żżż" is four bytes, `%5ls` of "ż" four spaces and
                    // two bytes), and the padding is there before a
                    // character that does not convert ends it (#796).
                    let mut units = wstr(memory, pointer);
                    if let Some(p) = precision.take() {
                        units.truncate(p);
                    }
                    let fill = width.saturating_sub(units.len());
                    match ctype.narrow(&units) {
                        Ok(bytes) => {
                            width = fill + bytes.len();
                            unicode::ansi_to_wide(&bytes)
                        }
                        Err(before) => {
                            if !left {
                                out.extend(std::iter::repeat_n(b' ' as u16, fill));
                            }
                            out.extend(unicode::ansi_to_wide(&before));
                            return Err(out);
                        }
                    }
                } else if is_wide {
                    match precision {
                        Some(p) => {
                            let mut units = wstr(memory, pointer);
                            units.truncate(p);
                            units
                        }
                        None => wstr(memory, pointer),
                    }
                } else if wide {
                    // (The precision counts the wide characters.)
                    match ctype.widen(&cstr(memory, pointer)) {
                        Ok(units) => units,
                        Err(before) => {
                            out.extend(before);
                            return Err(out);
                        }
                    }
                } else {
                    let mut bytes = cstr(memory, pointer);
                    if let Some(p) = precision {
                        bytes.truncate(p);
                    }
                    unicode::ansi_to_wide(&bytes)
                };
                if let Some(p) = precision {
                    text.truncate(p);
                }
                pad(&mut out, &text, width, left, None);
            }
            b'n' => {
                let pointer = args.next(memory, slot);
                if pointer != 0 {
                    let _ = memory.write_u32_at(pointer, out.len() as u32);
                }
            }
            0 => break,
            other => out.push(other as u16),
        }
    }
    Ok(out)
}

pub(super) fn output_for(out: &[u16], wide: bool) -> Vec<u16> {
    if wide { out.to_vec() } else { unicode::wide_to_ansi(out).into_iter().map(u16::from).collect() }
}

/// `va` whole: a 64-bit program's buffer may be above 4 GiB (#2028).
pub(super) fn write_units(memory: &mut dyn GuestMemory, va: impl Into<u64>, units: &[u16], wide: bool, terminate: bool) {
    let va = va.into();
    if wide {
        let mut bytes = units_bytes(units);
        if terminate {
            bytes.extend_from_slice(&[0, 0]);
        }
        let _ = memory.write_bytes_at(va, &bytes);
    } else {
        let mut bytes: Vec<u8> = units.iter().map(|&u| u as u8).collect();
        if terminate {
            bytes.push(0);
        }
        let _ = memory.write_bytes_at(va, &bytes);
    }
}

pub(super) fn read_format(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Vec<u16> {
    if wide { wstr(memory, va) } else { cstr(memory, va).into_iter().map(u16::from).collect() }
}

#[cfg(test)]
#[path = "positional_tests.rs"]
mod positional_tests;
#[cfg(test)]
#[path = "hexfloat_tests.rs"]
mod hexfloat_tests;
