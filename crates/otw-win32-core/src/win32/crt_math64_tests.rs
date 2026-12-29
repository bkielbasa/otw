//! A 64-bit program's maths calls take the short way and answer as the
//! usual way does (#2860).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::memory::GuestMemory;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{x64, Sparse};
use crate::win32::{crt_math64, native, ucrt, ApiContext};

/// A 64-bit program's memory and floating-point registers, and how often
/// its memory was read or written.
struct Registers {
    memory: Sparse,
    xmm: [u64; 3],
    touched: usize,
}

impl GuestMemory for Registers {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.touched += 1;
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.touched += 1;
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.touched += 1;
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn xmm(&mut self, index: usize) -> u64 {
        self.xmm.get(index).copied().unwrap_or(0)
    }
    fn set_xmm0(&mut self, bits: u64) {
        self.xmm[0] = bits;
    }
}

const MATHS: &str = "api-ms-win-crt-math-l1-1-0.dll";

/// What Shotcut calls most, and the rest of the runtime's maths.
const NAMES: &[&str] = &[
    "pow", "_hypot", "atan2f", "tanf", "asinf", "cosf", "sinf", "lrintf", "powf", "sin", "cos", "fabs", "sqrt", "sqrtf", "tan", "asin", "acos", "acosf",
    "atan", "atanf", "sinh", "sinhf", "cosh", "coshf", "tanh", "tanhf", "asinh", "asinhf", "acosh", "acoshf", "atanh", "atanhf", "exp", "expf", "exp2",
    "exp2f", "expm1", "expm1f", "log", "logf", "log10", "log10f", "log2", "log2f", "log1p", "log1pf", "cbrt", "cbrtf", "ceil", "ceilf", "floor", "floorf",
    "trunc", "truncf", "round", "roundf", "rint", "rintf", "nearbyint", "nearbyintf", "lrint", "llrint", "llrintf", "lround", "lroundf", "llround",
    "llroundf", "ilogb", "ilogbf", "erf", "erff", "erfc", "erfcf", "lgamma", "lgammaf", "_dclass", "_fdclass", "_ldclass", "_dsign", "_fdsign", "_ldsign",
    "_isnan", "_isnanf", "_finite", "_fpclass", "atan2", "fmod", "fmodf", "hypot", "_hypotf", "copysign", "_copysign", "copysignf", "_copysignf", "fmax",
    "fmaxf", "fmin", "fminf", "remainder", "remainderf", "nextafter", "nextafterf", "nexttoward", "fma", "fmaf",
];

fn program(xmm: [u64; 3]) -> (ApiContext, Registers) {
    let (ctx, memory) = x64();
    (ctx, Registers { memory, xmm, touched: 0 })
}

fn named(name: &str) -> ImportName {
    ImportName::ByName(name.into())
}

#[test]
fn a_maths_call_answers_as_the_usual_way_does() {
    // Doubles, singles, and what is no number, infinite, or past a
    // function's range (the usual way gives no error for those either).
    let singles = |a: f32, b: f32, c: f32| [a, b, c].map(|v| u64::from(v.to_bits()));
    let doubles = |a: f64, b: f64, c: f64| [a, b, c].map(f64::to_bits);
    let given = [
        doubles(0.5, 2.0, 3.0),
        doubles(-2.5, 0.75, -1.0),
        doubles(-0.0, 0.0, 1.0),
        doubles(f64::NAN, 1.0, f64::INFINITY),
        doubles(f64::INFINITY, f64::NEG_INFINITY, 0.0),
        doubles(1e300, 1e300, 1e300),
        singles(0.5, 2.0, 3.0),
        singles(-7.5, 0.3, 1.0),
        singles(f32::NAN, f32::INFINITY, 0.0),
    ];
    for &name in NAMES {
        assert!(ucrt::is_math(name), "{name}");
        for xmm in given {
            let args = Args::from_wide(&[1, 2, 3], true);
            let (ctx, mut usual) = program(xmm);
            let expected = crate::win32::x64::call(&ctx, &mut usual, MATHS, &named(name), &args, 0).unwrap_or_else(|| panic!("{name} not handled"));
            let (_, mut short) = program(xmm);
            let outcome = crt_math64::call(&mut short, MATHS, &named(name), &args).unwrap_or_else(|| panic!("{name} went the usual way"));
            assert_eq!((outcome.value, outcome.wide, outcome.arg_count), (expected.value, expected.wide, expected.arg_count), "{name}({xmm:x?})");
            assert_eq!(short.xmm, usual.xmm, "{name}({xmm:x?})");
            assert_eq!(short.touched, 0, "{name} touched the program's memory");
        }
    }
}

#[test]
fn only_the_universal_c_runtimes_maths_of_a_64_bit_program_is_taken() {
    let (_, mut memory) = program([4.0f64.to_bits(), 0, 0]);
    let wide = Args::from_wide(&[], true);
    for dll in [MATHS, "API-MS-WIN-CRT-MATH-L1-1-0.DLL", "ucrtbase.dll", "UCRTBASE.dll"] {
        assert!(crt_math64::call(&mut memory, dll, &named("sqrt"), &wide).is_some(), "{dll}");
    }
    // Another DLL's function of the name (MSVCRT's, a program's own).
    for dll in ["msvcrt.dll", "libm.dll", "api-ms-win-crt-heap-l1-1-0.dll", "ntdll.dll", ""] {
        assert!(crt_math64::call(&mut memory, dll, &named("sqrt"), &wide).is_none(), "{dll}");
    }
    // Those that write to memory or set errno, no function, an ordinal, a
    // 32-bit program's (its arguments are on the stack).
    for name in ["frexp", "modf", "_set_errno", "", "sqrtx"] {
        assert!(crt_math64::call(&mut memory, MATHS, &named(name), &wide).is_none(), "{name}");
    }
    assert!(crt_math64::call(&mut memory, MATHS, &ImportName::Ordinal(1), &wide).is_none());
    assert!(crt_math64::call(&mut memory, MATHS, &named("sqrt"), &Args::from_wide(&[0, 0], false)).is_none());
}

/// Through the subsystem's entry: the call is answered before anything is
/// looked up or served for it, so the program's memory is not touched (the
/// usual way reads the thread's last error from its TEB each time).
#[test]
fn a_maths_call_of_the_program_touches_no_memory_and_leaves_the_last_error() {
    let (ctx, mut memory) = program([3.0f64.to_bits(), 4.0f64.to_bits(), 0]);
    let teb = memory.current_tib();
    memory.write_u32(teb + native::TEB_LAST_ERROR, 1234).unwrap();
    ctx.shared.borrow_mut().last_error = 77;
    memory.touched = 0;
    let outcome = SystemCalls::call(&ctx, &mut memory, MATHS, &named("_hypot"), &Args::from_wide(&[], true), 0).unwrap();
    assert_eq!((outcome.wide, f64::from_bits(memory.xmm[0])), (Some(0), 5.0));
    assert_eq!((memory.touched, ctx.shared.borrow().last_error), (0, 77));
    assert_eq!(memory.read_u32(teb + native::TEB_LAST_ERROR), Some(1234));
}
