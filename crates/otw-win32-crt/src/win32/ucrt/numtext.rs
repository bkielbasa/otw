//! Floating-point numbers in the decimal point of LC_NUMERIC (#2924), as
//! Windows answered `locale2924n.cpp`: every function of either C runtime
//! that reads or writes one takes the locale's decimal point in place of
//! '.', which is then no part of a number ("1.5" is 1 in German,
//! "0x1,8p1" is 3). Thousands separators are never read or written.
//!
//! The readers know '.' alone: the text is turned into their form first
//! (`as_c`). Until a locale with another decimal point was made
//! (`locale::comma_chosen`) nothing is looked up or copied.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use alloc::borrow::Cow;

/// The decimal point of the locale setlocale chose.
pub(crate) fn point(ctx: &ApiContext, memory: &dyn GuestMemory) -> u8 {
    if !locale::comma_chosen() {
        return b'.';
    }
    crt_numeric(ctx, memory).decimal
}

/// The decimal point of a `_locale_t`; NULL is the current locale.
pub(super) fn point_of(ctx: &ApiContext, memory: &dyn GuestMemory, locale: u64) -> u8 {
    if !locale::comma_chosen() {
        return b'.';
    }
    localedata::numeric_at(ctx, locale).map_or_else(|| crt_numeric(ctx, memory).decimal, |numeric| numeric.decimal)
}

/// What stands for a '.' that is not the decimal point: in no number.
const NO_POINT: u8 = 1;

/// Narrow text with `point` as the decimal point, as a reader of '.'
/// takes it; every character stays where it was.
pub(crate) fn read_as_c(text: &mut [u8], point: u8) {
    if point == b'.' {
        return;
    }
    for c in text {
        if *c == point {
            *c = b'.';
        } else if *c == b'.' {
            *c = NO_POINT;
        }
    }
}

/// `read_as_c` of units, copied only when there is something to turn.
pub(super) fn as_c(text: &[u16], point: u8) -> Cow<'_, [u16]> {
    if point == b'.' {
        return Cow::Borrowed(text);
    }
    let turned = |&unit: &u16| match unit {
        _ if unit == u16::from(point) => u16::from(b'.'),
        0x2E => u16::from(NO_POINT),
        _ => unit,
    };
    Cow::Owned(text.iter().map(turned).collect())
}

/// Written text (its one '.', if any) with `point` as the decimal point.
pub(super) fn pointed(text: &mut [u8], point: u8) {
    if point != b'.' {
        if let Some(dot) = text.iter_mut().find(|c| **c == b'.') {
            *dot = point;
        }
    }
}

/// Which function of the `strtod` family reads.
pub(super) struct Read {
    pub(super) wide: bool,
    /// The result is a `float`.
    pub(super) float: bool,
    /// `atof`'s kind: no end pointer, no ERANGE.
    pub(super) atof: bool,
}

/// `strtod(text, end)` and its kin: the value goes to XMM0.
pub(super) fn read(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Read, text: u64, end: u64, point: u8) {
    let units = strings::units_at(memory, text, kind.wide);
    let (value, used, range) = parse::parse_float_ranged(&as_c(&units, point));
    if range && !kind.atof {
        set_errno(ctx, memory, ERANGE);
    }
    if !kind.atof && end != 0 {
        let _ = memory.write_ptr_at(end, text + used as u64 * if kind.wide { 2 } else { 1 });
    }
    if kind.float {
        memory.set_xmm0((value as f32).to_bits() as u64);
    } else {
        memory.set_xmm0(value.to_bits());
    }
}
