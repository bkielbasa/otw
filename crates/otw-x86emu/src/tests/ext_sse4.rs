//! Hand-written SSE3, SSSE3, POPCNT, SSE4.1 and SSE4.2 tests (#1330):
//! known answers at the edges (saturation, signs, imm8 selectors, the
//! string compares' index, mask and flags in each mode, NaNs and the
//! rounding modes of `round*`), the alignment `#GP` and `#UD` forms
//! Unicorn (QEMU 5.0) does not model, MXCSR's flags, CPUID.

use super::pure::{machine, DATA};
use super::TestMemory;
use crate::{reg, Cpu, Exit, Mode};

const IE: u32 = 1;
const DE: u32 = 2;
const PE: u32 = 0x20;
const CF: u32 = 1;
const PF: u32 = 4;
const AF: u32 = 0x10;
const ZF: u32 = 0x40;
const SF: u32 = 0x80;
const OF: u32 = 0x800;
const ARITH: u32 = CF | PF | AF | ZF | SF | OF;

/// One instruction in 32-bit mode (`long`: 64-bit).
fn step(code: &[u8], long: bool, setup: impl FnOnce(&mut Cpu, &mut TestMemory)) -> (Cpu, TestMemory, Result<(), Exit>) {
    let (mut cpu, mut mem) = machine(code);
    if long {
        cpu.mode = Mode::Long64;
    }
    setup(&mut cpu, &mut mem);
    let r = cpu.step(&mut mem);
    (cpu, mem, r)
}

/// `op xmm0, xmm1` (ModRM C1) on `a` and `b`: XMM0 after.
fn op2(code: &[u8], a: u128, b: u128) -> u128 {
    let (cpu, _, r) = step(code, false, |cpu, _| {
        cpu.ext.xmm[0] = a;
        cpu.ext.xmm[1] = b;
    });
    r.unwrap_or_else(|e| panic!("{code:02X?}: {e:?}"));
    cpu.ext.xmm[0]
}

/// `op xmm0, xmm1, imm8`.
fn op2i(code: &[u8], imm: u8, a: u128, b: u128) -> u128 {
    let mut c = code.to_vec();
    c.push(imm);
    op2(&c, a, b)
}

/// The run's fault.
fn fault(code: &[u8], setup: impl FnOnce(&mut Cpu, &mut TestMemory)) -> Exit {
    let (cpu, _, r) = step(code, false, setup);
    assert_eq!(cpu.rip, super::pure::CODE, "{code:02X?}: at the instruction");
    r.expect_err("a fault")
}

fn ps(v: [f32; 4]) -> u128 {
    v.iter().rev().fold(0, |a, x| a << 32 | x.to_bits() as u128)
}

fn pd(v: [f64; 2]) -> u128 {
    (v[1].to_bits() as u128) << 64 | v[0].to_bits() as u128
}

fn bytes(v: &[u8]) -> u128 {
    v.iter().rev().fold(0, |a, &b| a << 8 | b as u128)
}

fn words(v: &[u16]) -> u128 {
    v.iter().rev().fold(0, |a, &w| a << 16 | w as u128)
}

fn dwords(v: &[u32]) -> u128 {
    v.iter().rev().fold(0, |a, &d| a << 32 | d as u128)
}

#[test]
fn cpuid_reports_sse3_to_sse42_and_popcnt_only() {
    let wanted = 1 << 0 | 1 << 9 | 1 << 19 | 1 << 20 | 1 << 23;
    assert_eq!(crate::default_cpuid(1, 0)[2], wanted);
    assert_eq!(crate::x64_cpuid(1, 0)[2], wanted | 1 << 13, "and CMPXCHG16B");
    // No MONITOR (3), FMA (12), MOVBE (22), XSAVE (26), AVX (28).
    assert_eq!(crate::x64_cpuid(1, 0)[2] & (1 << 3 | 1 << 12 | 1 << 22 | 1 << 26 | 1 << 28), 0);
    assert_eq!(crate::x64_cpuid(0x8000_0001, 0)[2] & (1 << 5), 0, "no LZCNT (ABM)");
}

/// SSE3: the horizontal and alternating sums, the duplicating moves,
/// lddqu, the first operand's NaN, MXCSR's flags, alignment.
#[test]
fn sse3_forms() {
    let (a, b) = (ps([1.0, 2.0, 3.0, 4.0]), ps([10.0, 20.0, 30.0, 40.0]));
    assert_eq!(op2(&[0xF2, 0x0F, 0x7C, 0xC1], a, b), ps([3.0, 7.0, 30.0, 70.0]), "haddps");
    assert_eq!(op2(&[0xF2, 0x0F, 0x7D, 0xC1], a, b), ps([-1.0, -1.0, -10.0, -10.0]), "hsubps");
    assert_eq!(op2(&[0xF2, 0x0F, 0xD0, 0xC1], a, b), ps([-9.0, 22.0, -27.0, 44.0]), "addsubps");
    let (a, b) = (pd([1.0, 2.0]), pd([10.0, 20.0]));
    assert_eq!(op2(&[0x66, 0x0F, 0x7C, 0xC1], a, b), pd([3.0, 30.0]), "haddpd");
    assert_eq!(op2(&[0x66, 0x0F, 0x7D, 0xC1], a, b), pd([-1.0, -10.0]), "hsubpd");
    assert_eq!(op2(&[0x66, 0x0F, 0xD0, 0xC1], a, b), pd([-9.0, 22.0]), "addsubpd");
    let b = ps([1.0, 2.0, 3.0, 4.0]);
    assert_eq!(op2(&[0xF3, 0x0F, 0x12, 0xC1], 0, b), ps([1.0, 1.0, 3.0, 3.0]), "movsldup");
    assert_eq!(op2(&[0xF3, 0x0F, 0x16, 0xC1], 0, b), ps([2.0, 2.0, 4.0, 4.0]), "movshdup");
    assert_eq!(op2(&[0xF2, 0x0F, 0x12, 0xC1], 0, pd([5.0, 6.0])), pd([5.0, 5.0]), "movddup");

    // haddps: a QNaN and an SNaN in one sum give the first, IE for the
    // SNaN; an inexact sum PE.
    let nan = dwords(&[0x7FC0_0001, 0x7F80_0001, 1.0f32.to_bits(), 1e-10f32.to_bits()]);
    let (cpu, _, r) = step(&[0xF2, 0x0F, 0x7C, 0xC1], false, |cpu, _| cpu.ext.xmm[0] = nan);
    r.unwrap();
    assert_eq!(cpu.ext.xmm[0] as u32, 0x7FC0_0001);
    assert_eq!((cpu.ext.xmm[0] >> 32) as u32, 1.0f32.to_bits());
    assert_eq!(cpu.ext.mxcsr & 0x3F, IE | PE);

    // movddup and lddqu read anywhere; the packed forms and movsldup
    // want 16-byte alignment; lddqu has no register form.
    let (cpu, _, r) = step(&[0xF2, 0x0F, 0x12, 0x06], false, |cpu, m| {
        cpu.gpr[reg::ESI] = DATA + 4;
        m.poke(DATA + 4, &7.5f64.to_le_bytes());
    });
    r.unwrap();
    assert_eq!(cpu.ext.xmm[0], pd([7.5, 7.5]));
    let (cpu, _, r) = step(&[0xF2, 0x0F, 0xF0, 0x06], false, |cpu, m| {
        cpu.gpr[reg::ESI] = DATA + 3;
        m.poke(DATA + 3, &(1..=16).collect::<std::vec::Vec<u8>>());
    });
    r.unwrap();
    assert_eq!(cpu.ext.xmm[0], bytes(&(1..=16).collect::<std::vec::Vec<u8>>()));
    let misaligned = |cpu: &mut Cpu, _: &mut TestMemory| cpu.gpr[reg::ESI] = DATA + 8;
    assert_eq!(fault(&[0xF2, 0x0F, 0x7C, 0x06], misaligned), Exit::GeneralProtection, "haddps");
    assert_eq!(fault(&[0x66, 0x0F, 0xD0, 0x06], misaligned), Exit::GeneralProtection, "addsubpd");
    assert_eq!(fault(&[0xF3, 0x0F, 0x16, 0x06], misaligned), Exit::GeneralProtection, "movshdup");
    assert_eq!(fault(&[0xF2, 0x0F, 0xF0, 0xC1], |_, _| {}), Exit::InvalidOpcode, "lddqu xmm, xmm");
    assert_eq!(fault(&[0x0F, 0x7C, 0xC1], |_, _| {}), Exit::InvalidOpcode, "0F 7C without 66 or F2");
    assert_eq!(fault(&[0xF3, 0x0F, 0xD0, 0xC1], |_, _| {}), Exit::InvalidOpcode, "F3 0F D0");
    assert_eq!(fault(&[0x0F, 0x01, 0xC8], |_, _| {}), Exit::Unsupported, "monitor");
}

/// SSSE3 on XMM and MMX: pshufb's zeroing bit and index width,
/// saturating horizontal sums, pmaddubsw, pmulhrsw's rounding, psign,
/// pabs of the most negative, palignr's shifts.
#[test]
fn ssse3_forms() {
    let a = bytes(&(0x10..0x20).collect::<std::vec::Vec<u8>>());
    let mut sel: std::vec::Vec<u8> = (0..16).rev().collect();
    sel[3] = 0x80;
    sel[4] = 0x1F; // only the low 4 bits pick
    let mut want: std::vec::Vec<u8> = (0x10..0x20).rev().collect();
    want[3] = 0;
    want[4] = 0x1F;
    assert_eq!(op2(&[0x66, 0x0F, 0x38, 0x00, 0xC1], a, bytes(&sel)), bytes(&want), "pshufb");
    assert_eq!(op2(&[0x66, 0x0F, 0x38, 0x01, 0xC1], words(&[1, 2, 3, 4, 5, 6, 7, 8]), words(&[10, 20, 30, 40, 50, 60, 70, 80])), words(&[3, 7, 11, 15, 30, 70, 110, 150]), "phaddw");
    let sat = words(&[0x7FFF, 1, 0x8000, 0xFFFF, 0x8000, 1, 0x7FFF, 0xFFFF]);
    assert_eq!(op2(&[0x66, 0x0F, 0x38, 0x03, 0xC1], sat, 0) as u64, words(&[0x7FFF, 0x8000, 0x8001, 0x7FFE]) as u64, "phaddsw");
    assert_eq!(op2(&[0x66, 0x0F, 0x38, 0x07, 0xC1], sat, 0) as u64, words(&[0x7FFE, 0x8001, 0x8000, 0x7FFF]) as u64, "phsubsw");
    assert_eq!(op2(&[0x66, 0x0F, 0x38, 0x06, 0xC1], dwords(&[5, 3, 10, 1]), dwords(&[0, 1, 2, 3])), dwords(&[2, 9, u32::MAX, u32::MAX]), "phsubd");
    let maddub = op2(&[0x66, 0x0F, 0x38, 0x04, 0xC1], bytes(&[0xFF, 0xFF, 0xFF, 0xFF, 2, 3]), bytes(&[0x7F, 0x7F, 0x80, 0x80, 0xFF, 4]));
    assert_eq!(maddub as u64 & 0xFFFF_FFFF_FFFF, words(&[0x7FFF, 0x8000, 10]) as u64, "pmaddubsw saturates");
    assert_eq!(op2(&[0x66, 0x0F, 0x38, 0x0B, 0xC1], words(&[0x8000, 0x4000, 0xFFFF, 3]), words(&[0x8000, 0x4000, 1, 0x7FFF])) as u64, words(&[0x8000, 0x2000, 0, 3]) as u64, "pmulhrsw");
    assert_eq!(op2(&[0x66, 0x0F, 0x38, 0x08, 0xC1], bytes(&[5, 5, 5, 0x80]), bytes(&[1, 0, 0xFF, 0xFF])) as u32, 0x80FB_0005, "psignb");
    assert_eq!(op2(&[0x66, 0x0F, 0x38, 0x1C, 0xC1], 0, bytes(&[0x80, 0xFF, 1])) as u32, 0x0001_0180, "pabsb");
    assert_eq!(op2(&[0x66, 0x0F, 0x38, 0x1E, 0xC1], 0, dwords(&[0x8000_0000, (-5i32) as u32])) as u64, 0x5_8000_0000, "pabsd");
    let (hi, lo) = (a, bytes(&(0..16).collect::<std::vec::Vec<u8>>()));
    let palignr = [0x66, 0x0F, 0x3A, 0x0F, 0xC1];
    assert_eq!(op2i(&palignr, 0, hi, lo), lo);
    assert_eq!(op2i(&palignr, 4, hi, lo), lo >> 32 | hi << 96);
    assert_eq!(op2i(&palignr, 16, hi, lo), hi);
    assert_eq!(op2i(&palignr, 20, hi, lo), hi >> 32);
    assert_eq!(op2i(&palignr, 32, hi, lo), 0);
    assert_eq!(op2i(&palignr, 255, hi, lo), 0);

    // The MMX forms: 8 bytes, pshufb by 3 bits, then MMX mode.
    let (cpu, _, r) = step(&[0x0F, 0x38, 0x00, 0xC1, 0x0F, 0x3A, 0x0F, 0xD0, 0x03], false, |cpu, _| {
        cpu.ext.fpu.set_mm(0, 0x1716_1514_1312_1110);
        cpu.ext.fpu.set_mm(1, 0x8F0F_0001_0203_0405);
        cpu.ext.fpu.top = 3;
    });
    r.unwrap();
    assert_eq!(cpu.ext.fpu.mm(0), 0x0017_1011_1213_1415, "pshufb mm");
    assert_eq!((cpu.ext.fpu.top, cpu.ext.fpu.valid), (0, 0xFF), "MMX mode");
    let (mut cpu, mut mem) = machine(&[0x0F, 0x3A, 0x0F, 0xD0, 0x03]);
    cpu.ext.fpu.set_mm(2, 0x2726_2524_2322_2120);
    cpu.ext.fpu.set_mm(0, 0x0706_0504_0302_0100);
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.ext.fpu.mm(2), 0x2221_2007_0605_0403, "palignr mm2, mm0, 3");
    assert_eq!(fault(&[0xF3, 0x0F, 0x38, 0x00, 0xC1], |_, _| {}), Exit::InvalidOpcode, "F3 0F 38 00");
    assert_eq!(fault(&[0x66, 0x0F, 0x38, 0x00, 0x06], |cpu, _| cpu.gpr[reg::ESI] = DATA + 4), Exit::GeneralProtection, "pshufb xmm, m128 misaligned");
    // The MMX form reads 8 bytes anywhere.
    let (_, _, r) = step(&[0x0F, 0x38, 0x00, 0x06], false, |cpu, _| cpu.gpr[reg::ESI] = DATA + 4);
    r.unwrap();
}

/// In 64-bit mode the SSSE3 forms on MMX registers take the low three
/// bits of REX.R and REX.B register numbers, as the MMX forms do; XMM
/// forms take all four.
#[test]
fn ssse3_register_numbers_with_rex() {
    // 4D 0F 38 1C C1: pabsb mm0, mm1 with REX.R and REX.B (mm8, mm9 are mm0, mm1).
    let (cpu, _, r) = step(&[0x4D, 0x0F, 0x38, 0x1C, 0xC1], true, |cpu, _| {
        cpu.ext.fpu.set_mm(1, 0x80FF_0105);
        cpu.ext.xmm[8] = 7;
        cpu.ext.xmm[9] = 9;
    });
    r.unwrap();
    assert_eq!(cpu.ext.fpu.mm(0), 0x8001_0105);
    assert_eq!((cpu.ext.xmm[8], cpu.ext.xmm[9], cpu.ext.mxcsr), (7, 9, 0x1F80), "no XMM register written");
    // 66 4D 0F 3A 0F C1 04: palignr xmm8, xmm9, 4.
    let (cpu, _, r) = step(&[0x66, 0x4D, 0x0F, 0x3A, 0x0F, 0xC1, 0x04], true, |cpu, _| {
        cpu.ext.xmm[8] = 0x11;
        cpu.ext.xmm[9] = 0x2233_4455_6677;
    });
    r.unwrap();
    assert_eq!(cpu.ext.xmm[8], 0x2233 | 0x11 << 96);
}

#[test]
fn popcnt_counts_and_sets_only_zf() {
    for (v, count, flags) in [(0xF0F0u64, 8, 0), (0, 0, ZF), (u32::MAX as u64, 32, 0)] {
        let (cpu, _, r) = step(&[0xF3, 0x0F, 0xB8, 0xC1], false, |cpu, _| {
            cpu.gpr[reg::ECX] = v;
            cpu.eflags |= ARITH;
        });
        r.unwrap();
        assert_eq!((cpu.r32(reg::EAX), cpu.eflags & ARITH), (count, flags), "popcnt {v:#x}");
    }
    let (cpu, _, r) = step(&[0xF3, 0x48, 0x0F, 0xB8, 0xC1], true, |cpu, _| cpu.gpr[reg::ECX] = u64::MAX);
    r.unwrap();
    assert_eq!(cpu.gpr[reg::EAX], 64, "popcnt rax, rcx");
}

/// SSE4.1's integer forms: ptest's flags, the blends (XMM0 or imm8),
/// pmovsx/zx from registers and from memory of their size, multiplies,
/// min/max of each sign and size, packusdw, pcmpeqq/pcmpgtq,
/// phminposuw, mpsadbw, movntdqa.
#[test]
fn sse41_integer_forms() {
    for (a, b, flags) in [(0xF0u128, 0x0Fu128, ZF), (0xFF, 0x0F, CF), (0, 0, ZF | CF), (0xF0, 0x1F, 0)] {
        let (cpu, _, r) = step(&[0x66, 0x0F, 0x38, 0x17, 0xC1], false, |cpu, _| {
            cpu.ext.xmm[0] = a;
            cpu.ext.xmm[1] = b;
            cpu.eflags |= ARITH;
        });
        r.unwrap();
        assert_eq!(cpu.eflags & ARITH, flags, "ptest {a:#x} {b:#x}");
    }
    // pblendvb xmm1, xmm2 by XMM0's top bits; blendvps, blendvpd.
    let blendv = |op: u8, mask: u128| {
        let (cpu, _, r) = step(&[0x66, 0x0F, 0x38, op, 0xCA], false, |cpu, _| {
            cpu.ext.xmm[0] = mask;
            cpu.ext.xmm[1] = u128::MAX;
            cpu.ext.xmm[2] = 0;
        });
        r.unwrap();
        cpu.ext.xmm[1]
    };
    assert_eq!(blendv(0x10, bytes(&[0x80, 0x7F, 0xFF])), !0xFF00FF);
    assert_eq!(blendv(0x14, dwords(&[0x8000_0000, 0x7FFF_FFFF, 0xFFFF_FFFF, 0])), !dwords(&[u32::MAX, 0, u32::MAX, 0]));
    assert_eq!(blendv(0x15, 1u128 << 127), u64::MAX as u128);
    let (a, b) = (dwords(&[1, 2, 3, 4]), dwords(&[5, 6, 7, 8]));
    assert_eq!(op2i(&[0x66, 0x0F, 0x3A, 0x0C, 0xC1], 0b0101, a, b), dwords(&[5, 2, 7, 4]), "blendps");
    assert_eq!(op2i(&[0x66, 0x0F, 0x3A, 0x0D, 0xC1], 0b10, a, b), dwords(&[1, 2, 7, 8]), "blendpd");
    let (a, b) = (words(&[1, 2, 3, 4, 5, 6, 7, 8]), words(&[11, 12, 13, 14, 15, 16, 17, 18]));
    assert_eq!(op2i(&[0x66, 0x0F, 0x3A, 0x0E, 0xC1], 0xAA, a, b), words(&[1, 12, 3, 14, 5, 16, 7, 18]), "pblendw");

    let src = bytes(&[0x80, 0x7F, 0xFF, 1, 2, 3, 4, 5]);
    assert_eq!(op2(&[0x66, 0x0F, 0x38, 0x20, 0xC1], 0, src), words(&[0xFF80, 0x7F, 0xFFFF, 1, 2, 3, 4, 5]), "pmovsxbw");
    assert_eq!(op2(&[0x66, 0x0F, 0x38, 0x30, 0xC1], 0, src), words(&[0x80, 0x7F, 0xFF, 1, 2, 3, 4, 5]), "pmovzxbw");
    assert_eq!(op2(&[0x66, 0x0F, 0x38, 0x22, 0xC1], 0, src), 0xFFFF_FFFF_FFFF_FF80u128 | 0x7F << 64, "pmovsxbq");
    assert_eq!(op2(&[0x66, 0x0F, 0x38, 0x25, 0xC1], 0, dwords(&[0x8000_0000, 7])), dwords(&[0x8000_0000, u32::MAX, 7, 0]), "pmovsxdq");
    assert_eq!(op2(&[0x66, 0x0F, 0x38, 0x24, 0xC1], 0, words(&[0x8000, 2])), dwords(&[0xFFFF_8000, 0xFFFF_FFFF, 2, 0]), "pmovsxwq");
    // pmovzxbq m16 at the last two bytes of the data pages: only those read.
    let (cpu, _, r) = step(&[0x66, 0x0F, 0x38, 0x32, 0x06], false, |cpu, m| {
        cpu.gpr[reg::ESI] = DATA + 0x2000 - 2;
        m.poke(DATA + 0x2000 - 2, &[0x80, 0xFF]);
    });
    r.unwrap();
    assert_eq!(cpu.ext.xmm[0], 0x80 | 0xFF << 64, "pmovzxbq m16");
    // pmovsxbd m32, misaligned: no #GP.
    let (cpu, _, r) = step(&[0x66, 0x0F, 0x38, 0x21, 0x06], false, |cpu, m| {
        cpu.gpr[reg::ESI] = DATA + 1;
        m.poke(DATA + 1, &[0xFE, 1, 0x80, 0x7F]);
    });
    r.unwrap();
    assert_eq!(cpu.ext.xmm[0], dwords(&[0xFFFF_FFFE, 1, 0xFFFF_FF80, 0x7F]), "pmovsxbd m32");

    assert_eq!(op2(&[0x66, 0x0F, 0x38, 0x28, 0xC1], dwords(&[(-2i32) as u32, 9, 3, 9]), dwords(&[3, 9, (-4i32) as u32, 9])), ((-12i64 as u64 as u128) << 64) | (-6i64 as u64 as u128), "pmuldq");
    assert_eq!(op2(&[0x66, 0x0F, 0x38, 0x40, 0xC1], dwords(&[0x10000, u32::MAX, 7, 0x8000_0000]), dwords(&[0x10000, 5, 6, 2])), dwords(&[0, (-5i32) as u32, 42, 0]), "pmulld");
    assert_eq!(op2(&[0x66, 0x0F, 0x38, 0x38, 0xC1], bytes(&[0x80, 1]), bytes(&[0x7F, 0xFF])) as u16, 0xFF80, "pminsb");
    assert_eq!(op2(&[0x66, 0x0F, 0x38, 0x3C, 0xC1], bytes(&[0x80, 1]), bytes(&[0x7F, 0xFF])) as u16, 0x017F, "pmaxsb");
    assert_eq!(op2(&[0x66, 0x0F, 0x38, 0x39, 0xC1], dwords(&[u32::MAX, 1]), dwords(&[1, u32::MAX])) as u64, 0xFFFF_FFFF_FFFF_FFFF, "pminsd");
    assert_eq!(op2(&[0x66, 0x0F, 0x38, 0x3B, 0xC1], dwords(&[u32::MAX, 1]), dwords(&[1, u32::MAX])) as u64, 0x1_0000_0001, "pminud");
    assert_eq!(op2(&[0x66, 0x0F, 0x38, 0x3D, 0xC1], dwords(&[u32::MAX, 1]), dwords(&[1, u32::MAX])) as u64, 0x1_0000_0001, "pmaxsd");
    assert_eq!(op2(&[0x66, 0x0F, 0x38, 0x3F, 0xC1], dwords(&[u32::MAX, 1]), dwords(&[1, u32::MAX])) as u64, u64::MAX, "pmaxud");
    assert_eq!(op2(&[0x66, 0x0F, 0x38, 0x3A, 0xC1], words(&[0xFFFF, 1]), words(&[1, 0xFFFF])) as u32, 0x0001_0001, "pminuw");
    assert_eq!(op2(&[0x66, 0x0F, 0x38, 0x3E, 0xC1], words(&[0xFFFF, 1]), words(&[1, 0xFFFF])) as u32, 0xFFFF_FFFF, "pmaxuw");
    let packed = op2(&[0x66, 0x0F, 0x38, 0x2B, 0xC1], dwords(&[u32::MAX, 0x10000, 0x1234, 70000]), dwords(&[0, 1, 2, 3]));
    assert_eq!(packed, words(&[0, 0xFFFF, 0x1234, 0xFFFF, 0, 1, 2, 3]), "packusdw");
    let q = |lo: u64, hi: u64| lo as u128 | (hi as u128) << 64;
    assert_eq!(op2(&[0x66, 0x0F, 0x38, 0x29, 0xC1], q(5, 6), q(5, 7)), q(u64::MAX, 0), "pcmpeqq");
    assert_eq!(op2(&[0x66, 0x0F, 0x38, 0x37, 0xC1], q(u64::MAX, 2), q(1, 1)), q(0, u64::MAX), "pcmpgtq is signed");
    assert_eq!(op2(&[0x66, 0x0F, 0x38, 0x41, 0xC1], 0, words(&[5, 3, 9, 3, 7, 8, 9, 10])), 0x1_0003, "phminposuw: the first least");
    assert_eq!(op2(&[0x66, 0x0F, 0x38, 0x41, 0xC1], 0, words(&[0xFFFF; 8])), 0xFFFF, "phminposuw: index 0");

    let a = bytes(&(0..16).collect::<std::vec::Vec<u8>>());
    let b = bytes(&[0, 1, 2, 3, 4, 5, 6, 7]);
    let sad = |imm: u8| op2i(&[0x66, 0x0F, 0x3A, 0x42, 0xC1], imm, a, b);
    assert_eq!(sad(0), words(&[0, 4, 8, 12, 16, 20, 24, 28]), "mpsadbw blocks 0, 0");
    assert_eq!(sad(1), words(&[16, 12, 8, 4, 0, 4, 8, 12]), "mpsadbw: b's bytes 4-7");
    assert_eq!(sad(4), words(&[16, 20, 24, 28, 32, 36, 40, 44]), "mpsadbw: a from byte 4");

    // movntdqa: aligned memory only.
    let (cpu, _, r) = step(&[0x66, 0x0F, 0x38, 0x2A, 0x06], false, |cpu, m| {
        cpu.gpr[reg::ESI] = DATA + 16;
        m.poke(DATA + 16, &[9; 16]);
    });
    r.unwrap();
    assert_eq!(cpu.ext.xmm[0], bytes(&[9; 16]));
    assert_eq!(fault(&[0x66, 0x0F, 0x38, 0x2A, 0x06], |cpu, _| cpu.gpr[reg::ESI] = DATA + 8), Exit::GeneralProtection);
    assert_eq!(fault(&[0x66, 0x0F, 0x38, 0x2A, 0xC1], |_, _| {}), Exit::InvalidOpcode, "movntdqa xmm, xmm");
    assert_eq!(fault(&[0x66, 0x0F, 0x38, 0x17, 0x06], |cpu, _| cpu.gpr[reg::ESI] = DATA + 8), Exit::GeneralProtection, "ptest");
    assert_eq!(fault(&[0x0F, 0x38, 0x10, 0xC1], |_, _| {}), Exit::InvalidOpcode, "pblendvb without 66");
    assert_eq!(fault(&[0x0F, 0x38, 0x17, 0xC1], |_, _| {}), Exit::InvalidOpcode, "ptest without 66");
    assert_eq!(fault(&[0x66, 0x0F, 0x38, 0x18, 0xC1], |_, _| {}), Exit::InvalidOpcode, "AVX's vbroadcastss");
    assert_eq!(fault(&[0x0F, 0x38, 0xF0, 0x06], |_, _| {}), Exit::InvalidOpcode, "movbe");
}

/// pextrb/w/d/q and extractps to registers (zero-extended, 64 bits with
/// REX.W) and memory (their size); pinsrb/d/q, insertps's selectors.
#[test]
fn sse41_extracts_and_inserts() {
    let v = bytes(&(0x10..0x20).collect::<std::vec::Vec<u8>>());
    let extract = |code: &[u8], long: bool| {
        let (cpu, mem, r) = step(code, long, |cpu, m| {
            cpu.ext.xmm[1] = v;
            cpu.gpr[reg::EAX] = u64::MAX;
            cpu.gpr[reg::ESI] = DATA;
            m.poke(DATA, &[0xEE; 8]);
        });
        r.unwrap_or_else(|e| panic!("{code:02X?}: {e:?}"));
        (cpu.gpr[reg::EAX], mem.peek(DATA, 8))
    };
    assert_eq!(extract(&[0x66, 0x0F, 0x3A, 0x14, 0xC8, 0x15], false).0, 0x15, "pextrb eax, xmm1, 5 (of 15)");
    assert_eq!(extract(&[0x66, 0x0F, 0x3A, 0x14, 0xC8, 0x05], true).0, 0x15, "zero-extended to RAX");
    assert_eq!(extract(&[0x66, 0x0F, 0x3A, 0x15, 0xC8, 0x0F], false).0, 0x1F1E, "pextrw (of 7)");
    assert_eq!(extract(&[0x66, 0x0F, 0x3A, 0x16, 0xC8, 0x03], true).0, 0x1F1E_1D1C, "pextrd");
    assert_eq!(extract(&[0x66, 0x48, 0x0F, 0x3A, 0x16, 0xC8, 0x01], true).0, 0x1F1E_1D1C_1B1A_1918, "pextrq");
    assert_eq!(extract(&[0x66, 0x48, 0x0F, 0x3A, 0x17, 0xC8, 0x02], true).0, 0x1B1A_1918, "extractps r64");
    assert_eq!(extract(&[0x66, 0x0F, 0x3A, 0x14, 0x0E, 0x02], false).1, [0x12, 0xEE, 0xEE, 0xEE, 0xEE, 0xEE, 0xEE, 0xEE], "pextrb m8");
    assert_eq!(extract(&[0x66, 0x0F, 0x3A, 0x15, 0x0E, 0x01], false).1, [0x12, 0x13, 0xEE, 0xEE, 0xEE, 0xEE, 0xEE, 0xEE], "pextrw m16");
    assert_eq!(extract(&[0x66, 0x0F, 0x3A, 0x17, 0x0E, 0x01], false).1, [0x14, 0x15, 0x16, 0x17, 0xEE, 0xEE, 0xEE, 0xEE], "extractps m32");
    assert_eq!(extract(&[0x66, 0x48, 0x0F, 0x3A, 0x16, 0x0E, 0x00], true).1, [0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17], "pextrq m64");

    let insert = |code: &[u8], long: bool| {
        let (cpu, _, r) = step(code, long, |cpu, m| {
            cpu.ext.xmm[1] = 0;
            cpu.ext.xmm[2] = dwords(&[0xA0, 0xA1, 0xA2, 0xA3]);
            cpu.gpr[reg::EAX] = 0x1122_3344_5566_77AB;
            cpu.gpr[reg::ESI] = DATA + 1;
            m.poke(DATA + 1, &[0xC1, 0xC2, 0xC3, 0xC4, 0xC5, 0xC6, 0xC7, 0xC8]);
        });
        r.unwrap_or_else(|e| panic!("{code:02X?}: {e:?}"));
        cpu.ext.xmm[1]
    };
    assert_eq!(insert(&[0x66, 0x0F, 0x3A, 0x20, 0xC8, 0x1F], false), 0xABu128 << 120, "pinsrb xmm1, eax, 15 (of 15)");
    assert_eq!(insert(&[0x66, 0x0F, 0x3A, 0x20, 0x0E, 0x01], false), 0xC100, "pinsrb m8");
    assert_eq!(insert(&[0x66, 0x0F, 0x3A, 0x22, 0xC8, 0x02], false), 0x5566_77ABu128 << 64, "pinsrd");
    assert_eq!(insert(&[0x66, 0x48, 0x0F, 0x3A, 0x22, 0xC8, 0x01], true), 0x1122_3344_5566_77ABu128 << 64, "pinsrq");
    assert_eq!(insert(&[0x66, 0x48, 0x0F, 0x3A, 0x22, 0x0E, 0x00], true), 0xC8C7_C6C5_C4C3_C2C1, "pinsrq m64");
    // insertps: lane 3 of XMM2 into lane 1, lane 0 zeroed; from memory
    // bits 7-6 do not count.
    let (cpu, _, r) = step(&[0x66, 0x0F, 0x3A, 0x21, 0xCA, 0xD1], false, |cpu, _| {
        cpu.ext.xmm[1] = dwords(&[1, 2, 3, 4]);
        cpu.ext.xmm[2] = dwords(&[0xA0, 0xA1, 0xA2, 0xA3]);
    });
    r.unwrap();
    assert_eq!(cpu.ext.xmm[1], dwords(&[0, 0xA3, 3, 4]), "insertps");
    assert_eq!(insert(&[0x66, 0x0F, 0x3A, 0x21, 0x0E, 0xE8], false), dwords(&[0, 0, 0xC4C3_C2C1, 0]) , "insertps m32");
}

/// roundps..roundsd: each rounding mode on halves of each sign, MXCSR's
/// mode with bit 2, PE unless bit 3, NaNs, denormals (no DE; DAZ),
/// infinities, the unmasked PE.
#[test]
fn sse41_rounds() {
    let b = ps([2.5, -2.5, 0.5, -0.5]);
    let roundps = [0x66, 0x0F, 0x3A, 0x08, 0xC1];
    assert_eq!(op2i(&roundps, 0, 0, b), ps([2.0, -2.0, 0.0, -0.0]), "nearest");
    assert_eq!(op2i(&roundps, 1, 0, b), ps([2.0, -3.0, 0.0, -1.0]), "down");
    assert_eq!(op2i(&roundps, 2, 0, b), ps([3.0, -2.0, 1.0, -0.0]), "up");
    assert_eq!(op2i(&roundps, 3, 0, b), ps([2.0, -2.0, 0.0, -0.0]), "toward zero");
    let run = |code: &[u8], a: u128, b: u128, mxcsr: u32| {
        let (cpu, _, r) = step(code, false, |cpu, _| {
            cpu.ext.xmm[0] = a;
            cpu.ext.xmm[1] = b;
            cpu.ext.mxcsr = mxcsr;
        });
        (cpu.ext.xmm[0], cpu.ext.mxcsr, r)
    };
    let (v, m, _) = run(&[0x66, 0x0F, 0x3A, 0x08, 0xC1, 0x04], 0, b, 0x1F80 | 1 << 13);
    assert_eq!((v, m), (ps([2.0, -3.0, 0.0, -1.0]), 0x1F80 | 1 << 13 | PE), "bit 2: MXCSR's mode (down); PE");
    let (_, m, _) = run(&[0x66, 0x0F, 0x3A, 0x08, 0xC1, 0x08], 0, b, 0x1F80);
    assert_eq!(m, 0x1F80, "bit 3: no PE");
    let (_, m, _) = run(&[0x66, 0x0F, 0x3A, 0x08, 0xC1, 0x00], 0, ps([2.0, -3.0, 1e20, f32::INFINITY]), 0x1F80);
    assert_eq!(m, 0x1F80, "exact: no PE");
    let (v, m, _) = run(&[0x66, 0x0F, 0x3A, 0x09, 0xC1, 0x02], 0, pd([1.0000001, -1e300]), 0x1F80);
    assert_eq!((v, m), (pd([2.0, -1e300]), 0x1F80 | PE), "roundpd up");
    let (v, _, _) = run(&[0x66, 0x0F, 0x3A, 0x0B, 0xC1, 0x01], pd([9.0, 8.0]), pd([-0.25, 7.0]), 0x1F80);
    assert_eq!(v, pd([-1.0, 8.0]), "roundsd: the low lane, the high one kept");
    let (v, _, _) = run(&[0x66, 0x0F, 0x3A, 0x0A, 0xC1, 0x03], ps([9.0, 8.0, 7.0, 6.0]), ps([-3.75, 1.0, 1.0, 1.0]), 0x1F80);
    assert_eq!(v, ps([-3.0, 8.0, 7.0, 6.0]), "roundss");
    // An SNaN: quieted, IE; a QNaN: as it is, nothing.
    let (v, m, _) = run(&[0x66, 0x0F, 0x3A, 0x0A, 0xC1, 0x00], 0, 0x7F80_0001, 0x1F80);
    assert_eq!((v as u32, m), (0x7FC0_0001, 0x1F80 | IE));
    let (v, m, _) = run(&[0x66, 0x0F, 0x3A, 0x0A, 0xC1, 0x00], 0, 0xFFC0_0005, 0x1F80);
    assert_eq!((v as u32, m), (0xFFC0_0005, 0x1F80));
    // A denormal: no DE; up gives 1 and PE; DAZ reads it as +0.
    let (v, m, _) = run(&[0x66, 0x0F, 0x3A, 0x0A, 0xC1, 0x02], 0, 1, 0x1F80);
    assert_eq!((v as u32, m & 0x3F), (1.0f32.to_bits(), PE));
    let (v, m, _) = run(&[0x66, 0x0F, 0x3A, 0x0A, 0xC1, 0x02], 0, 1, 0x1F80 | 0x40);
    assert_eq!((v as u32, m & 0x3F), (0, 0), "DAZ");
    let _ = DE;
    // Unmasked PE: #XM, the destination as it was, PE set.
    let (v, m, r) = run(&[0x66, 0x0F, 0x3A, 0x08, 0xC1, 0x00], 7, b, 0x1F80 & !0x1000);
    assert_eq!((v, m & 0x3F, r), (7, PE, Err(Exit::SimdFloatingPoint)));
    assert_eq!(fault(&[0x66, 0x0F, 0x3A, 0x08, 0x06, 0x00], |cpu, _| cpu.gpr[reg::ESI] = DATA + 4), Exit::GeneralProtection, "roundps m128 misaligned");
    let (_, _, r) = step(&[0x66, 0x0F, 0x3A, 0x0B, 0x06, 0x00], false, |cpu, _| cpu.gpr[reg::ESI] = DATA + 4);
    r.expect("roundsd m64 anywhere");
}

/// dpps/dppd: products by imm8's high bits, sums into its low bits'
/// lanes, a NaN through, the alignment.
#[test]
fn sse41_dot_products() {
    let (a, b) = (ps([1.0, 2.0, 3.0, 4.0]), ps([5.0, 6.0, 7.0, 8.0]));
    let dpps = [0x66, 0x0F, 0x3A, 0x40, 0xC1];
    assert_eq!(op2i(&dpps, 0xF1, a, b), ps([70.0, 0.0, 0.0, 0.0]));
    assert_eq!(op2i(&dpps, 0x3E, a, b), ps([0.0, 17.0, 17.0, 17.0]));
    assert_eq!(op2i(&dpps, 0x0F, a, b), 0, "no products: +0 everywhere");
    let nan = op2i(&dpps, 0xF1, ps([f32::from_bits(0x7FC0_1234), 2.0, 3.0, 4.0]), b);
    assert_eq!(nan as u32, 0x7FC0_1234, "a NaN product goes through the sums");
    assert_eq!(op2i(&[0x66, 0x0F, 0x3A, 0x41, 0xC1], 0x31, pd([1.0, 2.0]), pd([3.0, 4.0])), pd([11.0, 0.0]), "dppd");
    assert_eq!(op2i(&[0x66, 0x0F, 0x3A, 0x41, 0xC1], 0x12, pd([1.0, 2.0]), pd([3.0, 4.0])), pd([0.0, 3.0]), "dppd");
    assert_eq!(fault(&[0x66, 0x0F, 0x3A, 0x40, 0x06, 0xFF], |cpu, _| cpu.gpr[reg::ESI] = DATA + 8), Exit::GeneralProtection);
}

/// A string compare: `code` (ModRM C1: xmm0, xmm1) with xmm0 = `a`,
/// xmm1 = `b`, EAX and EDX the lengths: ECX, XMM0 and the flags after.
fn pcmp(code: &[u8], a: &[u8], b: &[u8], eax: u64, edx: u64, long: bool) -> (u64, u128, u32) {
    let (cpu, _, r) = step(code, long, |cpu, _| {
        cpu.ext.xmm[0] = bytes(a);
        cpu.ext.xmm[1] = bytes(b);
        cpu.gpr[reg::EAX] = eax;
        cpu.gpr[reg::EDX] = edx;
        cpu.gpr[reg::ECX] = u64::MAX;
        cpu.eflags |= ARITH;
    });
    r.unwrap_or_else(|e| panic!("{code:02X?}: {e:?}"));
    (cpu.gpr[reg::ECX], cpu.ext.xmm[0], cpu.eflags & ARITH)
}

fn istri(imm: u8, a: &[u8], b: &[u8]) -> (u32, u32) {
    let (ecx, _, f) = pcmp(&[0x66, 0x0F, 0x3A, 0x63, 0xC1, imm], a, b, 0, 0, false);
    (ecx as u32, f)
}

/// pcmpistri in each aggregation and polarity, the index's ends,
/// words, signed ranges, the flags.
#[test]
fn sse42_implicit_string_compares() {
    // Equal any: 'a' or 'b' in "xxbxa": j 2 and 4.
    assert_eq!(istri(0x00, b"ab\0", b"xxbxa\0"), (2, CF | ZF | SF));
    assert_eq!(istri(0x40, b"ab\0", b"xxbxa\0"), (4, CF | ZF | SF), "the most significant");
    assert_eq!(istri(0x00, b"ab\0", b"xyz\0"), (16, ZF | SF), "none: 16");
    assert_eq!(istri(0x00, b"\0", b"xyz\0"), (16, ZF | SF), "an empty set matches nothing");
    assert_eq!(istri(0x10, b"ab\0", b"axbxxxxxxxxxxxxx"), (1, CF | SF), "negated");
    // Ranges: a-z in "Hello": j 1-4; negated: invalid elements too;
    // masked negated: only the valid ones.
    assert_eq!(istri(0x04, b"az\0", b"Hello\0"), (1, CF | ZF | SF));
    assert_eq!(istri(0x44, b"az\0", b"Hello\0"), (4, CF | ZF | SF));
    assert_eq!(istri(0x14, b"az\0", b"Hello\0"), (0, CF | ZF | SF | OF));
    assert_eq!(istri(0x54, b"az\0", b"Hello\0"), (15, CF | ZF | SF | OF));
    assert_eq!(istri(0x74, b"az\0", b"Hello\0"), (0, CF | ZF | SF | OF), "masked: only H");
    assert_eq!(istri(0x04, b"azA\0", b"AAA\0"), (16, ZF | SF), "an odd end of a range does not count");
    // Equal each (strcmp): two invalid elements are equal; negated: the
    // first difference.
    assert_eq!(istri(0x18, b"abcd\0", b"abxd\0"), (2, CF | ZF | SF));
    assert_eq!(istri(0x18, b"abcd\0", b"abcd\0"), (16, ZF | SF));
    assert_eq!(istri(0x18, b"abcd\0", b"abc\0"), (3, CF | ZF | SF), "one ends first");
    assert_eq!(istri(0x08, b"abcd\0", b"abxd\0"), (0, CF | ZF | SF | OF));
    // Equal ordered (strstr): "lo" at 2; at 15 a partial match where the
    // string runs to the end of the operand.
    let hay = b"xxloxxxxxxxxxxxl";
    assert_eq!(istri(0x0C, b"lo\0", hay), (2, CF | SF));
    assert_eq!(istri(0x4C, b"lo\0", hay), (15, CF | SF));
    assert_eq!(istri(0x4C, b"lo\0", b"xxloxxxxxxl\0"), (2, CF | ZF | SF), "no partial match before the string's end");
    assert_eq!(istri(0x0C, b"\0", b"abc\0"), (0, CF | ZF | SF | OF), "an empty needle matches everywhere");
    assert_eq!(istri(0x4C, b"\0", b"abc\0"), (15, CF | ZF | SF | OF));
    assert_eq!(istri(0x0C, b"abcdefghijklmnop", b"abcdefghijklmnop"), (0, CF | OF), "full operands");
    // Signed bytes in ranges: -128..16 holds -1 and 5, unsigned 0x80..0x10 nothing.
    assert_eq!(istri(0x06, &[0x80, 0x10, 0], &[0xFF, 0x20, 0x05, 0x7F, 0]), (0, CF | ZF | SF | OF));
    assert_eq!(istri(0x46, &[0x80, 0x10, 0], &[0xFF, 0x20, 0x05, 0x7F, 0]), (2, CF | ZF | SF | OF));
    assert_eq!(istri(0x04, &[0x80, 0x10, 0], &[0xFF, 0x20, 0x05, 0x7F, 0]), (16, ZF | SF));
    // Words: 8 elements; a zero word ends a string.
    let w = |v: &[u16]| -> std::vec::Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect() };
    assert_eq!(istri(0x01, &w(&[0x0161, 0]), &w(&[0x61, 0x6100, 0x0161, 0])), (2, CF | ZF | SF));
    assert_eq!(istri(0x01, &w(&[0x0161, 0]), &w(&[0x61, 0x6100, 0x0162, 1, 1, 1, 1, 1])), (8, SF), "none: 8");
    assert_eq!(istri(0x07, &w(&[0x8000, 0x0010, 0]), &w(&[0xFFFF, 0x20, 0])), (0, CF | ZF | SF | OF), "signed words");
    assert_eq!(istri(0x05, &w(&[0x8000, 0x0010, 0]), &w(&[0xFFFF, 0x20, 0])), (8, ZF | SF), "unsigned words");
}

/// pcmpestri/pcmpestrm: |EAX| and |EDX| saturated (i32::MIN too), RAX
/// and RDX with REX.W; pcmpistrm's bit and expanded masks; ECX
/// zero-extended in 64-bit mode; the memory operand unaligned.
#[test]
fn sse42_explicit_lengths_masks_and_memory() {
    let mut hay = [b'x'; 16];
    hay[7] = b'b';
    let estri = |imm: u8, eax: u64, edx: u64| {
        let (ecx, _, f) = pcmp(&[0x66, 0x0F, 0x3A, 0x61, 0xC1, imm], b"abab", &hay, eax, edx, false);
        (ecx as u32, f)
    };
    assert_eq!(estri(0x00, (-2i64) as u64, 100), (7, CF | SF), "|-2| of the set, 16 of the string");
    assert_eq!(estri(0x00, 1, 100), (16, SF), "only 'a' counts");
    assert_eq!(estri(0x00, 2, (-7i64) as u64), (16, ZF | SF), "the string's first 7");
    assert_eq!(estri(0x00, 0x8000_0000, 8), (7, CF | ZF), "|i32::MIN| saturates");
    assert_eq!(estri(0x00, 0x1_0000_0002, 8), (7, CF | ZF | SF), "EAX only");
    let (ecx, _, f) = pcmp(&[0x66, 0x48, 0x0F, 0x3A, 0x61, 0xC1, 0x00], b"abab", &hay, 0x1_0000_0002, 8, true);
    assert_eq!((ecx, f), (7, CF | ZF), "REX.W: RAX, saturated; ECX zero-extended into RCX");
    let (ecx, _, _) = pcmp(&[0x66, 0x0F, 0x3A, 0x61, 0xC1, 0x00], b"abab", &hay, 2, 16, true);
    assert_eq!(ecx, 7, "RCX's upper half cleared");
    let (ecx, _, f) = pcmp(&[0x66, 0x48, 0x0F, 0x3A, 0x61, 0xC1, 0x00], b"abab", &hay, 0x8000_0000_0000_0000, 3, true);
    assert_eq!((ecx, f), (16, ZF), "|i64::MIN| saturates; 'b' past the string's 3");

    // pcmpistrm: the bits zero-extended, or bytes/words of ones; ECX kept.
    let (ecx, m, f) = pcmp(&[0x66, 0x0F, 0x3A, 0x62, 0xC1, 0x00], b"ab\0", b"xxbxa\0", 0, 0, false);
    assert_eq!((ecx, m, f), (u64::MAX, 0b10100, CF | ZF | SF));
    let (_, m, _) = pcmp(&[0x66, 0x0F, 0x3A, 0x62, 0xC1, 0x40], b"ab\0", b"xxbxa\0", 0, 0, false);
    assert_eq!(m, 0xFF << 32 | 0xFF << 16);
    let w = |v: &[u16]| -> std::vec::Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect() };
    let (_, m, _) = pcmp(&[0x66, 0x0F, 0x3A, 0x62, 0xC1, 0x41], &w(&[7, 0]), &w(&[7, 1, 7, 0]), 0, 0, false);
    assert_eq!(m, 0xFFFF << 32 | 0xFFFF, "words");
    let (_, m, f) = pcmp(&[0x66, 0x0F, 0x3A, 0x60, 0xC1, 0x08], b"abcd", b"abXd", 4, 3, false);
    assert_eq!((m, f), (0b1111_1111_1111_0011, CF | ZF | SF | OF), "pcmpestrm, equal each: past both ends equal, d past one");

    // A memory operand anywhere (no #GP), XMM0 kept by pcmpistri.
    let (cpu, _, r) = step(&[0x66, 0x0F, 0x3A, 0x63, 0x06, 0x00], false, |cpu, m| {
        cpu.ext.xmm[0] = bytes(b"z\0");
        cpu.gpr[reg::ESI] = DATA + 1;
        m.poke(DATA + 1, b"abcdzfgh\0");
    });
    r.unwrap();
    assert_eq!((cpu.r32(reg::ECX), cpu.ext.xmm[0]), (4, bytes(b"z\0")));
    assert_eq!(fault(&[0x0F, 0x3A, 0x63, 0xC1, 0x00], |_, _| {}), Exit::InvalidOpcode, "without 66");
}

/// crc32: CRC-32C of "123456789" (0xE3069283 with the usual inversions)
/// a byte, a word, a dword and a qword at a time, the flags kept.
#[test]
fn sse42_crc32() {
    let check = |code: &[u8], long: bool| {
        let (mut cpu, mut mem) = machine(code);
        if long {
            cpu.mode = Mode::Long64;
        }
        cpu.gpr[reg::EAX] = 0xFFFF_FFFF | if long { 0xAB << 40 } else { 0 };
        cpu.gpr[reg::ESI] = DATA;
        cpu.eflags |= ARITH;
        mem.poke(DATA, b"123456789");
        while cpu.rip < super::pure::CODE + code.len() as u64 {
            cpu.step(&mut mem).unwrap_or_else(|e| panic!("{code:02X?}: {e:?}"));
        }
        assert_eq!(cpu.gpr[reg::EAX] ^ 0xFFFF_FFFF, 0xE306_9283, "{code:02X?}");
        assert_eq!(cpu.eflags & ARITH, ARITH, "flags kept");
    };
    let mut bytewise = std::vec::Vec::new();
    for i in 0..9u8 {
        bytewise.extend_from_slice(&[0xF2, 0x0F, 0x38, 0xF0, 0x46, i]);
    }
    check(&bytewise, false);
    // dword "1234", word "56", byte '7', word "89".
    check(&[0xF2, 0x0F, 0x38, 0xF1, 0x06, 0x66, 0xF2, 0x0F, 0x38, 0xF1, 0x46, 4, 0xF2, 0x0F, 0x38, 0xF0, 0x46, 6, 0x66, 0xF2, 0x0F, 0x38, 0xF1, 0x46, 7], false);
    // 64-bit: crc32 rax, qword "12345678" (RAX's upper half not read),
    // then the byte '9' into EAX.
    check(&[0xF2, 0x48, 0x0F, 0x38, 0xF1, 0x06, 0xF2, 0x0F, 0x38, 0xF0, 0x46, 8], true);
    // crc32 eax, bh (no REX: the high byte), as of the byte in memory.
    let (cpu, _, r) = step(&[0xF2, 0x0F, 0x38, 0xF0, 0xC7], false, |cpu, _| cpu.gpr[reg::EBX] = 0x3100);
    r.unwrap();
    let (by_memory, _, r) = step(&[0xF2, 0x0F, 0x38, 0xF0, 0x06], false, |cpu, m| {
        cpu.gpr[reg::ESI] = DATA;
        m.poke(DATA, b"1");
    });
    r.unwrap();
    assert_eq!(cpu.r32(reg::EAX), by_memory.r32(reg::EAX));
    assert_ne!(cpu.r32(reg::EAX), 0);
    assert_eq!(fault(&[0xF3, 0x0F, 0x38, 0xF0, 0xC1], |_, _| {}), Exit::InvalidOpcode, "F3 0F 38 F0");
}
