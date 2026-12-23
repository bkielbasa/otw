//! The 128-bit integer to float conversions LLVM calls, defined by the
//! kernel for its own target, UEFI with SSE (#1698).
//!
//! `compiler_builtins` has, for `target_os = "uefi"` on x86_64, forms of
//! these four that take the integer in two registers (RCX, RDX): what the
//! soft-float `x86_64-unknown-uefi` passes. Code for this kernel's target
//! (SSE on, `x86_64-otw-uefi.json`) passes it as any Win64 target with SSE
//! does, by reference: its address in RCX. Those took the address for the
//! number, and `i128 as f64` was garbage (TrueType scan conversion's
//! square root looped for minutes inside TextOutW; OLE Automation's
//! decimals converted wrongly). Defined here, these take the place of
//! `compiler_builtins`' weak definitions; the arithmetic is
//! `otw_platform::int_float`'s (tested on the host against Rust's own
//! conversions). With the soft-float target (`cargo check --target
//! x86_64-unknown-uefi`) `compiler_builtins`' own are right and stay.

use otw_vm::platform::int_float;

#[no_mangle]
pub extern "C" fn __floattidf(i: i128) -> f64 {
    int_float::i128_to_f64(i)
}

#[no_mangle]
pub extern "C" fn __floatuntidf(u: u128) -> f64 {
    int_float::u128_to_f64(u)
}

#[no_mangle]
pub extern "C" fn __floattisf(i: i128) -> f32 {
    int_float::i128_to_f32(i)
}

#[no_mangle]
pub extern "C" fn __floatuntisf(u: u128) -> f32 {
    int_float::u128_to_f32(u)
}

/// Whether `i128 as f64` is right (logged at boot if not: a toolchain whose
/// conversions disagree with the calls again).
pub fn conversions_work() -> bool {
    let small = core::hint::black_box(22032i128);
    let large = core::hint::black_box(-(1i128 << 100) - 1);
    let wide = core::hint::black_box(3u128 << 70);
    // (-2^100 and 3 * 2^70, written by their bits.)
    small as f64 == 22032.0 && large as f64 == f64::from_bits(0xC630_0000_0000_0000) && wide as f32 == f32::from_bits(0x6340_0000)
}
