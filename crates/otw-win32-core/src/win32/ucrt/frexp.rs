//! `frexp` and `ldexp` worked out from the double's bits (#2176).
//!
//! Both are exact in C (no rounding, except where `ldexp` lands among
//! the subnormal numbers). OTW used to compute them through `log2` and
//! `2^e`, which overflows to infinity for numbers near `DBL_MAX`: `frexp`
//! of GLib's `G_MAXDOUBLE` gave a mantissa of 0, and GLib's own printf
//! (gnulib's, behind `g_ascii_dtostr`), which splits the number with
//! `frexp`, set out to print a number with a wrong exponent: GIMP 3.2's
//! main thread asked for 890 MB and never finished writing its
//! `pluginrc`, the first plug-in argument with a double range.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

const EXPONENT: u64 = 0x7ff << 52;

/// 2^k for k in -1022..=1023 (a normal double, exact).
fn pow2(k: i32) -> f64 {
    debug_assert!((-1022..=1023).contains(&k));
    f64::from_bits(((k + 1023) as u64) << 52)
}

/// `m` (in [0.5, 1) or (-1, -0.5]) times 2^t, for t in -1021..=1024: the
/// exponent field set, exact.
fn with_exponent(m: f64, t: i32) -> f64 {
    f64::from_bits((m.to_bits() & !EXPONENT) | (((t + 1022) as u64) << 52))
}

/// `frexp(v)`: (m, e) with v = m * 2^e and |m| in [0.5, 1); zero, an
/// infinity and NaN come back as they are with an exponent of 0.
pub(crate) fn frexp(v: f64) -> (f64, i32) {
    if v == 0.0 || !v.is_finite() {
        return (v, 0);
    }
    let bits = v.to_bits();
    let field = ((bits & EXPONENT) >> 52) as i32;
    if field == 0 {
        // Subnormal: made normal first (exactly) by 2^54.
        let (m, e) = frexp(v * pow2(54));
        return (m, e - 54);
    }
    (f64::from_bits((bits & !EXPONENT) | (1022 << 52)), field - 1022)
}

/// `ldexp(v, n)`: v * 2^n, rounded once (to nearest even) where it lands
/// among the subnormal numbers, an infinity of v's sign past `DBL_MAX`,
/// a zero of v's sign below half the smallest subnormal.
pub(crate) fn ldexp(v: f64, n: i32) -> f64 {
    if v == 0.0 || !v.is_finite() || n == 0 {
        return v;
    }
    let (m, e) = frexp(v);
    let t = e.saturating_add(n);
    if t > 1024 {
        return f64::INFINITY.copysign(v);
    }
    if t >= -1021 {
        return with_exponent(m, t);
    }
    if t < -1100 {
        return 0.0f64.copysign(v);
    }
    // Normal at 2^100 times the result, then one multiplication (one
    // rounding) brings it down.
    with_exponent(m, t + 100) * pow2(-100)
}
