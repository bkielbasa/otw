//! C99's complex numbers (#2399) against Windows' answers to `fp2385.c`
//! (testdata/complex2399-windows-x64.txt and -x86): every kept line
//! replayed as a 64-bit and as a 32-bit program passes the numbers.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const X64: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/complex2399-windows-x64.txt");
const X86: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/complex2399-windows-x86.txt");

/// Where the operands and the result are.
const FIRST: u64 = 0x3000;
const SECOND: u64 = 0x3010;
const OUT: u64 = 0x4000;

/// A 64-bit program's memory with its XMM registers.
struct Registers {
    memory: Sparse,
    xmm: [u64; 4],
    result: Option<u64>,
}

impl GuestMemory for Registers {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn read_u32(&mut self, va: u32) -> Option<u32> {
        self.memory.read_u32(va)
    }
    fn read_u64(&mut self, va: u32) -> Option<u64> {
        self.memory.read_u64(va)
    }
    fn write_u64(&mut self, va: u32, value: u64) -> Option<()> {
        self.memory.write_u64(va, value)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn current_thread(&self) -> u32 {
        self.memory.current_thread()
    }
    fn current_tib(&self) -> u32 {
        self.memory.current_tib()
    }
    fn xmm(&mut self, index: usize) -> u64 {
        self.xmm[index]
    }
    fn set_xmm0(&mut self, bits: u64) {
        self.result = Some(bits);
    }
}

/// What a call gave: the 16 or 8 bytes of a complex number, or a real
/// number's bits.
#[derive(Debug, PartialEq)]
enum Answer {
    Complex(u64, u64),
    Real(u64),
}

/// A number as the probe prints an operand: decimal, or a double's bits.
fn number(text: &str) -> f64 {
    if text.len() == 16 {
        f64::from_bits(u64::from_str_radix(text, 16).unwrap())
    } else {
        text.parse().unwrap()
    }
}

fn pair(text: &str) -> (f64, f64) {
    let (re, im) = text.split_once(',').unwrap();
    (number(re), number(im))
}

/// A line's function, its operands (complex ones as pairs, a real one
/// alone) and Windows' answer.
struct Line {
    name: &'static str,
    first: (f64, f64),
    second: Option<(f64, f64)>,
    real: Option<f64>,
    answer: Answer,
    text: &'static str,
}

fn lines(text: &'static str) -> Vec<Line> {
    let mut all = Vec::new();
    for line in text.lines().filter(|line| line.starts_with("complex ") && !line.contains(" called ") && !line.contains("sizes:")) {
        let rest = line.strip_prefix("complex ucrtbase.dll ").unwrap();
        let (call, answer) = rest.split_once("): ").unwrap();
        let (name, operands) = call.split_once('(').unwrap();
        let (first, second, real) = if let Some((a, b)) = operands.split_once(" to ") {
            (pair(a), Some(pair(b)), None)
        } else if let Some((a, b)) = operands.split_once(" by ") {
            if b.contains(',') { (pair(a), Some(pair(b)), None) } else { (pair(a), None, Some(number(b))) }
        } else {
            (pair(operands), None, None)
        };
        let bits = |text: &str| u64::from_str_radix(text, 16).unwrap();
        let answer = match answer.strip_prefix("re=") {
            Some(parts) => {
                let (re, im) = parts.split_once(" im=").unwrap();
                Answer::Complex(bits(re), bits(im))
            }
            None => Answer::Real(bits(answer)),
        };
        all.push(Line { name, first, second, real, answer, text: line });
    }
    all
}

fn float(name: &str) -> bool {
    name.starts_with("_FC") || (name.ends_with('f') && !name.starts_with('_'))
}

fn build(name: &str) -> bool {
    name.ends_with("Cbuild")
}

fn single(value: f64) -> u32 {
    (value as f32).to_bits()
}

fn packed(z: (f64, f64)) -> u64 {
    u64::from(single(z.0)) | u64::from(single(z.1)) << 32
}

fn quad(memory: &mut dyn GuestMemory, at: u64) -> u64 {
    u64::from_le_bytes(memory.read_bytes_at(at, 8).unwrap().try_into().unwrap())
}

/// The call as a 64-bit program makes it.
fn wide(ctx: &ApiContext, line: &Line) -> Answer {
    let mut m = Registers { memory: x64().1, xmm: [0; 4], result: None };
    m.write_bytes_at(OUT, &[0x5A; 24]).unwrap();
    let put = |m: &mut Registers, at: u64, z: (f64, f64)| {
        m.write_bytes_at(at, &[z.0.to_bits().to_le_bytes(), z.1.to_bits().to_le_bytes()].concat()).unwrap();
    };
    let complex = matches!(line.answer, Answer::Complex(..));
    let args: Vec<u64> = if float(line.name) {
        if build(line.name) {
            m.xmm = [u64::from(single(line.first.0)), u64::from(single(line.first.1)), 0, 0];
            vec![0, 0]
        } else if let Some(real) = line.real {
            m.xmm[1] = u64::from(single(real));
            vec![packed(line.first), 0]
        } else {
            core::iter::once(line.first).chain(line.second).map(packed).collect()
        }
    } else if build(line.name) {
        m.xmm = [0, line.first.0.to_bits(), line.first.1.to_bits(), 0];
        vec![OUT, 0, 0]
    } else {
        put(&mut m, FIRST, line.first);
        let mut args = if complex { vec![OUT, FIRST] } else { vec![FIRST] };
        if let Some(second) = line.second {
            put(&mut m, SECOND, second);
            args.push(SECOND);
        }
        if let Some(real) = line.real {
            m.xmm[2] = real.to_bits();
            args.push(0);
        }
        args
    };
    assert_eq!(super::arg_count(line.name), Some(args.len()), "{}", line.text);
    let outcome = super::call(ctx, &mut m, line.name, &args).unwrap_or_else(|| panic!("no {}", line.name));
    match (complex, float(line.name)) {
        (false, _) => Answer::Real(m.result.expect("a real result in XMM0")),
        (true, true) => {
            let bits = outcome.wide.unwrap();
            Answer::Complex(bits & 0xFFFF_FFFF, bits >> 32)
        }
        (true, false) => {
            assert_eq!(outcome.wide, Some(OUT), "the hidden pointer comes back: {}", line.text);
            assert_eq!(m.read_bytes_at(OUT + 16, 8).unwrap(), [0x5A; 8], "{}", line.text);
            Answer::Complex(quad(&mut m, OUT), quad(&mut m, OUT + 8))
        }
    }
}

/// The call as a 32-bit program makes it.
fn narrow(ctx: &ApiContext, line: &Line) -> Answer {
    let mut m = x86().1;
    m.write_bytes_at(OUT, &[0x5A; 24]).unwrap();
    let complex = matches!(line.answer, Answer::Complex(..));
    let is_float = float(line.name);
    let mut slots: Vec<u32> = Vec::new();
    let push = |slots: &mut Vec<u32>, value: f64| {
        if is_float {
            slots.push(single(value));
        } else {
            slots.extend([value.to_bits() as u32, (value.to_bits() >> 32) as u32]);
        }
    };
    if complex && !is_float {
        slots.push(OUT as u32);
    }
    push(&mut slots, line.first.0);
    push(&mut slots, line.first.1);
    if let Some(second) = line.second {
        push(&mut slots, second.0);
        push(&mut slots, second.1);
    }
    if let Some(real) = line.real {
        push(&mut slots, real);
    }
    assert_eq!(super::x86::arg_count(line.name), Some(slots.len()), "{}", line.text);
    let outcome = super::x86::call(ctx, &mut m, line.name, &slots).unwrap_or_else(|| panic!("no {}", line.name));
    assert_eq!(outcome.arg_count, 0, "cdecl: {}", line.text);
    let bits = outcome.wide.unwrap();
    // A real result is loaded onto the x87 stack by machine code.
    let native = super::x86::native(line.name).is_some();
    assert_eq!(native, !complex, "{}", line.text);
    match (complex, is_float) {
        (false, _) => Answer::Real(bits),
        (true, true) => Answer::Complex(bits & 0xFFFF_FFFF, bits >> 32),
        (true, false) => {
            assert_eq!(bits, OUT, "the hidden pointer comes back: {}", line.text);
            assert_eq!(m.read_bytes_at(OUT + 16, 8).unwrap(), [0x5A; 8], "{}", line.text);
            Answer::Complex(quad(&mut m, OUT), quad(&mut m, OUT + 8))
        }
    }
}

/// The functions whose answers are Windows' to the bit.
fn exact(name: &str) -> bool {
    let names = ["conj", "conjf", "cproj", "cprojf", "creal", "crealf", "cimag", "cimagf", "norm", "normf"];
    name.starts_with('_') || names.contains(&name)
}

/// Whether `got` is `expected`: to the bit, or for the functions computed
/// from the real ones to rounding (Windows' own two builds differ so).
fn same(line: &Line, got: u64, expected: u64) -> bool {
    if got == expected {
        return true;
    }
    if exact(line.name) {
        return false;
    }
    let (got, expected, tolerance) = if float(line.name) {
        (f64::from(f32::from_bits(got as u32)), f64::from(f32::from_bits(expected as u32)), 2e-6)
    } else {
        (f64::from_bits(got), f64::from_bits(expected), 1e-12)
    };
    if expected.is_nan() || expected.is_infinite() {
        return (got.is_nan() && expected.is_nan()) || got == expected;
    }
    (got - expected).abs() <= tolerance * expected.abs().max(1.0)
}

fn check(line: &Line, got: Answer) {
    let ok = match (&got, &line.answer) {
        (Answer::Complex(re, im), Answer::Complex(expected_re, expected_im)) => same(line, *re, *expected_re) && same(line, *im, *expected_im),
        (Answer::Real(value), Answer::Real(expected)) => same(line, *value, *expected),
        _ => false,
    };
    assert!(ok, "{}: got {got:x?}", line.text);
}

#[test]
fn a_64_bit_program_s_complex_functions_answer_as_windows_does() {
    let ctx = x64().0;
    let all = lines(X64);
    assert_eq!(all.len(), 188);
    for line in &all {
        check(line, wide(&ctx, line));
    }
}

#[test]
fn a_32_bit_program_s_complex_functions_answer_as_windows_does() {
    let ctx = x86().0;
    // The x86 build's lines where they differ.
    let own = lines(X86);
    assert_eq!(own.len(), 2);
    for line in lines(X64).iter().filter(|line| !own.iter().any(|o| o.text.split("): ").next() == line.text.split("): ").next())).chain(&own) {
        check(line, narrow(&ctx, line));
    }
}

/// How the numbers travel, as the probe's own calls showed.
#[test]
fn complex_numbers_are_passed_as_windows_passes_them() {
    let said = |text: &'static str, what: &str| text.lines().find(|line| line.contains(what)).unwrap_or_else(|| panic!("no line {what}")).rsplit(' ').next().unwrap();
    let line = |name: &'static str, first: (f64, f64), answer: Answer| Line { name, first, second: None, real: None, answer, text: name };
    let (ctx64, ctx86) = (x64().0, x86().0);
    let block = |answer: Answer| match answer {
        Answer::Complex(re, im) => [re.to_le_bytes(), im.to_le_bytes(), [0x5A; 8]].concat().iter().map(|b| format!("{b:02x}")).collect::<String>(),
        Answer::Real(bits) => format!("{bits:016x}"),
    };
    let integer = |answer: Answer| match answer {
        Answer::Complex(re, im) => format!("{:016x}", re | im << 32),
        Answer::Real(bits) => format!("{bits:08x}"),
    };
    for (text, ctx, call) in [(X64, &ctx64, wide as fn(&ApiContext, &Line) -> Answer), (X86, &ctx86, narrow)] {
        assert_eq!(block(call(ctx, &line("conj", (3.0, 4.0), Answer::Complex(0, 0)))), said(text, "conj called"));
        assert_eq!(integer(call(ctx, &line("conjf", (3.0, 4.0), Answer::Complex(0, 0)))), said(text, "conjf called"));
        assert_eq!(block(call(ctx, &line("cabs", (3.0, 4.0), Answer::Real(0)))), said(text, "cabs called"));
        assert_eq!(integer(call(ctx, &line("cabsf", (3.0, 4.0), Answer::Real(0)))), said(text, "cabsf called"));
        // (The x86 build's builders' lines are the x64 build's.)
        assert_eq!(block(call(ctx, &line("_Cbuild", (1.5, -2.25), Answer::Complex(0, 0)))), said(X64, "_Cbuild(1.5,-2.25) called"));
        assert_eq!(integer(call(ctx, &line("_FCbuild", (1.5, -2.25), Answer::Complex(0, 0)))), said(X64, "_FCbuild(1.5,-2.25) called"));
    }
    assert_eq!(said(X64, "sizes:"), "_Fcomplex=8");
    // MSVCRT has none of them, the UCRT's `...l` are its `double` ones.
    assert_eq!(super::arg_count("cabsl"), super::arg_count("cabs"));
    assert_eq!(super::arg_count("_LCmulcr"), Some(3));
    assert_eq!(super::arg_count("_FCmulcr"), Some(2));
}
