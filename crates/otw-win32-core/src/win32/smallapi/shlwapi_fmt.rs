//! SHLWAPI's bounded printf's conversions, as Windows formats them (#2188,
//! `scripts/windows-oracle/wns2188.c`, runs 51801262494 and 51801682841,
//! testdata/wns2188-x64-windows.txt and wns2188-x86-windows.txt). The A and W
//! functions and their va_list forms format alike:
//!
//! - Flags `-`, `0`, `+`, space and `#`; a width and a precision, either
//!   `*` (from the arguments). `0` pads a number after its sign and a
//!   string in front; a precision of 0 prints no digits of 0.
//! - Size prefixes: `h` a short (for `d` and `u`; a narrow `c` or `s`),
//!   `l` and `w` (a wide `c` or `s`), `L` (nothing), `ll` and `I64` 64
//!   bits (two slots of a 32-bit program), `I32` 32 bits, `I` the
//!   pointer's size, but only before `d`, `i`, `o`, `u`, `x` or `X`.
//! - `%p`: the whole slot in upper-case hex digits, as many as a pointer
//!   has (8 or 16), `#` giving `0X` before them.
//! - `#` puts `0x`, `0X` or `0` before a number that is not 0.
//! - `%s` of NULL is `(null)`.
//! - No floating point: `%f`, `%e`, `%g` (and any other letter, `%n` too)
//!   print the letter alone and take no argument.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{unicode, GuestMemory, GuestMemoryAt};

/// The widest field made: a million characters (as USER32's, #348).
const LARGEST: usize = 1 << 20;

/// The arguments: the call's slots, or a va_list's in memory, 8 bytes
/// each in a 64-bit process and 4 in a 32-bit one.
struct Slots<'a> {
    slots: &'a [u64],
    next: usize,
    va_list: Option<u64>,
    x64: bool,
}

impl Slots<'_> {
    fn take(&mut self, memory: &mut dyn GuestMemory) -> u64 {
        match self.va_list {
            Some(va) if self.x64 => {
                self.va_list = Some(va + 8);
                memory.read_u64_at(va).unwrap_or(0)
            }
            Some(va) => {
                self.va_list = Some(va + 4);
                u64::from(memory.read_u32_at(va).unwrap_or(0))
            }
            None => {
                let value = self.slots.get(self.next).copied().unwrap_or(0);
                self.next += 1;
                if self.x64 { value } else { value & 0xFFFF_FFFF }
            }
        }
    }

    /// A 64-bit number: one slot, or two of a 32-bit process.
    fn take64(&mut self, memory: &mut dyn GuestMemory) -> u64 {
        if self.x64 {
            self.take(memory)
        } else {
            let low = self.take(memory);
            low | (self.take(memory) << 32)
        }
    }

    /// A number of `bits` (16, 32 or 64), unsigned.
    fn number(&mut self, memory: &mut dyn GuestMemory, bits: u32) -> u64 {
        match bits {
            64 => self.take64(memory),
            16 => self.take(memory) & 0xFFFF,
            _ => self.take(memory) & 0xFFFF_FFFF,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Size {
    Default,
    Short,
    Long,
    Bits32,
    Bits64,
    Pointer,
}

/// `format` (a W function's UTF-16 units, an A function's bytes as units)
/// with the arguments in `slots` or from `va_list`: the text, UTF-16 of a
/// W function (`wide`), else the code page's bytes as units.
pub(super) fn format_wnsprintf(memory: &mut dyn GuestMemory, format: &[u16], slots: &[u64], va_list: Option<u64>, wide: bool, x64: bool) -> Vec<u16> {
    let mut args = Slots { slots, next: 0, va_list, x64 };
    let mut out: Vec<u16> = Vec::new();
    let at = |i: usize| format.get(i).copied().unwrap_or(0);
    let is = |i: usize, c: u8| at(i) == u16::from(c);
    let mut i = 0;
    while i < format.len() {
        if !is(i, b'%') {
            out.push(format[i]);
            i += 1;
            continue;
        }
        i += 1;
        if i >= format.len() {
            break;
        }
        let (mut left, mut zero, mut plus, mut space, mut alt) = (false, false, false, false, false);
        loop {
            match u8::try_from(at(i)).unwrap_or(0) {
                b'-' => left = true,
                b'0' => zero = true,
                b'+' => plus = true,
                b' ' => space = true,
                b'#' => alt = true,
                _ => break,
            }
            i += 1;
        }
        let mut width = 0usize;
        if is(i, b'*') {
            let value = args.take(memory) as u32 as i32;
            left |= value < 0;
            width = value.unsigned_abs() as usize;
            i += 1;
        }
        while (u16::from(b'0')..=u16::from(b'9')).contains(&at(i)) {
            width = width.saturating_mul(10).saturating_add(usize::from(at(i) - u16::from(b'0')));
            i += 1;
        }
        let mut precision = None;
        if is(i, b'.') {
            i += 1;
            let mut p = 0usize;
            if is(i, b'*') {
                p = (args.take(memory) as u32 as i32).max(0) as usize;
                i += 1;
            }
            while (u16::from(b'0')..=u16::from(b'9')).contains(&at(i)) {
                p = p.saturating_mul(10).saturating_add(usize::from(at(i) - u16::from(b'0')));
                i += 1;
            }
            precision = Some(p.min(LARGEST));
        }
        let width = width.min(LARGEST);
        let mut size = Size::Default;
        let number_follows = |c: u16| u8::try_from(c).is_ok_and(|c| b"diouxX".contains(&c));
        if is(i, b'I') && is(i + 1, b'6') && is(i + 2, b'4') {
            size = Size::Bits64;
            i += 3;
        } else if is(i, b'I') && is(i + 1, b'3') && is(i + 2, b'2') {
            size = Size::Bits32;
            i += 3;
        } else if is(i, b'I') && number_follows(at(i + 1)) {
            size = Size::Pointer;
            i += 1;
        } else if is(i, b'l') && is(i + 1, b'l') {
            size = Size::Bits64;
            i += 2;
        } else if is(i, b'l') || is(i, b'w') {
            size = Size::Long;
            i += 1;
        } else if is(i, b'h') {
            size = Size::Short;
            while is(i, b'h') {
                i += 1;
            }
        } else if is(i, b'L') {
            i += 1;
        }
        if i >= format.len() {
            break;
        }
        let spec = at(i);
        i += 1;
        let bits = match size {
            Size::Bits64 => 64,
            Size::Pointer if x64 => 64,
            Size::Short => 16,
            _ => 32,
        };
        // (The text made, and where zeros go: after a sign or prefix.)
        let (mut body, zeros_at): (Vec<u16>, Option<usize>) = match u8::try_from(spec).unwrap_or(0) {
            b'd' | b'i' => {
                let value = args.number(memory, bits);
                let value = match bits {
                    64 => value as i64,
                    16 => i64::from(value as u16 as i16),
                    _ => i64::from(value as u32 as i32),
                };
                let mut text = digits(value.unsigned_abs(), 10, false, precision);
                let sign = if value < 0 {
                    "-"
                } else if plus {
                    "+"
                } else if space {
                    " "
                } else {
                    ""
                };
                text.splice(0..0, sign.encode_utf16());
                (text, (precision.is_none()).then_some(sign.len()))
            }
            c @ (b'u' | b'x' | b'X' | b'o') => {
                let value = args.number(memory, bits);
                let (radix, upper) = match c {
                    b'x' => (16, false),
                    b'X' => (16, true),
                    b'o' => (8, false),
                    _ => (10, false),
                };
                let mut text = digits(value, radix, upper, precision);
                let prefix = match c {
                    _ if !alt || value == 0 => "",
                    b'x' => "0x",
                    b'X' => "0X",
                    b'o' => "0",
                    _ => "",
                };
                text.splice(0..0, prefix.encode_utf16());
                (text, (precision.is_none()).then_some(prefix.len()))
            }
            b'p' => {
                let value = args.take(memory);
                let hex = if x64 { format!("{value:016X}") } else { format!("{:08X}", value as u32) };
                let prefix = if alt { "0X" } else { "" };
                (format!("{prefix}{hex}").encode_utf16().collect(), None)
            }
            c @ (b'c' | b'C') => {
                let value = args.take(memory);
                // A W function's %c and an A function's %C are of its own kind.
                let wide_char = match size {
                    Size::Short => false,
                    Size::Long => true,
                    _ => wide == (c == b'c'),
                };
                let units = match (wide_char, wide) {
                    (true, true) => vec![value as u16],
                    (false, true) => unicode::ansi_to_wide(&[value as u8]),
                    (true, false) => unicode::wide_to_ansi(&[value as u16]).into_iter().map(u16::from).collect(),
                    (false, false) => vec![u16::from(value as u8)],
                };
                (units, None)
            }
            c @ (b's' | b'S') => {
                let pointer = args.take(memory);
                let wide_text = match size {
                    Size::Short => false,
                    Size::Long => true,
                    _ => wide == (c == b's'),
                };
                let mut units: Vec<u16> = if pointer == 0 {
                    "(null)".encode_utf16().collect()
                } else {
                    match (wide_text, wide) {
                        (true, true) => unicode::read_wstr_at(memory, pointer),
                        (false, true) => unicode::ansi_to_wide(&crate::win32::read_cstr_at(memory, pointer)),
                        (true, false) => unicode::wide_to_ansi(&unicode::read_wstr_at(memory, pointer)).into_iter().map(u16::from).collect(),
                        (false, false) => crate::win32::read_cstr_at(memory, pointer).into_iter().map(u16::from).collect(),
                    }
                };
                if let Some(p) = precision {
                    units.truncate(p);
                }
                (units, Some(0))
            }
            b'%' => (vec![u16::from(b'%')], None),
            // The letter alone, no argument taken (%f, %n, ...).
            _ => (vec![spec], None),
        };
        if body.len() < width {
            let pad = width - body.len();
            match zeros_at {
                _ if left => body.extend(std::iter::repeat_n(u16::from(b' '), pad)),
                Some(at) if zero => {
                    body.splice(at..at, std::iter::repeat_n(u16::from(b'0'), pad));
                }
                _ => {
                    body.splice(0..0, std::iter::repeat_n(u16::from(b' '), pad));
                }
            }
        }
        out.extend(body);
    }
    out
}

/// `value`'s digits in `radix`, at least `precision` of them (a
/// precision of 0 makes none of 0).
fn digits(value: u64, radix: u32, upper: bool, precision: Option<usize>) -> Vec<u16> {
    let text = match radix {
        16 if upper => format!("{value:X}"),
        16 => format!("{value:x}"),
        8 => format!("{value:o}"),
        _ => format!("{value}"),
    };
    let mut units: Vec<u16> = if precision == Some(0) && value == 0 { Vec::new() } else { text.encode_utf16().collect() };
    if let Some(p) = precision {
        if units.len() < p {
            units.splice(0..0, std::iter::repeat_n(u16::from(b'0'), p - units.len()));
        }
    }
    units
}

#[cfg(test)]
#[path = "shlwapi_fmt_tests.rs"]
mod tests;
