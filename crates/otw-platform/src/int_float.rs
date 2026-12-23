//! 128-bit integers to floating point, correctly rounded, from 64-bit
//! conversions only (#1698).
//!
//! The x86_64 kernel's own target (`baremetal/x86_64-otw-uefi.json`: UEFI
//! with SSE) gets `compiler_builtins`' UEFI forms of `__floattidf`,
//! `__floattisf`, `__floatuntidf` and `__floatuntisf`, which take the
//! integer in two registers (low half in RCX, high in RDX), while the code
//! LLVM makes for the target passes it by reference (its address in RCX),
//! as for any Win64 target with SSE. Every `i128 as f64` in the kernel was
//! the conversion of a stack address: the scan converter's square root
//! (`ttscan`) started billions too high and counted down one at a time,
//! for minutes, holding the program's lock in the middle of TextOutW. The
//! kernel defines those four symbols itself with these functions
//! (`baremetal/src/arch/x86_64/int_float.rs`), its own definitions taking
//! the place of `compiler_builtins`' weak ones.
//!
//! Each conversion takes the top 64 bits of the magnitude, with a bit
//! lost below them folded into its lowest bit (a sticky bit: the 11 or 40
//! bits under the float's precision decide the rounding as the whole
//! number would), converts those (a 64-bit conversion, one instruction
//! with SSE) and scales by the power of two cut off (exact).

/// `2^shift` as an f64 (`shift` 0 to 64).
fn power_f64(shift: u32) -> f64 {
    f64::from_bits(((1023 + shift) as u64) << 52)
}

/// `2^shift` as an f32 (`shift` 0 to 64).
fn power_f32(shift: u32) -> f32 {
    f32::from_bits((127 + shift) << 23)
}

/// The top 64 bits of `u` with the bits below them folded into the
/// lowest, and how far they were shifted down.
fn top_bits(u: u128) -> (u64, u32) {
    let shift = 64 - u.leading_zeros().min(64);
    if shift == 0 {
        return (u as u64, 0);
    }
    let lost = u & ((1u128 << shift) - 1) != 0;
    ((u >> shift) as u64 | lost as u64, shift)
}

/// `u as f64`, rounded to nearest, ties to even.
pub fn u128_to_f64(u: u128) -> f64 {
    let (top, shift) = top_bits(u);
    top as f64 * power_f64(shift)
}

/// `i as f64`, rounded to nearest, ties to even.
pub fn i128_to_f64(i: i128) -> f64 {
    let magnitude = u128_to_f64(i.unsigned_abs());
    if i < 0 {
        -magnitude
    } else {
        magnitude
    }
}

/// `u as f32`, rounded to nearest, ties to even.
pub fn u128_to_f32(u: u128) -> f32 {
    let (top, shift) = top_bits(u);
    top as f32 * power_f32(shift)
}

/// `i as f32`, rounded to nearest, ties to even.
pub fn i128_to_f32(i: i128) -> f32 {
    let magnitude = u128_to_f32(i.unsigned_abs());
    if i < 0 {
        -magnitude
    } else {
        magnitude
    }
}

#[cfg(test)]
mod tests;
