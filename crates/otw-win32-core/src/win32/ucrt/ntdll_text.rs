//! The printf and scanf functions NTDLL exports (#2489), as Windows
//! answered `ntcrt2489.c` (testdata/ntcrt2489-windows.txt). They are not
//! MSVCRT's:
//!
//! - There is no floating point: `%f`, `%g` and the others are unknown
//!   conversions, which take no argument. An unknown conversion writes
//!   its letter, or ends the output of a `_s` function (-1), or the scan.
//! - Text goes from wide to narrow and back by the ANSI code page, in any
//!   locale; a character it lacks is '?'.
//! - No errno and no invalid-parameter handler: a refusal is -1 alone.
//! - The `_s` functions put a NUL in the last place they may write to as
//!   well, and one in the first place when the text does not fit.
//! - `%Z` is an ANSI_STRING, `%wZ` a UNICODE_STRING.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use format::{ascii, format_from, pad, read_format, write_units, VaList, PRINTF_LARGEST};

/// Where the text goes to or comes from: the arguments before the format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// Nowhere: the length only.
    Length,
    /// (buffer)
    Buffer,
    /// (buffer, the most characters)
    Counted,
    /// (buffer, its size), a `_s` function.
    Sized,
    /// (buffer, its size, the most characters), a `_s` function.
    SizedMost,
    /// (text), read.
    Text,
    /// (text), read by a `_s` function.
    TextSized,
    /// (text, its length), read by a `_s` function.
    TextCounted,
}

/// One of the functions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Form {
    pub(crate) place: Place,
    pub(crate) wide: bool,
    /// It takes a `va_list`, not the values.
    pub(crate) list: bool,
}

impl Form {
    /// The arguments before the values or the `va_list`.
    pub(crate) fn fixed(self) -> usize {
        match self.place {
            Place::Length => 1,
            Place::Buffer | Place::Text | Place::TextSized => 2,
            Place::Counted | Place::Sized | Place::TextCounted => 3,
            Place::SizedMost => 4,
        }
    }
}

const REFUSED: i32 = -1;

/// The call of function `f`: `fixed` its arguments up to the values,
/// `list` where those are.
pub(crate) fn call(memory: &mut dyn GuestMemory, f: Form, fixed: &[u64], list: u64) -> i32 {
    let arg = |i: usize| fixed.get(i).copied().unwrap_or(0);
    let format = arg(f.fixed() - 1);
    if format == 0 {
        return REFUSED;
    }
    let format = read_format(memory, format, f.wide);
    let secure = match f.place {
        Place::Text | Place::TextSized => return scanned(memory, f, arg(0), u64::MAX, &format, list),
        Place::TextCounted => return scanned(memory, f, arg(0), arg(1), &format, list),
        place => matches!(place, Place::Sized | Place::SizedMost),
    };
    let (buffer, size, most) = (arg(0), arg(1), arg(2));
    match f.place {
        Place::SizedMost if (buffer, size, most) == (0, 0, 0) => return 0,
        Place::Buffer if buffer == 0 => return REFUSED,
        Place::Counted if buffer == 0 && size != 0 => return REFUSED,
        Place::Sized | Place::SizedMost if buffer == 0 || size == 0 => return REFUSED,
        _ => {}
    }
    let truncate = if memory.ptr_size() == 8 { u64::MAX } else { u64::from(u32::MAX) };
    let made = text(memory, &format, list, f.wide, secure);
    let whole = made.is_ok();
    let text = made.unwrap_or_else(|before| before);
    let length = text.len() as u64;
    let unit = if f.wide { 2 } else { 1 };
    let mut put = |at: u64, units: &[u16], ended: bool| write_units(memory, buffer + at * unit, units, f.wide, ended);
    match f.place {
        Place::Length => {}
        Place::Buffer => put(0, &text, true),
        Place::Counted => {
            if buffer != 0 {
                put(0, &text[..length.min(size) as usize], length < size);
                if length > size {
                    return REFUSED;
                }
            }
        }
        _ => {
            // The last place for the NUL; text cut there is an answer
            // where the program asked for it (`_TRUNCATE`, or a count
            // below the size), and else none.
            let last = if f.place == Place::SizedMost { most.min(size - 1) } else { size - 1 };
            let cuts = f.place == Place::SizedMost && (most < size || most == truncate);
            // (A refused format's text has no NUL after it.)
            put(0, &text[..length.min(last) as usize], whole);
            // (A size no buffer has: "as much as it takes".)
            if last < 0x7FFF_FFFF {
                put(last, &[0], false);
            }
            if !whole || (length > last && !cuts) {
                put(0, &[0], false);
            }
            if !whole || length > last {
                return REFUSED;
            }
        }
    }
    length as i32
}

fn byte_of(unit: u16) -> u8 {
    unicode::cp_fit_byte(unicode::ACP, unit).unwrap_or(b'?')
}

/// Characters as the output has them: a narrow one's units are its bytes.
fn converted(units: Vec<u16>, from_wide: bool, wide: bool) -> Vec<u16> {
    match (from_wide, wide) {
        (true, false) => units.into_iter().map(|unit| byte_of(unit).into()).collect(),
        (false, true) => unicode::cp_to_wide(unicode::ACP, &units.into_iter().map(|unit| unit as u8).collect::<Vec<u8>>()),
        _ => units,
    }
}

/// The digits at `fmt[*i]`, `*i` past them.
fn number(fmt: &[u16], i: &mut usize) -> usize {
    let mut value = 0usize;
    while let Some(digit) = fmt.get(*i).and_then(|&unit| char::from_u32(unit.into())).and_then(|c| c.to_digit(10)) {
        value = value.saturating_mul(10).saturating_add(digit as usize);
        *i += 1;
    }
    value.min(PRINTF_LARGEST)
}

/// The text of a format; Err with what came before the conversion that
/// ended it (a `_s` function's).
fn text(memory: &mut dyn GuestMemory, fmt: &[u16], list: u64, wide: bool, secure: bool) -> Result<Vec<u16>, Vec<u16>> {
    let slot = memory.ptr_size();
    let mut args = VaList { at: list, slot };
    let mut out: Vec<u16> = Vec::new();
    // A letter of the format (0 for its end and for no ASCII character).
    let at = |i: usize| fmt.get(i).and_then(|&unit| u8::try_from(unit).ok()).unwrap_or(0);
    let mut i = 0;
    while i < fmt.len() {
        if at(i) != b'%' {
            out.push(fmt[i]);
            i += 1;
            continue;
        }
        i += 1;
        if at(i) == b'%' {
            out.push(b'%'.into());
            i += 1;
            continue;
        }
        let mut flags = String::new();
        while let c @ (b'-' | b'+' | b' ' | b'#' | b'0') = at(i) {
            flags.push(char::from(c));
            i += 1;
        }
        let width = if at(i) == b'*' {
            i += 1;
            let width = args.next(memory, 4) as u32 as i32;
            if width < 0 {
                flags.push('-');
            }
            (width.unsigned_abs() as usize).min(PRINTF_LARGEST)
        } else {
            number(fmt, &mut i)
        };
        let precision = match (at(i), at(i + 1)) {
            (b'.', b'*') => {
                i += 2;
                usize::try_from(args.next(memory, 4) as u32 as i32).ok().map(|p| p.min(PRINTF_LARGEST))
            }
            (b'.', _) => {
                i += 1;
                Some(number(fmt, &mut i))
            }
            _ => None,
        };
        // The size of a number, and whether text is wide.
        let (mut size, mut short, mut text_wide) = (4, false, None);
        loop {
            match at(i) {
                // (`%hhd` is `%hd`: 300 is 300.)
                b'h' => (short, text_wide) = (true, Some(false)),
                b'l' if at(i + 1) == b'l' => {
                    size = 8;
                    i += 1;
                }
                b'l' | b'w' => text_wide = Some(true),
                b'j' => size = 8,
                b'z' | b't' => size = slot,
                b'I' => match (at(i + 1), at(i + 2)) {
                    (b'6', b'4') => {
                        size = 8;
                        i += 2;
                    }
                    (b'3', b'2') => i += 2,
                    _ => size = slot,
                },
                b'L' => {}
                _ => break,
            }
            i += 1;
        }
        let conversion = at(i);
        match conversion {
            b'd' | b'i' | b'u' | b'o' | b'x' | b'X' | b'p' => {
                let length = match size {
                    8 => "I64",
                    _ if short => "h",
                    _ => "",
                };
                let width = if width == 0 { String::new() } else { width.to_string() };
                let precision = precision.map_or_else(String::new, |p| format!(".{p}"));
                let one = ascii(&format!("%{flags}{width}{precision}{length}{}", char::from(conversion)));
                let made = format_from(memory, &one, args.at, wide, true, locale::Ctype::C, b'.', &mut false, false);
                out.extend(made.unwrap_or_else(|before| before));
                args.next(memory, if conversion == b'p' { slot } else { size });
            }
            b'c' | b'C' => {
                let from_wide = text_wide.unwrap_or((conversion == b'c') == wide);
                let value = args.next(memory, 4) as u16;
                let value = if from_wide { value } else { value & 0xFF };
                pad(&mut out, &converted(vec![value], from_wide, wide), width, flags.contains('-'), None);
            }
            b's' | b'S' | b'Z' => {
                let from_wide = text_wide.unwrap_or(conversion != b'Z' && (conversion == b's') == wide);
                let pointer = args.next(memory, slot);
                let mut units = if conversion == b'Z' { counted(memory, pointer, from_wide) } else { terminated(memory, pointer, from_wide) }
                    .map_or_else(|| ascii("(null)"), |units| converted(units, from_wide, wide));
                units.truncate(precision.unwrap_or(usize::MAX));
                pad(&mut out, &units, width, flags.contains('-'), None);
            }
            _ if secure => return Err(out),
            0 if i >= fmt.len() => break,
            _ => out.push(fmt[i]),
        }
        i += 1;
    }
    Ok(out)
}

/// The string at `pointer`.
fn terminated(memory: &mut dyn GuestMemory, pointer: u64, wide: bool) -> Option<Vec<u16>> {
    (pointer != 0).then(|| read_format(memory, pointer, wide))
}

/// The characters of the ANSI_STRING or UNICODE_STRING at `pointer`: its
/// length in bytes, the room there is, the text.
fn counted(memory: &mut dyn GuestMemory, pointer: u64, wide: bool) -> Option<Vec<u16>> {
    if pointer == 0 {
        return None;
    }
    let length = memory.read_u32_at(pointer).unwrap_or(0) as u16;
    let slot = u64::from(memory.ptr_size());
    let at = memory.read_ptr_at(pointer + slot).unwrap_or(0);
    if at == 0 {
        return None;
    }
    let bytes = memory.read_bytes_at(at, length.into()).unwrap_or_default();
    Some(if wide {
        bytes.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect()
    } else {
        bytes.into_iter().map(u16::from).collect()
    })
}

/// A scan of the text at `from`, `most` characters of it at the most.
fn scanned(memory: &mut dyn GuestMemory, f: Form, from: u64, most: u64, fmt: &[u16], list: u64) -> i32 {
    if from == 0 {
        return REFUSED;
    }
    let mut input = read_format(memory, from, f.wide);
    input.truncate(usize::try_from(most).unwrap_or(usize::MAX));
    let (assigned, ..) = parse::scan(memory, &input, &without_floats(fmt), list, f.wide, f.place != Place::Text, b'.');
    // (No text at all: -1 of the narrow functions alone.)
    if f.wide { assigned.max(0) } else { assigned }
}

/// A scan's format up to its first floating-point conversion, which ends
/// it there as one that is none does (`%y`).
fn without_floats(fmt: &[u16]) -> Vec<u16> {
    let at = |i: usize| fmt.get(i).and_then(|&unit| u8::try_from(unit).ok()).unwrap_or(0);
    let mut i = 0;
    while i < fmt.len() {
        if at(i) != b'%' {
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        while matches!(at(i), b'*' | b'0'..=b'9' | b'h' | b'l' | b'L' | b'I' | b'w' | b'j' | b'z' | b't') {
            i += 1;
        }
        match at(i) {
            b'a' | b'A' | b'e' | b'E' | b'f' | b'F' | b'g' | b'G' => {
                let mut cut = fmt[..start].to_vec();
                cut.extend([u16::from(b'%'), u16::from(b'y')]);
                return cut;
            }
            b'[' => {
                // (The set: a `]` first in it is one of its characters.)
                i += 1 + usize::from(at(i + 1) == b'^');
                i += usize::from(at(i) == b']');
                while i < fmt.len() && at(i) != b']' {
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    fmt.to_vec()
}
