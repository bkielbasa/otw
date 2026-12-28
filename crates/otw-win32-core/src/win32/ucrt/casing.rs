//! A string made lower or upper case where it is (#2480): `_strlwr`,
//! `_strupr`, `_wcslwr`, `_wcsupr`, `_mbslwr`, `_mbsupr` (#2256) and
//! their `_s` forms, as Windows answered
//! `inv2424.c` and `crt2480.c` (testdata/inv2424-windows.txt,
//! crt2480-windows.txt):
//!
//! - The plain forms answer the string; a NULL one is EINVAL through the
//!   invalid-parameter handler and NULL.
//! - The `_s` forms take the buffer's size, which the string and its NUL
//!   must fit in: 0. A NULL string or a size of 0: EINVAL through the
//!   handler. A string with no NUL in `size` units: EINVAL through the
//!   handler, the string emptied (with a size of 0 too, but not by the
//!   multibyte forms).
//! - A narrow string's A-Z and a-z change (the "C" locale's letters);
//!   a wide string's letters as `towlower` and `towupper` change them.
//!   The multibyte forms leave both bytes of a two-byte character of
//!   `_setmbcp`'s code page as they are.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_strlwr" | "_strupr" | "_wcslwr" | "_wcsupr" | "_mbslwr" | "_mbsupr" => 1,
        "_strlwr_s" | "_strupr_s" | "_wcslwr_s" | "_wcsupr_s" | "_mbslwr_s" | "_mbsupr_s" => 2,
        _ => return None,
    })
}

/// `text` in the other case: A-Z or a-z; of a multibyte string not the
/// two bytes of a character of `page`.
fn changed(text: &[u16], lower: bool, page: u32, wide: bool) -> Vec<u16> {
    let mut out = Vec::with_capacity(text.len());
    let mut units = text.iter().copied();
    while let Some(unit) = units.next() {
        if page != 0 && u8::try_from(unit).is_ok_and(|byte| mbcs::lead(page, byte)) {
            out.push(unit);
            out.extend(units.next());
            continue;
        }
        out.push(match (wide, u8::try_from(unit)) {
            (true, _) if lower => lower_unit(unit),
            (true, _) => upper_unit(unit),
            (false, Ok(byte)) if lower && byte.is_ascii_uppercase() => u16::from(byte.to_ascii_lowercase()),
            (false, Ok(byte)) if !lower && byte.is_ascii_lowercase() => u16::from(byte.to_ascii_uppercase()),
            _ => unit,
        });
    }
    out
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let wide = name.starts_with("_wcs");
    let lower = name.contains("lwr");
    let page = if name.starts_with("_mbs") { mbcs::current(ctx) } else { 0 };
    let value = if count == 1 {
        if arg(0) == 0 {
            invalid::parameter(ctx, memory, EINVAL);
            0
        } else {
            let text = changed(&units_at(memory, arg(0), wide), lower, page, wide);
            write_units(memory, arg(0), &text, wide, false);
            arg(0)
        }
    } else if arg(0) == 0 || arg(1) == 0 {
        // (A size of 0: the narrow and the wide form empty the string
        // all the same, the multibyte form leaves it.)
        if arg(0) != 0 && !name.starts_with("_mbs") {
            write_units(memory, arg(0), &[], wide, true);
        }
        invalid::refused(ctx, memory, EINVAL)
    } else {
        let text = counted_units(memory, arg(0), arg(1), wide);
        if text.len() as u64 >= arg(1) {
            // (No NUL in the buffer's size.)
            write_units(memory, arg(0), &[], wide, true);
            invalid::refused(ctx, memory, EINVAL)
        } else {
            write_units(memory, arg(0), &changed(&text, lower, page, wide), wide, false);
            0
        }
    };
    Some(ApiOutcome::wide(value, count))
}
