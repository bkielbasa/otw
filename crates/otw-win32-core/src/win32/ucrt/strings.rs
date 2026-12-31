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
pub(crate) fn counted_units(memory: &mut dyn GuestMemory, va: u64, count: u64, wide: bool) -> Vec<u16> {
    let mut units = Vec::new();
    scan_units(memory, va, wide, count.min(usize::MAX as u64) as usize, |u| {
        units.push(u);
        false
    });
    units
}

pub(crate) use crate::win32::crt::text::scan_units;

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
