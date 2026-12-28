//! The calculator's numbers: decimal floating point, so what is typed in
//! tenths is kept in tenths (0.1 + 0.2 is 0.3, not 0.30000000000000004).
//!
//! A number is a sign, up to 19 decimal digits and a power of ten. Every
//! operation gives the exact result rounded to 19 significant digits,
//! halves away from zero; the display shows 16 of them
//! ([`Dec::display`]), rounded the same way, so the three digits kept
//! beyond it take up what a chain of operations loses (1 ÷ 3 × 3 shows
//! 1). A result of 10^10000 or more is an overflow; one under 10^-10000
//! is zero.
//!
//! Square roots are exact to the last digit; the other functions
//! (`functions.rs`) are computed in these numbers too, good to about 17
//! digits.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// Why there is no result: what the display says instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalcError {
    DivideByZero,
    Overflow,
    /// Outside the function's domain (the root of a negative number), or
    /// an expression that makes no sense.
    Invalid,
}

impl CalcError {
    pub fn message(self) -> &'static str {
        match self {
            CalcError::DivideByZero => "Cannot divide by zero",
            CalcError::Overflow => "Overflow",
            CalcError::Invalid => "Invalid input",
        }
    }
}

pub type Calc<T> = Result<T, CalcError>;

/// The digits a number keeps.
pub const PRECISION: u32 = 19;
/// The digits the display shows.
pub const SHOWN: u32 = 16;
/// 10^this and beyond is an overflow.
const LARGEST: i32 = 10_000;

/// `mant` × 10^`exp`, negative when `neg`. Kept without trailing zeros in
/// `mant` (zero is 0 × 10^0, never negative), so equal numbers are equal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dec {
    pub neg: bool,
    pub mant: u128,
    pub exp: i32,
}

/// 10^n, for n up to 38.
pub fn pow10(n: u32) -> u128 {
    10u128.pow(n)
}

/// How many decimal digits `m` has (0 for 0).
pub fn digits(m: u128) -> u32 {
    if m == 0 {
        0
    } else {
        m.ilog10() + 1
    }
}

/// The largest integer whose square is not above `n`.
fn isqrt(n: u128) -> u128 {
    if n < 2 {
        return n;
    }
    let mut x = 1u128 << ((128 - n.leading_zeros()).div_ceil(2));
    loop {
        let y = (x + n / x) / 2;
        if y >= x {
            return x;
        }
        x = y;
    }
}

impl Dec {
    pub const ZERO: Dec = Dec { neg: false, mant: 0, exp: 0 };
    pub const ONE: Dec = Dec { neg: false, mant: 1, exp: 0 };

    /// `mant` × 10^`exp` rounded to `keep` digits (halves away from
    /// zero), without the range check.
    fn rounded(neg: bool, mut mant: u128, mut exp: i32, keep: u32) -> Dec {
        let have = digits(mant);
        if have > keep {
            let drop = have - keep;
            let unit = pow10(drop);
            let (kept, rest) = (mant / unit, mant % unit);
            mant = if rest >= unit / 2 { kept + 1 } else { kept };
            exp += drop as i32;
        }
        if mant == 0 {
            return Dec::ZERO;
        }
        while mant % 10 == 0 {
            mant /= 10;
            exp += 1;
        }
        Dec { neg, mant, exp }
    }

    /// The number `mant` × 10^`exp`, rounded to the digits kept; an
    /// overflow when it is too large, zero when too small.
    pub fn make(neg: bool, mant: u128, exp: i32) -> Calc<Dec> {
        let number = Dec::rounded(neg, mant, exp, PRECISION);
        let magnitude = digits(number.mant) as i32 + number.exp;
        if number.mant != 0 && magnitude > LARGEST {
            return Err(CalcError::Overflow);
        }
        if magnitude < -LARGEST {
            return Ok(Dec::ZERO);
        }
        Ok(number)
    }

    pub fn from_int(value: i64) -> Dec {
        Dec::rounded(value < 0, u128::from(value.unsigned_abs()), 0, PRECISION)
    }

    pub fn is_zero(&self) -> bool {
        self.mant == 0
    }

    /// A whole number (no digits after the point).
    pub fn is_integer(&self) -> bool {
        self.exp >= 0
    }

    /// The whole number it is, when it is one that fits.
    pub fn to_i64(&self) -> Option<i64> {
        if !self.is_integer() || self.exp > 18 {
            return None;
        }
        let value = self.mant.checked_mul(pow10(self.exp as u32))?;
        let value = i64::try_from(value).ok()?;
        Some(if self.neg { -value } else { value })
    }

    pub fn negated(self) -> Dec {
        Dec { neg: !self.neg && self.mant != 0, ..self }
    }

    pub fn abs(self) -> Dec {
        Dec { neg: false, ..self }
    }

    /// Where the decimal point is: the number is 0.d1d2d3... × 10^this.
    pub fn point(&self) -> i32 {
        digits(self.mant) as i32 + self.exp
    }

    /// Compare the sizes, whatever the signs.
    fn cmp_abs(&self, other: &Dec) -> core::cmp::Ordering {
        match (self.is_zero(), other.is_zero()) {
            (true, true) => return core::cmp::Ordering::Equal,
            (true, false) => return core::cmp::Ordering::Less,
            (false, true) => return core::cmp::Ordering::Greater,
            _ => {}
        }
        self.point().cmp(&other.point()).then_with(|| {
            let left = self.mant * pow10(PRECISION - digits(self.mant));
            let right = other.mant * pow10(PRECISION - digits(other.mant));
            left.cmp(&right)
        })
    }

    pub fn cmp(&self, other: &Dec) -> core::cmp::Ordering {
        match (self.neg, other.neg) {
            (false, true) => core::cmp::Ordering::Greater,
            (true, false) => core::cmp::Ordering::Less,
            (false, false) => self.cmp_abs(other),
            (true, true) => other.cmp_abs(self),
        }
    }

    pub fn less_than(&self, other: &Dec) -> bool {
        self.cmp(other) == core::cmp::Ordering::Less
    }

    pub fn add(self, other: Dec) -> Calc<Dec> {
        if self.is_zero() {
            return Ok(other);
        }
        if other.is_zero() {
            return Ok(self);
        }
        let (high, low) = if self.exp >= other.exp { (self, other) } else { (other, self) };
        let apart = (high.exp - low.exp) as u32;
        // Both as whole numbers of the same unit. The one with the larger
        // unit is scaled up as far as fits; past that the other's last
        // digits are below anything the result keeps.
        let (big, small, exp) = if apart <= PRECISION {
            (high.mant * pow10(apart), low.mant, low.exp)
        } else {
            let below = apart - PRECISION;
            (high.mant * pow10(PRECISION), if below > PRECISION { 0 } else { low.mant / pow10(below) }, high.exp - PRECISION as i32)
        };
        if high.neg == low.neg {
            Dec::make(high.neg, big + small, exp)
        } else if big >= small {
            Dec::make(high.neg, big - small, exp)
        } else {
            Dec::make(low.neg, small - big, exp)
        }
    }

    pub fn sub(self, other: Dec) -> Calc<Dec> {
        self.add(other.negated())
    }

    pub fn mul(self, other: Dec) -> Calc<Dec> {
        Dec::make(self.neg != other.neg, self.mant * other.mant, self.exp.saturating_add(other.exp))
    }

    pub fn div(self, other: Dec) -> Calc<Dec> {
        if other.is_zero() {
            return Err(if self.is_zero() { CalcError::Invalid } else { CalcError::DivideByZero });
        }
        if self.is_zero() {
            return Ok(Dec::ZERO);
        }
        // The dividend scaled to 38 digits: the quotient has 19 or more.
        let scale = 38 - digits(self.mant);
        let dividend = self.mant * pow10(scale);
        let (mut quotient, rest) = (dividend / other.mant, dividend % other.mant);
        // (With just 19 digits the remainder is the half that rounds.)
        if digits(quotient) <= PRECISION && rest * 2 >= other.mant {
            quotient += 1;
        }
        Dec::make(self.neg != other.neg, quotient, self.exp.saturating_sub(scale as i32).saturating_sub(other.exp))
    }

    /// The square root, right to the last digit kept.
    pub fn sqrt(self) -> Calc<Dec> {
        if self.neg {
            return Err(CalcError::Invalid);
        }
        if self.is_zero() {
            return Ok(Dec::ZERO);
        }
        // Scaled to 37 or 38 digits with an even power of ten left over.
        let mut scale = 38 - digits(self.mant);
        if (self.exp - scale as i32) % 2 != 0 {
            scale -= 1;
        }
        let scaled = self.mant * pow10(scale);
        let mut root = isqrt(scaled);
        // (The root is between `root` and `root + 1`: past the half?)
        if scaled - root * root > root {
            root += 1;
        }
        Dec::make(false, root, (self.exp - scale as i32) / 2)
    }

    /// The whole part (towards zero).
    pub fn trunc(self) -> Dec {
        if self.exp >= 0 {
            return self;
        }
        let drop = self.exp.unsigned_abs();
        if drop >= digits(self.mant) {
            return Dec::ZERO;
        }
        Dec::rounded(self.neg, self.mant / pow10(drop), 0, PRECISION)
    }

    /// A number as typed: digits with an optional point, sign and
    /// exponent (`-12.5`, `1e-7`, `.5`). None for anything else.
    pub fn parse(text: &str) -> Option<Dec> {
        let text = text.trim();
        let (neg, text) = match text.strip_prefix(['-', '\u{2212}']) {
            Some(rest) => (true, rest),
            None => (false, text.strip_prefix('+').unwrap_or(text)),
        };
        let (number, exponent) = match text.split_once(['e', 'E']) {
            Some((number, exponent)) => (number, exponent.parse::<i32>().ok()?),
            None => (text, 0),
        };
        let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));
        if whole.is_empty() && fraction.is_empty() || !whole.bytes().chain(fraction.bytes()).all(|b| b.is_ascii_digit()) {
            return None;
        }
        let (mut mant, mut exp) = (0u128, 0i32);
        for (index, digit) in whole.bytes().chain(fraction.bytes()).enumerate() {
            let fractional = index >= whole.len();
            if digits(mant) < 37 {
                mant = mant * 10 + u128::from(digit - b'0');
                exp -= i32::from(fractional);
            } else if !fractional {
                // (More digits than can matter: only their place counts.)
                exp += 1;
            }
        }
        Dec::make(neg, mant, exp.saturating_add(exponent)).ok()
    }

    /// As the display shows it: 16 significant digits, no trailing zeros;
    /// a number of 10^16 or more, or under 10^-9, with an exponent
    /// (`1.5e20`, `2.5e-12`).
    pub fn display(&self) -> String {
        self.shown(SHOWN)
    }

    /// [`Dec::display`] with `keep` significant digits.
    pub fn shown(&self, keep: u32) -> String {
        let number = Dec::rounded(self.neg, self.mant, self.exp, keep);
        if number.is_zero() {
            return String::from("0");
        }
        let text = number.mant.to_string();
        let point = number.point();
        let sign = if number.neg { "-" } else { "" };
        if point > keep as i32 || point < -8 {
            let (first, rest) = text.split_at(1);
            let fraction = if rest.is_empty() { String::new() } else { format!(".{rest}") };
            return format!("{sign}{first}{fraction}e{}", point - 1);
        }
        if number.exp >= 0 {
            return format!("{sign}{text}{}", "0".repeat(number.exp as usize));
        }
        if point > 0 {
            let (whole, fraction) = text.split_at(point as usize);
            return format!("{sign}{whole}.{fraction}");
        }
        format!("{sign}0.{}{text}", "0".repeat(point.unsigned_abs() as usize))
    }
}
