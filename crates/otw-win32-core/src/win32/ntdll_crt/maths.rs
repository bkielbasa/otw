//! NTDLL's maths functions (#2489), and the 32-bit names a compiler calls
//! by itself for them: `_CIpow` (the numbers from the x87 stack, put by
//! the import's machine code where `pow` has them) and
//! `_libm_sse2_sin_precise` (in XMM0 and out of it). A number the
//! function is not defined for sets NTDLL's `errno` to EDOM, a result
//! that is infinite to ERANGE; one too small to tell from 0 sets none.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

const EDOM: u32 = 33;
const ERANGE: u32 = 34;

/// Where the function finds its numbers and leaves its answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Way {
    /// As the program's width passes a `double`.
    Usual,
    /// In XMM registers in a 32-bit program too.
    Registers,
}

/// The maths function behind `name`.
pub(super) fn function(name: &str) -> Option<(&str, Way)> {
    let helper = name.strip_prefix("_libm_sse2_").and_then(|rest| rest.strip_suffix("_precise"));
    let (base, way) = match (helper, name.strip_prefix("_CI")) {
        (Some(base), _) => (base, Way::Registers),
        (_, Some(base)) => (base, Way::Usual),
        _ => (name, Way::Usual),
    };
    numbers(base).map(|_| (base, way))
}

/// How many numbers it takes.
pub(super) fn numbers(base: &str) -> Option<usize> {
    match base {
        "atan" | "ceil" | "cos" | "fabs" | "floor" | "log" | "sin" | "sqrt" | "tan" => Some(1),
        "atan2" | "pow" => Some(2),
        _ => None,
    }
}

/// The function's value, and the `errno` it sets.
pub(super) fn value(base: &str, x: f64, y: f64) -> Option<(f64, Option<u32>)> {
    let value = match base {
        "atan" => x.atan(),
        "ceil" => x.ceil(),
        "cos" => x.cos(),
        "fabs" => x.abs(),
        "floor" => x.floor(),
        "log" => x.ln(),
        "sin" => x.sin(),
        "sqrt" => x.sqrt(),
        "tan" => x.tan(),
        "atan2" => x.atan2(y),
        "pow" => x.powf(y),
        _ => return None,
    };
    let two = numbers(base) == Some(2);
    let error = if value.is_nan() && !x.is_nan() && !(two && y.is_nan()) {
        Some(EDOM)
    } else if value.is_infinite() && x.is_finite() && !(two && y.is_infinite()) {
        Some(ERANGE)
    } else {
        None
    };
    Some((value, error))
}
