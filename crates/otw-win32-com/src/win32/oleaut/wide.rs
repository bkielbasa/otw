//! A 256-bit unsigned integer, enough for a DECIMAL's 96-bit mantissas
//! multiplied together or brought to a common scale (96 bits times
//! 10^28), with the little the arithmetic needs: products, sums,
//! differences and division by a power of ten.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::cmp::Ordering;

/// Four 64-bit limbs, the lowest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct U256(pub [u64; 4]);

impl U256 {
    pub fn from_u128(v: u128) -> U256 {
        U256([v as u64, (v >> 64) as u64, 0, 0])
    }

    /// The value if it fits in 128 bits.
    pub fn to_u128(self) -> Option<u128> {
        if self.0[2] != 0 || self.0[3] != 0 {
            return None;
        }
        Some(u128::from(self.0[1]) << 64 | u128::from(self.0[0]))
    }

    pub fn is_zero(self) -> bool {
        self.0 == [0; 4]
    }

    /// `a * b` exactly.
    pub fn mul(a: u128, b: u128) -> U256 {
        let (a0, a1) = (a as u64 as u128, a >> 64);
        let (b0, b1) = (b as u64 as u128, b >> 64);
        let mut out = U256::from_u128(a0 * b0);
        out = out.add(U256::from_u128(a0 * b1).shl64(1));
        out = out.add(U256::from_u128(a1 * b0).shl64(1));
        out.add(U256::from_u128(a1 * b1).shl64(2))
    }

    /// Shifted left by `n` limbs (what falls off the top is lost).
    fn shl64(self, n: usize) -> U256 {
        let mut out = [0u64; 4];
        for i in n..4 {
            out[i] = self.0[i - n];
        }
        U256(out)
    }

    /// `self * m` (None: past 256 bits).
    pub fn mul_small(self, m: u64) -> Option<U256> {
        let mut out = [0u64; 4];
        let mut carry: u128 = 0;
        for i in 0..4 {
            let v = u128::from(self.0[i]) * u128::from(m) + carry;
            out[i] = v as u64;
            carry = v >> 64;
        }
        (carry == 0).then_some(U256(out))
    }

    /// `self * 10^power` (None: past 256 bits).
    pub fn mul_pow10(self, power: u32) -> Option<U256> {
        let mut out = self;
        let mut left = power;
        while left > 0 {
            let step = left.min(19);
            out = out.mul_small(10u64.pow(step))?;
            left -= step;
        }
        Some(out)
    }

    pub fn add(self, other: U256) -> U256 {
        let mut out = [0u64; 4];
        let mut carry = 0u64;
        for i in 0..4 {
            let (s1, c1) = self.0[i].overflowing_add(other.0[i]);
            let (s2, c2) = s1.overflowing_add(carry);
            out[i] = s2;
            carry = u64::from(c1) + u64::from(c2);
        }
        U256(out)
    }

    /// `self - other` (`other` no larger).
    pub fn sub(self, other: U256) -> U256 {
        let mut out = [0u64; 4];
        let mut borrow = 0u64;
        for i in 0..4 {
            let (d1, b1) = self.0[i].overflowing_sub(other.0[i]);
            let (d2, b2) = d1.overflowing_sub(borrow);
            out[i] = d2;
            borrow = u64::from(b1) + u64::from(b2);
        }
        U256(out)
    }

    pub fn cmp(self, other: U256) -> Ordering {
        for i in (0..4).rev() {
            match self.0[i].cmp(&other.0[i]) {
                Ordering::Equal => {}
                unequal => return unequal,
            }
        }
        Ordering::Equal
    }

    /// The quotient and remainder of a division by `d` (not 0).
    pub fn divrem_small(self, d: u64) -> (U256, u64) {
        let mut out = [0u64; 4];
        let mut rem: u128 = 0;
        for i in (0..4).rev() {
            let v = rem << 64 | u128::from(self.0[i]);
            out[i] = (v / u128::from(d)) as u64;
            rem = v % u128::from(d);
        }
        (U256(out), rem as u64)
    }

    /// The quotient of a division by 10^power, and whether the remainder
    /// was more than, exactly or less than half the divisor (Greater,
    /// Equal, Less) and whether it was 0.
    pub fn div_pow10(self, power: u32) -> (U256, Ordering, bool) {
        // The digits dropped, the last one apart: the lowest decide
        // only whether anything is left past the half.
        let mut q = self;
        let mut sticky = false;
        let mut last = 0u64;
        for step in 0..power {
            let (next, digit) = q.divrem_small(10);
            if step + 1 < power {
                sticky |= digit != 0;
            } else {
                last = digit;
            }
            q = next;
        }
        if power == 0 {
            return (q, Ordering::Less, true);
        }
        let half = match last.cmp(&5) {
            Ordering::Equal if sticky => Ordering::Greater,
            other => other,
        };
        (q, half, last == 0 && !sticky)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn products_and_quotients_are_exact() {
        let max = (1u128 << 96) - 1;
        let p = U256::mul(max, max);
        let (q, r) = p.divrem_small(7);
        assert_eq!(q.mul_small(7).unwrap().add(U256::from_u128(r.into())), p);
        assert_eq!(U256::mul(10, 12).to_u128(), Some(120));
        assert_eq!(U256::from_u128(1).mul_pow10(38).unwrap().to_u128(), Some(10u128.pow(38)));
        let (q, half, exact) = U256::from_u128(12_5000).div_pow10(4);
        assert_eq!((q.to_u128(), half, exact), (Some(12), Ordering::Equal, false));
        let (q, half, _) = U256::from_u128(12_5001).div_pow10(4);
        assert_eq!((q.to_u128(), half), (Some(12), Ordering::Greater));
        assert_eq!(U256::from_u128(5).sub(U256::from_u128(3)).to_u128(), Some(2));
        assert_eq!(U256::from_u128(5).cmp(U256::mul(1 << 100, 1 << 100)), Ordering::Less);
    }
}
