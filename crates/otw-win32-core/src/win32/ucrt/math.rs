//! The maths library.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The floating-point class codes of `_dclass`: FP_INFINITE 1, FP_NAN 2,
/// FP_NORMAL -1, FP_SUBNORMAL -2, FP_ZERO 0.
pub(super) fn classify(value: f64) -> i32 {
    match value.classify() {
        std::num::FpCategory::Infinite => 1,
        std::num::FpCategory::Nan => 2,
        std::num::FpCategory::Normal => -1,
        std::num::FpCategory::Subnormal => -2,
        std::num::FpCategory::Zero => 0,
    }
}

pub(super) fn erf(x: f64) -> f64 {
    let y = 1.0 - erfc(x.abs());
    if x < 0.0 { -y } else { y }
}

/// 1 - erf(x), computed directly so that it keeps its precision far out.
pub(super) fn erfc(x: f64) -> f64 {
    // Abramowitz and Stegun 7.1.26.
    let t = 1.0 / (1.0 + 0.3275911 * x.abs());
    let y = (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t * (-x * x).exp();
    if x < 0.0 { 2.0 - y } else { y }
}

pub(super) fn lgamma(x: f64) -> f64 {
    // Lanczos approximation.
    if x < 0.5 {
        return (std::f64::consts::PI / (std::f64::consts::PI * x).sin().abs()).ln() - lgamma(1.0 - x);
    }
    const G: [f64; 9] = [
        0.999_999_999_999_809_9, 676.5203681218851, -1259.1392167224028, 771.323_428_777_653_1, -176.615_029_162_140_6,
        12.507343278686905, -0.13857109526572012, 9.984_369_578_019_572e-6, 1.5056327351493116e-7,
    ];
    let x = x - 1.0;
    let mut a = G[0];
    let t = x + 7.5;
    for (i, g) in G.iter().enumerate().skip(1) {
        a += g / (x + i as f64);
    }
    0.5 * (2.0 * std::f64::consts::PI).ln() + (x + 0.5) * t.ln() - t + a.ln()
}

pub(super) fn math(memory: &mut dyn GuestMemory, name: &str) -> Option<Option<u64>> {
    // Some(Some(int)) for integer results; Some(None) when XMM0 was set.
    let double = |memory: &mut dyn GuestMemory, f: fn(f64) -> f64| {
        let v = f(f64_arg(memory, 0));
        memory.set_xmm0(v.to_bits());
        Some(None)
    };
    let single = |memory: &mut dyn GuestMemory, f: fn(f32) -> f32| {
        let v = f(f32_arg(memory, 0));
        memory.set_xmm0(v.to_bits() as u64);
        Some(None)
    };
    let double2 = |memory: &mut dyn GuestMemory, f: fn(f64, f64) -> f64| {
        let v = f(f64_arg(memory, 0), f64_arg(memory, 1));
        memory.set_xmm0(v.to_bits());
        Some(None)
    };
    let single2 = |memory: &mut dyn GuestMemory, f: fn(f32, f32) -> f32| {
        let v = f(f32_arg(memory, 0), f32_arg(memory, 1));
        memory.set_xmm0(v.to_bits() as u64);
        Some(None)
    };
    let int = |v: i64| Some(Some(v as u64));
    match name {
        "fabs" => double(memory, f64::abs),
        "sqrt" => double(memory, f64::sqrt),
        "sqrtf" => single(memory, f32::sqrt),
        "sin" => double(memory, f64::sin),
        "sinf" => single(memory, f32::sin),
        "cos" => double(memory, f64::cos),
        "cosf" => single(memory, f32::cos),
        "tan" => double(memory, f64::tan),
        "tanf" => single(memory, f32::tan),
        "asin" => double(memory, f64::asin),
        "asinf" => single(memory, f32::asin),
        "acos" => double(memory, f64::acos),
        "acosf" => single(memory, f32::acos),
        "atan" => double(memory, f64::atan),
        "atanf" => single(memory, f32::atan),
        "sinh" => double(memory, f64::sinh),
        "sinhf" => single(memory, f32::sinh),
        "cosh" => double(memory, f64::cosh),
        "coshf" => single(memory, f32::cosh),
        "tanh" => double(memory, f64::tanh),
        "tanhf" => single(memory, f32::tanh),
        "asinh" => double(memory, f64::asinh),
        "asinhf" => single(memory, f32::asinh),
        "acosh" => double(memory, f64::acosh),
        "acoshf" => single(memory, f32::acosh),
        "atanh" => double(memory, f64::atanh),
        "atanhf" => single(memory, f32::atanh),
        "exp" => double(memory, f64::exp),
        "expf" => single(memory, f32::exp),
        "exp2" => double(memory, f64::exp2),
        "exp2f" => single(memory, f32::exp2),
        "expm1" => double(memory, f64::exp_m1),
        "expm1f" => single(memory, f32::exp_m1),
        "log" => double(memory, f64::ln),
        "logf" => single(memory, f32::ln),
        "log10" => double(memory, f64::log10),
        "log10f" => single(memory, f32::log10),
        "log2" => double(memory, f64::log2),
        "log2f" => single(memory, f32::log2),
        "log1p" => double(memory, f64::ln_1p),
        "log1pf" => single(memory, f32::ln_1p),
        "cbrt" => double(memory, f64::cbrt),
        "cbrtf" => single(memory, f32::cbrt),
        "ceil" => double(memory, f64::ceil),
        "ceilf" => single(memory, f32::ceil),
        "floor" => double(memory, f64::floor),
        "floorf" => single(memory, f32::floor),
        "trunc" => double(memory, f64::trunc),
        "truncf" => single(memory, f32::trunc),
        "round" => double(memory, f64::round),
        "roundf" => single(memory, f32::round),
        "rint" | "nearbyint" => double(memory, f64::round_ties_even),
        "rintf" | "nearbyintf" => single(memory, f32::round_ties_even),
        "erf" => double(memory, erf),
        "erff" => single(memory, |x| erf(x as f64) as f32),
        "erfc" => double(memory, erfc),
        "erfcf" => single(memory, |x| erfc(x as f64) as f32),
        "lgamma" | "lgammal" => double(memory, lgamma),
        "lgammaf" => single(memory, |x| lgamma(x as f64) as f32),
        "atan2" => double2(memory, f64::atan2),
        "atan2f" => single2(memory, f32::atan2),
        "pow" => double2(memory, f64::powf),
        "powf" => single2(memory, f32::powf),
        "fmod" => double2(memory, |a, b| a % b),
        "fmodf" => single2(memory, |a, b| a % b),
        "hypot" | "_hypot" => double2(memory, f64::hypot),
        "_hypotf" => single2(memory, f32::hypot),
        "copysign" | "_copysign" => double2(memory, f64::copysign),
        "copysignf" | "_copysignf" => single2(memory, f32::copysign),
        "fmax" => double2(memory, f64::max),
        "fmaxf" => single2(memory, f32::max),
        "fmin" => double2(memory, f64::min),
        "fminf" => single2(memory, f32::min),
        "remainder" => double2(memory, |a, b| a - (a / b).round_ties_even() * b),
        "remainderf" => single2(memory, |a, b| a - (a / b).round_ties_even() * b),
        "nextafter" | "nexttoward" => double2(memory, |a, b| {
            if a.is_nan() || b.is_nan() {
                return f64::NAN;
            }
            if a == b {
                return b;
            }
            if a == 0.0 {
                return f64::from_bits(1).copysign(b);
            }
            let bits = a.to_bits();
            f64::from_bits(if (b > a) == (a > 0.0) { bits + 1 } else { bits - 1 })
        }),
        "nextafterf" => single2(memory, |a, b| {
            if a.is_nan() || b.is_nan() {
                return f32::NAN;
            }
            if a == b {
                return b;
            }
            if a == 0.0 {
                return f32::from_bits(1).copysign(b);
            }
            let bits = a.to_bits();
            f32::from_bits(if (b > a) == (a > 0.0) { bits + 1 } else { bits - 1 })
        }),
        "fma" => {
            let v = f64_arg(memory, 0).mul_add(f64_arg(memory, 1), f64_arg(memory, 2));
            memory.set_xmm0(v.to_bits());
            Some(None)
        }
        "fmaf" => {
            let v = f32_arg(memory, 0).mul_add(f32_arg(memory, 1), f32_arg(memory, 2));
            memory.set_xmm0(v.to_bits() as u64);
            Some(None)
        }
        "lrint" | "llrint" => int(f64_arg(memory, 0).round_ties_even() as i64),
        "lrintf" | "llrintf" => int(f32_arg(memory, 0).round_ties_even() as i64),
        "lround" | "llround" | "llroundl" => int(f64_arg(memory, 0).round() as i64),
        "lroundf" | "llroundf" => int(f32_arg(memory, 0).round() as i64),
        "ilogb" => {
            let v = f64_arg(memory, 0);
            int(if v == 0.0 { i32::MIN as i64 } else if v.is_finite() { v.abs().log2().floor() as i64 } else { i32::MAX as i64 })
        }
        "ilogbf" => {
            let v = f32_arg(memory, 0) as f64;
            int(if v == 0.0 { i32::MIN as i64 } else if v.is_finite() { v.abs().log2().floor() as i64 } else { i32::MAX as i64 })
        }
        "_dclass" | "_ldclass" => int(classify(f64_arg(memory, 0)) as i64),
        "_fdclass" => int(classify(f32_arg(memory, 0) as f64) as i64),
        "_dsign" | "_ldsign" => int(i64::from(f64_arg(memory, 0).is_sign_negative()) * 0x8000),
        "_fdsign" => int(i64::from(f32_arg(memory, 0).is_sign_negative()) * 0x8000),
        "_isnan" => int(i64::from(f64_arg(memory, 0).is_nan())),
        "_isnanf" => int(i64::from(f32_arg(memory, 0).is_nan())),
        "_finite" => int(i64::from(f64_arg(memory, 0).is_finite())),
        "_fpclass" => {
            let v = f64_arg(memory, 0);
            let negative = v.is_sign_negative();
            int(match v.classify() {
                std::num::FpCategory::Nan => 2,
                std::num::FpCategory::Infinite => if negative { 4 } else { 0x200 },
                std::num::FpCategory::Normal => if negative { 8 } else { 0x100 },
                std::num::FpCategory::Subnormal => if negative { 0x10 } else { 0x80 },
                std::num::FpCategory::Zero => if negative { 0x20 } else { 0x40 },
            })
        }
        _ => None,
    }
}
