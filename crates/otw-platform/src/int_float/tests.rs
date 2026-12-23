use super::*;

/// Numbers around every power of two and the halfway points of both
/// precisions, small and large, positive and negative, and a spread of
/// others.
fn samples() -> Vec<u128> {
    let mut out = vec![0, 1, 2, 3, 22032, u64::MAX as u128, u64::MAX as u128 + 1, u128::MAX, i128::MAX as u128];
    for bit in 0..128u32 {
        let p = 1u128 << bit;
        for d in [0u128, 1, 2, 3] {
            out.push(p.wrapping_add(d));
            out.push(p.wrapping_sub(d));
        }
        // Ties and their neighbours for f64 (53 bits) and f32 (24 bits).
        for precision in [53u32, 24] {
            if bit > precision {
                let half = 1u128 << (bit - precision - 1);
                for base in [p, p | (1u128 << (bit - precision))] {
                    for v in [base + half, base + half - 1, base + half + 1] {
                        out.push(v);
                    }
                }
            }
        }
    }
    // A simple generator, for the rest.
    let mut x: u128 = 0x9E37_79B9_7F4A_7C15_F39C_C060_5CED_C834;
    for _ in 0..20000 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        out.push(x >> (x as u32 % 128));
    }
    out
}

#[test]
fn unsigned_conversions_are_rusts() {
    for u in samples() {
        assert_eq!(u128_to_f64(u).to_bits(), (u as f64).to_bits(), "{u:#x} as f64");
        assert_eq!(u128_to_f32(u).to_bits(), (u as f32).to_bits(), "{u:#x} as f32");
    }
}

#[test]
fn signed_conversions_are_rusts() {
    for u in samples() {
        for i in [u as i128, (u as i128).wrapping_neg(), i128::MIN, i128::MIN + 1, -1] {
            assert_eq!(i128_to_f64(i).to_bits(), (i as f64).to_bits(), "{i} as f64");
            assert_eq!(i128_to_f32(i).to_bits(), (i as f32).to_bits(), "{i} as f32");
        }
    }
}
