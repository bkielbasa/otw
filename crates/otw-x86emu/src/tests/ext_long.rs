//! x87, MMX, SSE and SSE2 in 64-bit mode (#1331), by hand: what the
//! differential tests (`diff::ext::long64`) cannot check against Unicorn
//! (the images' FIP/FDP fields, as measured on Windows x64; the
//! alignment `#GP`; `#GP`/`#SS` for non-canonical operands) and the
//! decoding rules a 64-bit program needs most, each pinned on its own.

use std::vec::Vec;

use super::pure::{machine, CODE, DATA};
use super::{TestMemory, R, W, X};
use crate::ext::X80;
use crate::{reg, Cpu, Exit, Mode, Seg};

fn machine64(code: &[u8]) -> (Cpu, TestMemory) {
    let (mut cpu, mem) = machine(code);
    cpu.mode = Mode::Long64;
    (cpu, mem)
}

/// Runs `code` in 64-bit mode to its end.
fn run64(code: &[u8], setup: impl FnOnce(&mut Cpu, &mut TestMemory)) -> (Cpu, TestMemory) {
    let (mut cpu, mut mem) = machine64(code);
    setup(&mut cpu, &mut mem);
    while cpu.rip < CODE + code.len() as u64 {
        cpu.step(&mut mem).unwrap_or_else(|e| panic!("{e:?} at {:#x}", cpu.rip));
    }
    (cpu, mem)
}

/// One instruction faults with `exit`, leaving the registers, RIP and
/// the x87/SSE state as they were.
fn faults(code: &[u8], exit: Exit, setup: impl FnOnce(&mut Cpu, &mut TestMemory)) {
    let (mut cpu, mut mem) = machine64(code);
    setup(&mut cpu, &mut mem);
    let before = (cpu.gpr, cpu.ext.clone());
    assert_eq!(cpu.step(&mut mem), Err(exit), "{code:02X?}");
    assert_eq!(cpu.rip, CODE, "{code:02X?}");
    assert_eq!((cpu.gpr, cpu.ext.clone()), before, "{code:02X?}");
}

/// The bytes of a line `name: xx xx ...` of the measured output.
fn measured(name: &str) -> Vec<u8> {
    const OUT: &str = include_str!("testdata/fpu1331-windows.txt");
    let line = OUT.lines().find(|l| l.split(": ").next() == Some(name)).unwrap_or_else(|| panic!("{name} measured"));
    line.split(": ").nth(1).unwrap().split(' ').map(|b| u8::from_str_radix(b, 16).unwrap()).collect()
}

/// The images of `fpu1321.c` round 1331 on Windows x64, replayed: its
/// code at the same addresses above 4 GiB, with CS 0x33 and DS 0x2B as
/// Windows has them. fxsave without REX.W: FIP and FDP cut to 32 bits
/// with the selectors; fxsave64: both 64 bits; fnstenv and fnsave: the
/// 32-bit layouts, REX.W ignored (registers at 28); fxrstor64 keeps FIP
/// and FDP sign-extended from bit 47; fxrstor without REX.W loads them
/// zero-extended, and FCS and FDS; XMM8 in both images; fnstenv masks
/// every exception, so ES and B clear. (MXCSR_MASK, bytes 28-31, is the
/// vendor's: OTW reports Intel's.)
#[test]
fn images_in_64_bit_mode_as_windows_x64_stores_them() {
    const PAGE: u64 = 0x1234_5678_0000;
    #[rustfmt::skip]
    const STUB: &[u8] = &[
        0xF3, 0x44, 0x0F, 0x7F, 0x81, 0x00, 0x0F, 0x00, 0x00, // movdqu [rcx+0xF00], xmm8
        0xF3, 0x44, 0x0F, 0x6F, 0x42, 0x10,                   // movdqu xmm8, [rdx+0x10]
        0xDB, 0xE3,                                           // fninit
        0xD9, 0x6A, 0x20,                                     // fldcw [rdx+0x20] (ZE unmasked)
        0xDD, 0x02,                                           // fld qword [rdx] (1.0)
        0xDC, 0x72, 0x08,                                     // fdiv qword [rdx+8] (0.0)
        0x0F, 0xAE, 0x01,                                     // fxsave [rcx]
        0x48, 0x0F, 0xAE, 0x81, 0x00, 0x02, 0x00, 0x00,       // fxsave64 [rcx+0x200]
        0xD9, 0xB1, 0x00, 0x04, 0x00, 0x00,                   // fnstenv [rcx+0x400]
        0xDD, 0xB1, 0x20, 0x04, 0x00, 0x00,                   // fnsave [rcx+0x420]
        0x48, 0x0F, 0xAE, 0x89, 0x00, 0x05, 0x00, 0x00,       // fxrstor64 [rcx+0x500]
        0x48, 0x0F, 0xAE, 0x81, 0x00, 0x07, 0x00, 0x00,       // fxsave64 [rcx+0x700]
        0x0F, 0xAE, 0x89, 0x00, 0x09, 0x00, 0x00,             // fxrstor [rcx+0x900]
        0x48, 0x0F, 0xAE, 0x81, 0x00, 0x0B, 0x00, 0x00,       // fxsave64 [rcx+0xB00]
        0x0F, 0xAE, 0x81, 0x00, 0x0D, 0x00, 0x00,             // fxsave [rcx+0xD00]
        0xDB, 0xE2,                                           // fnclex
        0xD9, 0xE8,                                           // fld1
        0xD9, 0xEB,                                           // fldpi
        0x48, 0xD9, 0xB1, 0x40, 0x0E, 0x00, 0x00,             // REX.W fnstenv [rcx+0xE40]
        0x48, 0xDD, 0xB1, 0x80, 0x0E, 0x00, 0x00,             // REX.W fnsave [rcx+0xE80]
        0xF3, 0x44, 0x0F, 0x6F, 0x81, 0x00, 0x0F, 0x00, 0x00, // movdqu xmm8, [rcx+0xF00]
        0xDB, 0xE3,                                           // fninit
    ];
    let (data, img) = (PAGE + 0x1000, PAGE + 0x2000);
    let mut mem = TestMemory::default();
    mem.map(PAGE, 0x1000, R | W | X);
    mem.map(data, 0x2000, R | W);
    mem.poke(PAGE, STUB);
    mem.poke(data, &1.0f64.to_bits().to_le_bytes());
    mem.poke(data + 8, &0.0f64.to_bits().to_le_bytes());
    mem.poke(data + 0x10, &(0xA0..0xB0).collect::<Vec<u8>>());
    mem.poke(data + 0x20, &0x037Bu16.to_le_bytes());
    // The images to load (the program's: its state, ZE pending, FOP
    // 0x123, FIP and FDP patterns; the 32-bit one's fields at 8-23).
    let mut image = [0u8; 512];
    image[0..2].copy_from_slice(&0x037Bu16.to_le_bytes());
    image[2..4].copy_from_slice(&0x8084u16.to_le_bytes());
    image[6..8].copy_from_slice(&0x0123u16.to_le_bytes());
    image[8..16].copy_from_slice(&0x1122_3344_5566_7788u64.to_le_bytes());
    image[16..24].copy_from_slice(&0x99AA_BBCC_DDEE_FF00u64.to_le_bytes());
    image[24..28].copy_from_slice(&0x1F80u32.to_le_bytes());
    image[28..32].copy_from_slice(&0xFFFFu32.to_le_bytes());
    mem.poke(img + 0x500, &image);
    for (at, v) in [(8, &0x1122_3344u32.to_le_bytes()[..]), (12, &[0x66, 0x55]), (14, &[0x88, 0x77]), (16, &0x99AA_BBCCu32.to_le_bytes()), (20, &[0xEE, 0xDD]), (22, &[0x00, 0xFF])] {
        image[at..at + v.len()].copy_from_slice(v);
    }
    mem.poke(img + 0x900, &image);

    let mut cpu = Cpu::new();
    cpu.mode = Mode::Long64;
    cpu.rip = PAGE;
    cpu.selector[Seg::Cs as usize] = 0x33;
    cpu.selector[Seg::Ds as usize] = 0x2B;
    cpu.gpr[reg::ECX] = img;
    cpu.gpr[reg::EDX] = data;
    cpu.ext.xmm[8] = 0x5555;
    while cpu.rip < PAGE + STUB.len() as u64 {
        cpu.step(&mut mem).unwrap_or_else(|e| panic!("{e:?} at {:#x}", cpu.rip));
    }
    assert_eq!(cpu.ext.xmm[8], 0x5555, "xmm8 back");
    for (name, at, len) in [
        ("fxsave", 0, 28),
        ("fxsave64", 0x200, 28),
        ("fnstenv", 0x400, 28),
        ("fnsave", 0x420, 28),
        ("fxsave64 after fxrstor64", 0x700, 28),
        ("fxsave64 after fxrstor", 0xB00, 28),
        ("fxsave after fxrstor", 0xD00, 28),
        ("REX.W fnstenv", 0xE40, 28),
        ("REX.W fnsave", 0xE80, 108),
    ] {
        assert_eq!(mem.peek(img + at, len), measured(name)[..len], "{name}");
    }
    assert_eq!(mem.peek(img + 288, 16), measured("fxsave xmm8"), "XMM8 in the image without REX.W");
    assert_eq!(mem.peek(img + 0x200 + 288, 16), measured("fxsave64 xmm8"), "XMM8 with REX.W");
}

/// fxsave in 64-bit mode stores XMM8-15 (bytes 288-415) and fxrstor
/// loads them; in 32-bit mode they are neither stored nor loaded.
#[test]
fn fxsave_and_fxrstor_take_xmm8_to_15_in_64_bit_mode_only() {
    // fxsave [rax]; fxrstor [rbx]
    let code = [0x0F, 0xAE, 0x00, 0x0F, 0xAE, 0x0B];
    for long in [true, false] {
        let (mut cpu, mut mem) = machine(&code);
        if long {
            cpu.mode = Mode::Long64;
        }
        for i in 0..16 {
            cpu.ext.xmm[i] = 0x1111 * (i as u128 + 1);
        }
        cpu.gpr[reg::EAX] = DATA;
        cpu.gpr[reg::EBX] = DATA + 0x400;
        mem.poke(DATA + 288, &[0xEE; 128]);
        let mut image = [0u8; 512];
        image[24..28].copy_from_slice(&0x1F80u32.to_le_bytes());
        image[160..416].fill(0x77);
        mem.poke(DATA + 0x400, &image);
        cpu.step(&mut mem).unwrap();
        cpu.step(&mut mem).unwrap();
        for i in 0..16usize {
            let stored = u128::from_le_bytes(mem.peek(DATA + 160 + 16 * i as u64, 16).try_into().unwrap());
            if i < 8 || long {
                assert_eq!(stored, 0x1111 * (i as u128 + 1), "XMM{i} stored (64-bit mode {long})");
                assert_eq!(cpu.ext.xmm[i], u128::from_le_bytes([0x77; 16]), "XMM{i} loaded");
            } else {
                assert_eq!(stored, u128::from_le_bytes([0xEE; 16]), "XMM{i} not stored in 32-bit mode");
                assert_eq!(cpu.ext.xmm[i], 0x1111 * (i as u128 + 1), "XMM{i} not loaded in 32-bit mode");
            }
        }
    }
}

/// A 128-bit operand of a packed instruction must be 16-byte aligned in
/// 64-bit mode as well (`#GP`; QEMU 5 does not check): with a base, an
/// index and RIP-relative; the unaligned moves and scalar forms take any
/// address. fxsave/fxrstor too.
#[test]
fn misaligned_packed_operands_are_gp_in_64_bit_mode() {
    let at = DATA + 8;
    let setup = |cpu: &mut Cpu, _: &mut TestMemory| {
        cpu.gpr[reg::EAX] = at;
        cpu.gpr[9] = at - 0x10;
        cpu.gpr[10] = 2;
    };
    // movaps xmm8, [rax]; movdqa xmm1, [r9 + r10*8]; addps xmm15, [rax];
    // movaps [rax], xmm9; fxsave [rax]; fxrstor64 [rax]; pshufd xmm0, [rax], 1
    for code in [
        &[0x44, 0x0F, 0x28, 0x00][..],
        &[0x66, 0x43, 0x0F, 0x6F, 0x0C, 0xD1],
        &[0x44, 0x0F, 0x58, 0x38],
        &[0x44, 0x0F, 0x29, 0x08],
        &[0x0F, 0xAE, 0x00],
        &[0x48, 0x0F, 0xAE, 0x08],
        &[0x66, 0x0F, 0x70, 0x00, 0x01],
    ] {
        faults(code, Exit::GeneralProtection, setup);
    }
    // movaps xmm0, [rip + disp]: the operand at CODE + 7 + 0xF001.
    faults(&[0x0F, 0x28, 0x05, 0x01, 0xF0, 0x00, 0x00], Exit::GeneralProtection, |_, _| {});
    // movups xmm8, [rax]; movdqu xmm9, [rax]; addss xmm10, [rax]: fine.
    let code = [0x44, 0x0F, 0x10, 0x00, 0xF3, 0x44, 0x0F, 0x6F, 0x08, 0xF3, 0x44, 0x0F, 0x58, 0x10];
    let (cpu, _) = run64(&code, |cpu, mem| {
        setup(cpu, mem);
        mem.poke(at, &[0x40; 16]);
    });
    assert_eq!(cpu.ext.xmm[8], u128::from_le_bytes([0x40; 16]));
    assert_eq!(cpu.ext.xmm[9], u128::from_le_bytes([0x40; 16]));
}

/// A non-canonical operand address: `#GP`, or `#SS` when the segment is
/// SS (a base of RSP or RBP; FS overrides that, a 36 or 3E prefix does
/// not count: measured, #1335), before
/// anything changes, for every kind of x87/SSE access (one load, m80,
/// m128, the images, a masked move at RDI). A 67 prefix cuts the address
/// to 32 bits: canonical then.
#[test]
fn non_canonical_operands_are_gp_or_ss() {
    const BAD: u64 = 0x8000_0000_0000_0000 | DATA;
    let bad = |cpu: &mut Cpu, _: &mut TestMemory| {
        for r in [reg::EAX, reg::ESP, reg::EBP, reg::EDI, 9] {
            cpu.gpr[r] = BAD;
        }
        cpu.ext.xmm[1] = u128::MAX;
    };
    for (code, exit) in [
        // movaps xmm0, [rax]; movaps xmm0, [rsp]; movaps xmm0, [rbp+0]
        (&[0x0F, 0x28, 0x00][..], Exit::GeneralProtection),
        (&[0x0F, 0x28, 0x04, 0x24], Exit::StackFault),
        (&[0x0F, 0x28, 0x45, 0x00], Exit::StackFault),
        // ss: movaps xmm0, [rax]; ds: movaps xmm0, [rbp+0]; fs: the same
        (&[0x36, 0x0F, 0x28, 0x00], Exit::GeneralProtection),
        (&[0x3E, 0x0F, 0x28, 0x45, 0x00], Exit::StackFault),
        (&[0x64, 0x0F, 0x28, 0x45, 0x00], Exit::GeneralProtection),
        // movd xmm0, [rax]; cvtsi2sd xmm0, qword [rsp]; movq [r9], xmm8
        (&[0x66, 0x0F, 0x6E, 0x00], Exit::GeneralProtection),
        (&[0xF2, 0x48, 0x0F, 0x2A, 0x04, 0x24], Exit::StackFault),
        (&[0x66, 0x45, 0x0F, 0xD6, 0x01], Exit::GeneralProtection),
        // fld tbyte [rax]; fstp tbyte [rbp+0]; fld dword [rax]
        (&[0xDB, 0x28], Exit::GeneralProtection),
        (&[0xDB, 0x7D, 0x00], Exit::StackFault),
        (&[0xD9, 0x00], Exit::GeneralProtection),
        // fxsave [rax]; fxrstor64 [rsp]; fnstenv [rax]; frstor [rax];
        // ldmxcsr [rax]
        (&[0x0F, 0xAE, 0x00], Exit::GeneralProtection),
        (&[0x48, 0x0F, 0xAE, 0x0C, 0x24], Exit::StackFault),
        (&[0xD9, 0x30], Exit::GeneralProtection),
        (&[0xDD, 0x20], Exit::GeneralProtection),
        (&[0x0F, 0xAE, 0x10], Exit::GeneralProtection),
        // maskmovdqu xmm0, xmm1 (all bytes): DS:RDI, a 36 prefix ignored
        (&[0x66, 0x0F, 0xF7, 0xC1], Exit::GeneralProtection),
        (&[0x36, 0x66, 0x0F, 0xF7, 0xC1], Exit::GeneralProtection),
        // maskmovq mm0, mm1
        (&[0x0F, 0xF7, 0xC1], Exit::GeneralProtection),
    ] {
        faults(code, exit, |cpu, mem| {
            bad(cpu, mem);
            cpu.ext.fpu.set_mm(1, u64::MAX);
            cpu.ext.fpu.valid = 0x7F;
        });
    }
    // 67: movaps xmm0, [eax]; maskmovdqu at EDI.
    let (cpu, mem) = run64(&[0x67, 0x0F, 0x28, 0x00, 0x67, 0x66, 0x0F, 0xF7, 0xC1], |cpu, mem| {
        bad(cpu, mem);
        cpu.gpr[reg::EDI] = 0xFFFF_0000_0000_0000 | (DATA + 0x100);
        mem.poke(DATA, &[0x33; 16]);
    });
    assert_eq!(cpu.ext.xmm[0], u128::from_le_bytes([0x33; 16]));
    assert_eq!(mem.peek(DATA + 0x100, 16), [0x33; 16], "maskmovdqu wrote xmm0 at EDI");
}

/// x87 and MMX register numbers are three bits: REX.B and REX.R do not
/// change them (fld st(1), paddd mm0, mm1); a general register operand of
/// an MMX instruction takes REX.B and REX.R (movd mm0, r8d; pextrw r9d,
/// mm1; pmovmskb r10d, mm2); movq2dq takes an XMM number with REX.R and
/// an MMX one, movdq2q the other way.
#[test]
fn x87_and_mmx_registers_take_the_low_three_bits_with_rex() {
    let (mut cpu, mut mem) = machine64(&[0x41, 0xD9, 0xC1]);
    cpu.ext.fpu.valid = 0x7F;
    cpu.ext.fpu.top = 0;
    cpu.ext.fpu.regs[1] = X80::new(0x3FFF, 1 << 63);
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.ext.fpu.st(0), X80::new(0x3FFF, 1 << 63), "fld st(1) with REX.B");

    #[rustfmt::skip]
    let code = [
        0x45, 0x0F, 0xFE, 0xC1,             // paddd mm0, mm1 (REX.R, REX.B)
        0x41, 0x0F, 0x6E, 0xD0,             // movd mm2, r8d
        0x44, 0x0F, 0xC5, 0xCB, 0x02,       // pextrw r9d, mm3, 2
        0x44, 0x0F, 0xD7, 0xD3,             // pmovmskb r10d, mm3
        0xF3, 0x44, 0x0F, 0xD6, 0xE1,       // movq2dq xmm12, mm1
        0xF2, 0x41, 0x0F, 0xD6, 0xEB,       // movdq2q mm5, xmm11
    ];
    let (cpu, _) = run64(&code, |cpu, _| {
        cpu.ext.fpu.set_mm(0, 0x0000_0001_0000_0002);
        cpu.ext.fpu.set_mm(1, 0x0000_0010_0000_0020);
        cpu.ext.fpu.set_mm(3, 0x8000_7777_0000_FF00);
        cpu.gpr[8] = 0xFFFF_FFFF_1234_5678;
        cpu.gpr[9] = u64::MAX;
        cpu.gpr[10] = u64::MAX;
        cpu.ext.xmm[11] = 0xAAAA_0000_0000_0000_0000_5555_6666_7777;
        cpu.ext.xmm[12] = u128::MAX;
    });
    let f = &cpu.ext.fpu;
    assert_eq!(f.mm(0), 0x0000_0011_0000_0022, "paddd mm0, mm1");
    assert_eq!(f.mm(2), 0x1234_5678, "movd mm2, r8d");
    assert_eq!(cpu.gpr[9], 0x7777, "pextrw r9d: word 2, zero-extended");
    assert_eq!(cpu.gpr[10], 0b1000_0010, "pmovmskb r10d");
    assert_eq!(cpu.ext.xmm[12], 0x0000_0010_0000_0020, "movq2dq xmm12, mm1");
    assert_eq!(f.mm(5), 0x5555_6666_7777, "movdq2q mm5, xmm11");
    assert_eq!(f.regs[0].se, 0xFFFF, "MMX writes set the exponent");
}

/// REX.W forms: cvtsi2sd from a 64-bit register, cvttsd2si into one,
/// movq between general and XMM registers, movnti of 64 bits, movmskps
/// and pextrw into R8-R15 (zero-extended).
#[test]
fn rex_w_forms_take_64_bit_general_operands() {
    #[rustfmt::skip]
    let code = [
        0xF2, 0x4D, 0x0F, 0x2A, 0xC1,       // cvtsi2sd xmm8, r9
        0xF2, 0x4D, 0x0F, 0x2C, 0xD3,       // cvttsd2si r10, xmm11
        0x66, 0x4D, 0x0F, 0x6E, 0xCA,       // movq xmm9, r10
        0x66, 0x4D, 0x0F, 0x7E, 0xE3,       // movq r11, xmm12
        0x4C, 0x0F, 0xC3, 0x18,             // movnti [rax], r11
        0x45, 0x0F, 0x50, 0xE5,             // movmskps r12d, xmm13
        0x66, 0x4D, 0x0F, 0xC5, 0xEE, 0x07, // pextrw r13, xmm14, 7
    ];
    let (cpu, mem) = run64(&code, |cpu, _| {
        cpu.gpr[9] = (-(1i64 << 40)) as u64;
        cpu.ext.xmm[11] = 3.0e12f64.to_bits() as u128;
        cpu.ext.xmm[12] = 0xFFFF_0000_1122_3344_5566_7788_99AA_BBCC;
        cpu.ext.xmm[13] = 0x8000_0000_0000_0000_8000_0000_0000_0000;
        cpu.ext.xmm[14] = 0xBEEF << 112;
        cpu.gpr[12] = u64::MAX;
        cpu.gpr[13] = u64::MAX;
        cpu.gpr[reg::EAX] = DATA;
    });
    assert_eq!(cpu.ext.xmm[8] as u64, (-(1i64 << 40) as f64).to_bits());
    assert_eq!(cpu.gpr[10], 3_000_000_000_000);
    assert_eq!(cpu.ext.xmm[9], 3_000_000_000_000);
    assert_eq!(cpu.gpr[11], 0x5566_7788_99AA_BBCC);
    assert_eq!(mem.peek(DATA, 8), 0x5566_7788_99AA_BBCCu64.to_le_bytes());
    assert_eq!(cpu.gpr[12], 0b1010);
    assert_eq!(cpu.gpr[13], 0xBEEF);
}

/// RIP-relative operands count from the end of the instruction, its imm8
/// included (pshufd, cmpps, pinsrw, shufps).
#[test]
fn rip_relative_operands_count_the_imm8() {
    let target = DATA + 0x40;
    let mut code = Vec::new();
    // pshufd xmm9, [rip + d], 0x1B; cmpps xmm1, [rip + d], 0 (eq);
    // pinsrw xmm2, [rip + d], 5; shufps xmm3, [rip + d], 0xE4
    for (op, imm) in [(&[0x66, 0x44, 0x0F, 0x70][..], 0x1B), (&[0x0F, 0xC2][..], 0), (&[0x66, 0x0F, 0xC4][..], 5), (&[0x0F, 0xC6][..], 0xE4)] {
        code.extend_from_slice(op);
        let reg = match op[op.len() - 1] {
            0x70 => 1,
            0xC2 => 1,
            0xC4 => 2,
            _ => 3,
        };
        code.push(reg << 3 | 5);
        let end = CODE + code.len() as u64 + 5;
        code.extend_from_slice(&(target.wrapping_sub(end) as u32).to_le_bytes());
        code.push(imm);
    }
    let lanes: u128 = 0x4080_0000_4040_0000_4000_0000_3F80_0000; // 4, 3, 2, 1
    let (cpu, _) = run64(&code, |cpu, mem| {
        mem.poke(target, &lanes.to_le_bytes());
        cpu.ext.xmm[1] = 0x4080_0000_0000_0000_4000_0000_0000_0000;
        cpu.ext.xmm[2] = u128::MAX;
        cpu.ext.xmm[3] = 0x1111_1111_2222_2222_3333_3333_4444_4444;
    });
    assert_eq!(cpu.ext.xmm[9], 0x3F80_0000_4000_0000_4040_0000_4080_0000, "pshufd reversed");
    assert_eq!(cpu.ext.xmm[1], 0xFFFF_FFFF_0000_0000_FFFF_FFFF_0000_0000, "cmpeqps");
    assert_eq!(cpu.ext.xmm[2], !(0xFFFFu128 << 80), "pinsrw: the operand's low word (0) into word 5");
    assert_eq!(cpu.ext.xmm[3], lanes & !(u64::MAX as u128) | 0x3333_3333_4444_4444, "shufps");
}

/// maskmovdqu and maskmovq store at DS:RDI: EDI with 67 (the upper half
/// ignored), FS:RDI with a 64 prefix; R8-R15 are not RDI.
#[test]
fn masked_moves_store_at_rdi() {
    let setup = |cpu: &mut Cpu, mem: &mut TestMemory| {
        mem.map(0x30000, 0x1000, R | W);
        cpu.base[Seg::Fs as usize] = 0x30000 - DATA;
        cpu.gpr[15] = DATA + 0x800;
        cpu.ext.xmm[8] = u128::from_le_bytes([0x88; 16]);
        cpu.ext.xmm[9] = 0x80 << 8 | 0x80 << 120;
        cpu.ext.fpu.set_mm(0, 0x2222_2222_2222_2222);
        cpu.ext.fpu.set_mm(1, 0x80);
    };
    // maskmovdqu xmm8, xmm9 (REX.R, REX.B): bytes 1 and 15 at RDI.
    let (_, mem) = run64(&[0x66, 0x45, 0x0F, 0xF7, 0xC1], |cpu, mem| {
        setup(cpu, mem);
        cpu.gpr[reg::EDI] = DATA;
    });
    let mut want = [0u8; 16];
    want[1] = 0x88;
    want[15] = 0x88;
    assert_eq!(mem.peek(DATA, 16), want);
    assert_eq!(mem.peek(DATA + 0x800, 16), [0; 16], "not at R15");
    // 67: at EDI, the upper half of RDI ignored.
    let (_, mem) = run64(&[0x67, 0x66, 0x45, 0x0F, 0xF7, 0xC1], |cpu, mem| {
        setup(cpu, mem);
        cpu.gpr[reg::EDI] = 0xDEAD_0000_0000_0000 | (DATA + 0x100);
    });
    assert_eq!(mem.peek(DATA + 0x101, 1), [0x88]);
    // fs: maskmovq mm0, mm1: byte 0 at FS:RDI.
    let (_, mem) = run64(&[0x64, 0x0F, 0xF7, 0xC1], |cpu, mem| {
        setup(cpu, mem);
        cpu.gpr[reg::EDI] = DATA + 0x10;
    });
    assert_eq!(mem.peek(0x30010, 2), [0x22, 0]);
    assert_eq!(mem.peek(DATA + 0x10, 1), [0]);
}
