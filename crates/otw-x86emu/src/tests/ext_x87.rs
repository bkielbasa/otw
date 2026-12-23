//! Hand-written x87 tests (#1321): what Unicorn cannot check (exception
//! flags, C1, stack faults, unmasked exceptions and `#MF`, precision
//! control, the environment images) and the transcendental results
//! against references computed to 400 bits (mpmath), rounded to nearest.
//!
//! The values marked "measured" are those of a CPU (AMD EPYC 9V74, run
//! 50929157449 of `scripts/windows-oracle/fpu1321.c`, Windows Server 2025
//! and 2022 alike; see its notes).

use super::pure::{machine, CODE, DATA};
use super::TestMemory;
use crate::ext::{fsw, X80};
use crate::{Cpu, Exit};

const ONE: X80 = X80::new(0x3FFF, 1 << 63);
const IE: u16 = 1;
const DE: u16 = 2;
const ZE: u16 = 4;
const OE: u16 = 8;
const UE: u16 = 0x10;
const PE: u16 = 0x20;

/// Runs `code` to its end (or an exit), with `setup` first.
fn run(code: &[u8], setup: impl FnOnce(&mut Cpu, &mut TestMemory)) -> (Cpu, TestMemory, Result<(), Exit>) {
    let (mut cpu, mut mem) = machine(code);
    setup(&mut cpu, &mut mem);
    let end = CODE + code.len() as u64;
    let mut result = Ok(());
    while cpu.rip != end {
        if let Err(e) = cpu.step(&mut mem) {
            result = Err(e);
            break;
        }
    }
    (cpu, mem, result)
}

/// Pushes `v` (as `fld` would, without checks).
fn push(cpu: &mut Cpu, v: X80) {
    let f = &mut cpu.ext.fpu;
    f.top = (f.top + 7) & 7;
    f.regs[f.top as usize] = v;
    f.valid |= 1 << f.top;
}

fn flags(cpu: &Cpu) -> u16 {
    cpu.ext.fpu.sw & 0x3F
}

/// `fdiv dword [DATA]` after `fld1`, DATA = 3.0f: 1/3 under each
/// precision; C1 says whether it rounded up.
#[test]
fn precision_control_rounds_the_significand() {
    let code = [0xD9, 0xE8, 0xD8, 0x35, 0x00, 0x00, 0x01, 0x00];
    for (cw, sig, up) in [(0x37F, 0xAAAA_AAAA_AAAA_AAAB, true), (0x27F, 0xAAAA_AAAA_AAAA_A800, false), (0x07F, 0xAAAA_AB00_0000_0000, true)] {
        let (cpu, _, r) = run(&code, |cpu, mem| {
            cpu.ext.fpu.cw = cw;
            mem.poke(DATA, &3.0f32.to_bits().to_le_bytes());
        });
        r.unwrap();
        assert_eq!(cpu.ext.fpu.st(0), X80::new(0x3FFD, sig), "cw {cw:#x}");
        assert_eq!(flags(&cpu), PE);
        assert_eq!(cpu.ext.fpu.sw & fsw::C1 != 0, up, "C1 for cw {cw:#x}");
    }
}

/// The four rounding modes on 1/3 and -1/3.
#[test]
fn rounding_modes() {
    // fld1; fchs (when negative); fdiv dword [DATA]
    for (rc, neg, sig) in [(0, false, 0xAAAB), (1, false, 0xAAAA), (2, false, 0xAAAB), (3, false, 0xAAAA), (1, true, 0xAAAB), (2, true, 0xAAAA)] {
        let mut code = std::vec![0xD9, 0xE8];
        if neg {
            code.extend_from_slice(&[0xD9, 0xE0]);
        }
        code.extend_from_slice(&[0xD8, 0x35, 0x00, 0x00, 0x01, 0x00]);
        let (cpu, _, _) = run(&code, |cpu, mem| {
            cpu.ext.fpu.cw = 0x37F | rc << 10;
            mem.poke(DATA, &3.0f32.to_bits().to_le_bytes());
        });
        let v = cpu.ext.fpu.st(0);
        assert_eq!(v.sig & 0xFFFF, sig, "rc {rc} neg {neg}");
        assert_eq!(v.sign(), neg);
    }
}

/// Masked exceptions: the flags and default results.
#[test]
fn masked_exceptions_give_default_results() {
    // fld tbyte [DATA]; fld tbyte [DATA+16]; fdivp st(1), st
    let code = [0xDB, 0x2D, 0x00, 0x00, 0x01, 0x00, 0xDB, 0x2D, 0x10, 0x00, 0x01, 0x00, 0xDE, 0xF9];
    let max = X80::new(0x7FFE, u64::MAX);
    let tiny = X80::new(0x0001, 1 << 63);
    let inf = X80::new(0x7FFF, 1 << 63);
    let cases = [
        (ONE, X80::ZERO, X80::new(0x7FFF, 1 << 63), ZE),
        (X80::ZERO, X80::ZERO, X80::INDEFINITE, IE),
        (inf, inf, X80::INDEFINITE, IE),
        (max, X80::new(0x3FFE, 1 << 63), inf, OE | PE),
        (tiny, X80::new(0x4000, 0xC000_0000_0000_0000), X80::new(0, 0x2AAA_AAAA_AAAA_AAAB), UE | PE),
        (X80::new(0, 1 << 40), ONE, X80::new(0, 1 << 40), DE),
        (X80::new(0x4001, 3 << 62), X80::new(0x4000, 3 << 62), X80::new(0x4000, 1 << 63), 0),
    ];
    for (a, b, want, f) in cases {
        let (cpu, _, r) = run(&code, |_, mem| {
            mem.poke(DATA, &a.to_bytes());
            mem.poke(DATA + 16, &b.to_bytes());
        });
        r.unwrap();
        assert_eq!(cpu.ext.fpu.st(0), want, "{a:?} / {b:?}");
        assert_eq!(flags(&cpu), f, "{a:?} / {b:?}");
        assert_eq!(cpu.ext.fpu.sw & fsw::ES, 0);
    }
}

/// An unmasked zero divide leaves the stack, sets ES and B; the next
/// waiting instruction is `#MF` at itself; `fnclex` (no wait) clears.
#[test]
fn unmasked_exceptions_raise_mf_at_the_next_waiting_instruction() {
    // fld1; fldz; fdivp st(1), st; nop; fwait
    let code = [0xD9, 0xE8, 0xD9, 0xEE, 0xDE, 0xF9, 0x90, 0x9B];
    let (cpu, mut mem, r) = run(&code, |cpu, _| cpu.ext.fpu.cw = 0x37B);
    assert_eq!(r, Err(Exit::FloatingPoint));
    assert_eq!(cpu.rip, CODE + 7, "at the fwait");
    let f = &cpu.ext.fpu;
    assert_eq!(f.sw & (fsw::ES | fsw::B | ZE), fsw::ES | fsw::B | ZE);
    assert_eq!((f.top, f.st(0), f.st(1)), (6, X80::ZERO, ONE), "nothing popped or written");
    // Another x87 instruction (fld1) also faults; fnclex does not.
    let mut cpu2 = cpu.clone();
    mem.poke(CODE + 7, &[0xD9, 0xE8]);
    assert_eq!(cpu2.step(&mut mem), Err(Exit::FloatingPoint));
    mem.poke(CODE + 7, &[0xDB, 0xE2]);
    cpu2.step(&mut mem).unwrap();
    assert_eq!(cpu2.ext.fpu.sw & 0x80FF, 0);
    // An MMX instruction faults too (paddb mm0, mm1).
    let mut cpu3 = cpu.clone();
    mem.poke(CODE + 7, &[0x0F, 0xFC, 0xC1]);
    assert_eq!(cpu3.step(&mut mem), Err(Exit::FloatingPoint));
    assert_eq!(cpu3.ext.fpu.top, 6, "no MMX transition");
}

/// fldcw that unmasks a flag already set makes it pending.
#[test]
fn fldcw_unmasking_a_set_flag_makes_it_pending() {
    // fldcw [DATA]; fwait
    let (_, _, r) = run(&[0xD9, 0x2D, 0x00, 0x00, 0x01, 0x00, 0x9B], |cpu, mem| {
        cpu.ext.fpu.sw = ZE;
        mem.poke(DATA, &0x37Bu16.to_le_bytes());
    });
    assert_eq!(r, Err(Exit::FloatingPoint));
}

/// Unmasked overflow: into a register, the exponent scaled by 2^-24576;
/// into memory, nothing stored and no pop.
#[test]
fn unmasked_overflow_scales_or_stores_nothing() {
    // fld tbyte [DATA]; fmul st, st(0)
    let (cpu, _, r) = run(&[0xDB, 0x2D, 0x00, 0x00, 0x01, 0x00, 0xD8, 0xC8], |cpu, mem| {
        cpu.ext.fpu.cw = 0x377;
        mem.poke(DATA, &X80::new(0x7FFE, u64::MAX).to_bytes());
    });
    r.unwrap();
    assert_eq!(cpu.ext.fpu.st(0), X80::new(0x5FFE, 0xFFFF_FFFF_FFFF_FFFE));
    // Measured: sw 0xB8A8 (B, ES, C1 rounded up, OE, PE), 5ffe:ff..fe.
    assert_eq!(cpu.ext.fpu.status(), 0xB8A8);
    // fld tbyte [DATA]; fstp dword [DATA+0x20]
    let (cpu, mem, r) = run(&[0xDB, 0x2D, 0x00, 0x00, 0x01, 0x00, 0xD9, 0x1D, 0x20, 0x00, 0x01, 0x00], |cpu, mem| {
        cpu.ext.fpu.cw = 0x377;
        mem.poke(DATA, &X80::new(0x4000 + 200, 1 << 63).to_bytes());
        mem.poke(DATA + 0x20, &[0x55; 4]);
    });
    r.unwrap();
    assert_eq!(mem.peek(DATA + 0x20, 4), [0x55; 4]);
    assert_eq!(cpu.ext.fpu.top, 7, "not popped");
    assert_eq!(flags(&cpu) & OE, OE);
    // Masked: the infinity, popped.
    let (cpu, mem, _) = run(&[0xDB, 0x2D, 0x00, 0x00, 0x01, 0x00, 0xD9, 0x1D, 0x20, 0x00, 0x01, 0x00], |_, mem| {
        mem.poke(DATA, &X80::new(0x4000 + 200, 1 << 63).to_bytes());
    });
    assert_eq!(mem.peek(DATA + 0x20, 4), 0x7F80_0000u32.to_le_bytes());
    assert_eq!((cpu.ext.fpu.top, flags(&cpu)), (0, OE | PE));
}

/// Stack overflow and underflow, masked.
#[test]
fn stack_faults() {
    // Nine fld1: the ninth overflows.
    let code = [0xD9, 0xE8].repeat(9);
    let (cpu, _, r) = run(&code, |_, _| {});
    r.unwrap();
    let f = &cpu.ext.fpu;
    assert_eq!(f.st(0), X80::INDEFINITE);
    assert_eq!(f.sw & (IE | fsw::SF | fsw::C1), IE | fsw::SF | fsw::C1);
    // fadd st, st(1) on an empty stack.
    let (cpu, _, _) = run(&[0xD8, 0xC1], |_, _| {});
    let f = &cpu.ext.fpu;
    assert_eq!((f.st(0), f.empty(0)), (X80::INDEFINITE, false));
    assert_eq!(f.sw & (IE | fsw::SF | fsw::C1), IE | fsw::SF);
    // fstp dword [DATA] from an empty stack: the indefinite.
    let (_, mem, _) = run(&[0xD9, 0x1D, 0x00, 0x00, 0x01, 0x00], |_, _| {});
    assert_eq!(mem.peek(DATA, 4), 0xFFC0_0000u32.to_le_bytes());
    // Unmasked: nothing written.
    let (cpu, _, _) = run(&[0xD8, 0xC1], |cpu, _| cpu.ext.fpu.cw = 0x37E);
    assert!(cpu.ext.fpu.empty(0));
    assert_ne!(cpu.ext.fpu.sw & fsw::ES, 0);
}

/// fnstenv: the 28-byte image (reserved halves all ones, the full tag
/// word, FIP and FOP of the last instruction), then every exception
/// masked; fldenv takes it back.
#[test]
fn fnstenv_image_and_fldenv() {
    // fld1; fnstenv [DATA]; fldcw [DATA+0x40]; fldenv [DATA]
    let code = [0xD9, 0xE8, 0xD9, 0x35, 0x00, 0x00, 0x01, 0x00];
    let (cpu, mem, _) = run(&code, |cpu, _| cpu.ext.fpu.cw = 0x360);
    let d = |i: u64| u32::from_le_bytes(mem.peek(DATA + i, 4).try_into().unwrap());
    assert_eq!(d(0), 0xFFFF_0360);
    assert_eq!(d(4), 0xFFFF_3800);
    assert_eq!(d(8), 0xFFFF_3FFF, "R7 valid, the others empty");
    assert_eq!(d(12), CODE as u32, "FIP: the fld1");
    assert_eq!(d(16) >> 16, 0x1E8, "FOP: D9 E8");
    assert_eq!(cpu.ext.fpu.cw, 0x37F, "masked after");
    let (cpu, _, _) = run(&[0xD9, 0x25, 0x00, 0x00, 0x01, 0x00], |_, m| m.poke(DATA, &mem.peek(DATA, 28)));
    let f = &cpu.ext.fpu;
    assert_eq!((f.cw, f.status(), f.valid), (0x360, 0x3800, 0x80));
}

/// fnsave writes the environment and the registers in stack order, then
/// initializes; frstor brings all back.
#[test]
fn fnsave_and_frstor() {
    // fnsave [DATA]; frstor [DATA]
    let (cpu, mem, _) = run(&[0xDD, 0x35, 0x00, 0x00, 0x01, 0x00], |cpu, _| {
        push(cpu, ONE);
        push(cpu, X80::new(0x4000, 1 << 63));
    });
    assert_eq!(cpu.ext.fpu, crate::ext::Fpu::default());
    assert_eq!(mem.peek(DATA + 28, 10), X80::new(0x4000, 1 << 63).to_bytes());
    assert_eq!(mem.peek(DATA + 38, 10), ONE.to_bytes());
    let image = mem.peek(DATA, 108);
    let (cpu, _, _) = run(&[0xDD, 0x25, 0x00, 0x00, 0x01, 0x00], |_, m| m.poke(DATA, &image));
    let f = &cpu.ext.fpu;
    assert_eq!((f.top, f.st(0), f.st(1), f.valid), (6, X80::new(0x4000, 1 << 63), ONE, 0xC0));
}

/// fxsave/fxrstor: 16-byte alignment, the abridged tags, MXCSR_MASK,
/// the registers in stack order; MXCSR with a reserved bit is #GP.
#[test]
fn fxsave_and_fxrstor() {
    let (_, _, r) = run(&[0x0F, 0xAE, 0x05, 0x08, 0x00, 0x01, 0x00], |_, _| {});
    assert_eq!(r, Err(Exit::GeneralProtection));
    // fxsave [DATA+0x100]
    let (cpu, mem, r) = run(&[0x0F, 0xAE, 0x05, 0x00, 0x01, 0x01, 0x00], |cpu, _| {
        push(cpu, ONE);
        cpu.ext.mxcsr = 0x1FA0;
        cpu.ext.xmm[3] = 0x0123_4567_89AB_CDEF_FEDC_BA98_7654_3210;
    });
    r.unwrap();
    let b = mem.peek(DATA + 0x100, 512);
    assert_eq!(&b[0..5], &[0x7F, 0x03, 0x00, 0x38, 0x80]);
    assert_eq!(u32::from_le_bytes(b[24..28].try_into().unwrap()), 0x1FA0);
    assert_eq!(u32::from_le_bytes(b[28..32].try_into().unwrap()), 0xFFFF);
    assert_eq!(&b[32..42], &ONE.to_bytes());
    assert_eq!(&b[160 + 48..160 + 64], &cpu.ext.xmm[3].to_le_bytes());
    // fxrstor [DATA+0x100] into a fresh CPU.
    let (cpu2, _, r) = run(&[0x0F, 0xAE, 0x0D, 0x00, 0x01, 0x01, 0x00], |_, m| m.poke(DATA + 0x100, &b));
    r.unwrap();
    assert_eq!(cpu2.ext.fpu.regs, cpu.ext.fpu.regs);
    assert_eq!((cpu2.ext.fpu.top, cpu2.ext.fpu.valid, cpu2.ext.mxcsr, cpu2.ext.xmm[3]), (7, 0x80, 0x1FA0, cpu.ext.xmm[3]));
    let mut bad = b.clone();
    bad[26] = 1;
    let (_, _, r) = run(&[0x0F, 0xAE, 0x0D, 0x00, 0x01, 0x01, 0x00], |_, m| m.poke(DATA + 0x100, &bad));
    assert_eq!(r, Err(Exit::GeneralProtection));
}

/// The constants are rounded by RC (fldpi, fldl2e, fldl2t).
#[test]
fn constants_follow_the_rounding_mode() {
    for (op, rc, sig) in [
        (0xEB, 0, 0xC90F_DAA2_2168_C235),
        (0xEB, 1, 0xC90F_DAA2_2168_C234),
        (0xEB, 2, 0xC90F_DAA2_2168_C235),
        (0xEA, 0, 0xB8AA_3B29_5C17_F0BC),
        (0xEA, 3, 0xB8AA_3B29_5C17_F0BB),
        (0xE9, 0, 0xD49A_784B_CD1B_8AFE),
        (0xE9, 2, 0xD49A_784B_CD1B_8AFF),
        (0xED, 0, 0xB172_17F7_D1CF_79AC),
        (0xEC, 0, 0x9A20_9A84_FBCF_F799),
        (0xED, 1, 0xB172_17F7_D1CF_79AB),
        (0xEC, 3, 0x9A20_9A84_FBCF_F798),
        (0xE9, 1, 0xD49A_784B_CD1B_8AFE),
    ] {
        let (cpu, _, _) = run(&[0xD9, op], |cpu, _| cpu.ext.fpu.cw = 0x37F | rc << 10);
        assert_eq!(cpu.ext.fpu.st(0).sig, sig, "D9 {op:02X} rc {rc}");
        assert_eq!(flags(&cpu), 0);
    }
}

/// fxam's classes, C1 the sign; fucom and fcom on NaNs.
#[test]
fn classify_and_compare() {
    let c = |v: X80| {
        let (cpu, _, _) = run(&[0xD9, 0xE5], |cpu, _| push(cpu, v));
        cpu.ext.fpu.sw & fsw::CC
    };
    assert_eq!(c(ONE), fsw::C2);
    assert_eq!(c(ONE.with_sign(true)), fsw::C2 | fsw::C1);
    assert_eq!(c(X80::ZERO), fsw::C3);
    assert_eq!(c(X80::new(0, 5)), fsw::C3 | fsw::C2);
    assert_eq!(c(X80::new(0x7FFF, 1 << 63)), fsw::C2 | fsw::C0);
    assert_eq!(c(X80::INDEFINITE), fsw::C0 | fsw::C1);
    assert_eq!(c(X80::new(0x3FFF, 5)), 0, "unnormal: unsupported");
    let (cpu, _, _) = run(&[0xD9, 0xE5], |_, _| {});
    assert_eq!(cpu.ext.fpu.sw & (fsw::C3 | fsw::C2 | fsw::C0), fsw::C3 | fsw::C0, "empty");
    // fucom / fcom st(1) with a QNaN: unordered; IE only for fcom.
    for (op, ie) in [([0xDD, 0xE1], 0), ([0xD8, 0xD1], IE)] {
        let (cpu, _, _) = run(&op, |cpu, _| {
            push(cpu, X80::INDEFINITE);
            push(cpu, ONE);
        });
        assert_eq!(cpu.ext.fpu.sw & (fsw::CC | 0x3F), fsw::C3 | fsw::C2 | fsw::C0 | ie);
    }
    // fcomi: EFLAGS, OF SF AF cleared.
    let (cpu, _, _) = run(&[0xDB, 0xF1], |cpu, _| {
        cpu.eflags |= crate::flags::OF | crate::flags::SF | crate::flags::AF;
        push(cpu, ONE);
        push(cpu, X80::new(0x4000, 1 << 63));
    });
    assert_eq!(cpu.eflags & crate::flags::ARITH, 0, "2 > 1: all clear");
}

/// fist out of range: the integer indefinite and IE; fist rounds by RC
/// and C1 says up; fbstp/fbld round trip.
#[test]
fn integer_and_bcd_stores() {
    // fild qword [DATA]; fistp dword [DATA+8]
    let (_, mem, _) = run(&[0xDF, 0x2D, 0, 0, 1, 0, 0xDB, 0x1D, 8, 0, 1, 0], |_, mem| mem.poke(DATA, &10_000_000_000i64.to_le_bytes()));
    assert_eq!(mem.peek(DATA + 8, 4), 0x8000_0000u32.to_le_bytes());
    // 2.5 to nearest: 2 (down, C1 0); 3.5: 4 (up, C1 1).
    for (v, want, up) in [(2.5f64, 2i32, false), (3.5, 4, true), (-3.5, -4, true)] {
        let (cpu, mem, _) = run(&[0xDD, 0x05, 0, 0, 1, 0, 0xDB, 0x1D, 8, 0, 1, 0], |_, mem| mem.poke(DATA, &v.to_bits().to_le_bytes()));
        assert_eq!(mem.peek(DATA + 8, 4), want.to_le_bytes());
        assert_eq!((cpu.ext.fpu.sw & fsw::C1 != 0, flags(&cpu)), (up, PE), "{v}");
    }
    // fild qword [DATA]; fbstp [DATA+16]; fbld [DATA+16]
    let (cpu, mem, _) = run(&[0xDF, 0x2D, 0, 0, 1, 0, 0xDF, 0x35, 16, 0, 1, 0, 0xDF, 0x25, 16, 0, 1, 0], |_, mem| {
        mem.poke(DATA, &(-123_456_789_012_345_678i64).to_le_bytes())
    });
    assert_eq!(mem.peek(DATA + 16, 10), [0x78, 0x56, 0x34, 0x12, 0x90, 0x78, 0x56, 0x34, 0x12, 0x80]);
    assert_eq!(cpu.ext.fpu.st(0), crate::ext::x87_value(crate::ext::softfloat::Num::from_int(-123_456_789_012_345_678)));
    // Beyond 18 digits: the BCD indefinite.
    let (_, mem, _) = run(&[0xDF, 0x2D, 0, 0, 1, 0, 0xDF, 0x35, 16, 0, 1, 0], |_, mem| mem.poke(DATA, &i64::MAX.to_le_bytes()));
    assert_eq!(mem.peek(DATA + 16, 10), [0, 0, 0, 0, 0, 0, 0, 0xC0, 0xFF, 0xFF]);
}

/// fprem's partial reduction (C2 set until done); fprem1's remainder to
/// nearest and the quotient bits.
#[test]
fn partial_remainders() {
    // fprem until C2 clears: 2^100 mod 3 = 1.
    let (mut cpu, mut mem) = machine(&[0xD9, 0xF8]);
    push(&mut cpu, X80::new(0x4000, 3 << 62));
    push(&mut cpu, X80::new(0x3FFF + 100, 1 << 63));
    let mut steps = 0;
    loop {
        cpu.rip = CODE;
        cpu.step(&mut mem).unwrap();
        steps += 1;
        if cpu.ext.fpu.sw & fsw::C2 == 0 {
            break;
        }
    }
    assert_eq!(cpu.ext.fpu.st(0), ONE);
    assert_eq!(steps, 2, "measured: two steps");
    // fprem1(5, 3) = -1, quotient 2: C0 0, C3 1, C1 0.
    let (cpu, _, _) = run(&[0xD9, 0xF5], |cpu, _| {
        push(cpu, X80::new(0x4000, 3 << 62));
        push(cpu, X80::new(0x4001, 5 << 61));
    });
    assert_eq!(cpu.ext.fpu.st(0), ONE.with_sign(true));
    assert_eq!(cpu.ext.fpu.sw & fsw::CC, fsw::C3);
}

/// fsin, fcos, fptan, fpatan, fyl2x, fyl2xp1, f2xm1 against references
/// (correctly rounded; fsin/fcos/fptan reduced by the 66-bit pi): within
/// one ulp, PE set; most of them exact.
#[test]
fn transcendental_results_within_one_ulp() {
    const CASES: &[(u8, u16, u64, u16, u64, u16, u64)] = include!("testdata/x87_transcendental.rs.in");
    let mut exact = 0;
    for &(op, ase, asig, bse, bsig, rse, rsig) in CASES {
        let (cpu, _, r) = run(&[0xD9, op], |cpu, _| {
            push(cpu, X80::new(bse, bsig));
            push(cpu, X80::new(ase, asig));
        });
        r.unwrap();
        let f = &cpu.ext.fpu;
        let got = if op == 0xF2 { f.st(1) } else { f.st(0) };
        if op == 0xF2 {
            assert_eq!(f.st(0), ONE);
        }
        assert_eq!(got.se, rse, "D9 {op:02X} of {ase:04x}:{asig:016x}: {:04x}:{:016x}", got.se, got.sig);
        assert!(got.sig.abs_diff(rsig) <= 1, "D9 {op:02X} of {ase:04x}:{asig:016x}: {:016x} vs {rsig:016x}", got.sig);
        assert_eq!(flags(&cpu) & PE, PE);
        exact += (got.sig == rsig) as usize;
    }
    assert!(exact * 10 >= CASES.len() * 9, "{exact} of {} correctly rounded", CASES.len());
}

/// Out of range (|x| >= 2^63): C2 set, the operand unchanged.
#[test]
fn trigonometry_out_of_range_sets_c2() {
    let big = X80::new(0x3FFF + 63, 1 << 63);
    let (cpu, _, _) = run(&[0xD9, 0xFE], |cpu, _| push(cpu, big));
    assert_eq!((cpu.ext.fpu.st(0), cpu.ext.fpu.sw & fsw::C2), (big, fsw::C2));
}

/// MMX: a write puts the x87 in MMX mode (TOP 0, all in use) and the
/// exponent to all ones; emms empties.
#[test]
fn mmx_mode_and_emms() {
    // paddb mm0, mm1; emms
    let (cpu, _, _) = run(&[0x0F, 0xFC, 0xC1], |cpu, _| {
        cpu.ext.fpu.top = 5;
        cpu.ext.fpu.regs[0] = X80::new(0x1234, 0x0102_0304_0506_0708);
        cpu.ext.fpu.regs[1] = X80::new(0, 0x0101_0101_0101_01FF);
    });
    let f = &cpu.ext.fpu;
    assert_eq!((f.top, f.valid, f.regs[0]), (0, 0xFF, X80::new(0xFFFF, 0x0203_0405_0607_0807)));
    let (cpu, _, _) = run(&[0x0F, 0x77], |cpu, _| cpu.ext.fpu.valid = 0xFF);
    assert_eq!(cpu.ext.fpu.valid, 0);
    // cvtpi2ps from memory: no transition; from an MMX register: one.
    let (cpu, _, _) = run(&[0x0F, 0x2A, 0x05, 0, 0, 1, 0], |cpu, _| cpu.ext.fpu.top = 3);
    assert_eq!(cpu.ext.fpu.top, 3);
    let (cpu, _, _) = run(&[0x0F, 0x2A, 0xC1], |cpu, _| cpu.ext.fpu.top = 3);
    assert_eq!(cpu.ext.fpu.top, 0);
}

/// A fault in the middle leaves the FPU as it was (fstp to a read-only
/// page: no pop).
#[test]
fn a_faulting_store_changes_nothing() {
    let (cpu, _, r) = run(&[0xDD, 0x1D, 0, 0, 0x30, 0], |cpu, _| push(cpu, ONE));
    assert!(matches!(r, Err(Exit::PageFault(_))));
    assert_eq!((cpu.ext.fpu.top, cpu.ext.fpu.valid, cpu.rip), (7, 0x80, CODE));
}

#[test]
fn denormal_operand_and_underflow_flags() {
    // fld dword [DATA] (a single denormal): DE, loaded normalized.
    let (cpu, _, _) = run(&[0xD9, 0x05, 0, 0, 1, 0], |_, m| m.poke(DATA, &1u32.to_le_bytes()));
    assert_eq!(flags(&cpu), DE);
    assert_eq!(cpu.ext.fpu.st(0), X80::new(0x3FFF - 149, 1 << 63));
    // fst dword of 2^-149 * 1.5: tiny, inexact: UE PE.
    let (_, mem, _) = run(&[0xD9, 0x15, 0, 0, 1, 0], |cpu, _| push(cpu, X80::new(0x3FFF - 149, 3 << 62)));
    assert_eq!(mem.peek(DATA, 4), 2u32.to_le_bytes());
}

/// #1106: the x87 state as a thread's context holds it (an FXSAVE
/// image's first 160 bytes) and back: control and status words, the
/// abridged tags, ST0-ST7 in 16-byte slots from the top of the stack.
#[test]
fn the_legacy_image_holds_the_state_and_gives_it_back() {
    let (cpu, _, _) = run(&[0x90], |cpu, _| {
        push(cpu, ONE);
        push(cpu, X80::new(0x4000, 1 << 63));
    });
    let image = cpu.ext.fpu.legacy_image();
    // TOP 6, physical registers 6 and 7 full.
    assert_eq!((u16::from_le_bytes([image[0], image[1]]), u16::from_le_bytes([image[2], image[3]]) & 0x3800, image[4]), (cpu.ext.fpu.cw, 6 << 11, 0xC0));
    assert_eq!(image[32..42], X80::new(0x4000, 1 << 63).to_bytes());
    assert_eq!(image[48..58], ONE.to_bytes());
    let mut other = crate::ext::Fpu::default();
    other.set_legacy_image(&image);
    assert_eq!(other.legacy_image(), image);
    assert_eq!((other.st(0), other.st(1)), (X80::new(0x4000, 1 << 63), ONE));
}
