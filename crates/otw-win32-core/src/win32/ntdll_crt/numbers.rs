//! NTDLL's `atoi` and its kin, and `strtol` and `strtoul` (#2489). The
//! first ones keep the low 32 bits of a number that does not fit
//! (99999999999 is 1215752191), where a C runtime's answer the nearest
//! `int`; the others answer the nearest one and set ERANGE. NULL is 0.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ucrt, GuestMemory, GuestMemoryAt};

pub(super) fn arg_count(name: &str) -> Option<usize> {
    match name {
        "atoi" | "atol" | "_wtoi" | "_wtol" => Some(1),
        "strtol" | "strtoul" => Some(3),
        _ => None,
    }
}

/// The function's answer, and the `errno` it sets.
pub(super) fn call(memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<(u64, Option<u32>)> {
    arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    if arg(0) == 0 {
        return Some((0, None));
    }
    let whole = name.starts_with("strto");
    let text = ucrt::counted_units(memory, arg(0), u64::MAX, name.starts_with("_w"));
    let (value, negative, used, overflow) = ucrt::parse_integer(&text, if whole { arg(2) as u32 } else { 10 });
    if whole && arg(1) != 0 {
        let _ = memory.write_ptr_at(arg(1), arg(0) + used as u64);
    }
    let signed = |value: u64| if negative { value.wrapping_neg() } else { value } as u32 as i32;
    let most = match (name, negative) {
        ("strtoul", _) => u64::from(u32::MAX),
        (_, true) => 1 << 31,
        _ => (1 << 31) - 1,
    };
    let (answer, error) = if whole && (overflow || value > most) {
        (if name == "strtoul" { -1 } else { signed(most) }, Some(ucrt::ERANGE))
    } else {
        (signed(value), None)
    };
    Some((answer as i64 as u64, error))
}
