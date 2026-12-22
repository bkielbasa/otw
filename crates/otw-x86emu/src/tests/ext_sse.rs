//! Hand-written SSE/SSE2 tests (#1321): MXCSR flags, unmasked `#XM`,
//! alignment `#GP`, FTZ/DAZ, the NaN rules and conversions that Unicorn
//! (QEMU 5.0) does not model, and the speed of a small SSE2 loop.

use super::pure::{machine, CODE, DATA};
use super::TestMemory;
use crate::{Cpu, Exit};

const IE: u32 = 1;
const DE: u32 = 2;
const ZE: u32 = 4;
const OE: u32 = 8;
const UE: u32 = 0x10;
const PE: u32 = 0x20;

fn run(code: &[u8], setup: impl FnOnce(&mut Cpu, &mut TestMemory)) -> (Cpu, TestMemory, Result<(), Exit>) {
    let (mut cpu, mut mem) = machine(code);
    setup(&mut cpu, &mut mem);
    let r = cpu.step(&mut mem);
    (cpu, mem, r)
}

fn ps(v: [f32; 4]) -> u128 {
    v.iter().rev().fold(0, |a, x| a << 32 | x.to_bits() as u128)
}

fn pd(v: [f64; 2]) -> u128 {
    (v[1].to_bits() as u128) << 64 | v[0].to_bits() as u128
}

/// `op xmm0, xmm1` with the given lanes and MXCSR: xmm0 and MXCSR after.
fn binop(code: &[u8], a: u128, b: u128, mxcsr: u32) -> (u128, u32, Result<(), Exit>) {
    let (cpu, _, r) = run(code, |cpu, _| {
        cpu.ext.xmm[0] = a;
        cpu.ext.xmm[1] = b;
        cpu.ext.mxcsr = mxcsr;
    });
    (cpu.ext.xmm[0], cpu.ext.mxcsr, r)
}

/// The flags of each lane are ORed into MXCSR; masked default results.
#[test]
fn packed_flags_and_masked_results() {
    // divps xmm0, xmm1: 1/0, 0/0, 1/3, 6/2.
    let (v, m, r) = binop(&[0x0F, 0x5E, 0xC1], ps([1.0, 0.0, 1.0, 6.0]), ps([0.0, 0.0, 3.0, 2.0]), 0x1F80);
    r.unwrap();
    assert_eq!(v, ps([f32::INFINITY, f32::from_bits(0xFFC0_0000), 1.0 / 3.0, 3.0]));
    assert_eq!(m, 0x1F80 | ZE | IE | PE);
    // addsd: overflow and inexact; only the low lane.
    let (v, m, _) = binop(&[0xF2, 0x0F, 0x58, 0xC1], pd([f64::MAX, 7.0]), pd([f64::MAX, 1.0]), 0x1F80);
    assert_eq!(v, pd([f64::INFINITY, 7.0]));
    assert_eq!(m & 0x3F, OE | PE);
    // mulss: underflow (tiny and inexact).
    let (v, m, _) = binop(&[0xF3, 0x0F, 0x59, 0xC1], ps([1e-30, 0.0, 0.0, 0.0]), ps([1e-15, 0.0, 0.0, 0.0]), 0x1F80);
    assert_eq!(v as u32, (1e-30f32 * 1e-15f32).to_bits());
    assert_eq!(m & 0x3F, UE | PE);
}

/// An unmasked exception: #XM, the destination unchanged, the flag set;
/// IE (before computing) keeps PE (after) from being raised.
#[test]
fn unmasked_exceptions_raise_xm_and_write_nothing() {
    let a = ps([1.0, 0.0, 1.0, 1.0]);
    // divps with ZE unmasked.
    let (v, m, r) = binop(&[0x0F, 0x5E, 0xC1], a, ps([0.0, 1.0, 3.0, 1.0]), 0x1F80 & !(ZE << 7));
    assert_eq!(r, Err(Exit::SimdFloatingPoint));
    assert_eq!(v, a);
    assert_eq!(m & 0x3F, ZE, "an unmasked pre-computation exception: post ones (PE of 1/3) not checked");
    // A masked pre-computation exception (IE of 0/0) does not stop the
    // post-computation check: PE (1/3), unmasked, is #XM.
    let a = ps([0.0, 1.0, 1.0, 1.0]);
    let (v, m, r) = binop(&[0x0F, 0x5E, 0xC1], a, ps([0.0, 3.0, 1.0, 1.0]), 0x1F80 & !(PE << 7));
    assert_eq!(r, Err(Exit::SimdFloatingPoint));
    assert_eq!((v, m & 0x3F), (a, IE | PE));
}

/// FTZ flushes tiny results to zero (UE and PE); DAZ reads denormals as
/// zero (no DE).
#[test]
fn flush_to_zero_and_denormals_are_zero() {
    let tiny = ps([1e-30, 0.0, 0.0, 0.0]);
    let (v, m, _) = binop(&[0xF3, 0x0F, 0x59, 0xC1], tiny, ps([1e-15, 0.0, 0.0, 0.0]), 0x9F80);
    assert_eq!(v as u32, 0);
    assert_eq!(m & 0x3F, UE | PE);
    let den = f32::from_bits(5);
    let (v, m, _) = binop(&[0xF3, 0x0F, 0x58, 0xC1], ps([den, 0.0, 0.0, 0.0]), ps([1.0, 0.0, 0.0, 0.0]), 0x1F80);
    assert_eq!((v as u32, m & 0x3F), ((den + 1.0).to_bits(), DE | PE));
    let (v, m, _) = binop(&[0xF3, 0x0F, 0x58, 0xC1], ps([den, 0.0, 0.0, 0.0]), ps([1.0, 0.0, 0.0, 0.0]), 0x1FC0);
    assert_eq!((v as u32, m & 0x3F), (1.0f32.to_bits(), 0));
    // minss/maxss under DAZ: the denormal read as +0 is what is returned
    // (measured, fpu1321: minss(den, 1) = 0, maxss(1, den) = 1).
    let (v, _, _) = binop(&[0xF3, 0x0F, 0x5D, 0xC1], ps([den, 0.0, 0.0, 0.0]), ps([1.0, 0.0, 0.0, 0.0]), 0x1FC0);
    assert_eq!(v as u32, 0);
    let (v, _, _) = binop(&[0xF3, 0x0F, 0x5F, 0xC1], ps([1.0, 0.0, 0.0, 0.0]), ps([den, 0.0, 0.0, 0.0]), 0x1FC0);
    assert_eq!(v as u32, 1.0f32.to_bits());
}

/// NaNs: the first operand's NaN wins (quieted), an SNaN raises IE;
/// min/max return the second operand on NaN or equal zeros.
#[test]
fn nan_rules() {
    let q1 = f32::from_bits(0x7FC0_0001);
    let s2 = f32::from_bits(0x7F80_0002);
    let (v, m, _) = binop(&[0xF3, 0x0F, 0x58, 0xC1], ps([q1, 0.0, 0.0, 0.0]), ps([s2, 0.0, 0.0, 0.0]), 0x1F80);
    assert_eq!((v as u32, m & 0x3F), (0x7FC0_0001, IE));
    let (v, _, _) = binop(&[0xF3, 0x0F, 0x58, 0xC1], ps([s2, 0.0, 0.0, 0.0]), ps([q1, 0.0, 0.0, 0.0]), 0x1F80);
    assert_eq!(v as u32, 0x7FC0_0002);
    // minss: NaN first -> the second; -0 vs +0 -> the second.
    let (v, m, _) = binop(&[0xF3, 0x0F, 0x5D, 0xC1], ps([q1, 0.0, 0.0, 0.0]), ps([2.0, 0.0, 0.0, 0.0]), 0x1F80);
    assert_eq!((v as u32, m & 0x3F), (2.0f32.to_bits(), IE));
    let (v, _, _) = binop(&[0xF3, 0x0F, 0x5D, 0xC1], ps([-0.0, 0.0, 0.0, 0.0]), ps([0.0, 0.0, 0.0, 0.0]), 0x1F80);
    assert_eq!(v as u32, 0);
}

/// Compares: the masks; ordered predicates raise IE on QNaNs, the
/// unordered ones only on SNaNs; comiss vs ucomiss.
#[test]
fn compares() {
    let nan = f32::from_bits(0x7FC0_0000);
    // cmpps xmm0, xmm1, pred
    for (pred, want, ie) in [(0u8, [0u32, !0, 0, 0], 0), (1, [!0, 0, 0, 0], IE), (3, [0, 0, 0, !0], 0), (4, [!0, 0, !0, !0], 0), (7, [!0, !0, !0, 0], 0)] {
        let (v, m, _) = binop(&[0x0F, 0xC2, 0xC1, pred], ps([1.0, 2.0, 3.0, nan]), ps([2.0, 2.0, 1.0, 1.0]), 0x1F80);
        let lanes: std::vec::Vec<u32> = (0..4).map(|i| (v >> (32 * i)) as u32).collect();
        assert_eq!(lanes, want, "pred {pred}");
        assert_eq!(m & 0x3F, ie, "pred {pred}");
    }
    // comiss / ucomiss with a QNaN: ZF PF CF, OF SF AF clear; IE only for comiss.
    for (op, ie) in [(0x2F, IE), (0x2E, 0)] {
        let (cpu, _, _) = run(&[0x0F, op, 0xC1], |cpu, _| {
            cpu.ext.xmm[0] = ps([nan, 0.0, 0.0, 0.0]);
            cpu.eflags |= crate::flags::OF | crate::flags::SF | crate::flags::AF;
        });
        assert_eq!(cpu.eflags & crate::flags::ARITH, crate::flags::ZF | crate::flags::PF | crate::flags::CF);
        assert_eq!(cpu.ext.mxcsr & 0x3F, ie);
    }
}

/// Conversions: rounding by MXCSR.RC, the integer indefinite on
/// overflow (IE), truncation for the `cvtt` forms.
#[test]
fn conversions() {
    // cvtsd2si eax, xmm1 under each RC on 2.5 and -2.5.
    for (rc, v, want) in [(0, 2.5f64, 2i32), (1, 2.5, 2), (2, 2.5, 3), (3, -2.5, -2), (0, 3.5, 4), (1, -2.5, -3)] {
        let (cpu, _, _) = run(&[0xF2, 0x0F, 0x2D, 0xC1], |cpu, _| {
            cpu.ext.xmm[1] = pd([v, 0.0]);
            cpu.ext.mxcsr = 0x1F80 | rc << 13;
        });
        assert_eq!((cpu.gpr[0] as i32, cpu.ext.mxcsr & 0x3F), (want, PE), "rc {rc} {v}");
    }
    // cvttss2si eax, xmm1 of 1e10: 0x80000000, IE.
    let (cpu, _, _) = run(&[0xF3, 0x0F, 0x2C, 0xC1], |cpu, _| cpu.ext.xmm[1] = ps([1e10, 0.0, 0.0, 0.0]));
    assert_eq!((cpu.gpr[0] as u32, cpu.ext.mxcsr & 0x3F), (0x8000_0000, IE));
    // cvtpd2ps: rounding to single, upper half zero.
    let (cpu, _, _) = run(&[0x66, 0x0F, 0x5A, 0xC1], |cpu, _| {
        cpu.ext.xmm[0] = !0;
        cpu.ext.xmm[1] = pd([0.1, -1e300]);
    });
    assert_eq!(cpu.ext.xmm[0], ps([0.1, f32::NEG_INFINITY, 0.0, 0.0]));
    assert_eq!(cpu.ext.mxcsr & 0x3F, OE | PE);
    // cvtdq2ps of 2^24 + 1: inexact.
    let (cpu, _, _) = run(&[0x0F, 0x5B, 0xC1], |cpu, _| cpu.ext.xmm[1] = (1 << 24) + 1);
    assert_eq!((cpu.ext.xmm[0] as u32, cpu.ext.mxcsr & 0x3F), (16_777_216f32.to_bits(), PE));
}

/// rcpps/rsqrtps: within 1.5 * 2^-12 relative; no flags.
#[test]
fn reciprocal_estimates() {
    for x in [1.0f32, 3.0, 0.7, 1234.5, 1e-20, 7e30] {
        let (cpu, _, _) = run(&[0x0F, 0x53, 0xC1], |cpu, _| cpu.ext.xmm[1] = ps([x, 0.0, 0.0, 0.0]));
        let got = f32::from_bits(cpu.ext.xmm[0] as u32) as f64;
        assert!((got * x as f64 - 1.0).abs() <= 1.5 / 4096.0, "rcp {x}: {got}");
        let (cpu, _, _) = run(&[0x0F, 0x52, 0xC1], |cpu, _| cpu.ext.xmm[1] = ps([x, 0.0, 0.0, 0.0]));
        let got = f32::from_bits(cpu.ext.xmm[0] as u32) as f64;
        assert!((got * (x as f64).sqrt() - 1.0).abs() <= 1.5 / 4096.0, "rsqrt {x}: {got}");
        assert_eq!(cpu.ext.mxcsr & 0x3F, 0);
    }
}

/// The aligned forms #GP on a misaligned operand; the unaligned ones do
/// not; movnt and the 16-byte integer forms too.
#[test]
fn alignment_checks() {
    // movaps xmm0, [DATA+8]; movups; movntps [DATA+8], xmm0; paddd xmm0, [DATA+8]; movdqu
    for (code, gp) in [
        (&[0x0F, 0x28, 0x05, 8, 0, 1, 0][..], true),
        (&[0x0F, 0x10, 0x05, 8, 0, 1, 0][..], false),
        (&[0x0F, 0x2B, 0x05, 8, 0, 1, 0][..], true),
        (&[0x66, 0x0F, 0xFE, 0x05, 8, 0, 1, 0][..], true),
        (&[0xF3, 0x0F, 0x6F, 0x05, 8, 0, 1, 0][..], false),
        (&[0x66, 0x0F, 0x58, 0x05, 8, 0, 1, 0][..], true),
        (&[0xF2, 0x0F, 0x58, 0x05, 8, 0, 1, 0][..], false),
    ] {
        let (cpu, _, r) = run(code, |_, _| {});
        assert_eq!(r == Err(Exit::GeneralProtection), gp, "{code:02X?}: {r:?}");
        if gp {
            assert_eq!(cpu.rip, CODE);
        }
    }
}

/// ldmxcsr with a reserved bit: #GP; stmxcsr stores it.
#[test]
fn ldmxcsr_and_stmxcsr() {
    let (_, _, r) = run(&[0x0F, 0xAE, 0x15, 0, 0, 1, 0], |_, m| m.poke(DATA, &0x1_0000u32.to_le_bytes()));
    assert_eq!(r, Err(Exit::GeneralProtection));
    let (cpu, _, r) = run(&[0x0F, 0xAE, 0x15, 0, 0, 1, 0], |_, m| m.poke(DATA, &0xFFC0u32.to_le_bytes()));
    r.unwrap();
    assert_eq!(cpu.ext.mxcsr, 0xFFC0);
    let (_, mem, _) = run(&[0x0F, 0xAE, 0x1D, 0, 0, 1, 0], |cpu, _| cpu.ext.mxcsr = 0x7F81);
    assert_eq!(mem.peek(DATA, 4), 0x7F81u32.to_le_bytes());
}

/// Integer SSE2: saturation, shifts beyond the width, pmaddwd, psadbw,
/// pshufd, maskmovdqu at DS:EDI.
#[test]
fn integer_forms() {
    let (v, _, _) = binop(&[0x66, 0x0F, 0xED, 0xC1], 0x7FFF_8000, 0x0001_FFFF, 0);
    assert_eq!(v, 0x7FFF_8000, "paddsw saturates");
    let (v, _, _) = binop(&[0x66, 0x0F, 0xF3, 0xC1], !0, 64, 0);
    assert_eq!(v, 0, "psllq by 64");
    let (v, _, _) = binop(&[0x66, 0x0F, 0xE2, 0xC1], 0x8000_0000, 40, 0);
    assert_eq!(v, 0xFFFF_FFFF, "psrad by 40 fills with the sign");
    let (v, _, _) = binop(&[0x66, 0x0F, 0xF5, 0xC1], 0x0003_0002, 0x0005_0004, 0);
    assert_eq!(v, 23, "pmaddwd");
    let (v, _, _) = binop(&[0x66, 0x0F, 0xF6, 0xC1], 0x0A_00_FF, 0x01_05_00, 0);
    assert_eq!(v, 9 + 5 + 255, "psadbw");
    let (v, _, _) = binop(&[0x66, 0x0F, 0x70, 0xC1, 0x1B], 0, 0x3_0000_0002_0000_0001_0000_0000, 0);
    assert_eq!(v, 0x0000_0000_0000_0001_0000_0002_0000_0003, "pshufd reverses");
    let (_, mem, _) = run(&[0x66, 0x0F, 0xF7, 0xC1], |cpu, m| {
        cpu.gpr[crate::reg::EDI] = DATA as u32 as u64;
        cpu.ext.xmm[0] = 0x1122_3344;
        cpu.ext.xmm[1] = 0x80_00_80_00;
        m.poke(DATA, &[0xAA; 4]);
    });
    assert_eq!(mem.peek(DATA, 4), [0xAA, 0x33, 0xAA, 0x11]);
}

/// Instructions per second of a small SSE2 loop (`--nocapture`): the
/// figure #1321 asks for.
#[test]
fn speed_of_an_sse2_loop() {
    // 0: mov ecx, N; 5: movdqa xmm1, [esi]; 9: paddd xmm0, xmm1;
    // d: mulpd xmm2, xmm3; 11: movdqa [esi+16], xmm0; 16: dec ecx; 17: jnz 5; 19: int3
    const N: u32 = 200_000;
    let mut code = std::vec![0xB9];
    code.extend_from_slice(&N.to_le_bytes());
    code.extend_from_slice(&[0x66, 0x0F, 0x6F, 0x0E, 0x66, 0x0F, 0xFE, 0xC1, 0x66, 0x0F, 0x59, 0xD3, 0x66, 0x0F, 0x7F, 0x46, 0x10, 0x49, 0x75, 0xEC, 0xCC]);
    let (mut cpu, mut mem) = machine(&code);
    cpu.gpr[crate::reg::ESI] = DATA;
    cpu.ext.xmm[2] = pd([1.0, 2.0]);
    cpu.ext.xmm[3] = pd([1.0000001, 0.9999999]);
    mem.poke(DATA, &1u128.to_le_bytes());
    let started = std::time::Instant::now();
    assert_eq!(cpu.run(&mut mem, u64::MAX), Exit::Breakpoint);
    let seconds = started.elapsed().as_secs_f64();
    assert_eq!(cpu.retired, 1 + 6 * N as u64 + 1);
    assert_eq!(cpu.ext.xmm[0], N as u128);
    std::println!("x86emu SSE2: {} instructions in {:.3} s: {:.1} million per second", cpu.retired, seconds, cpu.retired as f64 / seconds / 1e6);
}
