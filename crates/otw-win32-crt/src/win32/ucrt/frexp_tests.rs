//! `frexp` and `ldexp` at the ends of the double's range (#2176): GIMP's
//! `pluginrc` writes `G_MAXDOUBLE` through GLib's printf, which splits it
//! with `frexp`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::frexp::{frexp, ldexp};
use super::*;

#[test]
fn frexp_of_the_largest_double_is_just_under_one_times_2_to_the_1024() {
    let (m, e) = frexp(f64::MAX);
    assert_eq!(e, 1024);
    assert_eq!(m, 1.0 - f64::EPSILON / 2.0);
    assert_eq!(frexp(-f64::MAX), (-(1.0 - f64::EPSILON / 2.0), 1024));
}

#[test]
fn frexp_splits_ordinary_numbers_into_half_to_one() {
    assert_eq!(frexp(6.0), (0.75, 3));
    assert_eq!(frexp(1.0), (0.5, 1));
    assert_eq!(frexp(0.5), (0.5, 0));
    assert_eq!(frexp(-3.0), (-0.75, 2));
    assert_eq!(frexp(1e300).1, 997);
    // Exactly a power of two minus a little: log2 rounds to the power.
    let below = f64::from_bits(2.0f64.to_bits() - 1);
    assert_eq!(frexp(below), (f64::from_bits(1.0f64.to_bits() - 1), 1));
}

#[test]
fn frexp_of_the_smallest_numbers() {
    // The smallest normal and the smallest subnormal.
    assert_eq!(frexp(f64::MIN_POSITIVE), (0.5, -1021));
    assert_eq!(frexp(f64::from_bits(1)), (0.5, -1073));
    assert_eq!(frexp(f64::from_bits(3)), (0.75, -1072));
}

#[test]
fn frexp_leaves_zero_infinity_and_nan_alone() {
    assert_eq!(frexp(0.0), (0.0, 0));
    let (m, e) = frexp(-0.0);
    assert_eq!((m.to_bits(), e), ((-0.0f64).to_bits(), 0));
    assert_eq!(frexp(f64::INFINITY), (f64::INFINITY, 0));
    assert!(frexp(f64::NAN).0.is_nan());
}

#[test]
fn ldexp_undoes_frexp_over_the_whole_range() {
    for v in [f64::MAX, -f64::MAX, 1.0, 6.0, 1e-300, f64::MIN_POSITIVE, f64::from_bits(1), f64::from_bits(0x000f_ffff_ffff_ffff)] {
        let (m, e) = frexp(v);
        assert_eq!(ldexp(m, e), v, "{v:e}");
    }
}

#[test]
fn ldexp_past_the_largest_double_is_an_infinity_and_below_the_smallest_a_zero() {
    assert_eq!(ldexp(1.0, 1024), f64::INFINITY);
    assert_eq!(ldexp(-0.75, 1025), f64::NEG_INFINITY);
    // 2^-1075 is half the smallest subnormal: a tie, to even (zero).
    assert_eq!(ldexp(1.0, -1075), 0.0);
    assert_eq!(ldexp(1.5, -1075), f64::from_bits(1));
    assert_eq!(ldexp(-1.0, -5000).to_bits(), (-0.0f64).to_bits());
    // A large exponent with a small number, and the other way round.
    assert_eq!(ldexp(1e-300, 1100), 1e-300 * 2f64.powi(1000) * 2f64.powi(100));
    assert_eq!(ldexp(2f64.powi(1000), -2000), 2f64.powi(-1000));
    assert_eq!(ldexp(3.0, 4), 48.0);
    assert_eq!(ldexp(f64::INFINITY, -3), f64::INFINITY);
}

/// A 64-bit program's call: the double in XMM0, `&exp` in RDX.
struct X64Mem {
    mem: std::collections::BTreeMap<u32, u8>,
    xmm0: u64,
    out: u64,
}

impl GuestMemory for X64Mem {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u32).map(|i| self.mem.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, data: &[u8]) -> Option<()> {
        for (i, &b) in data.iter().enumerate() {
            self.mem.insert(va + i as u32, b);
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn xmm(&mut self, index: usize) -> u64 {
        if index == 0 { self.xmm0 } else { 0 }
    }
    fn set_xmm0(&mut self, bits: u64) {
        self.out = bits;
    }
}

#[test]
fn a_64_bit_programs_frexp_of_g_maxdouble() {
    let ctx = ApiContext::default();
    let mut m = X64Mem { mem: Default::default(), xmm0: f64::MAX.to_bits(), out: 0 };
    call(&ctx, &mut m, "frexp", &[0, 0x300]).unwrap();
    assert_eq!(f64::from_bits(m.out), 1.0 - f64::EPSILON / 2.0);
    assert_eq!(m.read_u32(0x300), Some(1024));
    // And back: ldexp(m, 1024) is G_MAXDOUBLE again, not an infinity.
    m.xmm0 = m.out;
    call(&ctx, &mut m, "ldexp", &[0, 1024]).unwrap();
    assert_eq!(f64::from_bits(m.out), f64::MAX);
}
