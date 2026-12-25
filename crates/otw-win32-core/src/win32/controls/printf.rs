//! wsprintf's formatting.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::GuestMemoryAt;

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
    let args: Vec<u64> = args.iter().map(|&value| u64::from(value)).collect();
    format_printf_slots(memory, format, &args, va_list.map(u64::from), unicode, false)
}

/// `format_printf_text` over a call's argument slots (`args`, or from the
/// va_list at `va_list`), each 8 bytes in a 64-bit process (`x64`) and 4
/// in a 32-bit one, as the calling conventions pass a variadic call's
/// arguments: a number takes its slot's low 4 bytes, a string's (and
/// %n's) pointer the whole slot, at its whole address above 4 GiB
/// (#2063: a 64-bit program's wsprintfA read its arguments as 4-byte
/// slots and its strings at their low halves). A double is one slot of
/// a 64-bit process, two of a 32-bit one. %p prints its slot's low 4
/// bytes, as before: how wide Windows prints a 64-bit pointer is not
/// measured yet.
pub fn format_printf_slots(
    memory: &mut dyn GuestMemory,
    format: &[u8],
    args: &[u64],
    va_list: Option<u64>,
    unicode: bool,
    x64: bool,
) -> Vec<u8> {
    let mut out = Vec::new();
    let mut arg_index = 0usize;
    let mut va = va_list.unwrap_or(0);
    let mut slot = |memory: &mut dyn GuestMemory| -> u64 {
        match va_list {
            Some(_) if x64 => {
                let value = memory.read_u64_at(va).unwrap_or(0);
                va += 8;
                value
            }
            Some(_) => {
                let value = memory.read_u32_at(va).unwrap_or(0);
                va += 4;
                u64::from(value)
            }
            None => {
                let value = args.get(arg_index).copied().unwrap_or(0);
                arg_index += 1;
                value
            }
        }
    };
    // A number: its slot's low 4 bytes (a 32-bit process's slots fit).
    macro_rules! next {
        ($memory:expr) => {
            slot($memory) as u32
        };
    }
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
            let w = next!(memory) as i32;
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
                p = next!(memory) as usize;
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
                let v = next!(memory) as i32;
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
            b'u' => next!(memory).to_string().into_bytes(),
            b'x' | b'X' | b'o' | b'p' => {
                let v = next!(memory);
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
                let value = next!(memory);
                let units = if wide || spec == b'C' { vec![value as u16] } else { crate::win32::unicode::ansi_to_wide(&[value as u8]) };
                String::from_utf16_lossy(&units).into_bytes()
            }
            b'c' | b'C' => {
                let value = next!(memory);
                vec![if (wide || spec == b'C') && value > 0xFF { b'?' } else { value as u8 }]
            }
            b's' | b'S' if unicode => {
                // (The pointer whole: one at 0x8_0000_0000 is no NULL.)
                let ptr = slot(memory);
                let text = if ptr == 0 {
                    "(null)".into()
                } else if wide || spec == b'S' {
                    String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, ptr))
                } else {
                    crate::win32::unicode::ansi_to_string(&crate::win32::read_cstr_at(memory, ptr))
                };
                match precision {
                    Some(p) => text.chars().take(p).collect::<String>().into_bytes(),
                    None => text.into_bytes(),
                }
            }
            b's' | b'S' => {
                let ptr = slot(memory);
                let mut s = if ptr == 0 {
                    b"(null)".to_vec()
                } else if wide || spec == b'S' {
                    crate::win32::unicode::wide_to_ansi(&crate::win32::unicode::read_wstr_at(memory, ptr))
                } else {
                    crate::win32::read_cstr_at(memory, ptr)
                };
                if let Some(p) = precision {
                    s.truncate(p);
                }
                s
            }
            b'e' | b'E' | b'f' | b'g' | b'G' => {
                // (One slot of a 64-bit process, two of a 32-bit one.)
                let bits = if x64 {
                    slot(memory)
                } else {
                    let lo_word = slot(memory);
                    lo_word | (slot(memory) << 32)
                };
                let value = f64::from_bits(bits);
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
                let ptr = slot(memory);
                let _ = memory.write_u32_at(ptr, out.len() as u32);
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

#[cfg(test)]
#[path = "printf_high_tests.rs"]
mod high_tests;
