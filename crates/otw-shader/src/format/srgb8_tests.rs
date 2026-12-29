//! The tables give what the powers give, bit for bit (#2762).

use super::super::{read, read_by_layout, read_f32, write, write_by_layout};
use super::*;

const FORMATS: [u32; 2] = [R8G8B8A8_UNORM_SRGB, B8G8R8A8_UNORM_SRGB];

#[test]
fn every_byte_reads_as_its_layout_reads_it() {
    for format in FORMATS {
        for byte in 0..=255u8 {
            let texel = [byte, byte.wrapping_add(85), byte.wrapping_mul(7), !byte];
            let plain = read_by_layout(format, &texel);
            assert_eq!(read(format, &texel), plain, "{format} {texel:?}");
            assert_eq!(read_f32(format, &texel).map(f32::to_bits), plain, "{format} {texel:?}");
        }
        assert_eq!(read(format, &[200, 100]), read_by_layout(format, &[200, 100]), "{format}: too few bytes");
    }
}

/// The values around every place the byte written changes and around every
/// bucket's edge, past both ends, and a spread of other bit patterns.
fn values() -> Vec<f32> {
    let tables = Tables::get();
    let edges = (0..BUCKETS as u32).map(|bucket| f32::from_bits(LEAST.to_bits() + (bucket << SHIFT)));
    let mut values: Vec<f32> = Vec::new();
    for place in tables.from.iter().copied().chain(edges) {
        values.extend((0..=64).flat_map(|step| [f32::from_bits(place.to_bits().saturating_sub(step)), f32::from_bits(place.to_bits() + step)]));
    }
    values.extend([-0.0, -1.0, 1.5, 1e30, -1e30, f32::INFINITY, f32::NEG_INFINITY, f32::NAN, f32::MIN_POSITIVE, 1e-45, 0.003_130_8]);
    let mut x = 0x1234_5678u32;
    for _ in 0..50_000 {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        values.push(f32::from_bits(x));
        values.push(x as f32 / u32::MAX as f32);
    }
    values
}

#[test]
fn every_value_writes_as_its_layout_writes_it() {
    for value in values() {
        let colour = [value, 1.0 - value, value * 0.5, value].map(f32::to_bits);
        for format in FORMATS {
            let (mut out, mut plain) = ([0x55u8; 5], [0x55u8; 5]);
            write(format, colour, &mut out);
            write_by_layout(format, colour, &mut plain);
            assert_eq!(out, plain, "{format} {value} ({:#x})", value.to_bits());
        }
    }
}

#[test]
fn a_texel_read_and_written_back_is_the_same() {
    for format in FORMATS {
        for byte in 0..=255u8 {
            let texel = [byte, !byte, byte / 2, byte];
            let mut out = [0u8; 4];
            write(format, read(format, &texel), &mut out);
            assert_eq!(out, texel, "{format}");
        }
    }
}
