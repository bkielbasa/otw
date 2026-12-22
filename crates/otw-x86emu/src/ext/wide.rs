//! 128-bit floating point for the x87's transcendental instructions
//! (`fsin`, `fcos`, `fsincos`, `fptan`, `fpatan`, `fyl2x`, `fyl2xp1`,
//! `f2xm1`): no host floating point, no libm.
//!
//! Values carry a 128-bit significand; operations truncate. The series
//! below are summed until a term falls 130 bits under the sum, so a
//! kernel's relative error stays under about 2^-118; the one rounding to
//! the 64-bit result after it makes the x87 results correctly rounded
//! but in cases within 2^-118 of a rounding boundary (the CPUs promise 1
//! ulp). `fsin`, `fcos`, `fsincos` and `fptan` reduce their argument by
//! multiples of pi/2 as the CPUs do, with pi rounded to 66 bits; the
//! reduction is exact for that pi.

use super::softfloat::Num;

/// `m * 2^(exp - 127)`; `m` has bit 127 set, or is zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct W {
    pub neg: bool,
    pub exp: i32,
    pub m: u128,
}

/// pi to 128 bits (exponent 1).
pub const PI: W = W { neg: false, exp: 1, m: 0xC90F_DAA2_2168_C234_C4C6_628B_80DC_1CD1 };
/// ln 2 to 128 bits.
pub const LN2: W = W { neg: false, exp: -1, m: 0xB172_17F7_D1CF_79AB_C9E3_B398_03F2_F6AF };
/// log2(e) to 128 bits.
pub const LOG2E: W = W { neg: false, exp: 0, m: 0xB8AA_3B29_5C17_F0BB_BE87_FED0_691D_3E88 };
/// pi/2 as the CPUs reduce by: 66 bits, `PIO2_66 * 2^-65`.
pub const PIO2_66: u128 = (0xC90F_DAA2_2168_C234u128 << 2) | 3;

impl W {
    pub const ZERO: W = W { neg: false, exp: 0, m: 0 };
    pub const ONE: W = W { neg: false, exp: 0, m: 1 << 127 };

    /// Normalizes `m * 2^(exp - 127)`.
    #[inline]
    pub fn new(neg: bool, exp: i32, m: u128) -> W {
        if m == 0 {
            return W { neg, exp: 0, m: 0 };
        }
        let lz = m.leading_zeros();
        W { neg, exp: exp - lz as i32, m: m << lz }
    }

    /// A finite or zero operand.
    pub fn of(n: &Num) -> W {
        if n.sig == 0 || n.kind == super::softfloat::Kind::Zero {
            return W { neg: n.sign, ..W::ZERO };
        }
        W::new(n.sign, n.exp, (n.sig as u128) << 64)
    }

    pub fn from_int(v: i64) -> W {
        W::new(v < 0, 127, v.unsigned_abs() as u128)
    }

    #[inline]
    pub fn is_zero(&self) -> bool {
        self.m == 0
    }

    pub fn neg(self) -> W {
        W { neg: !self.neg, ..self }
    }

    pub fn abs(self) -> W {
        W { neg: false, ..self }
    }

    /// `self * 2^k`.
    pub fn ldexp(self, k: i32) -> W {
        if self.m == 0 {
            self
        } else {
            W { exp: self.exp + k, ..self }
        }
    }

    pub fn add(self, o: W) -> W {
        if o.m == 0 {
            return self;
        }
        if self.m == 0 {
            return o;
        }
        let (x, y) = if (self.exp, self.m) >= (o.exp, o.m) { (self, o) } else { (o, self) };
        let d = (x.exp - y.exp) as u32;
        // One bit of room for the carry.
        let a = x.m >> 1;
        let b = if d + 1 >= 128 { 0 } else { y.m >> (d + 1) };
        if x.neg == y.neg {
            W::new(x.neg, x.exp + 1, a + b)
        } else {
            W::new(x.neg, x.exp + 1, a - b)
        }
    }

    pub fn sub(self, o: W) -> W {
        self.add(o.neg())
    }

    pub fn mul(self, o: W) -> W {
        if self.m == 0 || o.m == 0 {
            return W { neg: self.neg != o.neg, ..W::ZERO };
        }
        let (a1, a0) = (self.m >> 64, self.m as u64 as u128);
        let (b1, b0) = (o.m >> 64, o.m as u64 as u128);
        let p00 = a0 * b0;
        let p01 = a0 * b1;
        let p10 = a1 * b0;
        let p11 = a1 * b1;
        let mid = (p00 >> 64) + (p01 as u64 as u128) + (p10 as u64 as u128);
        let hi = p11 + (p01 >> 64) + (p10 >> 64) + (mid >> 64);
        W::new(self.neg != o.neg, self.exp + o.exp + 1, hi)
    }

    /// `self / o` (`o` nonzero): 128 quotient bits by restoring division.
    pub fn div(self, o: W) -> W {
        if self.m == 0 {
            return W { neg: self.neg != o.neg, ..W::ZERO };
        }
        let (mut r, mut q, mut carry) = (self.m, 0u128, false);
        for _ in 0..128 {
            q <<= 1;
            if carry || r >= o.m {
                r = r.wrapping_sub(o.m);
                q |= 1;
            }
            carry = r >> 127 != 0;
            r <<= 1;
        }
        W::new(self.neg != o.neg, self.exp - o.exp, q)
    }

    pub fn mul_int(self, k: u64) -> W {
        self.mul(W::from_int(k as i64))
    }

    pub fn div_int(self, k: u64) -> W {
        if self.m == 0 {
            return self;
        }
        // 128 bits / 64 bits, keeping 128 bits of quotient.
        let k = k as u128;
        let q1 = self.m / k;
        let r = self.m % k;
        let q0 = (r << 64) / k;
        // q1 * 2^64 + q0, in units of 2^-64 of m.
        let lz = q1.leading_zeros();
        let m = if lz >= 64 { (q1 << 64) | q0 } else { (q1 << lz) | (q0 >> (64 - lz)) };
        let exp = if lz >= 64 { self.exp - 64 } else { self.exp - lz as i32 };
        W::new(self.neg, exp, m)
    }

    pub fn sqrt(self) -> W {
        if self.m == 0 {
            return self;
        }
        // m * 2^(exp - 127): use 2^126 <= m' < 2^128 with an even
        // exponent, isqrt gives 64 bits; refine with one Newton step.
        let odd = (self.exp - 127).rem_euclid(2) != 0;
        let (m, e) = if odd { (self.m >> 1, self.exp - 127 + 1) } else { (self.m, self.exp - 127) };
        let (r, _) = super::softfloat::isqrt(m);
        let approx = W::new(false, e / 2 + 127, r);
        // x = (x + a/x) / 2
        approx.add(self.div(approx)).ldexp(-1)
    }
}

/// sin and cos of `r`, |r| <= pi/4 or a little more.
pub fn sin_cos_kernel(r: W) -> (W, W) {
    let r2 = r.mul(r);
    let mut s = r;
    let mut term = r;
    let mut k = 1u64;
    loop {
        term = term.mul(r2).div_int((2 * k) * (2 * k + 1)).neg();
        if term.is_zero() || term.exp < s.exp - 130 {
            break;
        }
        s = s.add(term);
        k += 1;
    }
    let mut c = W::ONE;
    let mut term = W::ONE;
    let mut k = 1u64;
    loop {
        term = term.mul(r2).div_int((2 * k - 1) * (2 * k)).neg();
        if term.is_zero() || term.exp < c.exp - 130 {
            break;
        }
        c = c.add(term);
        k += 1;
    }
    (s, c)
}

/// Reduces `x` (|x| < 2^63) by the nearest multiple k of pi/2 (pi to 66
/// bits, exactly): `(k mod 4, x - k pi/2)`.
pub fn reduce(x: &Num) -> (u32, W) {
    let w = W::of(x);
    if w.m == 0 || x.exp < -1 {
        return (0, w);
    }
    // x = sig * 2^(exp - 63) = X * 2^-65 with X = sig << (exp + 2).
    let big = (x.sig as u128) << (x.exp + 2) as u32;
    let k = big / PIO2_66;
    let mut r = big % PIO2_66;
    let mut k = k;
    let mut neg = false;
    if r > PIO2_66 / 2 {
        k += 1;
        r = PIO2_66 - r;
        neg = true;
    }
    let quadrant = (k & 3) as u32;
    let rw = W::new(x.sign != neg, 127 - 65, r);
    let quadrant = if x.sign { (4 - quadrant) & 3 } else { quadrant };
    (quadrant, rw)
}

/// sin and cos of `x` (|x| < 2^63).
pub fn sin_cos(x: &Num) -> (W, W) {
    let (q, r) = reduce(x);
    let (s, c) = sin_cos_kernel(r);
    match q {
        0 => (s, c),
        1 => (c, s.neg()),
        2 => (s.neg(), c.neg()),
        _ => (c.neg(), s),
    }
}

/// atan of `x` (finite).
pub fn atan(x: W) -> W {
    if x.m == 0 {
        return x;
    }
    let neg = x.neg;
    let mut x = x.abs();
    let mut offset = W::ZERO;
    if x.exp >= 0 && x.m > 1 << 127 || x.exp > 0 {
        // atan(x) = pi/2 - atan(1/x)
        x = W::ONE.div(x);
        offset = PI.ldexp(-1);
    }
    // Three halvings: atan(x) = 2 atan(x / (1 + sqrt(1 + x^2))).
    let mut halvings = 0;
    while x.exp >= -4 && halvings < 4 {
        let s = W::ONE.add(x.mul(x)).sqrt();
        x = x.div(W::ONE.add(s));
        halvings += 1;
    }
    let x2 = x.mul(x);
    let mut sum = x;
    let mut pow = x;
    let mut k = 1u64;
    loop {
        pow = pow.mul(x2).neg();
        let term = pow.div_int(2 * k + 1);
        if term.is_zero() || term.exp < sum.exp - 130 {
            break;
        }
        sum = sum.add(term);
        k += 1;
    }
    let mut r = sum.ldexp(halvings);
    if offset.m != 0 {
        r = offset.sub(r);
    }
    if neg {
        r.neg()
    } else {
        r
    }
}

/// 2 atanh(t) = ln((1 + t) / (1 - t)), |t| small.
fn atanh2(t: W) -> W {
    let t2 = t.mul(t);
    let mut sum = t;
    let mut pow = t;
    let mut k = 1u64;
    loop {
        pow = pow.mul(t2);
        let term = pow.div_int(2 * k + 1);
        if term.is_zero() || term.exp < sum.exp - 130 {
            break;
        }
        sum = sum.add(term);
        k += 1;
    }
    sum.ldexp(1)
}

/// log2 of a finite positive `x`.
pub fn log2(x: &Num) -> W {
    // x = m * 2^e, m in [1, 2); use m in [sqrt(1/2), sqrt(2)).
    let mut e = x.exp;
    let mut m = W::new(false, 0, (x.sig as u128) << 64);
    if x.sig > 0xB504_F333_F9DE_6484 {
        m = m.ldexp(-1);
        e += 1;
    }
    let one = W::ONE;
    let t = m.sub(one).div(m.add(one));
    let ln = atanh2(t);
    W::from_int(e as i64).add(ln.mul(LOG2E))
}

/// log2(1 + x) for a finite `x` > -1.
pub fn log2_1p(x: &Num) -> W {
    let w = W::of(x);
    if w.exp > -2 {
        // Not small: 1 + x is exact enough in 128 bits.
        let s = W::ONE.add(w);
        let n = Num::from_wide(false, s.exp, s.m);
        let mut r = log2(&n);
        // The bits of 1 + x below the 64 kept: ln(1 + d/s) ~ d/s.
        let back = W::of(&n);
        let d = s.sub(back);
        if d.m != 0 {
            r = r.add(d.div(s).mul(LOG2E));
        }
        return r;
    }
    // t = x / (2 + x): ln(1 + x) = 2 atanh(t).
    let t = w.div(W::ONE.ldexp(1).add(w));
    atanh2(t).mul(LOG2E)
}

/// 2^x - 1 for a finite |x| <= 1 (or a little more).
pub fn exp2m1(x: &Num) -> W {
    let u = W::of(x).mul(LN2);
    let mut sum = u;
    let mut term = u;
    let mut k = 2u64;
    loop {
        term = term.mul(u).div_int(k);
        if term.is_zero() || term.exp < sum.exp - 130 {
            break;
        }
        sum = sum.add(term);
        k += 1;
    }
    sum
}
