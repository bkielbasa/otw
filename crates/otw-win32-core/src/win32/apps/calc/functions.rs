//! The scientific view's functions on the calculator's decimal numbers:
//! powers, the exponential and logarithms, the trigonometric functions in
//! degrees or radians, and factorials. Each is computed in `Dec` (series,
//! after the argument is brought into a small range with constants of 25
//! to 33 digits), good to about 17 significant digits, of which the
//! display shows 16.
//!
//! In degrees the angles people type have exact answers: the sine of 30
//! is 0.5 and of 180 is 0, the tangent of 90 is no number. In radians a
//! multiple of π/2 as close as 19 digits can say it (the π key's value)
//! counts as that multiple, so sin π is 0.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::decimal::{digits, pow10, Calc, CalcError, Dec, PRECISION};

/// How angles are measured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Angle {
    Degrees,
    Radians,
}

pub const PI: Dec = Dec { neg: false, mant: 3_141_592_653_589_793_238, exp: -18 };
pub const E: Dec = Dec { neg: false, mant: 2_718_281_828_459_045_235, exp: -18 };
const HALF_PI: Dec = Dec { neg: false, mant: 1_570_796_326_794_896_619, exp: -18 };
const LN10: Dec = Dec { neg: false, mant: 2_302_585_092_994_045_684, exp: -18 };
/// ln 10 × 10^33 and π/2 × 10^25, for bringing arguments into range.
const LN10_33: u128 = 2_302_585_092_994_045_684_017_991_454_684_364;
const HALF_PI_25: u128 = 15_707_963_267_948_966_192_313_217;

fn int(value: i64) -> Dec {
    Dec::from_int(value)
}

/// Whether a series' next term is too small to change its sum.
fn negligible(term: &Dec, sum: &Dec) -> bool {
    term.is_zero() || term.point() < sum.point() - (PRECISION as i32 + 2)
}

/// e^x.
pub fn exp(x: Dec) -> Calc<Dec> {
    if x.is_zero() {
        return Ok(Dec::ONE);
    }
    if x.point() > 5 {
        return if x.neg { Ok(Dec::ZERO) } else { Err(CalcError::Overflow) };
    }
    // x = k ln 10 + r with |r| at most half of ln 10: e^x = e^r × 10^k.
    let (k, r) = if x.abs().less_than(&Dec { neg: false, mant: 12, exp: -1 }) {
        (0, x)
    } else {
        let fixed = x.mant * pow10((x.exp + 33) as u32);
        let k = (fixed + LN10_33 / 2) / LN10_33;
        let rest = fixed as i128 - (k * LN10_33) as i128;
        let r = Dec::make((rest < 0) != x.neg, rest.unsigned_abs(), -33)?;
        (if x.neg { -(k as i32) } else { k as i32 }, r)
    };
    let (mut sum, mut term) = (Dec::ONE, Dec::ONE);
    for n in 1..100 {
        term = term.mul(r)?.div(int(n))?;
        if negligible(&term, &sum) {
            break;
        }
        sum = sum.add(term)?;
    }
    Dec::make(sum.neg, sum.mant, sum.exp + k)
}

/// The natural logarithm.
pub fn ln(x: Dec) -> Calc<Dec> {
    if x.neg || x.is_zero() {
        return Err(CalcError::Invalid);
    }
    // x = f × 10^p with f between 1/√10 and √10: ln x = p ln 10 + ln f.
    let mut f = Dec { neg: false, mant: x.mant, exp: -(digits(x.mant) as i32) };
    let mut p = x.point();
    if f.less_than(&Dec { neg: false, mant: 3_162_277_660_168_379_332, exp: -19 }) {
        f.exp += 1;
        p -= 1;
    }
    // ln f = 2 (z + z³/3 + z⁵/5 + ...), z = (f - 1) / (f + 1).
    let z = f.sub(Dec::ONE)?.div(f.add(Dec::ONE)?)?;
    let z2 = z.mul(z)?;
    let (mut sum, mut power) = (z, z);
    for n in (3..400).step_by(2) {
        power = power.mul(z2)?;
        let term = power.div(int(n))?;
        if negligible(&term, &sum) {
            break;
        }
        sum = sum.add(term)?;
    }
    int(i64::from(p)).mul(LN10)?.add(sum.mul(int(2))?)
}

/// The logarithm to base 10: a power of ten's is exact.
pub fn log10(x: Dec) -> Calc<Dec> {
    if !x.neg && x.mant == 1 {
        return Ok(int(i64::from(x.exp)));
    }
    ln(x)?.div(LN10)
}

/// x to a whole power from 0, by squaring.
fn whole_power(x: Dec, n: u64) -> Calc<Dec> {
    let (mut result, mut square, mut left) = (Dec::ONE, x, n);
    while left > 0 {
        if left & 1 == 1 {
            result = result.mul(square)?;
        }
        left >>= 1;
        if left > 0 {
            square = square.mul(square)?;
        }
    }
    Ok(result)
}

/// x^y: a whole power by repeated multiplication (so 2^10 is 1024 to
/// the digit, and a negative number has its whole powers); any other
/// power of a positive number by logarithms.
pub fn pow(x: Dec, y: Dec) -> Calc<Dec> {
    if let Some(n) = y.to_i64().filter(|n| n.unsigned_abs() <= 1 << 31) {
        if x.is_zero() {
            return match n {
                0 => Ok(Dec::ONE),
                n if n < 0 => Err(CalcError::DivideByZero),
                _ => Ok(Dec::ZERO),
            };
        }
        let positive = whole_power(x, n.unsigned_abs());
        if n >= 0 {
            return positive;
        }
        return match positive {
            // (One over a number too large is nothing, and over one that
            // came to nothing too large.)
            Err(CalcError::Overflow) => Ok(Dec::ZERO),
            Ok(power) if power.is_zero() => Err(CalcError::Overflow),
            Ok(power) => Dec::ONE.div(power),
            Err(error) => Err(error),
        };
    }
    if x.is_zero() {
        return if y.neg { Err(CalcError::DivideByZero) } else { Ok(Dec::ZERO) };
    }
    if x.neg {
        return Err(CalcError::Invalid);
    }
    exp(y.mul(ln(x)?)?)
}

/// n!, for a whole number from 0.
pub fn factorial(x: Dec) -> Calc<Dec> {
    let n = x.to_i64().filter(|n| *n >= 0).ok_or(CalcError::Invalid)?;
    if n > 3300 {
        return Err(CalcError::Overflow);
    }
    let mut result = Dec::ONE;
    for factor in 2..=n {
        result = result.mul(int(factor))?;
    }
    Ok(result)
}

/// An angle from 0 (not negative) as a quarter turn count (mod 4) and
/// what is left, between -π/4 and π/4, in radians.
fn reduce(x: Dec) -> Calc<(u8, Dec)> {
    if x.point() > 12 {
        // (Its digits say nothing of where in the turn it is.)
        return Err(CalcError::Invalid);
    }
    if x.less_than(&Dec { neg: false, mant: 785, exp: -3 }) {
        return Ok((0, x));
    }
    let fixed = x.mant * pow10((x.exp + 25) as u32);
    let quarters = (fixed + HALF_PI_25 / 2) / HALF_PI_25;
    let rest = fixed as i128 - (quarters * HALF_PI_25) as i128;
    // As near a multiple of π/2 as the angle's own last digit can say
    // (3π in 19 digits is off by more than one of them): it is one.
    let rest = if rest.unsigned_abs() < pow10((x.point() + 7).max(0) as u32) { 0 } else { rest };
    Ok(((quarters % 4) as u8, Dec::make(rest < 0, rest.unsigned_abs(), -25)?))
}

/// The sine (`cosine`: the cosine) of a small angle, by its series.
fn series(r: Dec, cosine: bool) -> Calc<Dec> {
    let r2 = r.mul(r)?;
    let (mut sum, mut term) = if cosine { (Dec::ONE, Dec::ONE) } else { (r, r) };
    for n in 1..60 {
        let (a, b) = if cosine { (2 * n - 1, 2 * n) } else { (2 * n, 2 * n + 1) };
        term = term.mul(r2)?.div(int(a * b))?.negated();
        if negligible(&term, &sum) {
            break;
        }
        sum = sum.add(term)?;
    }
    Ok(sum)
}

/// A number of degrees from 0 brought under 360, exactly.
fn under_360(a: Dec) -> Dec {
    if a.exp >= 0 {
        let mut scale = 1u128;
        for _ in 0..a.exp {
            scale = scale * 10 % 360;
        }
        return int(((a.mant % 360) * scale % 360) as i64);
    }
    let places = a.exp.unsigned_abs();
    if places >= PRECISION {
        return a;
    }
    let unit = pow10(places);
    Dec::make(false, (a.mant / unit % 360) * unit + a.mant % unit, a.exp).unwrap_or(Dec::ZERO)
}

/// The sine of a whole number of degrees that has an exact one.
fn exact_sine(degrees: i64) -> Option<Dec> {
    let half = Dec { neg: false, mant: 5, exp: -1 };
    Some(match degrees {
        0 | 180 => Dec::ZERO,
        30 | 150 => half,
        90 => Dec::ONE,
        210 | 330 => half.negated(),
        270 => Dec::ONE.negated(),
        _ => return None,
    })
}

/// The sine of `x` plus `quarter` quarter turns (1: the cosine).
fn sine_shifted(x: Dec, angle: Angle, quarter: u8) -> Calc<Dec> {
    // sin(-a + q) for q = 0 is -sin a; for q = 1 (the cosine) cos a.
    let a = x.abs();
    let flip = x.neg && quarter == 0;
    let radians = match angle {
        Angle::Radians => a,
        Angle::Degrees => {
            let degrees = under_360(a);
            if let Some(exact) = degrees.to_i64().and_then(|d| exact_sine((d + 90 * i64::from(quarter)) % 360)) {
                return Ok(if flip { exact.negated() } else { exact });
            }
            degrees.mul(PI)?.div(int(180))?
        }
    };
    let (quarters, rest) = reduce(radians)?;
    let value = match (quarters + quarter) % 4 {
        0 => series(rest, false)?,
        1 => series(rest, true)?,
        2 => series(rest, false)?.negated(),
        _ => series(rest, true)?.negated(),
    };
    Ok(if flip { value.negated() } else { value })
}

pub fn sin(x: Dec, angle: Angle) -> Calc<Dec> {
    sine_shifted(x, angle, 0)
}

pub fn cos(x: Dec, angle: Angle) -> Calc<Dec> {
    sine_shifted(x, angle, 1)
}

/// The tangent; where the cosine is zero there is none.
pub fn tan(x: Dec, angle: Angle) -> Calc<Dec> {
    if angle == Angle::Degrees {
        if let Some(degrees) = under_360(x.abs()).to_i64() {
            let exact = match degrees {
                0 | 180 => Some(Dec::ZERO),
                45 | 225 => Some(Dec::ONE),
                135 | 315 => Some(Dec::ONE.negated()),
                90 | 270 => return Err(CalcError::Invalid),
                _ => None,
            };
            if let Some(exact) = exact {
                return Ok(if x.neg { exact.negated() } else { exact });
            }
        }
    }
    let cosine = cos(x, angle)?;
    if cosine.is_zero() {
        return Err(CalcError::Invalid);
    }
    sin(x, angle)?.div(cosine)
}

/// An angle in radians as `angle` measures it.
fn from_radians(radians: Dec, angle: Angle) -> Calc<Dec> {
    match angle {
        Angle::Radians => Ok(radians),
        Angle::Degrees => radians.mul(int(180))?.div(PI),
    }
}

/// The arc tangent in radians.
fn arc_tangent(x: Dec) -> Calc<Dec> {
    let mut a = x.abs();
    // Above 1: a quarter turn less the arc tangent of the reciprocal.
    let above = Dec::ONE.less_than(&a);
    if above {
        a = Dec::ONE.div(a)?;
    }
    // Halve the angle twice: atan a = 2 atan(a / (1 + √(1 + a²))).
    for _ in 0..2 {
        a = a.div(Dec::ONE.add(Dec::ONE.add(a.mul(a)?)?.sqrt()?)?)?;
    }
    let a2 = a.mul(a)?;
    let (mut sum, mut power) = (a, a);
    for n in (3..200).step_by(2) {
        power = power.mul(a2)?.negated();
        let term = power.div(int(n))?;
        if negligible(&term, &sum) {
            break;
        }
        sum = sum.add(term)?;
    }
    let mut value = sum.mul(int(4))?;
    if above {
        value = HALF_PI.sub(value)?;
    }
    Ok(if x.neg { value.negated() } else { value })
}

pub fn atan(x: Dec, angle: Angle) -> Calc<Dec> {
    from_radians(arc_tangent(x)?, angle)
}

/// The arc sine in radians: of a number from -1 to 1.
fn arc_sine(x: Dec) -> Calc<Dec> {
    match x.abs().cmp(&Dec::ONE) {
        core::cmp::Ordering::Greater => Err(CalcError::Invalid),
        core::cmp::Ordering::Equal => Ok(if x.neg { HALF_PI.negated() } else { HALF_PI }),
        core::cmp::Ordering::Less => arc_tangent(x.div(Dec::ONE.sub(x.mul(x)?)?.sqrt()?)?),
    }
}

pub fn asin(x: Dec, angle: Angle) -> Calc<Dec> {
    from_radians(arc_sine(x)?, angle)
}

pub fn acos(x: Dec, angle: Angle) -> Calc<Dec> {
    from_radians(HALF_PI.sub(arc_sine(x)?)?, angle)
}
