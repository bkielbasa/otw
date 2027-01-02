//! C functions the conformance tests found missing (#2328): the counted
//! multibyte copies, the bounded fills, `_atof_l`, `_logb` and MSVCRT's
//! `__STRINGTOLD`, as Windows answered `cxx2327.c`
//! (testdata/crt2328-windows.txt, the `mbs`, `strings` and `stringtold`
//! lines; msvcrt.dll and ucrtbase.dll, x86 and x64, agree but where
//! noted):
//!
//! - `_mbsncpy(to, from, count)` copies `count` characters (a lead byte
//!   and the byte after it are one) and, when the string ends before,
//!   one NUL for each character missing; a lead byte that ends the
//!   string becomes two NULs. `_mbsnbcpy` counts bytes and writes a NUL
//!   for a lead byte the count cuts from its second byte. With no
//!   multibyte code page both are `strncpy`.
//! - `_mbsncpy_s(to, size, from, count)`: 0 with nothing given at all;
//!   EINVAL for no destination or no room (nothing written) and for no
//!   source (`to[0]` NUL). A character is written while it fits (two
//!   bytes only while three are left); when the terminator has no room,
//!   `to[0]` is NUL and the result ERANGE. With `_TRUNCATE` what fits
//!   stays, the terminator replaces the last character when it has no
//!   room of its own, and the result is STRUNCATE (80, errno as it
//!   was). A lead byte that ends the source: a NUL in its place and
//!   EILSEQ. `_mbsnbcpy_s` counts bytes; a count that cuts a character
//!   in two gives NULs for both bytes and EILSEQ.
//! - `_mbsnlen(text, max)`: `max` when no NUL is among the first `max`
//!   bytes, else the string's characters.
//! - `_mbccpy_s(to, size, &copied, from)`: one character, no
//!   terminator; ERANGE (and `to[0]` NUL) for two bytes into one,
//!   EILSEQ (`to[0]` NUL, copied 1) for a lead byte before a NUL.
//! - `_strnset_s(text, size, c, count)`, `_strset_s`, `_wcsnset_s`,
//!   `_wcsset_s`: the first `count` characters become `c`; a string
//!   with no NUL among its `size` gets `c` up to `size - 1`, then
//!   `text[0]` NUL and EINVAL.
//! - `_logb(x)`: the exponent, as a double; minus infinity and ERANGE
//!   for zero; an infinity gives itself (`logb(-inf)` plus infinity); a
//!   NaN gives a quiet one, with EDOM from MSVCRT's `_logb`.
//! - `__STRINGTOLD(&value, &end, text, flags)` (MSVCRT only) reads a
//!   decimal number into an 80-bit `long double`, rounded to nearest
//!   even: 0, 2 for one too large (an infinity), 4 for no number (zero,
//!   `end` the text). `d` starts an exponent as `e` does; an exponent
//!   without digits is not read; neither are `0x` and `inf`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::GuestMemoryAt;

/// STRUNCATE: a copy cut to the room there was.
const STRUNCATE: u64 = 80;
const EDOM: u32 = 33;

/// The multibyte functions here, which follow `_setmbcp`'s code page.
pub(super) fn is_mbs(name: &str) -> bool {
    matches!(
        name,
        "_mbsncpy" | "_mbsnbcpy" | "_mbsncpy_s" | "_mbsnbcpy_s" | "_mbsnlen" | "_mbsnlen_l" | "_mbscmp" | "_mbscmp_l"
            | "_mbsnextc_l" | "_mbccpy_s" | "_mbsncpy_l" | "_mbsncpy_s_l" | "_mbccpy_s_l"
    )
}

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_logb" | "logb" => 1,
        "_mbsnlen" | "_mbscmp" | "_mbsnextc_l" | "_atof_l" | "_mbscspn" | "_mbspbrk" | "_scalb" | "strtok" => 2,
        "_mbsncpy" | "_mbsnbcpy" | "_mbsnlen_l" | "_mbscmp_l" | "_strset_s" | "_wcsset_s" => 3,
        "_mbsncpy_s" | "_mbsnbcpy_s" | "_mbccpy_s" | "_mbsncpy_l" | "_strnset_s" | "_wcsnset_s" => 4,
        "_mbsncpy_s_l" | "_mbccpy_s_l" => 5,
        _ => return None,
    })
}

/// A `size_t` argument: a 32-bit program's -1 is the largest there is.
fn size(memory: &dyn GuestMemory, value: u64) -> u64 {
    if memory.ptr_size() == 4 && value as u32 == u32::MAX { u64::MAX } else { value }
}

/// (EINVAL and ERANGE by the invalid-parameter handler, #2424.)
fn failed(ctx: &ApiContext, memory: &mut dyn GuestMemory, error: u32) -> u64 {
    set_errno(ctx, memory, error);
    invalid::copied(ctx, memory, error)
}

/// The characters of `text` as their bytes; a lead byte that ends the
/// string is one alone, last.
fn pieces(page: u32, text: &[u8]) -> Vec<&[u8]> {
    let mut out: Vec<&[u8]> = mbcs::characters(page, text).into_iter().map(|(at, length)| &text[at..at + length]).collect();
    let read: usize = out.iter().map(|piece| piece.len()).sum();
    if read < text.len() {
        out.push(&text[read..]);
    }
    out
}

/// Whether `piece` is a lead byte without its second byte.
fn lone(page: u32, piece: &[u8]) -> bool {
    piece.len() == 1 && mbcs::lead(page, piece[0])
}

/// `_mbsncpy`'s (`bytes` false) and `_mbsnbcpy`'s bytes for `count`.
pub(super) fn counted_copy(page: u32, text: &[u8], count: usize, bytes: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let mut used = 0;
    for piece in pieces(page, text) {
        let cost = if bytes { piece.len() } else { 1 };
        if used + cost > count {
            // (A lead byte the count cuts off: a NUL in its place.)
            if bytes && used < count {
                out.push(0);
                used += 1;
            }
            break;
        }
        if lone(page, piece) {
            out.extend_from_slice(if bytes { &[0] } else { &[0, 0] });
        } else {
            out.extend_from_slice(piece);
        }
        used += cost;
    }
    out.resize(out.len() + (count - used), 0);
    out
}

/// `_mbsncpy_s`: the bytes written from the destination's start, then
/// what replaces its first byte (when the copy failed), and the result.
pub(super) fn bounded_copy(page: u32, text: &[u8], room: usize, count: u64) -> (Vec<u8>, bool, u64) {
    let truncate = count == u64::MAX;
    let mut out: Vec<u8> = Vec::new();
    let mut last = 0;
    let mut whole = true;
    for (index, piece) in pieces(page, text).into_iter().enumerate() {
        if index as u64 >= count {
            break;
        }
        if lone(page, piece) {
            if out.len() < room {
                out.push(0);
            }
            return (out, false, u64::from(EILSEQ));
        }
        let left = room - out.len();
        let fits = if truncate { left >= piece.len() } else { left >= 2 * piece.len() - 1 };
        if !fits {
            whole = false;
            break;
        }
        last = out.len();
        out.extend_from_slice(piece);
    }
    if truncate {
        if out.len() == room {
            // No room for the terminator: it takes the last character's.
            out[last] = 0;
            return (out, false, STRUNCATE);
        }
        out.push(0);
        return (out, false, if whole { 0 } else { STRUNCATE });
    }
    if !whole || out.len() == room {
        return (out, true, u64::from(ERANGE));
    }
    out.push(0);
    (out, false, 0)
}

/// The zero MSVCRT.DLL reads where the UCRT reads on (#2387, #2328,
/// `crt2388.c`): it takes no hexadecimal number, stopping after the "0",
/// and no "inf" or "nan". None: `text` is neither.
fn msvcrt_stops_at_once(text: &[u8]) -> Option<f64> {
    let text = text.trim_ascii_start();
    let (negative, body) = match text.split_first() {
        Some((b'-', rest)) => (true, rest),
        Some((b'+', rest)) => (false, rest),
        _ => (false, text),
    };
    let begins = |word: &[u8]| body.get(..word.len()).is_some_and(|start| start.eq_ignore_ascii_case(word));
    if begins(b"0x") {
        Some(if negative { -0.0 } else { 0.0 })
    } else {
        (begins(b"inf") || begins(b"nan")).then_some(0.0)
    }
}

/// The exponent of `value` as `_logb` gives it, and the errno it sets.
pub(super) fn exponent(value: f64, c99: bool) -> (f64, Option<u32>) {
    if value.is_nan() {
        return (f64::from_bits(value.to_bits() | 0x0008_0000_0000_0000), (!c99).then_some(EDOM));
    }
    if value == 0.0 {
        return (f64::NEG_INFINITY, Some(ERANGE));
    }
    if value.is_infinite() {
        return (if c99 { f64::INFINITY } else { value }, None);
    }
    let bits = value.to_bits();
    let biased = (bits >> 52 & 0x7FF) as i32;
    let fraction = bits & 0x000F_FFFF_FFFF_FFFF;
    // (A denormal's exponent is that of its highest bit.)
    let exponent = if biased == 0 { -1074 + (63 - fraction.leading_zeros() as i32) } else { biased - 1023 };
    (f64::from(exponent), None)
}

/// A whole number of any size: its 32-bit digits, the lowest first.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Big(Vec<u32>);

impl Big {
    fn from(value: u32) -> Self {
        Self(vec![value])
    }

    fn trim(&mut self) {
        while self.0.len() > 1 && self.0.last() == Some(&0) {
            self.0.pop();
        }
    }

    fn mul_add(&mut self, factor: u32, add: u32) {
        let mut carry = u64::from(add);
        for digit in &mut self.0 {
            let value = u64::from(*digit) * u64::from(factor) + carry;
            *digit = value as u32;
            carry = value >> 32;
        }
        if carry != 0 {
            self.0.push(carry as u32);
        }
    }

    fn bits(&self) -> usize {
        let top = self.0.len() - 1;
        top * 32 + (32 - self.0[top].leading_zeros() as usize)
    }

    fn shifted(&self, bits: usize) -> Self {
        let (words, rest) = (bits / 32, bits % 32);
        let mut out = vec![0; words];
        let mut carry = 0u32;
        for &digit in &self.0 {
            out.push(if rest == 0 { digit } else { digit << rest | carry });
            carry = if rest == 0 { 0 } else { digit >> (32 - rest) };
        }
        if carry != 0 {
            out.push(carry);
        }
        Self(out)
    }

    fn at_least(&self, other: &Self) -> bool {
        if self.0.len() != other.0.len() {
            return self.0.len() > other.0.len();
        }
        for (a, b) in self.0.iter().rev().zip(other.0.iter().rev()) {
            if a != b {
                return a > b;
            }
        }
        true
    }

    /// `self -= other` (`other` no larger).
    fn subtract(&mut self, other: &Self) {
        let mut borrow = 0i64;
        for (index, digit) in self.0.iter_mut().enumerate() {
            let value = i64::from(*digit) - i64::from(other.0.get(index).copied().unwrap_or(0)) - borrow;
            *digit = value as u32;
            borrow = i64::from(value < 0);
        }
        self.trim();
    }

    fn is_zero(&self) -> bool {
        self.0.iter().all(|&digit| digit == 0)
    }
}

/// What `__STRINGTOLD` reads `text` as: the ten bytes of the `long
/// double`, how many bytes of `text` the number took, and the result.
pub(crate) fn long_double(text: &[u8]) -> ([u8; 10], usize, u32) {
    decimal_long_double(text, true, 4, 2, 0)
}

/// `quotient * 2^-shift` (`quotient` at least 66 bits, `sticky` any
/// bits below it) rounded to nearest even as an 80-bit `long double`.
pub(super) fn pack_long_double(
    quotient: u128,
    shift: i64,
    sticky: bool,
    sign: u8,
    overflow: u32,
    underflow: u32,
) -> ([u8; 10], u32) {
    let mut out = [0u8; 10];
    out[9] = sign;
    let length = 128 - quotient.leading_zeros() as i64;
    // The value is quotient * 2^-shift: its highest bit's exponent.
    let mut exponent = length - 1 - shift;
    // A denormal keeps fewer bits.
    let drop = (length - 64 + (-16382 - exponent).max(0)) as u32;
    if drop > length as u32 {
        return (out, underflow);
    }
    let mut mantissa = (quotient >> drop) as u64;
    let half = quotient >> (drop - 1) & 1 != 0;
    let below = quotient & ((1u128 << (drop - 1)) - 1) != 0 || sticky;
    let denormal = exponent < -16382;
    if half && (below || mantissa & 1 != 0) {
        mantissa = mantissa.wrapping_add(1);
        if mantissa == 0 {
            mantissa = 1 << 63;
            exponent += 1;
        }
    }
    if mantissa == 0 {
        return (out, underflow);
    }
    if exponent > 16383 {
        out[7] = 0x80;
        out[8] = 0xFF;
        out[9] = sign | 0x7F;
        return (out, overflow);
    }
    let biased = if denormal { u16::from(mantissa >> 63 != 0) } else { (exponent + 16383) as u16 };
    out[..8].copy_from_slice(&mantissa.to_le_bytes());
    out[8] = biased as u8;
    out[9] = sign | (biased >> 8) as u8;
    (out, 0)
}

/// A decimal number in `text` as an 80-bit `long double`: `d_exponent`
/// takes `d`/`D` as an exponent (`__STRINGTOLD`), and `empty`,
/// `overflow` and `underflow` are the codes returned there.
pub(super) fn decimal_long_double(
    text: &[u8],
    d_exponent: bool,
    empty: u32,
    overflow: u32,
    underflow: u32,
) -> ([u8; 10], usize, u32) {
    let at = |i: usize| text.get(i).copied().unwrap_or(0);
    let mut i = 0;
    while matches!(at(i), b' ' | 9..=13) {
        i += 1;
    }
    let negative = at(i) == b'-';
    if matches!(at(i), b'+' | b'-') {
        i += 1;
    }
    // The digits as a whole number, and the power of ten it is times.
    let mut number = Big::from(0);
    let mut power = 0i64;
    let mut digits = 0;
    let mut point = false;
    loop {
        match at(i) {
            c @ b'0'..=b'9' => {
                // (Beyond 5000 digits the rest cannot change the rounding
                // by more than a sticky bit.)
                if number.0.len() < 520 {
                    number.mul_add(10, u32::from(c - b'0'));
                    power -= i64::from(point);
                } else {
                    power += i64::from(!point);
                }
                digits += 1;
            }
            b'.' if !point => point = true,
            _ => break,
        }
        i += 1;
    }
    let sign = if negative { 0x80 } else { 0 };
    let mut out = [0u8; 10];
    if digits == 0 {
        return (out, 0, empty);
    }
    if matches!(at(i), b'e' | b'E') || (d_exponent && matches!(at(i), b'd' | b'D')) {
        let mut j = i + 1;
        let minus = at(j) == b'-';
        if matches!(at(j), b'+' | b'-') {
            j += 1;
        }
        if at(j).is_ascii_digit() {
            let mut exponent = 0i64;
            while at(j).is_ascii_digit() {
                exponent = (exponent * 10 + i64::from(at(j) - b'0')).min(100_000);
                j += 1;
            }
            power += if minus { -exponent } else { exponent };
            i = j;
        }
    }
    out[9] = sign;
    number.trim();
    if number.is_zero() {
        return (out, i, 0);
    }
    if power < -6000 {
        return (out, i, underflow);
    }
    if power > 6000 {
        out[7] = 0x80;
        out[8] = 0xFF;
        out[9] = sign | 0x7F;
        return (out, i, overflow);
    }
    // number * 10^power = numerator / denominator.
    let mut ten = Big::from(1);
    for _ in 0..power.unsigned_abs() {
        ten.mul_add(10, 0);
    }
    let (mut numerator, denominator) = if power >= 0 {
        for _ in 0..power {
            number.mul_add(10, 0);
        }
        (number, Big::from(1))
    } else {
        (number, ten)
    };
    // The quotient with 66 or 67 bits: 64 of them the mantissa.
    let shift = 66 + denominator.bits() as i64 - numerator.bits() as i64;
    let denominator = if shift >= 0 {
        numerator = numerator.shifted(shift as usize);
        denominator
    } else {
        denominator.shifted((-shift) as usize)
    };
    let mut quotient = 0u128;
    for bit in (0..68).rev() {
        let step = denominator.shifted(bit);
        if numerator.at_least(&step) {
            numerator.subtract(&step);
            quotient |= 1 << bit;
        }
    }
    let sticky = !numerator.is_zero();
    let (bytes, result) = pack_long_double(quotient, shift, sticky, sign, overflow, underflow);
    (bytes, i, result)
}

/// MSVCRT's `__STRINGTOLD(&value, &end, text, flags)`.
pub(crate) fn stringtold(memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let text = cstr(memory, arg(2));
    let (bytes, used, result) = long_double(&text);
    let _ = memory.write_bytes_at(arg(0), &bytes);
    if arg(1) != 0 {
        let _ = memory.write_ptr_at(arg(1), arg(2) + used as u64);
    }
    u64::from(result)
}

/// `_strnset_s` and its kin: the string of `size` units at `text`
/// (`wide`: 16-bit ones) gets `c` in its first `count`.
fn fill(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: u64, size: u64, c: u64, count: u64, wide: bool) -> u64 {
    if text == 0 && size == 0 && count == 0 {
        return 0;
    }
    if text == 0 || size == 0 {
        return failed(ctx, memory, EINVAL);
    }
    let unit = if wide { 2 } else { 1 };
    let size = size.min(0x1000_0000);
    let units = read_units(memory, text, size as usize, wide);
    let length = units.iter().position(|&u| u == 0);
    let filled = count.min(length.map_or(size - 1, |l| l as u64));
    let bytes: Vec<u8> = (0..filled).flat_map(|_| if wide { (c as u16).to_le_bytes().to_vec() } else { vec![c as u8] }).collect();
    let _ = memory.write_bytes_at(text, &bytes);
    if length.is_some() {
        return 0;
    }
    let _ = memory.write_bytes_at(text, &vec![0; unit]);
    failed(ctx, memory, EINVAL)
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let page = mbcs::current(ctx);
    let value = match name {
        "_mbsncpy" | "_mbsnbcpy" | "_mbsncpy_l" => {
            let text = cstr(memory, arg(1));
            let wanted = size(memory, arg(2)).min(0x1000_0000) as usize;
            let _ = memory.write_bytes_at(arg(0), &counted_copy(page, &text, wanted, name == "_mbsnbcpy"));
            arg(0)
        }
        "_mbsncpy_s" | "_mbsnbcpy_s" | "_mbsncpy_s_l" => {
            let (to, room, from, wanted) = (arg(0), size(memory, arg(1)), arg(2), size(memory, arg(3)));
            if to == 0 && room == 0 && wanted == 0 {
                return Some(ApiOutcome::wide(0, count));
            }
            if to == 0 || room == 0 {
                return Some(ApiOutcome::wide(failed(ctx, memory, EINVAL), count));
            }
            if wanted == 0 {
                let _ = memory.write_bytes_at(to, &[0]);
                return Some(ApiOutcome::wide(0, count));
            }
            if from == 0 {
                let _ = memory.write_bytes_at(to, &[0]);
                return Some(ApiOutcome::wide(failed(ctx, memory, EINVAL), count));
            }
            let text = cstr(memory, from);
            let room = room.min(0x1000_0000) as usize;
            let (bytes, clear, result) = if name == "_mbsnbcpy_s" {
                bounded_bytes(page, &text, room, wanted)
            } else {
                bounded_copy(page, &text, room, wanted)
            };
            let _ = memory.write_bytes_at(to, &bytes);
            if clear {
                let _ = memory.write_bytes_at(to, &[0]);
            }
            if result != 0 && result != STRUNCATE {
                set_errno(ctx, memory, result as u32);
                invalid::copied(ctx, memory, result as u32);
            }
            result
        }
        "_mbsnlen" | "_mbsnlen_l" => {
            let most = size(memory, arg(1)).min(0x1000_0000);
            let bytes = memory.read_bytes_at(arg(0), most as usize).unwrap_or_default();
            match bytes.iter().position(|&b| b == 0) {
                None => most,
                Some(end) => mbcs::characters(page, &bytes[..end]).len() as u64,
            }
        }
        "_mbscmp" | "_mbscmp_l" => {
            let (left, right) = (cstr(memory, arg(0)), cstr(memory, arg(1)));
            let values = |text: &[u8]| -> Vec<u32> { pieces(page, text).iter().map(|piece| piece.iter().fold(0, |v, &b| v << 8 | u32::from(b))).collect() };
            match values(&left).cmp(&values(&right)) {
                core::cmp::Ordering::Less => u64::from(u32::MAX),
                core::cmp::Ordering::Equal => 0,
                core::cmp::Ordering::Greater => 1,
            }
        }
        // The first character of the text that is one of the set's
        // (#2329: 64-bit MSVCRT and the UCRT lacked them): its offset in
        // bytes (the text's length when there is none), or where it is.
        "_mbscspn" | "_mbspbrk" => {
            let (text, set) = (cstr(memory, arg(0)), cstr(memory, arg(1)));
            let members: Vec<&[u8]> = mbcs::characters(page, &set).iter().map(|&(at, length)| &set[at..at + length]).collect();
            let found = mbcs::characters(page, &text).into_iter().find(|&(at, length)| members.contains(&&text[at..at + length]));
            match (name, found) {
                ("_mbscspn", Some((at, _))) => at as u64,
                ("_mbscspn", None) => text.len() as u64,
                (_, Some((at, _))) => arg(0) + at as u64,
                (_, None) => 0,
            }
        }
        // strtok(text, delimiters): strtok_s with the runtime's own
        // place for where it stopped (#2329: 64-bit MSVCRT and the UCRT
        // lacked it).
        "strtok" => {
            let context = static_block(ctx, memory, "strtok", 8);
            // (No delimiters, or no text and nothing kept: Windows
            // faults reading them, where strtok_s calls the
            // invalid-parameter handler. No fault here: NULL, with errno
            // left alone and no handler; #2424.)
            if arg(1) == 0 || (arg(0) == 0 && memory.read_ptr_at(u64::from(context)).unwrap_or(0) == 0) {
                return Some(ApiOutcome::wide(0, count));
            }
            return super::call(ctx, memory, "strtok_s", &[arg(0), arg(1), u64::from(context)]).map(|outcome| ApiOutcome::wide(outcome.wide.unwrap_or(0), count));
        }
        // _scalb(x, n): x times 2 to the n, as ldexp.
        "_scalb" => return super::call(ctx, memory, "ldexp", a),
        "_mbsnextc_l" => return mbcs::call(ctx, memory, "_mbsnextc", &[arg(0)]).map(|outcome| ApiOutcome::wide(outcome.wide.unwrap_or(0), count)),
        "_mbccpy_s" | "_mbccpy_s_l" => {
            let (to, room, copied, from) = (arg(0), size(memory, arg(1)), arg(2), arg(3));
            let note = |memory: &mut dyn GuestMemory, bytes: u32| {
                if copied != 0 {
                    let _ = memory.write_u32_at(copied, bytes);
                }
            };
            note(memory, 0);
            if to == 0 || room == 0 {
                return Some(ApiOutcome::wide(failed(ctx, memory, EINVAL), count));
            }
            if from == 0 {
                let _ = memory.write_bytes_at(to, &[0]);
                return Some(ApiOutcome::wide(failed(ctx, memory, EINVAL), count));
            }
            let bytes = memory.read_bytes_at(from, 1).unwrap_or_default();
            let first = bytes.first().copied().unwrap_or(0);
            if !mbcs::lead(page, first) {
                let _ = memory.write_bytes_at(to, &[first]);
                note(memory, 1);
                0
            } else {
                let second = memory.read_bytes_at(from + 1, 1).and_then(|b| b.first().copied()).unwrap_or(0);
                if second == 0 {
                    let _ = memory.write_bytes_at(to, &[0]);
                    note(memory, 1);
                    failed(ctx, memory, EILSEQ)
                } else if room < 2 {
                    let _ = memory.write_bytes_at(to, &[0]);
                    failed(ctx, memory, ERANGE)
                } else {
                    let _ = memory.write_bytes_at(to, &[first, second]);
                    note(memory, 2);
                    0
                }
            }
        }
        "_strnset_s" | "_wcsnset_s" => {
            let (room, wanted) = (size(memory, arg(1)), size(memory, arg(3)));
            fill(ctx, memory, arg(0), room, arg(2), wanted, name == "_wcsnset_s")
        }
        "_strset_s" | "_wcsset_s" => {
            let room = size(memory, arg(1));
            // (All of it: never "nothing asked".)
            fill(ctx, memory, arg(0), room, arg(2), u64::MAX, name == "_wcsset_s")
        }
        "_atof_l" => {
            if invalid::is_msvcrt(ctx, memory) {
                if let Some(zero) = msvcrt_stops_at_once(&cstr(memory, arg(0))) {
                    memory.set_xmm0(zero.to_bits());
                    return Some(ApiOutcome::wide(0, count));
                }
            }
            // (In the locale given, #2924.)
            if locale::comma_chosen() && arg(0) != 0 {
                let point = numtext::point_of(ctx, memory, arg(1));
                numtext::read(ctx, memory, numtext::Read { wide: false, float: false, atof: true }, arg(0), 0, point);
                return Some(ApiOutcome::wide(0, count));
            }
            return super::call(ctx, memory, "atof", &[arg(0)]).map(|outcome| ApiOutcome::wide(outcome.wide.unwrap_or(0), count));
        }
        "_logb" | "logb" => {
            let value = f64_arg(memory, 0);
            let (result, error) = exponent(value, name == "logb");
            // (A NaN is EDOM to MSVCRT's alone, #2387.)
            if let Some(error) = error.filter(|_| !value.is_nan() || invalid::is_msvcrt(ctx, memory)) {
                set_errno(ctx, memory, error);
            }
            memory.set_xmm0(result.to_bits());
            0
        }
        _ => return None,
    };
    Some(ApiOutcome::wide(value, count))
}

/// `_mbsnbcpy_s`: as [`bounded_copy`], `count` in bytes.
fn bounded_bytes(page: u32, text: &[u8], room: usize, count: u64) -> (Vec<u8>, bool, u64) {
    let truncate = count == u64::MAX;
    let mut wanted = (count.min(text.len() as u64)) as usize;
    let mut result = 0;
    if wanted + 1 > room {
        if !truncate {
            // (What fitted stays behind the emptied first byte:
            // "_mbsnbcpy_s(buf, Z(4), "abcdef", Z(4)) => ret=34
            // buf=00626364", crt2480.)
            return (text[..room.min(text.len())].to_vec(), true, u64::from(ERANGE));
        }
        wanted = room - 1;
        result = STRUNCATE;
    }
    let mut out = text[..wanted].to_vec();
    // A character the count cut in two: NULs for its byte.
    let cut = mbcs::characters(page, text).into_iter().any(|(at, length)| length == 2 && at + 1 == wanted);
    if cut || (wanted > 0 && wanted == text.len() && pieces(page, text).last().is_some_and(|piece| lone(page, piece))) {
        out[wanted - 1] = 0;
        result = u64::from(EILSEQ);
    }
    out.push(0);
    (out, false, result)
}
