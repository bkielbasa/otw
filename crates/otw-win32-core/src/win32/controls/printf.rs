//! wsprintf's formatting.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── printf ───────────────────────────────────────────────────────────────

/// The widest field `format_printf` makes: a million characters (#348).
pub(super) const PRINTF_LARGEST: usize = 1 << 20;

/// Format a C printf string. Arguments come from `args` (stack words) or,
/// when `va_list` is set, from guest memory starting at that address.

pub fn format_printf(
    memory: &mut dyn GuestMemory,
    format: &[u8],
    args: &[u32],
    va_list: Option<u32>,
) -> Vec<u8> {
    format_printf_text(memory, format, args, va_list, false)
}

/// The same, in UTF-8 if `unicode` (wsprintfW's: its strings and
/// characters whole, a narrow one's from the code page; widths and
/// precisions in characters), else in the code page.
pub fn format_printf_text(
    memory: &mut dyn GuestMemory,
    format: &[u8],
    args: &[u32],
    va_list: Option<u32>,
    unicode: bool,
) -> Vec<u8> {
    let mut out = Vec::new();
    let mut arg_index = 0usize;
    let mut va = va_list.unwrap_or(0);
    let mut next = |memory: &mut dyn GuestMemory| -> u32 {
        match va_list {
            Some(_) => {
                let value = memory.read_u32(va).unwrap_or(0);
                va += 4;
                value
            }
            None => {
                let value = args.get(arg_index).copied().unwrap_or(0);
                arg_index += 1;
                value
            }
        }
    };
    let mut i = 0;
    while i < format.len() {
        let c = format[i];
        if c != b'%' {
            out.push(c);
            i += 1;
            continue;
        }
        i += 1;
        if i >= format.len() {
            break;
        }
        if format[i] == b'%' {
            out.push(b'%');
            i += 1;
            continue;
        }
        let mut left = false;
        let mut zero = false;
        let mut plus = false;
        let mut space = false;
        let mut alt = false;
        while i < format.len() && b"-0+ #".contains(&format[i]) {
            match format[i] {
                b'-' => left = true,
                b'0' => zero = true,
                b'+' => plus = true,
                b' ' => space = true,
                _ => alt = true,
            }
            i += 1;
        }
        let mut width = 0usize;
        if i < format.len() && format[i] == b'*' {
            // A negative width is the '-' flag and its size, as in C (it
            // was about 2^64 here, #348).
            let w = next(memory) as i32;
            if w < 0 {
                left = true;
            }
            width = w.unsigned_abs() as usize;
            i += 1;
        }
        while i < format.len() && format[i].is_ascii_digit() {
            width = width.saturating_mul(10).saturating_add((format[i] - b'0') as usize);
            i += 1;
        }
        let mut precision: Option<usize> = None;
        if i < format.len() && format[i] == b'.' {
            i += 1;
            let mut p = 0usize;
            if i < format.len() && format[i] == b'*' {
                p = next(memory) as usize;
                i += 1;
            }
            while i < format.len() && format[i].is_ascii_digit() {
                p = p.saturating_mul(10).saturating_add((format[i] - b'0') as usize);
                i += 1;
            }
            precision = Some(p);
        }
        // The program's numbers: no field longer than PRINTF_LARGEST
        // characters is made, and a float's digits stop at 65535 (Rust's
        // formatting panics past them), #348.
        let width = width.min(PRINTF_LARGEST);
        let precision = precision.map(|p| p.min(PRINTF_LARGEST));
        let mut long_double = false;
        // `l` and `w` make %s and %c wide; %S and %C are always wide.
        let mut wide = false;
        while i < format.len() && b"hlLIwq".contains(&format[i]) {
            match format[i] {
                b'L' => long_double = true,
                b'l' | b'w' => wide = true,
                _ => {}
            }
            i += 1;
        }
        let _ = long_double;
        if i >= format.len() {
            break;
        }
        let spec = format[i];
        i += 1;
        let mut body: Vec<u8> = match spec {
            b'd' | b'i' => {
                let v = next(memory) as i32;
                let mut s = v.unsigned_abs().to_string().into_bytes();
                if let Some(p) = precision {
                    if s.len() < p {
                        s.splice(0..0, std::iter::repeat_n(b'0', p - s.len()));
                    }
                }
                if v < 0 {
                    s.insert(0, b'-');
                } else if plus {
                    s.insert(0, b'+');
                } else if space {
                    s.insert(0, b' ');
                }
                s
            }
            b'u' => next(memory).to_string().into_bytes(),
            b'x' | b'X' | b'o' | b'p' => {
                let v = next(memory);
                let mut s = match spec {
                    b'x' => format!("{v:x}"),
                    b'X' => format!("{v:X}"),
                    b'o' => format!("{v:o}"),
                    _ => format!("{v:08X}"),
                }
                .into_bytes();
                if let Some(p) = precision {
                    if s.len() < p {
                        s.splice(0..0, std::iter::repeat_n(b'0', p - s.len()));
                    }
                }
                if alt && v != 0 && spec != b'o' {
                    s.splice(
                        0..0,
                        if spec == b'X' {
                            b"0X".iter().copied()
                        } else {
                            b"0x".iter().copied()
                        },
                    );
                }
                s
            }
            b'c' | b'C' if unicode => {
                let value = next(memory);
                let units = if wide || spec == b'C' { vec![value as u16] } else { crate::win32::unicode::ansi_to_wide(&[value as u8]) };
                String::from_utf16_lossy(&units).into_bytes()
            }
            b'c' | b'C' => {
                let value = next(memory);
                vec![if (wide || spec == b'C') && value > 0xFF { b'?' } else { value as u8 }]
            }
            b's' | b'S' if unicode => {
                let ptr = next(memory);
                let text = if ptr == 0 {
                    "(null)".into()
                } else if wide || spec == b'S' {
                    String::from_utf16_lossy(&crate::win32::unicode::read_wstr(memory, ptr))
                } else {
                    crate::win32::unicode::ansi_to_string(&read_cstr(memory, ptr))
                };
                match precision {
                    Some(p) => text.chars().take(p).collect::<String>().into_bytes(),
                    None => text.into_bytes(),
                }
            }
            b's' | b'S' => {
                let ptr = next(memory);
                let mut s = if ptr == 0 {
                    b"(null)".to_vec()
                } else if wide || spec == b'S' {
                    crate::win32::unicode::wide_to_ansi(&crate::win32::unicode::read_wstr(memory, ptr))
                } else {
                    read_cstr(memory, ptr)
                };
                if let Some(p) = precision {
                    s.truncate(p);
                }
                s
            }
            b'e' | b'E' | b'f' | b'g' | b'G' => {
                let lo_word = next(memory) as u64;
                let hi_word = next(memory) as u64;
                let value = f64::from_bits(lo_word | (hi_word << 32));
                let p = precision.unwrap_or(6).min(u16::MAX as usize);
                let s = match spec {
                    b'f' => format!("{value:.p$}"),
                    b'e' => format!("{value:.p$e}"),
                    b'E' => format!("{value:.p$E}"),
                    _ => {
                        let s = format!("{value}");
                        s
                    }
                };
                let mut s = s.into_bytes();
                if plus && value >= 0.0 {
                    s.insert(0, b'+');
                }
                s
            }
            b'n' => {
                let ptr = next(memory);
                let _ = memory.write_u32(ptr, out.len() as u32);
                Vec::new()
            }
            other => vec![b'%', other],
        };
        let length = if unicode { String::from_utf8_lossy(&body).chars().count() } else { body.len() };
        if length < width {
            let pad = width - length;
            if left {
                body.extend(std::iter::repeat_n(b' ', pad));
            } else if zero && !matches!(spec, b's' | b'c') {
                let sign = matches!(body.first(), Some(b'-') | Some(b'+') | Some(b' ')) as usize;
                body.splice(sign..sign, std::iter::repeat_n(b'0', pad));
            } else {
                body.splice(0..0, std::iter::repeat_n(b' ', pad));
            }
        }
        out.extend_from_slice(&body);
    }
    out
}
