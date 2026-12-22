//! Differential tests of x87, MMX, SSE and SSE2 (#1321) against Unicorn:
//! each form from random states (fixed seeds), the x87 registers bit for
//! bit, TOP, the tags, C0/C2/C3 (C1 where a form says), FCW, the XMM
//! registers, MXCSR's control bits, and what part 1 compares.
//!
//! Unicorn is QEMU 5.0's TCG, whose floating point differs from the
//! CPUs; these are not compared (the `pure` tests pin them):
//! - the exception flags of FSW and MXCSR, ES, B, SF (QEMU 5.0 merges
//!   none of its softfloat flags into either), C1's rounding direction;
//! - stack faults (QEMU has none): the states have the registers a form
//!   reads in use and room for what it pushes;
//! - unmasked exceptions (QEMU raises none but `fwait`'s): every state
//!   masks them;
//! - FTZ (QEMU 5.0 sets it on the x87's status, not SSE's): never set;
//! - two NaN operands of one SSE lane (QEMU picks by the x87's rule, the
//!   CPUs take the first): never generated;
//! - the x87's transcendental instructions, `fprem`'s partial reduction
//!   and `f2xm1` (QEMU computes in host doubles): compared to 2^-48
//!   relative, on arguments a double holds well; `fprem`/`fprem1` on
//!   small integers only;
//! - denormal x87 operands of `fxtract`, `fscale` (QEMU mishandles
//!   them), NaN operands of `fscale`, `fbstp` beyond 10^18;
//! - the exponent of an MMX register (the CPUs write all ones, QEMU
//!   leaves it);
//! - FIP, FCS, FOP, FDP, FDS and the reserved halves in `fnstenv`,
//!   `fnsave` and `fxsave` images (QEMU writes zeros or stale values),
//!   `fxsave`'s reserved bytes;
//! - misaligned SSE operands (QEMU 5.0 has no `#GP` for the aligned
//!   forms): only x87 forms get them; images never cross into the
//!   unmapped page (QEMU reads only the fields it uses);
//! - SNaNs loaded or stored by `fld`/`fst` m32/m64 (QEMU does not quiet
//!   them): never generated;
//! - OF, SF, AF after `fcomi`/`fucomi` (the CPUs clear them, QEMU leaves
//!   them);
//! - C0, C2, C3 after `fsqrt`, `fincstp`, `fdecstp` (undefined; QEMU
//!   changes them);
//! - `fscale` under PC other than 64 bits (QEMU rounds it by PC, which
//!   on the CPUs governs only add, subtract, multiply, divide and square
//!   root); `fisttp` of values beyond the integer (QEMU stores the
//!   saturated value, the CPUs the integer indefinite);
//! - `minps`..`maxsd` under DAZ (QEMU returns the denormal operand);
//! - `cvtpi2ps`/`cvtpi2pd` from memory (QEMU switches to MMX mode there
//!   too, the CPUs only for a register source).

use std::format;
use std::string::String;
use std::vec::Vec;

use unicorn_engine::{RegisterX86 as Ux, Unicorn};

use super::{compare, random_state, After, Oracle, Outcome, Rng, State, REGIONS, SELECTORS};
use crate::ext::{Extended, X80};
use crate::tests::TestMemory;
use crate::{Cpu, Exit, Seg};

mod long64;
mod sse4_forms;
mod sse_forms;
mod x87_forms;

/// What an x87/SSE form needs from its state and how it is compared.
pub(crate) mod k {
    /// Pushes one value: ST(7) empty.
    pub const PUSH: u32 = 1;
    /// Compared with a tolerance (QEMU's host doubles).
    pub const APPROX: u32 = 2;
    /// C1 compared.
    pub const C1: u32 = 4;
    /// Touches MMX registers: their exponents not compared.
    pub const MMX: u32 = 8;
    /// The x87 operands small integers.
    pub const SMALL_INT: u32 = 0x10;
    /// No NaN, infinity or denormal among the x87 operands.
    pub const FINITE: u32 = 0x20;
    /// x87 arguments moderate (|x| < 64), for the transcendentals.
    pub const MODERATE: u32 = 0x40;
    /// The SSE lanes are doubles (else singles); for scalar forms too.
    pub const PD: u32 = 0x80;
    /// No DAZ.
    pub const NO_DAZ: u32 = 0x100;
    /// x87 registers hold doubles only (exact in QEMU's double math).
    pub const DOUBLES: u32 = 0x200;
    /// MXCSR rounding to nearest only.
    pub const NEAREST: u32 = 0x400;
    /// No x87 denormal operands.
    pub const NO_DENORMAL: u32 = 0x800;
    /// Pushes two (ST(6), ST(7) empty).
    pub const PUSH2: u32 = 0x1000;
    /// The memory operand an environment, save or fxsave image: the
    /// bytes QEMU does not write as the CPUs do are not compared.
    pub const IMAGE: u32 = 0x2000;
    /// FCW: precision 64 bits only.
    pub const PC64: u32 = 0x4000;
    /// x87 operands at most 10^17 in magnitude (fbstp).
    pub const BCD: u32 = 0x8000;
    /// x87 operands of magnitude 2^-9 to 1/2 (f2xm1, fyl2xp1).
    pub const UNIT: u32 = 0x1_0000;
    /// ST(0) positive (fyl2x).
    pub const POSITIVE: u32 = 0x2_0000;
    /// ST(0) = k ST(1) + r with ST(1) a small integer and k >= 2
    /// (fprem, fprem1: QEMU's double arithmetic is exact there).
    pub const FPREM: u32 = 0x4_0000;
    /// The immediate below 8 (cmpps: QEMU's `#UD` for the others).
    pub const IMM8: u32 = 0x8_0000;
    /// Singles of moderate exponent, normal (rcpps, rsqrtps).
    pub const RCP: u32 = 0x10_0000;
    /// EDI in the data region (maskmovq).
    pub const EDI_DATA: u32 = 0x20_0000;
    /// A valid MXCSR value in memory (ldmxcsr).
    pub const MXCSR: u32 = 0x40_0000;
    /// No SNaN operands (QEMU 5.0 loads and stores them unquieted).
    pub const NO_SNAN: u32 = 0x80_0000;
    /// OF, SF, AF not compared (fcomi: QEMU leaves them, the CPUs clear).
    pub const FCOMI: u32 = 0x100_0000;
    /// C0, C2, C3 not compared (undefined; QEMU's fsqrt sets them).
    pub const NO_CC: u32 = 0x200_0000;
    /// No NaN lanes (horizontal sums, dot products: two NaNs meet in one
    /// operation, and QEMU picks between them by the x87's rule, #1330).
    pub const NO_NAN: u32 = 0x400_0000;
    /// Strings: elements of a small alphabet with zeros at times, small
    /// lengths in EAX and EDX at times (the SSE4.2 compares, #1330).
    pub const STRINGS: u32 = 0x800_0000;
    /// Register forms with two different registers (QEMU 5.0's
    /// horizontal sums write the destination while they read the source:
    /// `phaddw xmm1, xmm1` comes out wrong there, #1330).
    pub const DISTINCT: u32 = 0x1000_0000;
    /// TOP and the tags not compared: QEMU 5.0's SSSE3 forms on MMX
    /// registers do not enter MMX mode (the CPUs do, #1330).
    pub const NO_MMX_MODE: u32 = 0x2000_0000;
}

/// ModRM of an x87/SSE form.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum XM {
    /// The opcode bytes are the whole instruction (ModRM included).
    None,
    /// The last byte plus 0-7 (`D8 C0+i`).
    Spread,
    /// A memory operand, `reg` fixed.
    Mem(u8),
    /// Memory, any `reg`.
    MemAny,
    /// A register operand, `reg` fixed.
    Reg(u8),
    /// Registers only, any.
    RegAny,
    /// Register or memory, any `reg`.
    Any,
}

/// The memory operand's contents.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mt {
    F32,
    F64,
    F80,
    I16,
    I32,
    I64,
    Bcd,
    /// 4, 8, 16 bytes of lanes (singles or doubles by `k::PD`, or
    /// integers by `Lanes::Int`).
    M32,
    M64,
    M128,
    /// An image (environment, save area, fxsave): `n` bytes of a state.
    Image(usize),
}

/// What the XMM (and MM) registers hold.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Lanes {
    Float,
    Int,
}

#[derive(Clone)]
pub(crate) struct XForm {
    pub name: String,
    pub op: Vec<u8>,
    pub modrm: XM,
    pub imm: bool,
    pub mem: Mt,
    pub lanes: Lanes,
    pub kind: u32,
}

pub(crate) fn x(name: &str, op: &[u8], modrm: XM, mem: Mt, kind: u32) -> XForm {
    XForm { name: String::from(name), op: op.to_vec(), modrm, imm: false, mem, lanes: Lanes::Float, kind }
}

/// The extended state of a case.
#[derive(Clone, Debug)]
pub(crate) struct XState {
    pub ext: Extended,
    /// The memory operand's address.
    pub target: Option<u64>,
}

/// Where memory operands go: the first read-write region.
const DATA: u64 = 0x10000;
const DATA_LEN: u64 = 0x4000;

// Values.

fn f80_value(rng: &mut Rng, kind: u32) -> X80 {
    let sign = (rng.chance(40) as u16) << 15;
    if kind & k::SMALL_INT != 0 {
        let v = rng.below(2000) as i64 - 1000;
        let v = if v == 0 { 7 } else { v };
        return int80(v);
    }
    if kind & k::BCD != 0 {
        let v = (rng.next() % 100_000_000_000_000_000) as i64;
        let n = crate::ext::softfloat::Num::from_int(if rng.chance(50) { -v } else { v });
        let x = crate::ext::x87_value(n);
        // Some fractions.
        return if rng.chance(50) { X80::new(x.se.wrapping_sub(if x.se & 0x7FFF > 3 { 3 } else { 0 }), x.sig) } else { x };
    }
    if kind & k::UNIT != 0 {
        let e = 0x3FFF - 9 + rng.below(8) as u16;
        return X80::new(sign | e, rng.next() | 1 << 63);
    }
    if kind & k::MODERATE != 0 {
        let e = 0x3FFF - 8 + rng.below(14) as u16;
        let sig = rng.next() | 1 << 63;
        let sig = if kind & k::DOUBLES != 0 { sig & !0x7FF } else { sig };
        return X80::new(sign | e, sig);
    }
    let finite = kind & k::FINITE != 0;
    let doubles = kind & k::DOUBLES != 0;
    let choice = rng.below(100);
    let v = match choice {
        0..=4 => X80::new(sign, 0),
        5..=9 if !finite => X80::new(sign | 0x7FFF, 1 << 63),
        10..=12 if !finite => X80::new(sign | 0x7FFF, rng.next() | 3 << 62),
        13..=14 if !finite => X80::new(sign | 0x7FFF, (rng.next() & !(1 << 62)) | 1 << 63 | 1),
        15..=19 if !finite && kind & k::NO_DENORMAL == 0 => X80::new(sign, rng.next() >> (1 + rng.below(62))),
        20..=34 => int80(rng.below(100_000) as i64 - 50_000),
        35..=44 => {
            let e = rng.pick(&[1u16, 2, 0x3C00, 0x3C01, 0x43FE, 0x43FF, 0x3F80, 0x3F81, 0x407E, 0x407F, 0x7FFE, 0x7FFD]);
            X80::new(sign | e, rng.next() | 1 << 63)
        }
        _ => {
            let e = (0x3FFF + rng.below(160) as i64 - 80) as u16;
            X80::new(sign | e, rng.next() | 1 << 63)
        }
    };
    let v = if v.exp() == 0 && v.sig != 0 && kind & k::NO_DENORMAL != 0 { X80::new(v.se | 0x3FFF, v.sig | 1 << 63) } else { v };
    if doubles && v.exp() != 0x7FFF {
        // A double's significand (and exponent range).
        let e = v.exp();
        let e = if e == 0 { 0 } else { e.clamp(0x3FFF - 1000, 0x3FFF + 1000) };
        return X80::new((v.se & 0x8000) | e, v.sig & !0x7FF);
    }
    v
}

fn int80(v: i64) -> X80 {
    crate::ext::x87_value(crate::ext::softfloat::Num::from_int(v))
}

fn f64_value(rng: &mut Rng, finite: bool) -> u64 {
    let sign = (rng.chance(40) as u64) << 63;
    let frac = rng.next() & ((1 << 52) - 1);
    sign | match rng.below(100) {
        0..=4 => 0,
        5..=8 if !finite => 0x7FF0_0000_0000_0000,
        9..=11 if !finite => 0x7FF8_0000_0000_0000 | frac,
        12..=13 if !finite => 0x7FF0_0000_0000_0000 | (frac & !(1 << 51)) | 1,
        14..=18 => frac >> rng.below(52),
        19..=30 => {
            let v = rng.below(100_000) as f64 - 50_000.0;
            v.to_bits() & !(1 << 63)
        }
        31..=40 => (rng.pick(&[1u64, 2, 0x7FE, 0x7FD, 0x3FF, 0x380, 0x381, 0x47E, 0x47F, 0x36A, 0x369]) << 52) | frac,
        41..=50 => 0x3FF0_0000_0000_0000 | (frac >> rng.below(52)) << rng.below(2),
        _ => ((0x3FF + rng.below(200) - 100) << 52) | frac,
    }
}

fn f32_value(rng: &mut Rng, finite: bool) -> u32 {
    let sign = (rng.chance(40) as u32) << 31;
    let frac = rng.next() as u32 & 0x7F_FFFF;
    sign | match rng.below(100) {
        0..=4 => 0,
        5..=8 if !finite => 0x7F80_0000,
        9..=11 if !finite => 0x7FC0_0000 | frac,
        12..=13 if !finite => 0x7F80_0000 | (frac & !(1 << 22)) | 1,
        14..=18 => frac >> rng.below(23),
        19..=30 => (rng.below(100_000) as f32 - 50_000.0).to_bits() & !(1 << 31),
        31..=40 => (rng.pick(&[1u32, 2, 0xFE, 0xFD, 0x7F, 0x67, 0x68, 0x96, 0x97]) << 23) | frac,
        41..=50 => 0x3F80_0000 | (frac >> rng.below(23)) << rng.below(2),
        _ => ((0x7F + rng.below(60) as u32 - 30) << 23) | frac,
    }
}

fn quiet32(v: u32, kind: u32) -> u32 {
    if kind & k::NO_SNAN != 0 && v & 0x7F80_0000 == 0x7F80_0000 && v << 9 != 0 {
        v | 0x40_0000
    } else {
        v
    }
}

fn quiet64(v: u64, kind: u32) -> u64 {
    if kind & k::NO_SNAN != 0 && v & 0x7FF0_0000_0000_0000 == 0x7FF0_0000_0000_0000 && v << 12 != 0 {
        v | 1 << 51
    } else {
        v
    }
}

fn int_value(rng: &mut Rng) -> u64 {
    match rng.below(4) {
        0 => rng.next(),
        1 => rng.next() & 0x00FF_00FF_00FF_00FF,
        2 => rng.pick(&[0, u64::MAX, 0x8000_8000_8000_8000, 0x7FFF_7FFF_7FFF_7FFF, 0x8080_8080_8080_8080, 0x7F7F_7F7F_7F7F_7F7F]),
        _ => rng.next() ^ (rng.next() & rng.next()),
    }
}

/// 128 bits of lanes.
fn lanes128(rng: &mut Rng, form: &XForm) -> u128 {
    if form.kind & k::STRINGS != 0 {
        return string128(rng);
    }
    let v = any_lanes128(rng, form);
    if form.kind & k::NO_NAN == 0 {
        return v;
    }
    let lane = if form.kind & k::PD != 0 { 64 } else { 32 };
    no_double_nans(v, v, lane)
}

/// 16 bytes or 8 words of a string: an alphabet with its edges (signed
/// and unsigned), zeros at times, or anything.
fn string128(rng: &mut Rng) -> u128 {
    let mut v = 0u128;
    if rng.chance(35) {
        for i in 0..8 {
            let w: u16 = if rng.chance(6) { 0 } else { rng.pick(&[0x61, 0x62, 0x63, 0x8000, 0x7FFF, 0xFFFF, 0x0161, 0x6100]) };
            v |= (w as u128) << (16 * i);
        }
    } else if rng.chance(10) {
        v = rng.next() as u128 | (rng.next() as u128) << 64;
    } else {
        for i in 0..16 {
            let b: u8 = if rng.chance(5) { 0 } else { rng.pick(&[b'a', b'b', b'c', b'a', b'b', 0x80, 0xFF, 0x7F, 0x01]) };
            v |= (b as u128) << (8 * i);
        }
    }
    v
}

/// An explicit string length other than i32::MIN and i64::MIN: QEMU 5.0
/// takes their absolute values as negative lengths and runs off its
/// arrays (Unicorn crashes); `ext_sse4` has them.
pub(crate) fn not_min(v: u64) -> u64 {
    if v as u32 == 0x8000_0000 || v == 1 << 63 {
        v ^ 1
    } else {
        v
    }
}

/// A small explicit string length (EAX, EDX): -20..20, often in range.
pub(crate) fn string_length(rng: &mut Rng) -> i64 {
    rng.below(41) as i64 - 20
}

fn any_lanes128(rng: &mut Rng, form: &XForm) -> u128 {
    let finite = false;
    if form.kind & k::RCP != 0 {
        let mut v = 0u128;
        for i in 0..4 {
            let s = (rng.chance(30) as u32) << 31;
            v |= ((s | (0x7F + rng.below(80) as u32 - 40) << 23 | (rng.next() as u32 & 0x7F_FFFF)) as u128) << (32 * i);
        }
        return v;
    }
    match form.lanes {
        Lanes::Int => int_value(rng) as u128 | (int_value(rng) as u128) << 64,
        Lanes::Float if form.kind & k::PD != 0 => f64_value(rng, finite) as u128 | (f64_value(rng, finite) as u128) << 64,
        Lanes::Float => {
            let mut v = 0u128;
            for i in 0..4 {
                v |= (f32_value(rng, finite) as u128) << (32 * i);
            }
            v
        }
    }
}

fn is_nan_lane(v: u128, lane: u32) -> bool {
    if lane == 64 {
        let b = v as u64;
        b & 0x7FF0_0000_0000_0000 == 0x7FF0_0000_0000_0000 && b << 12 != 0
    } else {
        let b = v as u32;
        b & 0x7F80_0000 == 0x7F80_0000 && b << 9 != 0
    }
}

/// Replaces the lanes of `src` that are NaNs where `dst`'s are too.
fn no_double_nans(dst: u128, src: u128, lane: u32) -> u128 {
    let mut out = src;
    let mask = if lane == 64 { u64::MAX as u128 } else { 0xFFFF_FFFF };
    for i in 0..128 / lane {
        let (d, s) = (dst >> (i * lane), src >> (i * lane));
        if is_nan_lane(d, lane) && is_nan_lane(s, lane) {
            let one = if lane == 64 { 0x3FF0_0000_0000_0000u128 } else { 0x3F80_0000 };
            out = (out & !(mask << (i * lane))) | one << (i * lane);
        }
    }
    out
}

/// One case of an x87/SSE form.
pub(crate) fn generate(form: &XForm, rng: &mut Rng) -> (State, XState) {
    let mut state = random_state(rng);
    let mut ext = Extended::default();
    let f = &mut ext.fpu;
    let pc = if form.kind & k::PC64 != 0 { 3 } else { rng.pick(&[3u16, 3, 3, 3, 3, 2, 2, 0]) };
    f.cw = 0x40 | 0x3F | pc << 8 | (rng.below(4) as u16) << 10;
    f.top = rng.below(8) as u8;
    f.sw = (rng.next() as u16) & (0x3F | 0x4700) & !0x200;
    f.valid = 0xFF;
    for i in 0..8 {
        f.regs[i] = f80_value(rng, form.kind);
        if form.kind & k::NO_SNAN != 0 && f.regs[i].exp() == 0x7FFF && f.regs[i].sig << 1 != 0 {
            f.regs[i].sig |= 1 << 62;
        }
    }
    if form.kind & k::NEAREST != 0 {
        f.cw &= !0xC00;
    }
    if form.kind & k::POSITIVE != 0 {
        let p = f.phys(0);
        f.regs[p] = f.regs[p].with_sign(false);
    }
    if form.kind & k::FPREM != 0 {
        let b = 1 + rng.below(64) as i64;
        let a = b * (2 + rng.below(1000) as i64) + rng.below(b as u64) as i64;
        let (p0, p1) = (f.phys(0), f.phys(1));
        f.regs[p1] = int80(if rng.chance(30) { -b } else { b });
        f.regs[p0] = int80(if rng.chance(30) { -a } else { a });
    }
    if form.kind & k::EDI_DATA != 0 {
        state.regs[7] = (DATA + 0x200 + rng.below(0x1000)) as u32;
    }
    if form.kind & k::STRINGS != 0 {
        for r in [0, 2] {
            if rng.chance(75) {
                state.regs[r] = string_length(rng) as u32;
            }
            state.regs[r] = not_min(state.regs[r] as u64) as u32;
        }
    }
    if form.kind & (k::PUSH | k::PUSH2) != 0 {
        let p = f.phys(7);
        f.valid &= !(1 << p);
        if form.kind & k::PUSH2 != 0 {
            let p = f.phys(6);
            f.valid &= !(1 << p);
        }
    }
    let rc = if form.kind & k::NEAREST != 0 { 0 } else { rng.below(4) as u32 };
    ext.mxcsr = 0x1F80 | rc << 13 | (rng.next() as u32 & 0x3F);
    if form.kind & k::NO_DAZ == 0 && rng.chance(25) {
        ext.mxcsr |= 0x40;
    }
    for i in 0..8 {
        ext.xmm[i] = lanes128(rng, form);
    }
    // MMX registers: integers in the significands of some.
    if form.kind & k::MMX != 0 {
        for i in 0..8 {
            if rng.chance(70) {
                ext.fpu.regs[i] = X80::new(0xFFFF, int_value(rng));
            }
        }
    }

    // The code: prefixes (a segment override at times), opcode, ModRM.
    let mut code = Vec::new();
    let seg = rng.chance(10);
    if seg {
        code.push(0x64);
    }
    code.extend_from_slice(&form.op);
    let lane = if form.kind & k::PD != 0 { 64 } else { 32 };
    let reg_field = match form.modrm {
        XM::Mem(r) | XM::Reg(r) => r,
        _ => rng.below(8) as u8,
    };
    let memory = match form.modrm {
        XM::None | XM::RegAny | XM::Reg(_) => false,
        XM::Spread => {
            // (Not ST(7) when it is the empty one a push needs.)
            let n = if form.kind & (k::PUSH | k::PUSH2) != 0 { 6 } else { 8 };
            *code.last_mut().unwrap() += rng.below(n) as u8;
            false
        }
        XM::Mem(_) | XM::MemAny => true,
        XM::Any => rng.chance(40),
    };
    if !memory && matches!(form.modrm, XM::RegAny | XM::Reg(_) | XM::Any) {
        let mut rm = rng.below(8) as u8;
        if form.kind & k::DISTINCT != 0 && rm == reg_field {
            rm = (rm + 1) & 7;
        }
        code.push(0xC0 | reg_field << 3 | rm);
        if form.lanes == Lanes::Float && form.kind & k::MMX == 0 {
            let d = ext.xmm[reg_field as usize];
            ext.xmm[rm as usize] = no_double_nans(d, ext.xmm[rm as usize], lane);
        }
    }
    let mut image_at = None;
    if memory {
        let size = match form.mem {
            Mt::F32 | Mt::I32 | Mt::M32 => 4,
            Mt::F64 | Mt::I64 | Mt::M64 => 8,
            Mt::F80 | Mt::Bcd => 10,
            Mt::I16 => 2,
            Mt::M128 => 16,
            Mt::Image(n) => n as u64,
        };
        let align = if size >= 16 { 16 } else { 8 };
        let mut target = DATA + 0x100 + rng.below((DATA_LEN - 0x400) / align) * align;
        let roll = rng.below(100);
        // (Not misaligned: QEMU 5.0 does not check SSE alignment; not
        // across into the unmapped page for images: QEMU reads only the
        // fields it uses.)
        let x87 = (0xD8..=0xDF).contains(&form.op[0]);
        if roll < 4 && x87 && !matches!(form.mem, Mt::Image(_)) {
            // Read-only or crossing into the unmapped page.
            target = if rng.chance(50) { 0x14000 + rng.below(0x100) * 16 } else { 0x15000 - 1 - rng.below(size) };
        }
        image_at = Some(target);
        // The operand's value.
        let mut bytes = Vec::new();
        match form.mem {
            Mt::F32 => bytes.extend_from_slice(&quiet32(f32_value(rng, form.kind & k::FINITE != 0), form.kind).to_le_bytes()),
            Mt::F64 => bytes.extend_from_slice(&quiet64(f64_value(rng, form.kind & k::FINITE != 0), form.kind).to_le_bytes()),
            Mt::F80 => bytes.extend_from_slice(&f80_value(rng, form.kind).to_bytes()),
            Mt::I16 => bytes.extend_from_slice(&(int_value(rng) as u16).to_le_bytes()),
            Mt::I32 => bytes.extend_from_slice(&(int_value(rng) as u32).to_le_bytes()),
            Mt::I64 => bytes.extend_from_slice(&int_value(rng).to_le_bytes()),
            Mt::Bcd => {
                for _ in 0..9 {
                    bytes.push((rng.below(10) as u8) << 4 | rng.below(10) as u8);
                }
                bytes.push(if rng.chance(50) { 0x80 } else { 0 });
            }
            Mt::M32 if form.kind & k::MXCSR != 0 => {
                let v = 0x1F80 | (rng.below(4) as u32) << 13 | (rng.next() as u32 & 0x7F);
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            Mt::M32 | Mt::M64 | Mt::M128 => {
                let v = lanes128(rng, form);
                let d = ext.xmm[reg_field as usize];
                let v = if form.lanes == Lanes::Float && form.kind & k::MMX == 0 { no_double_nans(d, v, lane) } else { v };
                bytes.extend_from_slice(&v.to_le_bytes()[..size as usize]);
            }
            Mt::Image(n) => {
                for _ in 0..n {
                    bytes.push(rng.next() as u8);
                }
                image_fixup(rng, form, &mut bytes, &ext);
            }
        }
        for (i, &(start, len, _)) in REGIONS.iter().enumerate() {
            for (j, b) in bytes.iter().enumerate() {
                let a = target + j as u64;
                if a >= start && a < start + len {
                    state.memory[i][(a - start) as usize] = *b;
                }
            }
        }
        // ModRM: [disp32] or [base + disp8].
        let offset = if seg { target.wrapping_sub(super::FS_BASE) & 0xFFFF_FFFF } else { target };
        if rng.chance(60) {
            code.push(reg_field << 3 | 5);
            code.extend_from_slice(&(offset as u32).to_le_bytes());
        } else {
            let base = rng.pick(&[0u8, 1, 2, 3, 5, 6, 7]);
            let disp = rng.below(256) as u8;
            state.regs[base as usize] = (offset as u32).wrapping_sub(disp as i8 as i32 as u32);
            code.push(0x40 | reg_field << 3 | base);
            code.push(disp);
        }
    }
    if form.imm {
        let mut imm = if form.kind & k::IMM8 != 0 { rng.below(8) as u8 } else { rng.next() as u8 };
        if form.kind & k::STRINGS != 0 && (imm >> 2) & 3 == 3 {
            // Not "equal ordered": QEMU 5.0 misses its matches that run
            // past the end of the operand (`measured_sse4` has them).
            imm ^= 4;
        }
        code.push(imm);
    }
    state.code = code;
    state.code_at = super::CODE_AT;
    (state, XState { ext, target: image_at })
}

/// The bytes of an image QEMU writes otherwise than the CPUs (or not at
/// all): FIP, FCS, FOP, FDP, FDS and the reserved halves.
fn image_ignored(len: usize, offset: usize) -> bool {
    match len {
        512 => (5..24).contains(&offset),
        28 | 108 => matches!(offset, 2 | 3 | 6 | 7 | 10 | 11) || (12..28).contains(&offset),
        _ => false,
    }
}

/// Makes a random image loadable: sensible FCW/MXCSR, registers of the
/// kinds the other cases use.
fn image_fixup(rng: &mut Rng, form: &XForm, bytes: &mut [u8], ext: &Extended) {
    let n = bytes.len();
    let kind = form.kind & !(k::PUSH | k::PUSH2);
    let regs_at = match n {
        512 => {
            let cw = ext.fpu.cw;
            bytes[0..2].copy_from_slice(&cw.to_le_bytes());
            bytes[2..4].copy_from_slice(&(ext.fpu.status() & !0x80FF).to_le_bytes());
            bytes[24..28].copy_from_slice(&(0x1F80u32 | (rng.below(4) as u32) << 13).to_le_bytes());
            Some((32, 16))
        }
        28 | 108 => {
            bytes[0..2].copy_from_slice(&ext.fpu.cw.to_le_bytes());
            bytes[4..6].copy_from_slice(&(ext.fpu.status() & !0x80FF).to_le_bytes());
            if n == 108 {
                Some((28, 10))
            } else {
                None
            }
        }
        _ => None,
    };
    if let Some((at, step)) = regs_at {
        for i in 0..8 {
            let v = f80_value(rng, kind);
            bytes[at + step * i..at + step * i + 10].copy_from_slice(&v.to_bytes());
        }
    }
}

/// What a run left of the extended state.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct XAfter {
    /// Physical registers.
    pub regs: [X80; 8],
    pub sw: u16,
    pub cw: u16,
    pub tags: u16,
    /// XMM0-15 (8-15 zero in 32-bit mode).
    pub xmm: [u128; 16],
    pub mxcsr: u32,
}

impl XAfter {
    /// What a run of the interpreter left.
    pub(crate) fn of(cpu: &Cpu) -> XAfter {
        let f = &cpu.ext.fpu;
        XAfter { regs: f.regs, sw: f.status(), cw: f.cw, tags: f.tag_word(), xmm: cpu.ext.xmm, mxcsr: cpu.ext.mxcsr }
    }
}

fn run_ours(state: &State, xs: &XState) -> (After, XAfter) {
    let mut mem = TestMemory::default();
    mem.map(super::CODE, 0x1000, super::R | super::W | super::X);
    for (i, &(start, len, perms)) in REGIONS.iter().enumerate() {
        mem.map(start, len, perms);
        mem.poke(start, &state.memory[i]);
    }
    mem.poke(state.code_at, &state.code);
    let mut cpu = Cpu::new();
    for (i, v) in state.regs.iter().enumerate() {
        cpu.gpr[i] = *v as u64;
    }
    cpu.eflags = state.eflags;
    cpu.rip = state.code_at;
    cpu.selector = SELECTORS;
    cpu.base[Seg::Fs as usize] = super::FS_BASE;
    cpu.base[Seg::Gs as usize] = super::GS_BASE;
    cpu.ext = xs.ext.clone();
    let outcome = match cpu.step(&mut mem) {
        Ok(()) => Outcome::Done,
        Err(Exit::PageFault(f)) => Outcome::Fault(f.address, f.access),
        Err(Exit::InvalidOpcode) => Outcome::Vector(6),
        Err(Exit::GeneralProtection) => Outcome::Vector(13),
        Err(Exit::FloatingPoint) => Outcome::Vector(16),
        Err(Exit::SimdFloatingPoint) => Outcome::Vector(19),
        Err(other) => panic!("{other:?} from {:02X?}", state.code),
    };
    let mut regs = [0u32; 8];
    for (i, r) in regs.iter_mut().enumerate() {
        *r = cpu.gpr[i] as u32;
    }
    let after = After {
        outcome,
        regs,
        eip: cpu.rip as u32,
        eflags: cpu.eflags,
        memory: REGIONS.iter().map(|&(start, len, _)| mem.peek(start, len as usize)).collect(),
    };
    (after, XAfter::of(&cpu))
}

const XMMS: [Ux; 16] = [
    Ux::XMM0,
    Ux::XMM1,
    Ux::XMM2,
    Ux::XMM3,
    Ux::XMM4,
    Ux::XMM5,
    Ux::XMM6,
    Ux::XMM7,
    Ux::XMM8,
    Ux::XMM9,
    Ux::XMM10,
    Ux::XMM11,
    Ux::XMM12,
    Ux::XMM13,
    Ux::XMM14,
    Ux::XMM15,
];
const STS: [Ux; 8] = [Ux::ST0, Ux::ST1, Ux::ST2, Ux::ST3, Ux::ST4, Ux::ST5, Ux::ST6, Ux::ST7];

/// CR0.NE (x87 errors as #MF) and CR4.OSFXSR, OSXMMEXCPT.
pub(crate) fn enable_fpu(uc: &mut Unicorn<'static, ()>) {
    let cr0 = uc.reg_read(Ux::CR0).unwrap();
    uc.reg_write(Ux::CR0, cr0 | 1 << 5).unwrap();
    let cr4 = uc.reg_read(Ux::CR4).unwrap();
    uc.reg_write(Ux::CR4, cr4 | 1 << 9 | 1 << 10).unwrap();
}

/// Puts the x87 and SSE state (the first `n` XMM registers) in Unicorn.
pub(crate) fn put_ext(uc: &mut Unicorn<'static, ()>, ext: &Extended, n: usize) {
    let f = &ext.fpu;
    uc.reg_write(Ux::FPCW, f.cw as u64).unwrap();
    uc.reg_write(Ux::FPSW, f.status() as u64).unwrap();
    for i in 0..8u8 {
        uc.reg_write_long(STS[i as usize], &f.st(i).to_bytes()).unwrap();
    }
    uc.reg_write(Ux::FPTAG, f.tag_word() as u64).unwrap();
    uc.reg_write(Ux::MXCSR, ext.mxcsr as u64).unwrap();
    for i in 0..n {
        uc.reg_write_long(XMMS[i], &ext.xmm[i].to_le_bytes()).unwrap();
    }
}

/// The x87 and SSE state Unicorn has (the first `n` XMM registers).
pub(crate) fn get_ext(uc: &Unicorn<'static, ()>, n: usize) -> XAfter {
    let sw = uc.reg_read(Ux::FPSW).unwrap() as u16;
    let top = ((sw >> 11) & 7) as usize;
    let mut regs = [X80::ZERO; 8];
    for i in 0..8 {
        let b = uc.reg_read_long(STS[i]).unwrap();
        regs[(top + i) & 7] = X80::from_bytes(&b);
    }
    let mut xmm = [0u128; 16];
    for i in 0..n {
        let b = uc.reg_read_long(XMMS[i]).unwrap();
        let mut a = [0u8; 16];
        a.copy_from_slice(&b);
        xmm[i] = u128::from_le_bytes(a);
    }
    XAfter {
        regs,
        sw,
        cw: uc.reg_read(Ux::FPCW).unwrap() as u16,
        tags: uc.reg_read(Ux::FPTAG).unwrap() as u16,
        xmm,
        mxcsr: uc.reg_read(Ux::MXCSR).unwrap() as u32,
    }
}

impl Oracle {
    fn run_ext(&mut self, state: &State, xs: &XState) -> (After, XAfter) {
        put_ext(&mut self.uc, &xs.ext, 8);
        let after = self.run(state, false);
        (after, get_ext(&self.uc, 8))
    }
}

/// An x87 value as an f64 (for the tolerances).
fn approx(v: X80) -> f64 {
    let e = v.exp() as i32;
    let m = v.sig as f64 * 2f64.powi(-63);
    let x = if e == 0 { m * 2f64.powi(-16382) } else { m * 2f64.powi(e - 16383) };
    if v.sign() {
        -x
    } else {
        x
    }
}

fn close80(a: X80, b: X80) -> bool {
    if a == b {
        return true;
    }
    if a.exp() == 0x7FFF || b.exp() == 0x7FFF {
        return false;
    }
    let (x, y) = (approx(a), approx(b));
    (x - y).abs() <= 2f64.powi(-48) * x.abs().max(y.abs()).max(1.0)
}

/// The differences in the extended state, if any.
fn compare_ext(form: &XForm, ours: &XAfter, theirs: &XAfter, outcome: Outcome) -> Vec<String> {
    let mut why = Vec::new();
    let mut sw_mask = if form.kind & k::NO_CC != 0 { 0x3800 } else { 0x3800 | 0x4500 };
    if form.kind & k::C1 != 0 {
        sw_mask |= 0x200;
    }
    if form.kind & k::NO_MMX_MODE != 0 {
        sw_mask &= !0x3800;
    }
    if ours.sw & sw_mask != theirs.sw & sw_mask {
        why.push(format!("fsw: ours {:#06x}, unicorn {:#06x}", ours.sw, theirs.sw));
    }
    if ours.cw != theirs.cw {
        why.push(format!("fcw: ours {:#06x}, unicorn {:#06x}", ours.cw, theirs.cw));
    }
    let empty = |tw: u16, i: usize| form.kind & k::NO_MMX_MODE == 0 && (tw >> (2 * i)) & 3 == 3;
    for i in 0..8 {
        if empty(ours.tags, i) != empty(theirs.tags, i) {
            why.push(format!("R{i} empty: ours {}, unicorn {}", empty(ours.tags, i), empty(theirs.tags, i)));
            continue;
        }
        if empty(ours.tags, i) {
            continue;
        }
        let (a, b) = (ours.regs[i], theirs.regs[i]);
        let same = if form.kind & k::MMX != 0 {
            a.sig == b.sig
        } else if form.kind & k::APPROX != 0 {
            close80(a, b)
        } else {
            a == b
        };
        if !same {
            why.push(format!("R{i}: ours {:04x}:{:016x}, unicorn {:04x}:{:016x}", a.se, a.sig, b.se, b.sig));
        }
    }
    for i in 0..16 {
        if ours.xmm[i] != theirs.xmm[i] {
            why.push(format!("xmm{i}: ours {:032x}, unicorn {:032x}", ours.xmm[i], theirs.xmm[i]));
        }
    }
    if ours.mxcsr & !0x3F != theirs.mxcsr & !0x3F {
        why.push(format!("mxcsr: ours {:#x}, unicorn {:#x}", ours.mxcsr, theirs.mxcsr));
    }
    let _ = outcome;
    why
}

/// Runs `cases` cases of each form; panics listing the first differences.
/// The number of cases that ran to their end.
pub(crate) fn check_xforms(forms: &[XForm], cases: usize, seed: u64) -> usize {
    let mut oracle = Oracle::new();
    enable_fpu(&mut oracle.uc);
    let mut rng = Rng::new(seed);
    let mut failures = Vec::new();
    let mut done = 0;
    for form in forms {
        let mut failed = 0;
        for _ in 0..cases {
            let (state, xs) = generate(form, &mut rng);
            let (mut ours, xo) = run_ours(&state, &xs);
            let (theirs, xt) = oracle.run_ext(&state, &xs);
            if let (Mt::Image(n), Some(at)) = (form.mem, xs.target) {
                for (i, &(start, len, _)) in REGIONS.iter().enumerate() {
                    for off in 0..n {
                        let a = at + off as u64;
                        if a >= start && a < start + len && image_ignored(n, off) {
                            ours.memory[i][(a - start) as usize] = theirs.memory[i][(a - start) as usize];
                        }
                    }
                }
            }
            if ours.outcome == Outcome::Done {
                done += 1;
            }
            let mut why = Vec::new();
            if let Some(w) = compare(&state, &ours, &theirs, if form.kind & k::FCOMI != 0 { crate::flags::OF | crate::flags::SF | crate::flags::AF } else { 0 }, true, false) {
                why.push(w);
            }
            if ours.outcome == Outcome::Done && theirs.outcome == Outcome::Done {
                why.extend(compare_ext(form, &xo, &xt, ours.outcome));
            }
            if !why.is_empty() {
                failed += 1;
                if failed <= 3 && failures.len() < 40 {
                    failures.push(format!("{}: {:02X?} fpu {:?} mxcsr {:#x}:\n    {}", form.name, state.code, short(&xs), xs.ext.mxcsr, why.join("\n    ")));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{} differences:\n{}", failures.len(), failures.join("\n"));
    done
}

fn short(xs: &XState) -> String {
    let f = &xs.ext.fpu;
    let st: Vec<String> = (0..3).map(|i| format!("{:04x}:{:016x}", f.st(i).se, f.st(i).sig)).collect();
    format!("cw {:#x} sw {:#x} st {:?}", f.cw, f.status(), st)
}
