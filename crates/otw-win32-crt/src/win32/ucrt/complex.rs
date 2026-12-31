//! C99's complex numbers in the UCRT (#2399): `_Cbuild`, `_FCbuild`,
//! `_LCbuild`, `_Cmulcc`, `_Cmulcr` and theirs for `float` and
//! `long double`, and `<complex.h>`'s functions (`cabs`, `carg`, `creal`,
//! `cimag`, `norm`, `conj`, `cproj`, `cexp`, `clog`, `clog10`, `csqrt`,
//! `cpow`, the trigonometric and hyperbolic ones and their inverses), each
//! also as `...f` and `...l`, as Windows answered `fp2385.c`
//! (testdata/complex2399-windows-x64.txt and -x86). MSVCRT has none.
//!
//! How Windows passes them (measured):
//!
//! - `_Dcomplex` and `_Lcomplex` are two doubles (16 bytes). A 64-bit
//!   program passes one by pointer and gets one through a hidden first
//!   argument, the pointer the function returns; a real argument is in
//!   the XMM register of its position. A 32-bit program pushes the two
//!   doubles and passes the hidden pointer first; a real result is on the
//!   x87 stack.
//! - `_Fcomplex` is two floats (8 bytes): a 64-bit program passes it as
//!   one 64-bit integer and gets it in RAX; a 32-bit one pushes the two
//!   floats and gets it in EDX:EAX.
//!
//! The values: `conj`, `cproj`, `creal`, `cimag`, `norm`, the builders
//! and the multiplications are exact; the others are computed here from
//! the real functions and agree with Windows' to rounding (Windows' own
//! 32-bit and 64-bit answers differ in the last bits of some).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::x86::Returns;
use super::*;

type Complex = (f64, f64);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// complex -> complex.
    Unary,
    /// complex -> real.
    Real,
    /// (complex, complex) -> complex.
    Binary,
    /// (complex, real) -> complex.
    TimesReal,
    /// (real, real) -> complex.
    Build,
}

const UNARY: [&str; 18] = [
    "cacos", "cacosh", "casin", "casinh", "catan", "catanh", "ccos", "ccosh", "cexp", "clog", "clog10", "conj",
    "cproj", "csin", "csinh", "csqrt", "ctan", "ctanh",
];
const REAL: [&str; 5] = ["cabs", "carg", "cimag", "creal", "norm"];

/// The function without its type's letter, whether it is the `float`
/// one, and its shape.
fn parse(name: &str) -> Option<(&str, bool, Shape)> {
    let built = |float| match name.trim_start_matches(['_', 'F', 'L']) {
        "Cbuild" => Some(("build", float, Shape::Build)),
        "Cmulcc" => Some(("mulcc", float, Shape::Binary)),
        "Cmulcr" => Some(("mulcr", float, Shape::TimesReal)),
        _ => None,
    };
    if name.starts_with("_C") || name.starts_with("_LC") {
        return built(false);
    }
    if name.starts_with("_FC") {
        return built(true);
    }
    let shape = |base: &str| {
        if UNARY.contains(&base) {
            Some(Shape::Unary)
        } else if REAL.contains(&base) {
            Some(Shape::Real)
        } else if base == "cpow" {
            Some(Shape::Binary)
        } else {
            None
        }
    };
    if let Some(shape) = shape(name) {
        return Some((name, false, shape));
    }
    let (base, float) = match name.strip_suffix('l') {
        Some(base) => (base, false),
        None => (name.strip_suffix('f')?, true),
    };
    Some((base, float, shape(base)?))
}

/// A 64-bit program's arguments.
pub(super) fn arg_count(name: &str) -> Option<usize> {
    let (_, float, shape) = parse(name)?;
    Some(match (float, shape) {
        (false, Shape::Unary) => 2,
        (false, Shape::Real) => 1,
        (false, _) => 3,
        (true, Shape::Unary | Shape::Real) => 1,
        (true, _) => 2,
    })
}

/// A 32-bit program's arguments (`x86::signature`'s letters) and where
/// the result goes.
pub(super) fn signature_x86(name: &str) -> Option<(&'static str, Returns)> {
    let (_, float, shape) = parse(name)?;
    Some(match (float, shape) {
        (false, Shape::Unary | Shape::Build) => ("idd", Returns::Int),
        (false, Shape::Real) => ("dd", Returns::Double),
        (false, Shape::Binary) => ("idddd", Returns::Int),
        (false, Shape::TimesReal) => ("iddd", Returns::Int),
        (true, Shape::Unary | Shape::Build) => ("ff", Returns::Int),
        (true, Shape::Real) => ("ff", Returns::Float),
        (true, Shape::Binary) => ("ffff", Returns::Int),
        (true, Shape::TimesReal) => ("fff", Returns::Int),
    })
}

fn times(a: Complex, b: Complex) -> Complex {
    (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0)
}

fn log(z: Complex) -> Complex {
    (z.0.hypot(z.1).ln(), z.1.atan2(z.0))
}

fn exp(z: Complex) -> Complex {
    let size = z.0.exp();
    (size * z.1.cos(), size * z.1.sin())
}

fn sqrt(z: Complex) -> Complex {
    if z.0 == 0.0 && z.1 == 0.0 {
        return (0.0, z.1);
    }
    let t = ((z.0.abs() + z.0.hypot(z.1)) / 2.0).sqrt();
    if z.0 >= 0.0 { (t, z.1 / (2.0 * t)) } else { (z.1.abs() / (2.0 * t), t.copysign(z.1)) }
}

fn asinh(z: Complex) -> Complex {
    if z.0 == 0.0 && z.1 == 0.0 {
        return z;
    }
    let root = sqrt({
        let square = times(z, z);
        (square.0 + 1.0, square.1)
    });
    log((z.0 + root.0, z.1 + root.1))
}

fn atanh(z: Complex) -> Complex {
    if z.0 == 0.0 && z.1 == 0.0 {
        return z;
    }
    let (up, down) = (log((1.0 + z.0, z.1)), log((1.0 - z.0, -z.1)));
    ((up.0 - down.0) / 2.0, (up.1 - down.1) / 2.0)
}

/// `-i f(i z)`: the circular function of a hyperbolic one.
fn turned(f: fn(Complex) -> Complex, z: Complex) -> Complex {
    let w = f((-z.1, z.0));
    (w.1, -w.0)
}

fn unary(base: &str, z: Complex) -> Complex {
    let (x, y) = z;
    match base {
        "conj" => (x, -y),
        "cproj" => {
            if x.is_infinite() || y.is_infinite() {
                (f64::INFINITY, 0f64.copysign(y))
            } else {
                z
            }
        }
        "cexp" => exp(z),
        "clog" => log(z),
        "clog10" => {
            let w = log(z);
            (w.0 / core::f64::consts::LN_10, w.1 / core::f64::consts::LN_10)
        }
        "csqrt" => sqrt(z),
        "csin" => (x.sin() * y.cosh(), x.cos() * y.sinh()),
        "ccos" => (x.cos() * y.cosh(), -(x.sin() * y.sinh())),
        "csinh" => (x.sinh() * y.cos(), x.cosh() * y.sin()),
        "ccosh" => (x.cosh() * y.cos(), x.sinh() * y.sin()),
        "ctan" => {
            let below = (2.0 * x).cos() + (2.0 * y).cosh();
            ((2.0 * x).sin() / below, (2.0 * y).sinh() / below)
        }
        "ctanh" => {
            let below = (2.0 * x).cosh() + (2.0 * y).cos();
            ((2.0 * x).sinh() / below, (2.0 * y).sin() / below)
        }
        "casinh" => asinh(z),
        "casin" => turned(asinh, z),
        "cacos" => {
            let w = turned(asinh, z);
            (core::f64::consts::FRAC_PI_2 - w.0, -w.1)
        }
        "cacosh" => {
            let product = times(sqrt((x + 1.0, y)), sqrt((x - 1.0, y)));
            log((x + product.0, y + product.1))
        }
        "catanh" => atanh(z),
        "catan" => turned(atanh, z),
        _ => z,
    }
}

fn real(base: &str, z: Complex) -> f64 {
    match base {
        "cabs" => z.0.hypot(z.1),
        "carg" => z.1.atan2(z.0),
        "cimag" => z.1,
        "creal" => z.0,
        _ => z.0 * z.0 + z.1 * z.1,
    }
}

fn binary(base: &str, a: Complex, b: Complex) -> Complex {
    if base == "mulcc" {
        return times(a, b);
    }
    // cpow: Windows' zero to a power is (0, -0).
    if a == (0.0, 0.0) && b != (0.0, 0.0) {
        return (0.0, -0.0);
    }
    exp(times(b, log(a)))
}

fn double_at(memory: &mut dyn GuestMemory, at: u64) -> Complex {
    let part = |memory: &mut dyn GuestMemory, at: u64| {
        let bytes = memory.read_bytes_at(at, 8).unwrap_or_default();
        f64::from_bits(u64::from_le_bytes(bytes.try_into().unwrap_or([0; 8])))
    };
    (part(memory, at), part(memory, at + 8))
}

fn put_double(memory: &mut dyn GuestMemory, at: u64, z: Complex) -> u64 {
    let bytes = [z.0.to_bits().to_le_bytes(), z.1.to_bits().to_le_bytes()].concat();
    let _ = memory.write_bytes_at(at, &bytes);
    at
}

/// An `_Fcomplex` as the 64-bit integer it travels as.
fn unpacked(bits: u64) -> Complex {
    (f64::from(f32::from_bits(bits as u32)), f64::from(f32::from_bits((bits >> 32) as u32)))
}

fn packed(z: Complex) -> u64 {
    u64::from((z.0 as f32).to_bits()) | u64::from((z.1 as f32).to_bits()) << 32
}

fn single(bits: u64) -> f64 {
    f64::from(f32::from_bits(bits as u32))
}

/// The function of its operands: a complex or a real result.
fn compute(base: &str, shape: Shape, a: Complex, b: Complex) -> Result<Complex, f64> {
    match shape {
        Shape::Unary => Ok(unary(base, a)),
        Shape::Real => Err(real(base, a)),
        Shape::Binary => Ok(binary(base, a, b)),
        Shape::TimesReal => Ok((a.0 * b.0, a.1 * b.0)),
        Shape::Build => Ok((a.0, b.0)),
    }
}

/// A 64-bit program's call.
pub(super) fn call(memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let (base, float, shape) = parse(name)?;
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let value = if float {
        let (first, second) = match shape {
            Shape::Unary | Shape::Real => (unpacked(arg(0)), (0.0, 0.0)),
            Shape::Binary => (unpacked(arg(0)), unpacked(arg(1))),
            Shape::TimesReal => (unpacked(arg(0)), (single(memory.xmm(1)), 0.0)),
            Shape::Build => ((single(memory.xmm(0)), 0.0), (single(memory.xmm(1)), 0.0)),
        };
        match compute(base, shape, first, second) {
            Ok(z) => packed(z),
            Err(value) => {
                let bits = u64::from((value as f32).to_bits());
                memory.set_xmm0(bits);
                bits
            }
        }
    } else {
        let (first, second) = match shape {
            Shape::Unary => (double_at(memory, arg(1)), (0.0, 0.0)),
            Shape::Real => (double_at(memory, arg(0)), (0.0, 0.0)),
            Shape::Binary => (double_at(memory, arg(1)), double_at(memory, arg(2))),
            Shape::TimesReal => (double_at(memory, arg(1)), (f64::from_bits(memory.xmm(2)), 0.0)),
            Shape::Build => ((f64::from_bits(memory.xmm(1)), 0.0), (f64::from_bits(memory.xmm(2)), 0.0)),
        };
        match compute(base, shape, first, second) {
            Ok(z) => put_double(memory, arg(0), z),
            Err(value) => {
                memory.set_xmm0(value.to_bits());
                value.to_bits()
            }
        }
    };
    Some(ApiOutcome::wide(value, count))
}

/// A 32-bit program's call, from its stack slots: a complex result
/// through the hidden pointer (EAX) or in EDX:EAX, a real one's bits for
/// the machine code that loads them onto the x87 stack (`x86::native`).
pub(super) fn call_x86(memory: &mut dyn GuestMemory, name: &str, slots: &[u32]) -> Option<ApiOutcome> {
    let (base, float, shape) = parse(name)?;
    let slot = |i: usize| u64::from(slots.get(i).copied().unwrap_or(0));
    let value = if float {
        let pair = |i: usize| (single(slot(i)), single(slot(i + 1)));
        let (first, second) = match shape {
            Shape::Unary | Shape::Real => (pair(0), (0.0, 0.0)),
            Shape::Binary => (pair(0), pair(2)),
            Shape::TimesReal => (pair(0), (single(slot(2)), 0.0)),
            Shape::Build => ((single(slot(0)), 0.0), (single(slot(1)), 0.0)),
        };
        match compute(base, shape, first, second) {
            Ok(z) => packed(z),
            Err(value) => u64::from((value as f32).to_bits()),
        }
    } else {
        let double = |i: usize| f64::from_bits(slot(i) | slot(i + 1) << 32);
        let pair = |i: usize| (double(i), double(i + 2));
        let (first, second) = match shape {
            Shape::Unary => (pair(1), (0.0, 0.0)),
            Shape::Real => (pair(0), (0.0, 0.0)),
            Shape::Binary => (pair(1), pair(5)),
            Shape::TimesReal => (pair(1), (double(5), 0.0)),
            Shape::Build => ((double(1), 0.0), (double(3), 0.0)),
        };
        match compute(base, shape, first, second) {
            Ok(z) => put_double(memory, slot(0), z),
            Err(value) => value.to_bits(),
        }
    };
    Some(ApiOutcome::wide(value, 0))
}
