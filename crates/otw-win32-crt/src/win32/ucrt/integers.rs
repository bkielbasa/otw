//! Integers (#2256, #2257), as documented and as Windows answered
//! `crt2256.c` (testdata/crt2256-windows.txt):
//!
//! - `labs`, `_abs64`, `imaxabs`; `ldiv`, whose quotient and remainder
//!   are one 64-bit result.
//! - `_rotr`, `_lrotl`, `_lrotr`, `_rotl64`, `_rotr64`: the count is taken
//!   within the value's width. `_byteswap_ushort`, `_byteswap_ulong`,
//!   `_byteswap_uint64`.
//! - `atoll`, `_wtoll`, `strtoimax`, `strtoumax`, `wcstoimax` and
//!   `wcstoumax` are `strtoll` and its kin, in base 10 with no end asked
//!   for in the first two; a NULL string of these is EINVAL through the
//!   handler and 0.
//! - `strtold` and `wcstold` are `strtod` and `wcstod`: a `long double`
//!   is a `double` to Microsoft's compiler.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "labs" | "_abs64" | "imaxabs" | "_byteswap_ushort" | "_byteswap_ulong" | "_byteswap_uint64" | "atoll" | "_wtoll" => 1,
        "ldiv" | "_rotr" | "_lrotl" | "_lrotr" | "_rotl64" | "_rotr64" | "strtold" | "wcstold" => 2,
        "strtoimax" | "strtoumax" | "wcstoimax" | "wcstoumax" => 3,
        _ => return None,
    })
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let (value, turn) = (arg(0) as u32, arg(1) as u32);
    let again = |memory: &mut dyn GuestMemory, function: &str, args: &[u64]| {
        super::call(ctx, memory, function, args).map(|outcome| ApiOutcome { arg_count: count, ..outcome })
    };
    let result = match name {
        "labs" => u64::from((value as i32).unsigned_abs()),
        "_abs64" | "imaxabs" => (arg(0) as i64).unsigned_abs(),
        "ldiv" => {
            let (n, d) = (value as i32, turn as i32);
            if d == 0 {
                0
            } else {
                u64::from(n.wrapping_div(d) as u32) | u64::from(n.wrapping_rem(d) as u32) << 32
            }
        }
        "_rotr" | "_lrotr" => u64::from(value.rotate_right(turn & 31)),
        "_lrotl" => u64::from(value.rotate_left(turn & 31)),
        "_rotl64" => arg(0).rotate_left(turn & 63),
        "_rotr64" => arg(0).rotate_right(turn & 63),
        "_byteswap_ushort" => u64::from((value as u16).swap_bytes()),
        "_byteswap_ulong" => u64::from(value.swap_bytes()),
        "_byteswap_uint64" => arg(0).swap_bytes(),
        "atoll" => return again(memory, "_atoi64", a),
        "_wtoll" => return again(memory, "_wtoi64", a),
        "strtoimax" => return again(memory, "strtoll", a),
        "strtoumax" => return again(memory, "strtoull", a),
        "wcstoimax" => return again(memory, "wcstoll", a),
        "wcstoumax" => return again(memory, "wcstoull", a),
        "strtold" => return again(memory, "strtod", a),
        _ => return again(memory, "wcstod", a),
    };
    Some(ApiOutcome::wide(result, count))
}
