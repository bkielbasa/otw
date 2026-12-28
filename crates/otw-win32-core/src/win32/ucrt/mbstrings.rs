//! The multibyte string functions #2480 added and the bounded moves, as
//! Windows answered `inv2424.c` and `crt2480.c`
//! (testdata/inv2424-windows.txt, crt2480-windows.txt):
//!
//! - `_mbscpy_s`, `_mbscat_s` and `_mbsnbcat_s` are `strcpy_s`,
//!   `strcat_s` and `strncat_s` (a count of bytes), with their refusals.
//! - `_mbsicmp(a, b)`, `_mbsnicmp(a, b, characters)` and `_mbsicoll`
//!   compare without case, A-Z as a-z, and answer the first two
//!   characters that differ, one less the other ("ab" against "abc" is
//!   -99); a 32-bit program's `_mbsnicmp` answers -1, 0 or 1. A NULL
//!   string is EINVAL through the invalid-parameter handler and
//!   `_NLSCMPERROR` (INT_MAX); a count of 0 answers 0 before the strings
//!   are looked at.
//! - `_mbsnbcmp(a, b, bytes)` compares at most that many bytes, with
//!   case: -1, 0 or 1. It reads a NULL string (an access violation on
//!   Windows; 0 here).
//! - `memmove_s(to, size, from, count)` and `wmemmove_s` (units): 0. A
//!   count of 0 is 0 whatever the pointers are; a NULL pointer is EINVAL
//!   and a count above `size` ERANGE, both through the handler, the
//!   destination as it was.
//!
//! A character of `_setmbcp`'s code page that takes two bytes is compared
//! as one, by its two bytes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const NLSCMPERROR: u64 = 0x7FFF_FFFF;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_mbsicmp" | "_mbsicoll" => 2,
        "_mbscpy_s" | "_mbscat_s" | "_mbsnbcmp" | "_mbsnicmp" => 3,
        "_mbsnbcat_s" | "memmove_s" | "wmemmove_s" => 4,
        _ => return None,
    })
}

/// The characters of `text` in `page`, each as one value: a byte, or a
/// lead byte and the one after it; A-Z as a-z for `fold`.
pub(super) fn characters(page: u32, text: &[u8], fold: bool) -> Vec<u16> {
    mbcs::characters(page, text)
        .into_iter()
        .map(|(at, length)| match length {
            2 => u16::from(text[at]) << 8 | u16::from(text[at + 1]),
            _ if fold => u16::from(text[at].to_ascii_lowercase()),
            _ => u16::from(text[at]),
        })
        .collect()
}

/// How `a` and `b` compare, as a C `int`: the first characters that
/// differ, one less the other (a string's end is 0); only its sign (-1,
/// 0 or 1) for `sign`.
pub(super) fn order(a: &[u16], b: &[u16], sign: bool) -> u64 {
    let at = |text: &[u16], index: usize| i32::from(text.get(index).copied().unwrap_or(0));
    let difference = (0..a.len().max(b.len())).map(|index| at(a, index) - at(b, index)).find(|&d| d != 0).unwrap_or(0);
    u64::from((if sign { difference.signum() } else { difference }) as u32)
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let again = |memory: &mut dyn GuestMemory, name: &str| super::call(ctx, memory, name, a).map(|o| ApiOutcome { arg_count: count, ..o });
    let page = mbcs::current(ctx);
    let value = match name {
        "_mbscpy_s" => return again(memory, "strcpy_s"),
        "_mbscat_s" => return again(memory, "strcat_s"),
        "_mbsnbcat_s" => {
            // (Nothing to add is 0 whatever the source; a destination
            // with no end in its size is EINVAL, emptied.)
            let (to, room) = (arg(0), arg(1).min(0x1000_0000) as usize);
            if to != 0 && room != 0 && arg(3) == 0 && arg(2) == 0 {
                return Some(ApiOutcome::wide(0, count));
            }
            if to != 0 && room != 0 && arg(2) != 0 && !memory.read_bytes_at(to, room).unwrap_or_default().contains(&0) {
                let _ = memory.write_bytes_at(to, &[0]);
                invalid::parameter(ctx, memory, EINVAL);
                return Some(ApiOutcome::wide(u64::from(EINVAL), count));
            }
            return again(memory, "strncat_s");
        }
        "_mbsicmp" | "_mbsicoll" | "_mbsnicmp" => {
            let most = if name == "_mbsnicmp" { arg(2) as usize } else { usize::MAX };
            if most == 0 {
                0
            } else if arg(0) == 0 || arg(1) == 0 {
                invalid::parameter(ctx, memory, EINVAL);
                NLSCMPERROR
            } else {
                let mut x = characters(page, &cstr(memory, arg(0)), true);
                let mut y = characters(page, &cstr(memory, arg(1)), true);
                x.truncate(most);
                y.truncate(most);
                // (Only a 32-bit `_mbsnicmp` answers the sign.)
                order(&x, &y, name == "_mbsnicmp" && memory.ptr_size() == 4)
            }
        }
        "_mbsnbcmp" => {
            if arg(2) == 0 || arg(0) == 0 || arg(1) == 0 {
                0
            } else {
                let most = arg(2);
                let x: Vec<u16> = counted_units(memory, arg(0), most, false);
                let y: Vec<u16> = counted_units(memory, arg(1), most, false);
                let bytes = |units: Vec<u16>| units.into_iter().map(|unit| unit as u8).collect::<Vec<u8>>();
                order(&characters(page, &bytes(x), false), &characters(page, &bytes(y), false), true)
            }
        }
        _ => {
            // memmove_s and wmemmove_s: (to, size, from, count).
            let unit = if name == "wmemmove_s" { 2 } else { 1 };
            if arg(3) == 0 {
                0
            } else if arg(0) == 0 || arg(2) == 0 {
                invalid::refused(ctx, memory, EINVAL)
            } else if arg(1) < arg(3) {
                invalid::refused(ctx, memory, ERANGE)
            } else {
                let length = usize::try_from(arg(3).saturating_mul(unit)).unwrap_or(0);
                let bytes = memory.read_bytes_at(arg(2), length).unwrap_or_default();
                let _ = memory.write_bytes_at(arg(0), &bytes);
                0
            }
        }
    };
    Some(ApiOutcome::wide(value, count))
}
