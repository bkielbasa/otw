//! Hand-checked results of single instructions (the manuals' examples
//! and edge cases), without Unicorn.

use super::pure::{machine, CODE, DATA, STACK_TOP};
use crate::flags::*;
use crate::{reg, Cpu, Exit};

/// Runs `code` from registers `regs` (EAX..EDI) and EFLAGS `eflags`
/// until it is done; the CPU.
fn run(code: &[u8], regs: [u32; 8], eflags: u32) -> Cpu {
    let (mut cpu, mut mem) = machine(code);
    for (i, v) in regs.iter().enumerate() {
        cpu.gpr[i] = *v as u64;
    }
    cpu.eflags = eflags | RESERVED1;
    while cpu.rip < CODE + code.len() as u64 {
        cpu.step(&mut mem).unwrap();
    }
    cpu
}

const SP: u32 = STACK_TOP as u32;

#[test]
fn add_and_sub_set_the_six_flags() {
    // add eax, ebx
    let cpu = run(&[0x01, 0xD8], [0x7FFF_FFFF, 0, 0, 1, SP, 0, 0, 0], 0);
    assert_eq!(cpu.r32(reg::EAX), 0x8000_0000);
    assert_eq!(cpu.eflags & ARITH, OF | SF | AF | PF);
    let cpu = run(&[0x01, 0xD8], [0xFFFF_FFFF, 0, 0, 1, SP, 0, 0, 0], 0);
    assert_eq!(cpu.eflags & ARITH, CF | ZF | AF | PF);
    // sub eax, ebx: 0 - 1
    let cpu = run(&[0x29, 0xD8], [0, 0, 0, 1, SP, 0, 0, 0], 0);
    assert_eq!(cpu.r32(reg::EAX), u32::MAX);
    assert_eq!(cpu.eflags & ARITH, CF | SF | AF | PF);
    // adc al, 0xFF with CF: 0x01 + 0xFF + 1
    let cpu = run(&[0x14, 0xFF], [0x01, 0, 0, 0, SP, 0, 0, 0], CF);
    assert_eq!(cpu.r32(reg::EAX), 0x01);
    assert_eq!(cpu.eflags & ARITH, CF | AF);
    // sbb ax, 1 with CF: 0x8001 - 1 - 1
    let cpu = run(&[0x66, 0x83, 0xD8, 0x01], [0x8001, 0, 0, 0, SP, 0, 0, 0], CF);
    assert_eq!(cpu.r32(reg::EAX), 0x7FFF);
    assert_eq!(cpu.eflags & ARITH, OF | AF | PF);
    // inc keeps CF; dec to zero
    let cpu = run(&[0x40, 0x4B], [0xFFFF_FFFF, 0, 0, 1, SP, 0, 0, 0], CF);
    assert_eq!(cpu.r32(reg::EAX), 0);
    assert_eq!(cpu.eflags & ARITH, CF | ZF | PF);
}

#[test]
fn byte_registers_are_al_to_bh() {
    // mov ah, 0x12 ; mov bh, ah ; mov cl, bh ; xchg dh, cl
    let cpu = run(&[0xB4, 0x12, 0x88, 0xE7, 0x88, 0xF9, 0x86, 0xCE], [0xAAAA_AAAA; 8], 0);
    assert_eq!(cpu.r32(reg::EAX), 0xAAAA_12AA);
    assert_eq!(cpu.r32(reg::EBX), 0xAAAA_12AA);
    assert_eq!(cpu.r32(reg::ECX), 0xAAAA_AAAA);
    assert_eq!(cpu.r32(reg::EDX), 0xAAAA_12AA);
}

#[test]
fn shifts_and_rotates() {
    // shl eax, 4 ; shr ebx, 1 ; sar ecx, 31 ; rol dl, 1
    let cpu = run(&[0xC1, 0xE0, 0x04, 0xD1, 0xEB, 0xC1, 0xF9, 0x1F, 0xD0, 0xC2], [0xF000_000F, 0, 0, 0, SP, 0, 0, 0], 0);
    assert_eq!(cpu.r32(reg::EAX), 0xF0);
    let cpu = run(&[0xC1, 0xE0, 0x04], [0x1800_0001, 0, 0, 0, SP, 0, 0, 0], 0);
    assert_eq!(cpu.eflags & CF, CF, "the last bit out");
    // rcl al, 1 with CF: 0x80 -> 0x01, CF = 1, OF = 0 ^ 1
    let cpu = run(&[0xD0, 0xD0], [0x80, 0, 0, 0, SP, 0, 0, 0], CF);
    assert_eq!(cpu.r32(reg::EAX), 0x01);
    assert_eq!(cpu.eflags & (CF | OF), CF | OF);
    // rcr by 9 on a byte: all the way round, unchanged.
    let cpu = run(&[0xC0, 0xD8, 0x09], [0x5A, 0, 0, 0, SP, 0, 0, 0], CF);
    assert_eq!(cpu.r32(reg::EAX), 0x5A);
    assert_eq!(cpu.eflags & CF, CF);
    // shl by 0: flags untouched
    let cpu = run(&[0xD3, 0xE0], [1, 0, 0, 0, SP, 0, 0, 0], OF | CF | ZF);
    assert_eq!(cpu.eflags & ARITH, OF | CF | ZF);
    // shld eax, ebx, 8 ; shrd ecx, edx, cl (cl = 4)
    let cpu = run(&[0x0F, 0xA4, 0xD8, 0x08], [0x1122_3344, 0, 0, 0xAABB_CCDD, SP, 0, 0, 0], 0);
    assert_eq!(cpu.r32(reg::EAX), 0x2233_44AA);
    let cpu = run(&[0x0F, 0xAD, 0xD1], [0, 4, 0xF, 0, SP, 0, 0, 0], 0);
    assert_eq!(cpu.r32(reg::ECX), 0xF000_0000);
}

#[test]
fn multiply_and_divide() {
    // mul ebx: 0x10000 * 0x10000
    let cpu = run(&[0xF7, 0xE3], [0x10000, 0, 0, 0x10000, SP, 0, 0, 0], 0);
    assert_eq!((cpu.r32(reg::EDX), cpu.r32(reg::EAX)), (1, 0));
    assert_eq!(cpu.eflags & (CF | OF), CF | OF);
    // imul eax, ebx, -2 (6B C3 FE)
    let cpu = run(&[0x6B, 0xC3, 0xFE], [0, 0, 0, 3, SP, 0, 0, 0], 0);
    assert_eq!(cpu.r32(reg::EAX), (-6i32) as u32);
    assert_eq!(cpu.eflags & (CF | OF), 0);
    // imul bl: -128 * -1 = 128, does not fit AL
    let cpu = run(&[0xF6, 0xEB], [0x80, 0, 0, 0xFF, SP, 0, 0, 0], 0);
    assert_eq!(cpu.r32(reg::EAX) & 0xFFFF, 0x0080);
    assert_eq!(cpu.eflags & (CF | OF), CF | OF);
    // div bl: 0x0105 / 2
    let cpu = run(&[0xF6, 0xF3], [0x0105, 0, 0, 2, SP, 0, 0, 0], 0);
    assert_eq!(cpu.r32(reg::EAX) & 0xFFFF, 0x0182);
    // idiv ecx: -7 / 2 = -3 rem -1
    let cpu = run(&[0xF7, 0xF9], [(-7i32) as u32, 2, u32::MAX, 0, SP, 0, 0, 0], 0);
    assert_eq!((cpu.r32(reg::EAX), cpu.r32(reg::EDX)), ((-3i32) as u32, u32::MAX));
}

#[test]
fn bit_instructions() {
    // bt [eax], ecx with ECX = -1: bit 7 of the byte before
    let (mut cpu, mut mem) = machine(&[0x0F, 0xA3, 0x08]);
    mem.poke(DATA + 0xFFF, &[0x80]);
    cpu.gpr[reg::EAX] = DATA + 0x1000;
    cpu.gpr[reg::ECX] = u32::MAX as u64;
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.eflags & CF, CF);
    // bts eax, 33 (immediate, modulo 32)
    let cpu = run(&[0x0F, 0xBA, 0xE8, 33], [0, 0, 0, 0, SP, 0, 0, 0], 0);
    assert_eq!(cpu.r32(reg::EAX), 2);
    // bsf, bsr; of zero: ZF, destination kept
    let cpu = run(&[0x0F, 0xBC, 0xC3, 0x0F, 0xBD, 0xCB], [0, 0, 0, 0x0010_0100, SP, 0, 0, 0], 0);
    assert_eq!((cpu.r32(reg::EAX), cpu.r32(reg::ECX)), (8, 20));
    let cpu = run(&[0x0F, 0xBC, 0xC3], [0x1234, 0, 0, 0, SP, 0, 0, 0], 0);
    assert_eq!(cpu.r32(reg::EAX), 0x1234);
    assert_eq!(cpu.eflags & ZF, ZF);
    // bswap ; popcnt
    let cpu = run(&[0x0F, 0xC8, 0xF3, 0x0F, 0xB8, 0xD8], [0x1122_3344, 0, 0, 0, SP, 0, 0, 0], 0);
    assert_eq!((cpu.r32(reg::EAX), cpu.r32(reg::EBX)), (0x4433_2211, 10));
}

#[test]
fn compare_and_exchange() {
    // lock cmpxchg [esi], ecx: equal, then not
    let (mut cpu, mut mem) = machine(&[0xF0, 0x0F, 0xB1, 0x0E, 0xF0, 0x0F, 0xB1, 0x0E]);
    mem.poke(DATA, &7u32.to_le_bytes());
    cpu.gpr[reg::ESI] = DATA;
    cpu.gpr[reg::EAX] = 7;
    cpu.gpr[reg::ECX] = 9;
    cpu.step(&mut mem).unwrap();
    assert_eq!(mem.peek(DATA, 4), 9u32.to_le_bytes());
    assert_eq!(cpu.eflags & ZF, ZF);
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.r32(reg::EAX), 9);
    assert_eq!(cpu.eflags & ZF, 0);
    // cmpxchg8b [esi]
    let (mut cpu, mut mem) = machine(&[0x0F, 0xC7, 0x0E]);
    mem.poke(DATA, &0x0000_0002_0000_0001u64.to_le_bytes());
    cpu.gpr[reg::ESI] = DATA;
    (cpu.gpr[reg::EAX], cpu.gpr[reg::EDX], cpu.gpr[reg::EBX], cpu.gpr[reg::ECX]) = (1, 2, 3, 4);
    cpu.step(&mut mem).unwrap();
    assert_eq!(mem.peek(DATA, 8), 0x0000_0004_0000_0003u64.to_le_bytes());
    // xadd eax, eax: the sum wins
    let cpu = run(&[0x0F, 0xC1, 0xC0], [5, 0, 0, 0, SP, 0, 0, 0], 0);
    assert_eq!(cpu.r32(reg::EAX), 10);
}

#[test]
fn stack_frames() {
    // pusha ; popa leaves everything; push esp pushes the old value
    let cpu = run(&[0x60, 0x61, 0x54, 0x5B], [1, 2, 3, 4, SP, 6, 7, 8], 0);
    assert_eq!(cpu.r32(reg::EBX), SP);
    assert_eq!(cpu.r32(reg::ESP), SP);
    assert_eq!((cpu.r32(reg::EAX), cpu.r32(reg::EDI)), (1, 8));
    // enter 8, 2 ; leave
    let (mut cpu, mut mem) = machine(&[0xC8, 0x08, 0x00, 0x02, 0xC9]);
    cpu.gpr[reg::EBP] = 0x20F00;
    mem.poke(0x20EFC, &0xABCDu32.to_le_bytes());
    cpu.step(&mut mem).unwrap();
    let frame = SP as u64 - 4;
    assert_eq!(cpu.gpr[reg::EBP], frame);
    assert_eq!(cpu.gpr[reg::ESP], frame - 8 - 8);
    assert_eq!(mem.peek(frame - 4, 4), 0xABCDu32.to_le_bytes(), "the outer frame's link");
    assert_eq!(mem.peek(frame - 8, 4), (frame as u32).to_le_bytes(), "this frame");
    cpu.step(&mut mem).unwrap();
    assert_eq!((cpu.gpr[reg::EBP], cpu.gpr[reg::ESP]), (0x20F00, SP as u64));
    // pop [esp+4]: the address uses ESP after the pop
    let (mut cpu, mut mem) = machine(&[0x8F, 0x44, 0x24, 0x04]);
    mem.poke(SP as u64, &[1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0]);
    cpu.step(&mut mem).unwrap();
    assert_eq!(mem.peek(SP as u64 + 8, 4), [1, 0, 0, 0]);
}

#[test]
fn flags_to_and_from_the_stack() {
    // pushf ; popf of all ones: IF, IOPL, VM, RF stay as they were
    let (mut cpu, mut mem) = machine(&[0x9C, 0x9D]);
    cpu.step(&mut mem).unwrap();
    assert_eq!(mem.peek(SP as u64 - 4, 4), (RESERVED1 | IF).to_le_bytes());
    mem.poke(SP as u64 - 4, &u32::MAX.to_le_bytes());
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.eflags, USER_POPF | RESERVED1 | IF);
    // sahf ; lahf
    let cpu = run(&[0x9E, 0x9F], [0xFF00, 0, 0, 0, SP, 0, 0, 0], 0);
    assert_eq!(cpu.eflags & ARITH, ARITH & !OF);
    assert_eq!(cpu.r32(reg::EAX) >> 8, 0xD7);
}

#[test]
fn the_trap_flag_stops_after_each_instruction_and_popf_s_after_the_next() {
    // nop; mov eax, 1 with TF on: each done, then the single step's #DB
    // (as `int1`'s), EIP after it (#1562).
    let (mut cpu, mut mem) = machine(&[0x90, 0xB8, 1, 0, 0, 0]);
    cpu.eflags |= TF;
    assert_eq!(cpu.step(&mut mem), Err(Exit::Interrupt(1)));
    assert_eq!(cpu.rip, CODE + 1);
    assert_eq!(cpu.step(&mut mem), Err(Exit::Interrupt(1)));
    assert_eq!((cpu.rip, cpu.r32(reg::EAX)), (CODE + 6, 1));
    // pushf; or dword [esp], 0x100; popf; nop; nop: popf's TF stops after
    // the instruction after it, not after popf (`rtl1445.c` r3_step_popf).
    let (mut cpu, mut mem) = machine(&[0x9C, 0x81, 0x0C, 0x24, 0x00, 0x01, 0x00, 0x00, 0x9D, 0x90, 0x90]);
    for _ in 0..3 {
        cpu.step(&mut mem).unwrap();
    }
    assert_ne!(cpu.eflags & TF, 0);
    assert_eq!(cpu.step(&mut mem), Err(Exit::Interrupt(1)));
    assert_eq!(cpu.rip, CODE + 10);
    // A fault under TF is the fault, EIP at it.
    let (mut cpu, mut mem) = machine(&[0x0F, 0x0B]);
    cpu.eflags |= TF;
    assert_eq!(cpu.step(&mut mem), Err(Exit::InvalidOpcode));
    assert_eq!(cpu.rip, CODE);
}

#[test]
fn decimal_adjustments() {
    // daa after 0x79 + 0x35 = 0xAE: 0x14, CF
    let cpu = run(&[0x27], [0xAE, 0, 0, 0, SP, 0, 0, 0], 0);
    assert_eq!((cpu.r32(reg::EAX), cpu.eflags & CF), (0x14, CF));
    // das after 0x35 - 0x47 = 0xEE with CF and AF: 0x88
    let cpu = run(&[0x2F], [0xEE, 0, 0, 0, SP, 0, 0, 0], CF | AF);
    assert_eq!((cpu.r32(reg::EAX), cpu.eflags & CF), (0x88, CF));
    // aaa: AL 0x0F -> AX 0x0105
    let cpu = run(&[0x37], [0x000F, 0, 0, 0, SP, 0, 0, 0], 0);
    assert_eq!(cpu.r32(reg::EAX), 0x0105);
    // aam: 0x3F -> 06 03 ; aad: 06 03 -> 0x3F
    let cpu = run(&[0xD4, 0x0A, 0xD5, 0x0A], [0x3F, 0, 0, 0, SP, 0, 0, 0], 0);
    assert_eq!(cpu.r32(reg::EAX), 0x3F);
}

#[test]
fn sixteen_bit_addressing_and_operands() {
    // mov ax, [bp+si+2] (67 66 8B 42 02): BP + SI in SS
    let (mut cpu, mut mem) = machine(&[0x67, 0x66, 0x8B, 0x42, 0x02]);
    mem.map(0x8000, 0x1000, super::R | super::W);
    mem.poke(0x8012, &[0x34, 0x12]);
    cpu.gpr[reg::EBP] = 0xFFFF_8000;
    cpu.gpr[reg::ESI] = 0x10;
    cpu.gpr[reg::EAX] = 0xAAAA_AAAA;
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.r32(reg::EAX), 0xAAAA_1234, "the upper halves of BP and EAX are not used");
    // movzx, movsx; cbw, cwde, cdq
    let cpu = run(&[0x0F, 0xB6, 0xC3, 0x0F, 0xBF, 0xCB], [0, 0, 0, 0x80FF, SP, 0, 0, 0], 0);
    assert_eq!((cpu.r32(reg::EAX), cpu.r32(reg::ECX)), (0xFF, 0xFFFF_80FF));
    let cpu = run(&[0x66, 0x98, 0x98, 0x99], [0x80, 0, 0, 0, SP, 0, 0, 0], 0);
    assert_eq!((cpu.r32(reg::EAX), cpu.r32(reg::EDX)), (0xFFFF_FF80, u32::MAX));
}

#[test]
fn conditions_and_branches() {
    // cmp eax, ebx ; setl cl ; cmovg edx, ebx ; jle +2 ; nop ; nop
    let cpu = run(&[0x39, 0xD8, 0x0F, 0x9C, 0xC1, 0x0F, 0x4F, 0xD3, 0x7E, 0x02, 0x90, 0x90], [5, 0, 7, (-3i32) as u32, SP, 0, 0, 0], 0);
    assert_eq!(cpu.r32(reg::ECX) & 0xFF, 0);
    assert_eq!(cpu.r32(reg::EDX), (-3i32) as u32);
    // F6 /1 is test as /0 is, on CPUs (QEMU: #UD, so not in `diff`)
    let cpu = run(&[0xF6, 0xC8, 0x0F], [0xF0, 0, 0, 0, SP, 0, 0, 0], 0);
    assert_eq!(cpu.eflags & (ZF | PF), ZF | PF);
    // cmov from memory faults even when it does not move
    let (mut cpu, mut mem) = machine(&[0x0F, 0x44, 0x00]);
    cpu.gpr[reg::EAX] = 0x5000_0000;
    assert!(matches!(cpu.step(&mut mem), Err(Exit::PageFault(_))));
    // loop with ECX = 1 falls through; jecxz with ECX = 0 jumps
    let cpu = run(&[0xE2, 0x00, 0xE3, 0x00], [0, 1, 0, 0, SP, 0, 0, 0], 0);
    assert_eq!(cpu.r32(reg::ECX), 0);
    // call ; ret 4
    let (mut cpu, mut mem) = machine(&[0xE8, 0x01, 0, 0, 0, 0x90, 0xC2, 0x04, 0x00]);
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.rip, CODE + 6);
    cpu.step(&mut mem).unwrap();
    assert_eq!((cpu.rip, cpu.gpr[reg::ESP]), (CODE + 5, STACK_TOP + 4));
    // ret 0x8000: the count is not signed (QEMU's is; not in `diff`)
    let (mut cpu, mut mem) = machine(&[0xC2, 0x00, 0x80]);
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.gpr[reg::ESP], STACK_TOP + 4 + 0x8000);
}

/// `enter` with a 16-bit operand on a 32-bit stack sets all of EBP;
/// `rcr` by 0 writes its operand back (a read-only page faults), as QEMU.
#[test]
fn enter16_and_shifts_by_zero() {
    let cpu = run(&[0x66, 0xC8, 0x04, 0x00, 0x00], [0, 0, 0, 0, SP, 0xAAAA_AAAA, 0, 0], 0);
    assert_eq!(cpu.gpr[reg::EBP], STACK_TOP - 2);
    assert_eq!(cpu.gpr[reg::ESP], STACK_TOP - 6);
    let (mut cpu, mut mem) = machine(&[0xD3, 0x18]);
    mem.map(0x30000, 0x1000, super::R);
    cpu.gpr[reg::EAX] = 0x30000;
    assert!(matches!(cpu.step(&mut mem), Err(Exit::PageFault(f)) if f.access == crate::Access::Write));
}

#[test]
fn string_instructions() {
    // repne scasb finds the zero; DF moves backwards for std; movsd
    let (mut cpu, mut mem) = machine(&[0xF2, 0xAE]);
    mem.poke(DATA, b"abc\0");
    cpu.gpr[reg::EDI] = DATA;
    cpu.gpr[reg::ECX] = u32::MAX as u64;
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.gpr[reg::EDI], DATA + 4);
    assert_eq!(cpu.r32(reg::ECX), u32::MAX - 4);
    assert_eq!(cpu.eflags & ZF, ZF);
    // std ; lodsw ; cld
    let (mut cpu, mut mem) = machine(&[0xFD, 0x66, 0xAD, 0xFC]);
    mem.poke(DATA + 0x10, &[0x34, 0x12]);
    cpu.gpr[reg::ESI] = DATA + 0x10;
    cpu.run(&mut mem, 3);
    assert_eq!((cpu.gpr[reg::EAX] & 0xFFFF, cpu.gpr[reg::ESI]), (0x1234, DATA + 0x0E));
    assert_eq!(cpu.eflags & DF, 0);
    // repe cmpsb stops at the difference
    let (mut cpu, mut mem) = machine(&[0xF3, 0xA6]);
    mem.poke(DATA, b"abcd");
    mem.poke(DATA + 0x100, b"abXd");
    (cpu.gpr[reg::ESI], cpu.gpr[reg::EDI], cpu.gpr[reg::ECX]) = (DATA, DATA + 0x100, 4);
    cpu.step(&mut mem).unwrap();
    assert_eq!((cpu.gpr[reg::ECX], cpu.gpr[reg::ESI]), (1, DATA + 3));
    assert_eq!(cpu.eflags & ZF, 0);
}
