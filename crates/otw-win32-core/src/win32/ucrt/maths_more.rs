//! More of the maths functions (#2256, #2257), as documented and as
//! Windows answered `crt2256.c` (testdata/crt2256-windows.txt):
//!
//! - `fdim(x, y)`: `x - y`, or 0 when `x` is no larger.
//! - `tgamma(x)`: a negative whole number is EDOM and NaN, 0 and a result
//!   too large ERANGE and infinity.
//! - `remquo(x, y, &quotient)`: `x` less the whole multiple of `y` nearest
//!   to it (the even one of two as near), and which multiple that is, its
//!   low 30 bits with its sign. A `y` of 0 and an infinite `x` are EDOM.
//! - `scalbln(x, n)` is `ldexp` with a `long`; `logbf` and `_logbf` are
//!   `logb` and `_logb` of a `float`; `nexttowardf(x, y)` the next `float`
//!   after `x` towards a `double`.
//! - `_chgsign`, `_finitef`, `_fpclassf`; `_cabs(z)`, whose structure of
//!   two doubles a 64-bit program passes by its address.
//!
//! The `long double` forms (`fdiml`, `truncl`) are the `double` ones
//! (`alias`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const EDOM: u32 = 33;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "tgamma" | "tgammaf" | "logbf" | "_logbf" | "_chgsign" | "_chgsignf" | "_finitef" | "_fpclassf" | "_cabs" => 1,
        "fdim" | "fdimf" | "scalbln" | "scalblnf" | "_scalbf" | "nexttowardf" => 2,
        "remquo" | "remquof" => 3,
        _ => return None,
    })
}

/// The arguments of one of these as a 32-bit program passes them, and
/// its result (`x86::signature`).
pub(super) fn signature_x86(name: &str) -> Option<(&'static str, x86::Returns)> {
    use x86::Returns::{Double, Float, Int};
    Some(match name {
        "tgamma" | "_chgsign" => ("d", Double),
        "tgammaf" | "logbf" | "_logbf" | "_chgsignf" => ("f", Float),
        "_finitef" | "_fpclassf" => ("f", Int),
        "fdim" | "_cabs" => ("dd", Double),
        "fdimf" => ("ff", Float),
        "scalbln" => ("di", Double),
        "scalblnf" | "_scalbf" => ("fi", Float),
        "nexttowardf" => ("fd", Float),
        "remquo" => ("ddi", Double),
        "remquof" => ("ffi", Float),
        _ => return None,
    })
}

/// The gamma function, and the errno it sets.
pub(super) fn tgamma(x: f64) -> (f64, Option<u32>) {
    if x.is_nan() || x == f64::INFINITY {
        return (x, None);
    }
    if x == 0.0 {
        return (f64::INFINITY.copysign(x), Some(ERANGE));
    }
    if x < 0.0 && x == x.trunc() {
        return (f64::NAN, Some(EDOM));
    }
    if x > 171.7 {
        return (f64::INFINITY, Some(ERANGE));
    }
    if x == x.trunc() {
        // (A factorial, exact as far as a double is.)
        return ((2..x as u32).fold(1.0, |product, factor| product * f64::from(factor)), None);
    }
    if x < 0.5 {
        // (The reflection formula.)
        let sine = (std::f64::consts::PI * (x % 2.0)).sin();
        return (std::f64::consts::PI / (sine * tgamma(1.0 - x).0), None);
    }
    // Lanczos' approximation, the power in two halves so that it does
    // not overflow before the result does.
    const G: [f64; 9] = [
        0.999_999_999_999_809_9, 676.5203681218851, -1259.1392167224028, 771.323_428_777_653_1, -176.615_029_162_140_6,
        12.507343278686905, -0.13857109526572012, 9.984_369_578_019_572e-6, 1.5056327351493116e-7,
    ];
    let x = x - 1.0;
    let t = x + 7.5;
    let sum = (1u32..).zip(&G[1..]).fold(G[0], |sum, (i, g)| sum + g / (x + f64::from(i)));
    let half = t.powf((x + 0.5) / 2.0);
    let value = (2.0 * std::f64::consts::PI).sqrt() * half * (-t).exp() * half * sum;
    (value, value.is_infinite().then_some(ERANGE))
}

/// `remquo`: the remainder and the multiple's low bits; None: EDOM.
pub(super) fn remquo(x: f64, y: f64) -> Option<(f64, i32)> {
    if x.is_nan() || y.is_nan() {
        return Some((x + y, 0));
    }
    if x.is_infinite() || y == 0.0 {
        return None;
    }
    if y.is_infinite() {
        return Some((x, 0));
    }
    let size = y.abs();
    // (What is left of a multiple of 2^30 times `y`: every step exact.)
    let modulus = size * f64::from(1u32 << 30);
    let left = if modulus.is_finite() { x.abs() % modulus } else { x.abs() };
    let mut rest = left % size;
    let mut multiple = ((left - rest) / size).round() as u32;
    let over = size - rest;
    if rest > over || (rest == over && multiple % 2 == 1) {
        rest -= size;
        multiple += 1;
    }
    let low = (multiple & 0x3FFF_FFFF) as i32;
    Some((if x.is_sign_negative() { -rest } else { rest }, if x.is_sign_negative() == y.is_sign_negative() { low } else { -low }))
}

/// The `float` after `x` towards `y`.
pub(super) fn next_towards(x: f32, y: f64) -> f32 {
    let from = f64::from(x);
    if x.is_nan() || y.is_nan() {
        f32::NAN
    } else if from == y {
        y as f32
    } else if x == 0.0 {
        f32::from_bits(1).copysign(y as f32)
    } else {
        let bits = x.to_bits();
        f32::from_bits(if (y > from) == (x > 0.0) { bits + 1 } else { bits - 1 })
    }
}

/// `_fpclassf`: the _FPCLASS_* bit of `value`.
fn class(value: f32) -> u64 {
    let negative = value.is_sign_negative();
    match value.classify() {
        std::num::FpCategory::Nan => 2,
        std::num::FpCategory::Infinite => if negative { 4 } else { 0x200 },
        std::num::FpCategory::Normal => if negative { 8 } else { 0x100 },
        std::num::FpCategory::Subnormal => if negative { 0x10 } else { 0x80 },
        std::num::FpCategory::Zero => if negative { 0x20 } else { 0x40 },
    }
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    // (An integer after floating-point arguments: in the register of its
    // place on x64, in the first integer one on ARM64.)
    let integer = |memory: &dyn GuestMemory, place: usize| a.get(if memory.is_arm64() { 0 } else { place }).copied().unwrap_or(0);
    let single = signature_x86(name).is_some_and(|(params, _)| params.starts_with('f'));
    if let "_finitef" | "_fpclassf" = name {
        let value = f32_arg(memory, 0);
        return Some(ApiOutcome::wide(if name == "_finitef" { value.is_finite().into() } else { class(value) }, count));
    }
    if name == "_cabs" {
        let (x, y) = match a.first() {
            Some(&z) if memory.ptr_size() == 8 && !memory.is_arm64() => {
                let mut part = |at: u64| f64::from_bits(memory.read_u64_at(at).unwrap_or(0));
                (part(z), part(z + 8))
            }
            _ => (f64_arg(memory, 0), f64_arg(memory, 1)),
        };
        memory.set_xmm0(x.hypot(y).to_bits());
        return Some(ApiOutcome::wide(0, count));
    }
    let number = |memory: &mut dyn GuestMemory, place: usize| if single { f64::from(f32_arg(memory, place)) } else { f64_arg(memory, place) };
    let x = number(memory, 0);
    let (value, error) = match name.trim_end_matches('f') {
        "_chgsign" => (-x, None),
        "tgamma" => tgamma(x),
        "logb" | "_logb" => bounded::exponent(x, !name.starts_with('_')),
        "scalbln" | "_scalb" => {
            let exponent = integer(memory, 1) as u32 as i32;
            (frexp::ldexp(x, exponent), None)
        }
        "nexttoward" => (next_towards(x as f32, f64_arg(memory, 1)).into(), None),
        "fdim" => {
            let y = number(memory, 1);
            let value = if x <= y { 0.0 } else { x - y };
            (value, (value.is_infinite() && x.is_finite() && y.is_finite()).then_some(ERANGE))
        }
        _ => {
            let y = number(memory, 1);
            let (value, multiple, error) = match remquo(x, y) {
                Some((value, multiple)) => (value, multiple, None),
                None => (f64::NAN, 0, Some(EDOM)),
            };
            let at = integer(memory, 2);
            if at != 0 {
                let _ = memory.write_u32_at(at, multiple as u32);
            }
            (value, error)
        }
    };
    let error = if single && (value as f32).is_infinite() && value.is_finite() { Some(ERANGE) } else { error };
    if let Some(error) = error {
        set_errno(ctx, memory, error);
    }
    memory.set_xmm0(if single { u64::from((value as f32).to_bits()) } else { value.to_bits() });
    Some(ApiOutcome::wide(0, count))
}
