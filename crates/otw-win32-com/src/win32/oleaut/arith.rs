//! DECIMAL, CURRENCY and DOUBLE arithmetic: VarDecAdd, VarDecSub,
//! VarDecMul, VarDecDiv, VarDecAbs, VarDecFix, VarDecInt, VarDecNeg,
//! VarDecRound, VarDecCmp, VarDecCmpR8, the VarCy* family, VarR8Round,
//! VarR8Pow and VarR4CmpR8, as measured on Windows (sa1609.c round ar1633,
//! #1633).
//!
//! What Windows does: results are exact when they fit, else rounded half
//! to even to the most places that fit 96 bits (DISP_E_OVERFLOW when not
//! even the units do); a sum keeps the larger scale, a product the sum of
//! the scales (at most 28), a quotient the smallest scale at or above the
//! difference of the scales that holds it exactly, else as many places as
//! fit; DISP_E_DIVBYZERO for a zero divisor. 32- and 64-bit oleaut32
//! differ in the sign of a zero sum (the second operand's in a 32-bit
//! process, the first one's in a 64-bit one) and in a quotient's trailing
//! zeros (a 64-bit process drops them all, a 32-bit one only those of an
//! inexact quotient).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::cmp::Ordering;

use super::convert;
use super::number::round_div;
use super::value::*;
use super::wide::U256;

pub const DISP_E_DIVBYZERO: u32 = 0x8002_0012;

/// VARCMP_LT, VARCMP_EQ and VARCMP_GT.
pub fn varcmp(ordering: Ordering) -> u32 {
    match ordering {
        Ordering::Less => 0,
        Ordering::Equal => 1,
        Ordering::Greater => 2,
    }
}

/// `mantissa / 10^scale` rounded half to even to the most places (at most
/// 28) whose mantissa fits 96 bits (None: not even the units fit).
fn fit(mantissa: U256, scale: u32) -> Option<(u128, u32)> {
    let mut drop = scale.saturating_sub(28);
    loop {
        let (q, half, _) = mantissa.div_pow10(drop);
        let up = half == Ordering::Greater || half == Ordering::Equal && q.0[0] & 1 == 1;
        let q = if up { q.add(U256::from_u128(1)) } else { q };
        if let Some(v) = q.to_u128().filter(|&v| v <= DEC_MAX) {
            return Some((v, scale - drop));
        }
        if drop >= scale {
            return None;
        }
        drop += 1;
    }
}

fn dec(negative: bool, scale: u32, mantissa: u128) -> Decimal {
    Decimal { negative, scale: scale as u8, mantissa }
}

/// VarDecAdd (VarDecSub is `b` negated first). `wide`: a 64-bit process.
pub fn dec_add(a: Decimal, b: Decimal, wide: bool) -> Result<Decimal, u32> {
    let scale = u32::from(a.scale.max(b.scale));
    // At most 96 bits times 10^28: well inside 256.
    let x = U256::from_u128(a.mantissa).mul_pow10(scale - u32::from(a.scale)).unwrap_or_default();
    let y = U256::from_u128(b.mantissa).mul_pow10(scale - u32::from(b.scale)).unwrap_or_default();
    let (sum, negative) = if a.negative == b.negative {
        (x.add(y), a.negative)
    } else if x.cmp(y) != Ordering::Less {
        let d = x.sub(y);
        // A zero difference has the second operand's sign in 32-bit
        // oleaut32, the first one's in 64-bit.
        let negative = if d.is_zero() && !wide { b.negative } else { a.negative };
        (d, negative)
    } else {
        (y.sub(x), b.negative)
    };
    let (mantissa, scale) = fit(sum, scale).ok_or(DISP_E_OVERFLOW)?;
    Ok(dec(negative, scale, mantissa))
}

pub fn dec_neg(a: Decimal) -> Decimal {
    Decimal { negative: !a.negative, ..a }
}

/// VarDecMul: the exact product at the sum of the scales, rounded to fit.
/// A zero from operands of more than 32 bits is a plain 0; two of 32 bits
/// whose scales add up past 47 give a plain 0 too.
pub fn dec_mul(a: Decimal, b: Decimal) -> Result<Decimal, u32> {
    let negative = a.negative != b.negative;
    let small = a.mantissa >> 32 == 0 && b.mantissa >> 32 == 0;
    let product = U256::mul(a.mantissa, b.mantissa);
    let scale = u32::from(a.scale) + u32::from(b.scale);
    if !small && product.is_zero() || small && scale >= 28 + 20 {
        return Ok(Decimal::default());
    }
    let (mantissa, scale) = fit(product, scale).ok_or(DISP_E_OVERFLOW)?;
    Ok(dec(negative, scale, mantissa))
}

/// VarDecDiv.
pub fn dec_div(a: Decimal, b: Decimal, wide: bool) -> Result<Decimal, u32> {
    if b.mantissa == 0 {
        return Err(DISP_E_DIVBYZERO);
    }
    let negative = a.negative != b.negative;
    let d = b.mantissa;
    let (mut q, mut r) = (a.mantissa / d, a.mantissa % d);
    let mut scale = i32::from(a.scale) - i32::from(b.scale);
    // One more digit of the quotient (`r` below `d`, so `r * 10` fits).
    let digit = |q: &mut u128, r: &mut u128| {
        *r *= 10;
        *q = *q * 10 + *r / d;
        *r %= d;
    };
    while scale < 0 {
        digit(&mut q, &mut r);
        scale += 1;
        if q > DEC_MAX {
            return Err(DISP_E_OVERFLOW);
        }
    }
    while r != 0 && scale < 28 && q * 10 + 9 <= DEC_MAX {
        digit(&mut q, &mut r);
        scale += 1;
    }
    let mut scale = scale as u32;
    let strip = |q: &mut u128, scale: &mut u32| {
        while *scale > 0 && *q % 10 == 0 {
            *q /= 10;
            *scale -= 1;
        }
    };
    if r != 0 {
        if 2 * r > d || 2 * r == d && q % 2 == 1 {
            q += 1;
        }
        if q > DEC_MAX {
            if scale == 0 {
                return Err(DISP_E_OVERFLOW);
            }
            q = round_div(q, 10);
            scale -= 1;
        }
        strip(&mut q, &mut scale);
    }
    if wide {
        strip(&mut q, &mut scale);
    }
    Ok(dec(negative, scale, q))
}

/// VarDecCmp: by value (0 and -0 are equal).
pub fn dec_cmp(a: Decimal, b: Decimal) -> u32 {
    let (za, zb) = (a.mantissa == 0, b.mantissa == 0);
    if za && zb {
        return varcmp(Ordering::Equal);
    }
    let sign = |d: Decimal, zero: bool| if zero { 0 } else if d.negative { -1 } else { 1 };
    let (sa, sb) = (sign(a, za), sign(b, zb));
    if sa != sb {
        return varcmp(sa.cmp(&sb));
    }
    let scale = u32::from(a.scale.max(b.scale));
    let x = U256::from_u128(a.mantissa).mul_pow10(scale - u32::from(a.scale)).unwrap_or_default();
    let y = U256::from_u128(b.mantissa).mul_pow10(scale - u32::from(b.scale)).unwrap_or_default();
    let ordering = x.cmp(y);
    varcmp(if sa < 0 { ordering.reverse() } else { ordering })
}

/// VarDecCmpR8: `b` as VarDecFromR8 makes it; VARCMP_LT when it makes
/// none (2^96 and beyond, before rounding to 15 digits).
pub fn dec_cmp_r8(a: Decimal, b: f64) -> u32 {
    if b.abs() >= 79_228_162_514_264_337_593_543_950_336.0 {
        return varcmp(Ordering::Less);
    }
    match convert::dec_from_float(b, 15) {
        Some(d) => dec_cmp(a, d),
        None => varcmp(Ordering::Less),
    }
}

fn dec_whole(a: Decimal, floor: bool) -> Decimal {
    if a.scale == 0 {
        return a;
    }
    let p = 10u128.pow(u32::from(a.scale).min(38));
    let (mut q, r) = (a.mantissa / p, a.mantissa % p);
    if floor && a.negative && r != 0 {
        q += 1;
    }
    dec(a.negative, 0, q)
}

/// VarDecFix: the fraction dropped (the sign kept: -0.5 is -0).
pub fn dec_fix(a: Decimal) -> Decimal {
    dec_whole(a, false)
}

/// VarDecInt: rounded down.
pub fn dec_int(a: Decimal) -> Decimal {
    dec_whole(a, true)
}

/// VarDecRound: to `places` decimals half to even (E_INVALIDARG below 0).
pub fn dec_round(a: Decimal, places: i32) -> Result<Decimal, u32> {
    if places < 0 {
        return Err(E_INVALIDARG);
    }
    let places = places as u32;
    if u32::from(a.scale) <= places {
        return Ok(a);
    }
    let q = round_div(a.mantissa, 10u128.pow(u32::from(a.scale) - places));
    Ok(dec(a.negative, places, q))
}

// ---- CURRENCY: 64-bit integers of ten-thousandths ---------------------

fn cy(v: i128) -> Result<i64, u32> {
    i64::try_from(v).map_err(|_| DISP_E_OVERFLOW)
}

/// `n / d` rounded half to even (`d` above 0).
fn round_div_signed(n: i128, d: i128) -> i128 {
    let q = round_div(n.unsigned_abs(), d as u128) as i128;
    if n < 0 {
        -q
    } else {
        q
    }
}

pub fn cy_mul(a: i64, b: i64) -> Result<i64, u32> {
    cy(round_div_signed(i128::from(a) * i128::from(b), 10000))
}

/// VarCyMulI8: the product's magnitude at most 2^63 - 1 (so never the
/// smallest CURRENCY).
pub fn cy_mul_i8(a: i64, b: i64) -> Result<i64, u32> {
    let p = i128::from(a) * i128::from(b);
    if p.unsigned_abs() > i64::MAX as u128 {
        return Err(DISP_E_OVERFLOW);
    }
    cy(p)
}

/// VarCyRound: to `places` decimals (0-4) half to even.
pub fn cy_round(a: i64, places: i32) -> Result<i64, u32> {
    if places < 0 {
        return Err(E_INVALIDARG);
    }
    if places >= 4 {
        return Ok(a);
    }
    let d = 10i128.pow(4 - places as u32);
    cy(round_div_signed(i128::from(a), d) * d)
}

/// VarCyCmpR8: `b` as VarCyFromR8 makes it; VARCMP_LT when it makes none.
pub fn cy_cmp_r8(a: i64, b: f64) -> u32 {
    match convert::scaled_f64(b, 4).and_then(|v| i64::try_from(v).ok()) {
        Some(c) => varcmp(a.cmp(&c)),
        None => varcmp(Ordering::Less),
    }
}

// ---- DOUBLE -------------------------------------------------------------

/// `v` rounded half to even, its sign kept.
fn round_even(v: f64) -> f64 {
    let a = v.abs();
    let floor = a.floor();
    let diff = a - floor;
    let odd = floor - 2.0 * (floor / 2.0).floor() == 1.0;
    let up = diff > 0.5 || diff == 0.5 && odd;
    let r = if up { floor + 1.0 } else { floor };
    if v.is_sign_negative() {
        -r
    } else {
        r
    }
}

/// VarR8Round: `x * 10^places` rounded half to even and divided back
/// (places 0-22, else E_INVALIDARG); a number whose scaled value has no
/// fraction left (2^52 and up) is as it was; a 64-bit process gives -0 as
/// 0.
pub fn r8_round(x: f64, places: i32, wide: bool) -> Result<f64, u32> {
    if !(0..=22).contains(&places) {
        return Err(E_INVALIDARG);
    }
    if wide && x == 0.0 {
        return Ok(0.0);
    }
    let scale = 10f64.powi(places);
    let v = x * scale;
    if !v.is_finite() || v.abs() >= 4_503_599_627_370_496.0 {
        return Ok(x);
    }
    Ok(round_even(v) / scale)
}

/// VarR8Pow: E_INVALIDARG for no real result (a negative base's fraction,
/// 0 to a negative power), DISP_E_OVERFLOW beyond a DOUBLE.
pub fn r8_pow(x: f64, y: f64) -> Result<f64, u32> {
    if x == 0.0 && y < 0.0 {
        return Err(E_INVALIDARG);
    }
    let r = x.powf(y);
    if r.is_nan() {
        return Err(E_INVALIDARG);
    }
    if r.is_infinite() {
        return Err(DISP_E_OVERFLOW);
    }
    Ok(r)
}

/// VarR4CmpR8: the DOUBLE rounded to a FLOAT first (1.1f equals 1.1).
pub fn r4_cmp_r8(a: f32, b: f64) -> u32 {
    varcmp(a.partial_cmp(&(b as f32)).unwrap_or(Ordering::Less))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(negative: bool, scale: u8, mantissa: u128) -> Decimal {
        Decimal { negative, scale, mantissa }
    }

    #[test]
    fn decimal_sums_round_half_to_even_and_sign_a_zero_by_process() {
        // 2.5 + -max: -79228162514264337593543950332.5 rounds to ...332.
        let r = dec_add(d(false, 1, 25), d(true, 0, DEC_MAX), false).unwrap();
        assert_eq!(r, d(true, 0, DEC_MAX - 3));
        // 1.1 - 1.1: -0.0 in a 32-bit process, 0.0 in a 64-bit one.
        assert_eq!(dec_add(d(false, 1, 11), d(true, 1, 11), false).unwrap(), d(true, 1, 0));
        assert_eq!(dec_add(d(false, 1, 11), d(true, 1, 11), true).unwrap(), d(false, 1, 0));
        assert_eq!(dec_add(d(false, 0, DEC_MAX), d(false, 1, 5), false), Err(DISP_E_OVERFLOW));
    }

    #[test]
    fn decimal_quotients_keep_the_smallest_exact_scale() {
        // 12.5 / 0.4 = 31.25; 1 / 3 to 28 places; 10.000 / 1 keeps its zeros in 32 bits only.
        assert_eq!(dec_div(d(false, 1, 125), d(false, 1, 4), false).unwrap(), d(false, 2, 3125));
        assert_eq!(dec_div(d(false, 0, 1), d(false, 0, 3), false).unwrap(), d(false, 28, 3_333_333_333_333_333_333_333_333_333));
        assert_eq!(dec_div(d(false, 3, 10_000), d(false, 0, 1), false).unwrap(), d(false, 3, 10_000));
        assert_eq!(dec_div(d(false, 3, 10_000), d(false, 0, 1), true).unwrap(), d(false, 0, 10));
        assert_eq!(dec_div(d(false, 0, 1), d(true, 0, 0), false), Err(DISP_E_DIVBYZERO));
    }

    #[test]
    fn currency_and_double_rounding() {
        assert_eq!(cy_round(25000, 0), Ok(20000));
        assert_eq!(cy_round(12345, 3), Ok(12340));
        assert_eq!(cy_round(1, -1), Err(E_INVALIDARG));
        assert_eq!(cy_mul_i8(1, i64::MIN), Err(DISP_E_OVERFLOW));
        // 2.45 * 10 is 24.5 in binary: 2.4.
        assert_eq!(r8_round(2.45, 1, false), Ok(2.4));
        assert_eq!(r8_round(1e300, 22, false), Ok(1e300));
        assert_eq!(r8_round(-0.0, 0, true).map(f64::to_bits), Ok(0));
        assert_eq!(r8_pow(-8.0, 1.0 / 3.0), Err(E_INVALIDARG));
        assert_eq!(r8_pow(10.0, 309.0), Err(DISP_E_OVERFLOW));
        assert_eq!(r4_cmp_r8(1.1, 1.1), 1);
    }
}
