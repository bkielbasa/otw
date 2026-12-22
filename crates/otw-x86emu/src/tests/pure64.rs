//! Hand-written tests of 64-bit mode (#1322), without Unicorn: what the
//! differential tests cannot check (QEMU differs from the CPUs, or
//! Unicorn runs at CPL 0) and the behaviours a 64-bit program needs
//! most, each pinned on its own.

use std::vec::Vec;

use super::pure::{machine, CODE, DATA, STACK_TOP};
use super::{TestMemory, R, W, X};
use crate::flags::*;
use crate::{reg, Access, Cpu, Exit, Fault, Mode, Seg};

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

/// The state is as at the instruction's start after `exit`.
fn faults(code: &[u8], exit: Exit, setup: impl FnOnce(&mut Cpu, &mut TestMemory)) {
    let (mut cpu, mut mem) = machine64(code);
    setup(&mut cpu, &mut mem);
    let before = (cpu.gpr, cpu.eflags);
    assert_eq!(cpu.step(&mut mem), Err(exit), "{code:02X?}");
    assert_eq!(cpu.rip, CODE, "{code:02X?}");
    assert_eq!((cpu.gpr, cpu.eflags), before, "{code:02X?}");
}

/// REX.W makes operands 64-bit; a 32-bit result zero-extends, 16- and
/// 8-bit ones merge; `mov r64, imm64` and a sign-extended imm32.
#[test]
fn rex_w_gives_64_bit_operands_and_32_bit_results_zero_extend() {
    let mut code = std::vec![0x66, 0x01, 0xD8, 0x01, 0xD8, 0x48, 0x01, 0xD8, 0x48, 0xC7, 0xC1, 0xFF, 0xFF, 0xFF, 0xFF];
    let after_rcx = code.len();
    code.extend_from_slice(&[0x89, 0xC9, 0x48, 0xB8]);
    code.extend_from_slice(&0x1122_3344_5566_7788u64.to_le_bytes());
    code.extend_from_slice(&[0xB0, 0x99]);
    let (mut cpu, mut mem) = machine64(&code);
    cpu.gpr[reg::EAX] = 0x1234_5678_9ABC_DEF0;
    cpu.gpr[reg::EBX] = 0x1_0000_0001;
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.gpr[reg::EAX], 0x1234_5678_9ABC_DEF1, "add ax, bx merges");
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.gpr[reg::EAX], 0x9ABC_DEF2, "add eax, ebx zero-extends");
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.gpr[reg::EAX], 0x1_9ABC_DEF3, "add rax, rbx");
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.rip, CODE + after_rcx as u64);
    assert_eq!(cpu.gpr[reg::ECX], u64::MAX, "mov rcx, -1 (imm32 sign-extended)");
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.gpr[reg::ECX], 0xFFFF_FFFF, "mov ecx, ecx clears the upper half");
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.gpr[reg::EAX], 0x1122_3344_5566_7788, "movabs rax, imm64");
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.gpr[reg::EAX], 0x1122_3344_5566_7799, "mov al merges");
}

/// Byte registers 4-7 are AH-BH without REX, SPL-DIL with any REX;
/// REX.B and REX.R reach R8B-R15B.
#[test]
fn byte_registers_with_and_without_rex() {
    // mov al, ah ; mov al, spl ; mov r8b, al ; mov sil, 0x77 ; mov dh, 0x77
    let code = [0x88, 0xE0, 0x40, 0x88, 0xE0, 0x41, 0x88, 0xC0, 0x40, 0xB6, 0x77, 0xB6, 0x77];
    let (mut cpu, mut mem) = machine64(&code);
    cpu.gpr[reg::EAX] = 0x1234;
    cpu.gpr[reg::ESP] = 0x20FAB;
    cpu.gpr[reg::ESI] = 0x1000;
    cpu.gpr[8] = 0xFFFF_FFFF_FFFF_FF00;
    for _ in 0..5 {
        cpu.step(&mut mem).unwrap();
    }
    assert_eq!(cpu.gpr[reg::EAX], 0x12AB);
    assert_eq!(cpu.gpr[8], 0xFFFF_FFFF_FFFF_FFAB);
    assert_eq!(cpu.gpr[reg::ESI], 0x1077);
    assert_eq!(cpu.gpr[reg::EDX], 0x7700);
    // lahf and mul's AH are AH, REX or not.
    let (cpu, _) = run64(&[0x48, 0x9F, 0x40, 0xF6, 0xE1], |cpu, _| {
        cpu.gpr[reg::EAX] = 0x10;
        cpu.gpr[reg::ECX] = 0x20;
        cpu.eflags = RESERVED1 | CF;
    });
    assert_eq!(cpu.gpr[reg::EAX], 0x0200, "AH = 0x03 from lahf, then mul cl: AX = 0x10 * 0x20");
}

/// A REX prefix counts only right before the opcode: one followed by
/// another prefix is ignored, of two REX the last counts. (QEMU 5
/// keeps the first one: not in the differential tests.)
#[test]
fn a_rex_before_another_prefix_is_ignored() {
    let (cpu, _) = run64(&[0x48, 0x66, 0x01, 0xD8], |cpu, _| {
        cpu.gpr[reg::EAX] = u64::MAX;
        cpu.gpr[reg::EBX] = 1;
    });
    assert_eq!(cpu.gpr[reg::EAX], 0xFFFF_FFFF_FFFF_0000, "add ax, bx");
    let (cpu, _) = run64(&[0x48, 0x40, 0x01, 0xD8], |cpu, _| {
        cpu.gpr[reg::EAX] = u64::MAX;
        cpu.gpr[reg::EBX] = 1;
    });
    assert_eq!(cpu.gpr[reg::EAX], 0, "add eax, ebx");
    let (cpu, _) = run64(&[0x40, 0x3E, 0x88, 0xE0], |cpu, _| cpu.gpr[reg::EAX] = 0x1234);
    assert_eq!(cpu.gpr[reg::EAX], 0x1212, "mov al, ah: no REX left");
    let (_, mem) = run64(&[0x41, 0xF0, 0x01, 0x03], |cpu, _| {
        cpu.gpr[reg::EBX] = DATA;
        cpu.gpr[reg::EAX] = 5;
        cpu.gpr[3 | 8] = DATA + 0x100;
    });
    assert_eq!((mem.peek(DATA, 4), mem.peek(DATA + 0x100, 4)), (5u32.to_le_bytes().to_vec(), std::vec![0; 4]), "lock add [rbx], eax");
}

/// Appends `op` with a RIP-relative operand at `target` and the
/// immediate `imm`: the displacement counts from the instruction's end.
fn rip_rel(code: &mut Vec<u8>, op: &[u8], target: u64, imm: &[u8]) {
    let end = CODE + (code.len() + op.len() + 4 + imm.len()) as u64;
    code.extend_from_slice(op);
    code.extend_from_slice(&(target.wrapping_sub(end) as u32).to_le_bytes());
    code.extend_from_slice(imm);
}

#[test]
fn rip_relative_operands_count_from_the_end_of_the_instruction() {
    let mut code = Vec::new();
    rip_rel(&mut code, &[0x8B, 0x05], DATA, &[]);
    rip_rel(&mut code, &[0x81, 0x05], DATA + 4, &0x100u32.to_le_bytes());
    rip_rel(&mut code, &[0xC6, 0x05], DATA + 8, &[0x5A]);
    rip_rel(&mut code, &[0xF7, 0x05], DATA + 4, &0x0001_0100u32.to_le_bytes());
    rip_rel(&mut code, &[0x48, 0x8D, 0x05], 0x1234, &[]);
    // bt dword [rip], 1 (an imm8 after the displacement)
    rip_rel(&mut code, &[0x0F, 0xBA, 0x25], DATA + 8, &[1]);
    let (cpu, mem) = run64(&code, |cpu, mem| {
        mem.poke(DATA, &0xCAFEu32.to_le_bytes());
        mem.poke(DATA + 4, &0x10u32.to_le_bytes());
        cpu.gpr[reg::EAX] = u64::MAX;
    });
    assert_eq!(cpu.gpr[reg::EAX], 0x1234, "lea rax, [rip + disp]");
    assert_eq!(mem.peek(DATA + 4, 4), 0x110u32.to_le_bytes(), "add [rip], imm32");
    assert_eq!(mem.peek(DATA + 8, 1), [0x5A], "mov byte [rip], imm8");
    assert_eq!(cpu.eflags & (CF | ZF), CF, "bt: bit 1 of 0x5A; test of 0x110 & 0x10100 not zero");
    // mov eax, [rip + disp] (the first instruction)
    let (cpu, _) = run64(&code[..6], |_, mem| mem.poke(DATA, &0xCAFEu32.to_le_bytes()));
    assert_eq!(cpu.gpr[reg::EAX], 0xCAFE);
}

/// `movabs` with a 64-bit offset (32 with 67), `movsxd`, `cdqe`, `cqo`.
#[test]
fn movabs_movsxd_cdqe_and_cqo() {
    let mut code = std::vec![0x48, 0xA1];
    code.extend_from_slice(&DATA.to_le_bytes());
    code.push(0xA3);
    code.extend_from_slice(&(DATA + 0x10).to_le_bytes());
    code.extend_from_slice(&[0x67, 0x8B, 0x0C, 0x25]);
    code.extend_from_slice(&(DATA as u32 + 0x10).to_le_bytes());
    let (cpu, mem) = run64(&code, |_, mem| mem.poke(DATA, &0x8877_6655_4433_2211u64.to_le_bytes()));
    assert_eq!(cpu.gpr[reg::EAX], 0x8877_6655_4433_2211);
    assert_eq!(mem.peek(DATA + 0x10, 8), [0x11, 0x22, 0x33, 0x44, 0, 0, 0, 0]);
    assert_eq!(cpu.gpr[reg::ECX], 0x4433_2211);
    let mut code = std::vec![0x67, 0xA1];
    code.extend_from_slice(&(DATA as u32).to_le_bytes());
    let (cpu, _) = run64(&code, |_, mem| mem.poke(DATA, &0x8877_6655_4433_2211u64.to_le_bytes()));
    assert_eq!(cpu.gpr[reg::EAX], 0x4433_2211, "mov eax, [moffs32]");
    let (cpu, _) = run64(&[0x48, 0x63, 0xC3, 0x63, 0xCB], |cpu, _| {
        cpu.gpr[reg::EBX] = 0xFFFF_FFFF_8000_0001;
        cpu.gpr[reg::ECX] = u64::MAX;
    });
    assert_eq!(cpu.gpr[reg::EAX], 0xFFFF_FFFF_8000_0001, "movsxd rax, ebx");
    assert_eq!(cpu.gpr[reg::ECX], 0x8000_0001, "movsxd ecx, ebx: a plain move");
    let (cpu, _) = run64(&[0x48, 0x98, 0x48, 0x99], |cpu, _| cpu.gpr[reg::EAX] = 0x8000_0000);
    assert_eq!(cpu.gpr[reg::EAX], 0xFFFF_FFFF_8000_0000, "cdqe");
    assert_eq!(cpu.gpr[reg::EDX], u64::MAX, "cqo");
}

/// Pushes and pops are 64 bits (16 with 66), calls push 64-bit return
/// addresses, pushfq/popfq.
#[test]
fn the_stack_is_64_bit() {
    // push rax ; push r9 ; push ax ; push -1 ; pushfq ; popfq ; pop rbx ;
    // pop cx ; pop r10 ; pop rdx
    let code = [0x50, 0x41, 0x51, 0x66, 0x50, 0x6A, 0xFF, 0x9C, 0x9D, 0x5B, 0x66, 0x59, 0x41, 0x5A, 0x5A];
    let (mut cpu, mut mem) = machine64(&code);
    cpu.gpr[reg::EAX] = 0x1111_2222_3333_4444;
    cpu.gpr[9] = 0x5555_6666_7777_8888;
    cpu.gpr[reg::ECX] = 0xAAAA_BBBB_CCCC_DDDD;
    cpu.eflags = RESERVED1 | IF | CF | ZF;
    for _ in 0..5 {
        cpu.step(&mut mem).unwrap();
    }
    assert_eq!(cpu.gpr[reg::ESP], STACK_TOP - 8 - 8 - 2 - 8 - 8);
    assert_eq!(mem.peek(STACK_TOP - 8, 8), 0x1111_2222_3333_4444u64.to_le_bytes());
    assert_eq!(mem.peek(STACK_TOP - 18, 2), [0x44, 0x44]);
    assert_eq!(mem.peek(STACK_TOP - 26, 8), u64::MAX.to_le_bytes());
    assert_eq!(mem.peek(STACK_TOP - 34, 8), ((RESERVED1 | IF | CF | ZF) as u64).to_le_bytes());
    for _ in 0..5 {
        cpu.step(&mut mem).unwrap();
    }
    assert_eq!(cpu.gpr[reg::ESP], STACK_TOP);
    assert_eq!(cpu.eflags & (CF | ZF), CF | ZF);
    assert_eq!(cpu.gpr[reg::EBX], u64::MAX);
    assert_eq!(cpu.gpr[reg::ECX], 0xAAAA_BBBB_CCCC_4444);
    assert_eq!(cpu.gpr[10], 0x5555_6666_7777_8888);
    assert_eq!(cpu.gpr[reg::EDX], 0x1111_2222_3333_4444);
    // call +1 ; int3 ; ret (at +6)
    let (mut cpu, mut mem) = machine64(&[0xE8, 0x01, 0, 0, 0, 0xCC, 0xC3]);
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.rip, CODE + 6);
    assert_eq!(mem.peek(STACK_TOP - 8, 8), (CODE + 5).to_le_bytes());
    cpu.step(&mut mem).unwrap();
    assert_eq!((cpu.rip, cpu.gpr[reg::ESP]), (CODE + 5, STACK_TOP));
}

/// enter and leave with a 64-bit stack.
#[test]
fn enter_and_leave_64() {
    let (mut cpu, mut mem) = machine64(&[0xC8, 0x10, 0x00, 0x02, 0xC9]);
    cpu.gpr[reg::EBP] = 0x20F80;
    mem.poke(0x20F78, &0x1111u64.to_le_bytes());
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.gpr[reg::EBP], 0x20FF8);
    assert_eq!(cpu.gpr[reg::ESP], 0x20FD8);
    assert_eq!(mem.peek(0x20FF8, 8), 0x20F80u64.to_le_bytes());
    assert_eq!(mem.peek(0x20FF0, 8), 0x1111u64.to_le_bytes());
    assert_eq!(mem.peek(0x20FE8, 8), 0x20FF8u64.to_le_bytes());
    cpu.step(&mut mem).unwrap();
    assert_eq!((cpu.gpr[reg::EBP], cpu.gpr[reg::ESP]), (0x20F80, STACK_TOP));
}

/// Intel's CPUs ignore 66 on near branches in 64-bit mode: the
/// displacement stays 32 bits and RIP is not cut. (QEMU 5 does AMD's
/// 16 bits: not in the differential tests.)
#[test]
fn near_branches_ignore_66() {
    const HIGH: u64 = 0x7FF6_1234_0000;
    let mut mem = TestMemory::default();
    mem.map(HIGH, 0x1000, R | X);
    mem.map(0x20000, 0x2000, R | W);
    // jmp rel32 (66) ; ... ; at +0x16: je rel32 (66, taken) ; at +0x30: call rel32 (66)
    mem.poke(HIGH, &[0x66, 0xE9, 0x10, 0, 0, 0]);
    mem.poke(HIGH + 0x16, &[0x66, 0x0F, 0x84, 0x13, 0, 0, 0]);
    mem.poke(HIGH + 0x30, &[0x66, 0xE8, 0x00, 0, 0, 0]);
    let mut cpu = Cpu::new();
    cpu.mode = Mode::Long64;
    cpu.rip = HIGH;
    cpu.gpr[reg::ESP] = STACK_TOP;
    cpu.eflags |= ZF;
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.rip, HIGH + 0x16);
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.rip, HIGH + 0x30);
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.rip, HIGH + 0x36);
    assert_eq!((cpu.gpr[reg::ESP], mem.peek(STACK_TOP - 8, 8)), (STACK_TOP - 8, (HIGH + 0x36).to_le_bytes().to_vec()));
}

/// Non-canonical addresses: `#GP`, `#SS` for stack references; a branch
/// to a non-canonical address faults at the branch; 67 cuts addresses
/// to 32 bits first.
#[test]
fn non_canonical_addresses_fault() {
    const BAD: u64 = 0x8000_0000_0000_0000;
    faults(&[0x8B, 0x03], Exit::GeneralProtection, |cpu, _| cpu.gpr[reg::EBX] = BAD);
    faults(&[0x8B, 0x45, 0x00], Exit::StackFault, |cpu, _| cpu.gpr[reg::EBP] = BAD);
    faults(&[0x8B, 0x04, 0x24], Exit::StackFault, |cpu, _| cpu.gpr[reg::ESP] = BAD);
    faults(&[0x50], Exit::StackFault, |cpu, _| cpu.gpr[reg::ESP] = BAD);
    faults(&[0x64, 0x8B, 0x03], Exit::GeneralProtection, |cpu, _| {
        cpu.base[Seg::Fs as usize] = 0x7FFF_FFFF_F000;
        cpu.gpr[reg::EBX] = 0x1000;
    });
    faults(&[0xFF, 0xE3], Exit::GeneralProtection, |cpu, _| cpu.gpr[reg::EBX] = 0x0000_8000_0000_0000);
    let (mut cpu, mut mem) = machine64(&[0xC3]);
    cpu.gpr[reg::ESP] = STACK_TOP - 8;
    mem.poke(STACK_TOP - 8, &BAD.to_le_bytes());
    assert_eq!(cpu.step(&mut mem), Err(Exit::GeneralProtection), "ret to a non-canonical address");
    assert_eq!((cpu.rip, cpu.gpr[reg::ESP]), (CODE, STACK_TOP - 8));
    let (cpu, _) = run64(&[0x67, 0x8B, 0x03], |cpu, mem| {
        cpu.gpr[reg::EBX] = BAD | DATA;
        mem.poke(DATA, &7u32.to_le_bytes());
    });
    assert_eq!(cpu.gpr[reg::EAX], 7);
    // Fetching across into the non-canonical half.
    let mut mem = TestMemory::default();
    mem.map(0x7FFF_FFFF_F000, 0x1000, R | X);
    mem.poke(0x7FFF_FFFF_FFFE, &[0x48, 0xB8]);
    let mut cpu = Cpu::new();
    cpu.mode = Mode::Long64;
    cpu.rip = 0x7FFF_FFFF_FFFE;
    assert_eq!(cpu.step(&mut mem), Err(Exit::GeneralProtection));
}

/// `syscall` exits with RIP after it, RCX = RIP, R11 = RFLAGS; `sysret`
/// and `swapgs` are privileged.
#[test]
fn syscall_sysret_and_swapgs() {
    let (mut cpu, mut mem) = machine64(&[0x0F, 0x05]);
    cpu.eflags = RESERVED1 | IF | CF | DF;
    cpu.gpr[reg::EAX] = 0x55;
    assert_eq!(cpu.step(&mut mem), Err(Exit::Syscall));
    assert_eq!(cpu.rip, CODE + 2);
    assert_eq!(cpu.gpr[reg::ECX], CODE + 2);
    assert_eq!(cpu.gpr[11], (RESERVED1 | IF | CF | DF) as u64);
    assert_eq!(cpu.gpr[reg::EAX], 0x55);
    assert_eq!(cpu.retired, 1);
    faults(&[0x0F, 0x07], Exit::GeneralProtection, |_, _| {});
    faults(&[0x48, 0x0F, 0x07], Exit::GeneralProtection, |_, _| {});
    faults(&[0x0F, 0x01, 0xF8], Exit::GeneralProtection, |_, _| {});
    // In 32-bit mode syscall stays #UD (part 1).
    let (mut cpu, mut mem) = machine(&[0x0F, 0x05]);
    assert_eq!(cpu.step(&mut mem), Err(Exit::InvalidOpcode));
}

/// The one-byte opcodes 64-bit mode does not have.
#[test]
fn opcodes_64_bit_mode_does_not_have_are_invalid() {
    let cases: &[&[u8]] = &[
        &[0x06],
        &[0x07],
        &[0x0E],
        &[0x16],
        &[0x17],
        &[0x1E],
        &[0x1F],
        &[0x27],
        &[0x2F],
        &[0x37],
        &[0x3F],
        &[0x60],
        &[0x61],
        &[0x62, 0x00],
        &[0x82, 0xC0, 0x01],
        &[0x9A, 0, 0, 0, 0, 0x33, 0],
        &[0xC4, 0x00],
        &[0xC5, 0x00],
        &[0xCE],
        &[0xD4, 0x0A],
        &[0xD5, 0x0A],
        &[0xD6],
        &[0xEA, 0, 0, 0, 0, 0x33, 0],
        &[0x48, 0x06],
    ];
    for code in cases {
        faults(code, Exit::InvalidOpcode, |cpu, _| cpu.eflags |= OF);
    }
    // 40-4F are REX: inc/dec need FF /0 /1.
    let (cpu, _) = run64(&[0x40, 0x90, 0x48, 0xFF, 0xC0], |_, _| {});
    assert_eq!(cpu.gpr[reg::EAX], 1);
}

/// `cmpxchg16b`: equal, unequal, misaligned (`#GP`).
#[test]
fn cmpxchg16b() {
    let setup = |cpu: &mut Cpu, mem: &mut TestMemory| {
        mem.poke(DATA, &1u64.to_le_bytes());
        mem.poke(DATA + 8, &2u64.to_le_bytes());
        cpu.gpr[reg::EBX] = DATA;
        cpu.gpr[reg::EAX] = 1;
        cpu.gpr[reg::EDX] = 2;
        cpu.gpr[reg::ECX] = 0x33;
    };
    let code = [0x48, 0x0F, 0xC7, 0x0B];
    // [rbx] with RBX = DATA: equal.
    let (mut cpu, mut mem) = machine64(&code);
    setup(&mut cpu, &mut mem);
    // The new value is RCX:RBX: RBX holds the address here too.
    cpu.step(&mut mem).unwrap();
    assert_ne!(cpu.eflags & ZF, 0);
    assert_eq!(mem.peek(DATA, 16), [DATA.to_le_bytes(), 0x33u64.to_le_bytes()].concat());
    // Unequal now: RDX:RAX loaded.
    let (mut cpu2, _) = machine64(&code);
    cpu2.gpr = cpu.gpr;
    cpu2.step(&mut mem).unwrap();
    assert_eq!(cpu2.eflags & ZF, 0);
    assert_eq!((cpu2.gpr[reg::EAX], cpu2.gpr[reg::EDX]), (DATA, 0x33));
    faults(&code, Exit::GeneralProtection, |cpu, mem| {
        setup(cpu, mem);
        cpu.gpr[reg::EBX] = DATA + 8;
    });
}

/// GS's base is 64 bits: `mov rax, gs:[0x30]` reads the x64 TEB's self
/// pointer.
#[test]
fn gs_base_is_64_bit() {
    const TEB: u64 = 0x7FF6_ABCD_0000;
    let (cpu, _) = run64(&[0x65, 0x48, 0x8B, 0x04, 0x25, 0x30, 0, 0, 0], |cpu, mem| {
        mem.map(TEB, 0x1000, R | W);
        mem.poke(TEB + 0x30, &TEB.to_le_bytes());
        cpu.base[Seg::Gs as usize] = TEB;
    });
    assert_eq!(cpu.gpr[reg::EAX], TEB);
}

/// String instructions with 64-bit registers, and with 67 the 32-bit
/// ones (ECX counts, written zero-extended).
#[test]
fn strings_in_64_bit_mode() {
    let (cpu, mem) = run64(&[0xF3, 0x48, 0xA5], |cpu, mem| {
        cpu.gpr[reg::ECX] = 3;
        cpu.gpr[reg::ESI] = DATA;
        cpu.gpr[reg::EDI] = DATA + 0x100;
        mem.poke(DATA, &[7; 24]);
    });
    assert_eq!(mem.peek(DATA + 0x100, 25), [[7u8; 24].as_slice(), &[0]].concat());
    assert_eq!((cpu.gpr[reg::ECX], cpu.gpr[reg::ESI], cpu.gpr[reg::EDI]), (0, DATA + 24, DATA + 0x118));
    let (cpu, mem) = run64(&[0x67, 0xF3, 0xAA], |cpu, _| {
        cpu.gpr[reg::ECX] = 0xFFFF_FFFF_0000_0002;
        cpu.gpr[reg::EDI] = 0x1234_0000_0000_0000 | DATA;
        cpu.gpr[reg::EAX] = 0x99;
    });
    assert_eq!(mem.peek(DATA, 3), [0x99, 0x99, 0]);
    assert_eq!((cpu.gpr[reg::ECX], cpu.gpr[reg::EDI]), (0, DATA + 2));
}

/// 64-bit division, and its overflow (no panic: `#DE`).
#[test]
fn division_64() {
    let (cpu, _) = run64(&[0x48, 0xF7, 0xF1], |cpu, _| {
        cpu.gpr[reg::EDX] = 1;
        cpu.gpr[reg::ECX] = 2;
    });
    assert_eq!((cpu.gpr[reg::EAX], cpu.gpr[reg::EDX]), (0x8000_0000_0000_0000, 0));
    faults(&[0x48, 0xF7, 0xF9], Exit::DivideError, |cpu, _| {
        cpu.gpr[reg::EDX] = 0x8000_0000_0000_0000;
        cpu.gpr[reg::ECX] = u64::MAX;
    });
    faults(&[0x48, 0xF7, 0xF9], Exit::DivideError, |cpu, _| {
        cpu.gpr[reg::EDX] = u64::MAX;
        cpu.gpr[reg::EAX] = 0x8000_0000_0000_0000;
        cpu.gpr[reg::ECX] = u64::MAX;
    });
}

/// `90` is a nop (no zero-extension), with REX.B `xchg r8, rax`; a
/// 32-bit `cmov` writes its destination even when nothing moves.
#[test]
fn xchg_r8_and_cmov_zero_extension() {
    let (cpu, _) = run64(&[0x90, 0x41, 0x90, 0x0F, 0x44, 0xDB], |cpu, _| {
        cpu.gpr[reg::EAX] = 0x1_0000_0001;
        cpu.gpr[8] = 2;
        cpu.gpr[reg::EBX] = 0x1_0000_0003;
    });
    assert_eq!((cpu.gpr[reg::EAX], cpu.gpr[8]), (2, 1), "xchg r8d, eax: both zero-extended");
    assert_eq!(cpu.gpr[reg::EBX], 3, "cmove ebx, ebx with ZF clear");
}

/// Where QEMU 5 differs from the manuals (so not in the differential
/// tests): REX.R in a `/digit` is ignored; REX.W wins over 66 for
/// popcnt; shld's imm8 counts for a RIP-relative operand.
#[test]
fn rex_r_in_a_digit_rex_w_over_66_and_shld_rip_relative() {
    // mov ebx, 0x10 (C7 /0 with REX.R) ; mov byte [rsi], 7 (C6 /0 with REX.R)
    let (cpu, mem) = run64(&[0x44, 0xC7, 0xC3, 0x10, 0, 0, 0, 0x44, 0xC6, 0x06, 0x07], |cpu, _| {
        cpu.gpr[reg::EBX] = u64::MAX;
        cpu.gpr[reg::ESI] = DATA;
    });
    assert_eq!((cpu.gpr[reg::EBX], mem.peek(DATA, 1)), (0x10, std::vec![7]));
    // popcnt r15, rdx (66 F3 REX.W)
    let (cpu, _) = run64(&[0x66, 0xF3, 0x4C, 0x0F, 0xB8, 0xFA], |cpu, _| cpu.gpr[reg::EDX] = 0xFFFF_0000_0000_0001);
    assert_eq!(cpu.gpr[15], 17);
    // shld dword [rip + disp], eax, 4
    let mut code = Vec::new();
    rip_rel(&mut code, &[0x0F, 0xA4, 0x05], DATA, &[4]);
    let (_, mem) = run64(&code, |cpu, mem| {
        mem.poke(DATA, &0x1234_5678u32.to_le_bytes());
        cpu.gpr[reg::EAX] = 0xF000_0000;
    });
    assert_eq!(mem.peek(DATA, 4), 0x2345_678Fu32.to_le_bytes());
}

/// A page fault in 64-bit mode gives the 64-bit address.
#[test]
fn page_faults_give_64_bit_addresses() {
    const FAR: u64 = 0x7FF0_0000_0000;
    faults(&[0x48, 0x89, 0x03], Exit::PageFault(Fault { address: FAR, access: Access::Write }), |cpu, _| cpu.gpr[reg::EBX] = FAR);
}

/// Instructions per second of a simple loop in 64-bit mode, printed.
#[test]
fn speed_of_a_simple_loop_in_64_bit_mode() {
    const N: u64 = 1_000_000;
    // mov rcx, N ; add rax, [rsi] ; xor rdx, rax ; mov [rsi+8], rdx ;
    // shl rax, 1 ; dec rcx ; jnz ; int3
    let mut code = std::vec![0x48, 0xB9];
    code.extend_from_slice(&N.to_le_bytes());
    code.extend_from_slice(&[0x48, 0x03, 0x06, 0x48, 0x31, 0xC2, 0x48, 0x89, 0x56, 0x08, 0x48, 0xD1, 0xE0, 0x48, 0xFF, 0xC9, 0x75, 0xEE, 0xCC]);
    let mut mem = TestMemory::default();
    mem.map(CODE, 0x1000, R | X);
    mem.map(DATA, 0x1000, R | W);
    mem.poke(CODE, &code);
    let mut cpu = Cpu::new();
    cpu.mode = Mode::Long64;
    cpu.rip = CODE;
    cpu.gpr[reg::ESI] = DATA;
    let started = std::time::Instant::now();
    assert_eq!(cpu.run(&mut mem, u64::MAX), Exit::Breakpoint);
    let seconds = started.elapsed().as_secs_f64();
    assert_eq!(cpu.retired, 1 + 6 * N + 1);
    std::println!("x86emu 64-bit: {} instructions in {:.3} s: {:.1} million per second", cpu.retired, seconds, cpu.retired as f64 / seconds / 1e6);
}

/// CPUID in 64-bit mode answers from `cpuid64`: an x64 program's
/// processor, Windows on ARM's emulated "AuthenticAMD" one with
/// CMPXCHG16B and long mode (#1345); 32-bit code keeps its own.
#[test]
fn cpuid_in_64_bit_mode_is_the_x64_processors() {
    let (mut cpu, mut mem) = machine64(&[0x0F, 0xA2, 0x0F, 0xA2, 0x0F, 0xA2]);
    cpu.step(&mut mem).unwrap();
    let vendor: Vec<u8> = [reg::EBX, reg::EDX, reg::ECX].iter().flat_map(|r| cpu.r32(*r).to_le_bytes()).collect();
    assert_eq!(&vendor, b"AuthenticAMD");
    cpu.gpr[reg::EAX] = 1;
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.r32(reg::EAX), 0x0060_0F01, "family 21, as Windows on ARM's emulation says");
    assert_eq!(cpu.r32(reg::ECX), 1 << 13 | crate::default_cpuid(1, 0)[2], "CMPXCHG16B, which the interpreter runs, and SSE3-SSE4.2 and POPCNT (#1330)");
    assert_eq!(cpu.r32(reg::EDX), crate::default_cpuid(1, 0)[3], "the 32-bit features");
    cpu.gpr[reg::EAX] = 0x8000_0001;
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.r32(reg::EDX) & 1 << 29, 1 << 29, "long mode");
    let (mut cpu, mut mem) = machine(&[0x0F, 0xA2]);
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.r32(reg::EBX).to_le_bytes(), *b"Virt", "a 32-bit program's: Virtual CPU");
}
