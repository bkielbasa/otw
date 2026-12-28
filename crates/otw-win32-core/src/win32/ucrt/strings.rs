//! String helpers of the secure (`_s`) functions, counted comparisons and
//! `_itoa`'s digits.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Copy at most `capacity` units of `text` plus a terminator; the secure
/// copy rules (`*_s`): 0, or ERANGE with an emptied destination. `dest`
/// whole (a 64-bit program's above 4 GiB, #2028).
pub(super) fn secure_copy(memory: &mut dyn GuestMemory, dest: impl Into<u64>, capacity: u64, text: &[u16], wide: bool, truncate: bool) -> u32 {
    let dest = dest.into();
    if dest == 0 || capacity == 0 {
        return EINVAL;
    }
    if (text.len() as u64) < capacity {
        write_units(memory, dest, text, wide, true);
        return 0;
    }
    if truncate {
        write_units(memory, dest, &text[..capacity as usize - 1], wide, true);
        return STRUNCATE;
    }
    // (What fits is copied before the destination is emptied, as
    // Windows leaves it: "abcdef" into four is NUL, b, c, d; #2424.)
    write_units(memory, dest, &text[..capacity as usize], wide, false);
    write_units(memory, dest, &[], wide, true);
    ERANGE
}

pub(super) fn units_at(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Vec<u16> {
    if wide { wstr(memory, va) } else { cstr(memory, va).into_iter().map(u16::from).collect() }
}

/// At most `count` units of the string at `va`, up to its NUL; no more of
/// it is read.
pub(super) fn counted_units(memory: &mut dyn GuestMemory, va: u64, count: u64, wide: bool) -> Vec<u16> {
    let mut units = Vec::new();
    scan_units(memory, va, wide, count.min(usize::MAX as u64) as usize, |u| {
        units.push(u);
        false
    });
    units
}

/// The first unit of the NUL-terminated string at `va` (`wide`: UTF-16)
/// that `stop` holds for, looked for in at most `limit` units: its index
/// and the unit, or the string's length (the limit, or where its memory
/// ends) and None. `stop` sees each unit before it in order. The string
/// is read in a short piece, then a page at a time, and no further than
/// the scan goes: GIMP 3's strspn calls over long texts read the whole
/// text each time, 51 µs a call, seven seconds of its start (#2196).
pub(super) fn scan_units(memory: &mut dyn GuestMemory, va: u64, wide: bool, limit: usize, mut stop: impl FnMut(u16) -> bool) -> (usize, Option<u16>) {
    let unit = if wide { 2 } else { 1 };
    let mut index = 0usize;
    if va == 0 {
        return (0, None);
    }
    let mut piece = 256usize;
    // (As far as `units_until_nul` reads at most.)
    while index < limit && index * unit < 1 << 26 {
        let at = va.wrapping_add((index * unit) as u64);
        let length = piece.min((0x1000 - (at & 0xFFF)) as usize);
        let length = if length < unit { unit } else { length - length % unit };
        // A mapping smaller than a page: shorter reads.
        let Some(chunk) = [length, 64.min(length), unit].into_iter().find_map(|n| memory.read_bytes_at(at, n)) else {
            break;
        };
        for bytes in chunk.chunks_exact(unit) {
            let u = if wide { u16::from_le_bytes([bytes[0], bytes[1]]) } else { u16::from(bytes[0]) };
            if index >= limit || u == 0 {
                return (index, None);
            }
            if stop(u) {
                return (index, Some(u));
            }
            index += 1;
        }
        if chunk.len() < unit {
            break;
        }
        piece = 0x1000;
    }
    (index, None)
}

pub(super) fn compare_units(a: &[u16], b: &[u16], fold: bool) -> i32 {
    let map = |u: u16| if fold { lower_unit(u) } else { u };
    for (x, y) in a.iter().map(|&u| map(u)).chain(std::iter::once(0)).zip(b.iter().map(|&u| map(u)).chain(std::iter::once(0))) {
        if x != y {
            return if x < y { -1 } else { 1 };
        }
        if x == 0 {
            break;
        }
    }
    0
}

pub(super) fn to_radix(mut value: u64, radix: u32, negative: bool) -> Vec<u16> {
    let radix = radix.clamp(2, 36) as u64;
    let mut digits = Vec::new();
    loop {
        let d = (value % radix) as u32;
        digits.push(std::char::from_digit(d, radix as u32).unwrap_or('0') as u16);
        value /= radix;
        if value == 0 {
            break;
        }
    }
    if negative {
        digits.push(b'-' as u16);
    }
    digits.reverse();
    digits
}
