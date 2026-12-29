//! Hand-written tests of the exits, the precise state, faults, segments
//! and the OTW boundary: no Unicorn needed.

use super::{TestMemory, R, W, X};
use crate::{flags, reg, Access, Cpu, Exit, Fault, Seg};

pub(crate) const CODE: u64 = 0x1000;
pub(crate) const DATA: u64 = 0x10000;
pub(crate) const STACK_TOP: u64 = 0x21000;

/// `code` at 0x1000 (one page, RWX), data at 0x10000 (two pages, RW),
/// the stack below 0x21000 (two pages from 0x20000, RW; 0x22000 up is
/// unmapped).
pub(crate) fn machine(code: &[u8]) -> (Cpu, TestMemory) {
    let mut mem = TestMemory::default();
    mem.map(CODE, 0x1000, R | W | X);
    mem.map(DATA, 0x2000, R | W);
    mem.map(0x20000, 0x2000, R | W);
    mem.poke(CODE, code);
    let mut cpu = Cpu::new();
    cpu.rip = CODE;
    cpu.gpr[reg::ESP] = STACK_TOP;
    (cpu, mem)
}

/// The OTW boundary (see the crate's documentation): an import called
/// through its IAT slot reaches the thunk `int 0x80; ret`, the
/// interpreter stops there with EIP after the `int` (the kernel finds the
/// import at EIP - 2), and going on returns to the caller.
#[test]
fn an_import_thunk_exits_at_int_0x80_and_returns_to_the_caller() {
    const THUNK_BASE: u64 = 0x7000_0000;
    // call [0x10000] (the IAT slot); mov ebx, eax
    let (mut cpu, mut mem) = machine(&[0xFF, 0x15, 0x00, 0x00, 0x01, 0x00, 0x89, 0xC3]);
    mem.map(THUNK_BASE, 0x1000, R | X);
    mem.poke(THUNK_BASE + 8, &[0xCD, 0x80, 0xC3, 0x90]);
    mem.poke(DATA, &(THUNK_BASE as u32 + 8).to_le_bytes());
    assert_eq!(cpu.run(&mut mem, 100), Exit::Interrupt(0x80));
    assert_eq!(cpu.rip, THUNK_BASE + 10, "after the int");
    assert_eq!((cpu.rip - 2 - THUNK_BASE) / 4, 2, "the import's index");
    assert_eq!(mem.peek(STACK_TOP - 4, 4), (CODE as u32 + 6).to_le_bytes(), "the return address");
    // The kernel answers in EAX.
    cpu.gpr[reg::EAX] = 0x1234;
    assert_eq!(cpu.step(&mut mem), Ok(()));
    assert_eq!(cpu.rip, CODE + 6);
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.r32(reg::EBX), 0x1234);
    assert_eq!(cpu.gpr[reg::ESP], STACK_TOP);
}

/// Traps leave EIP after the instruction; `into` only with OF set.
#[test]
fn traps_leave_eip_after_the_instruction() {
    for (code, exit, len) in [
        (&[0xCC][..], Exit::Breakpoint, 1),
        (&[0xCD, 0x2E][..], Exit::Interrupt(0x2E), 2),
        (&[0xCD, 0x81][..], Exit::Interrupt(0x81), 2),
        (&[0xF1][..], Exit::Debug, 1),
        (&[0xCD, 0x01][..], Exit::Interrupt(1), 2),
        (&[0x0F, 0x34][..], Exit::Sysenter, 2),
    ] {
        let (mut cpu, mut mem) = machine(code);
        assert_eq!(cpu.step(&mut mem), Err(exit));
        assert_eq!(cpu.rip, CODE + len, "{exit:?}");
        assert_eq!(cpu.retired, 1);
    }
    let (mut cpu, mut mem) = machine(&[0xCE, 0xCE]);
    assert_eq!(cpu.step(&mut mem), Ok(()), "into without OF");
    cpu.eflags |= flags::OF;
    assert_eq!(cpu.step(&mut mem), Err(Exit::Interrupt(4)));
    assert_eq!(cpu.rip, CODE + 2);
}

/// Faults leave everything as at the instruction's start.
#[test]
fn faults_leave_the_state_at_the_instruction_start() {
    let cases: &[(&[u8], Exit)] = &[
        (&[0xF4], Exit::Halt),
        (&[0x0F, 0x0B], Exit::InvalidOpcode),
        (&[0xFA], Exit::GeneralProtection),
        (&[0xE4, 0x60], Exit::GeneralProtection),
        (&[0x0F, 0x20, 0xC0], Exit::GeneralProtection),
        // lgdt [eax], invlpg [eax], lmsw ax, ltr ax; and sgdt [eax], which
        // a program may run
        (&[0x0F, 0x01, 0x10], Exit::GeneralProtection),
        (&[0x0F, 0x01, 0x38], Exit::GeneralProtection),
        (&[0x0F, 0x01, 0xF0], Exit::GeneralProtection),
        (&[0x0F, 0x00, 0xD8], Exit::GeneralProtection),
        (&[0x0F, 0x01, 0x00], Exit::Unsupported),
        (&[0x0F, 0x05], Exit::InvalidOpcode),
        // div ecx with ECX = 0
        (&[0xF7, 0xF1], Exit::DivideError),
        // idiv: 0x80000000:00000000 / -1 overflows
        (&[0xF7, 0xFB], Exit::DivideError),
        // aam 0
        (&[0xD4, 0x00], Exit::DivideError),
        // x87, SSE encodings that are no instruction (#1321)
        (&[0xD9, 0xD1], Exit::InvalidOpcode),
        (&[0x66, 0x0F, 0x12, 0xC1], Exit::InvalidOpcode),
        (&[0xF3, 0x0F, 0xEF, 0xC0], Exit::InvalidOpcode),
        // a far call
        (&[0x9A, 0, 0, 0, 0, 0x23, 0], Exit::Unsupported),
        // lea with a register
        (&[0x8D, 0xC0], Exit::InvalidOpcode),
        // lock on a register destination, on mov
        (&[0xF0, 0x01, 0xC0], Exit::InvalidOpcode),
        (&[0xF0, 0x89, 0x00], Exit::InvalidOpcode),
        // cmpxchg8b with a register
        (&[0x0F, 0xC7, 0xC8], Exit::InvalidOpcode),
    ];
    for (code, exit) in cases {
        let (mut cpu, mut mem) = machine(code);
        cpu.gpr[reg::EDX] = 0x8000_0000;
        cpu.gpr[reg::EBX] = u32::MAX as u64;
        cpu.gpr[reg::EAX] = DATA;
        let before = (cpu.gpr, cpu.eflags);
        assert_eq!(cpu.step(&mut mem), Err(*exit), "{code:02X?}");
        assert_eq!(cpu.rip, CODE, "{code:02X?}");
        assert_eq!((cpu.gpr, cpu.eflags), before, "{code:02X?}");
        assert_eq!(cpu.retired, 0);
    }
}

/// A page fault gives the address and the access; registers an
/// instruction changed before it faulted (push's ESP) are put back.
#[test]
fn page_faults_say_where_and_what() {
    // mov [eax], ebx ; mov ebx, [eax] ; add [eax], ebx ; push ebx
    let unmapped = 0x5000_0000u64;
    for (code, access) in [(&[0x89, 0x18][..], Access::Write), (&[0x8B, 0x18][..], Access::Read), (&[0x01, 0x18][..], Access::Write)] {
        let (mut cpu, mut mem) = machine(code);
        cpu.gpr[reg::EAX] = unmapped;
        assert_eq!(cpu.step(&mut mem), Err(Exit::PageFault(Fault { address: unmapped, access })), "{code:02X?}");
    }
    // A read-only page: read fine, written not.
    let (mut cpu, mut mem) = machine(&[0x8B, 0x18, 0x01, 0x18]);
    mem.map(0x30000, 0x1000, R);
    cpu.gpr[reg::EAX] = 0x30000;
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.step(&mut mem), Err(Exit::PageFault(Fault { address: 0x30000, access: Access::Write })));
    // push below the stack.
    let (mut cpu, mut mem) = machine(&[0x53]);
    cpu.gpr[reg::ESP] = 0x20000;
    assert_eq!(cpu.step(&mut mem), Err(Exit::PageFault(Fault { address: 0x1FFFC, access: Access::Write })));
    assert_eq!(cpu.gpr[reg::ESP], 0x20000);
    // A dword across the data's end: the first byte past it.
    let (mut cpu, mut mem) = machine(&[0x8B, 0x18]);
    cpu.gpr[reg::EAX] = DATA + 0x2000 - 2;
    assert_eq!(cpu.step(&mut mem), Err(Exit::PageFault(Fault { address: DATA + 0x2000, access: Access::Read })));
}

/// An instruction that runs off the code's last page faults on fetch, at
/// the first byte it could not fetch, with EIP at its start.
#[test]
fn an_instruction_across_into_an_unmapped_page_faults_on_fetch() {
    let (mut cpu, mut mem) = machine(&[]);
    // mov eax, imm32 with its last two bytes past the page.
    mem.poke(CODE + 0xFFD, &[0xB8, 1, 2]);
    cpu.rip = CODE + 0xFFD;
    assert_eq!(cpu.step(&mut mem), Err(Exit::PageFault(Fault { address: CODE + 0x1000, access: Access::Execute })));
    assert_eq!(cpu.rip, CODE + 0xFFD);
    // Mapped after all: it runs across the boundary.
    mem.map(CODE + 0x1000, 0x1000, R | X);
    mem.poke(CODE + 0x1000, &[3, 4]);
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.r32(reg::EAX), 0x0403_0201);
    // Data is not code.
    cpu.rip = DATA;
    assert_eq!(cpu.step(&mut mem), Err(Exit::PageFault(Fault { address: DATA, access: Access::Execute })));
}

/// 15 bytes are an instruction; 16 are `#GP`.
#[test]
fn an_instruction_longer_than_15_bytes_is_a_general_protection_fault() {
    let mut code = [0x66u8; 16];
    code[14] = 0x90;
    let (mut cpu, mut mem) = machine(&code[..15]);
    assert_eq!(cpu.step(&mut mem), Ok(()));
    assert_eq!(cpu.rip, CODE + 15);
    code[14] = 0x66;
    code[15] = 0x90;
    let (mut cpu, mut mem) = machine(&code);
    assert_eq!(cpu.step(&mut mem), Err(Exit::GeneralProtection));
}

/// Code a program writes runs as written, even the next instruction.
#[test]
fn self_modifying_code_runs_as_written() {
    // mov byte [0x1008], 0x2A ; mov eax, 0x01 (its immediate is at 0x1008)
    let (mut cpu, mut mem) = machine(&[0xC6, 0x05, 0x08, 0x10, 0x00, 0x00, 0x2A, 0xB8, 0x01, 0, 0, 0]);
    assert_eq!(cpu.run(&mut mem, 2), Exit::Limit);
    assert_eq!(cpu.r32(reg::EAX), 0x2A);
    // And a loop that rewrites its body on each pass: inc's operand.
    //   0: mov ecx, 3 ; 5: add eax, 1 ; 8: inc byte [0x1007] ; e: loop 5
    let (mut cpu, mut mem) = machine(&[0xB9, 3, 0, 0, 0, 0x83, 0xC0, 0x01, 0xFE, 0x05, 0x07, 0x10, 0, 0, 0xE2, 0xF5]);
    cpu.run(&mut mem, 1 + 3 * 3);
    assert_eq!(cpu.r32(reg::EAX), 1 + 2 + 3);
}

/// `rep movsb` faulting midway: the bytes before are copied, ESI/EDI/ECX
/// moved past them, EIP at the instruction; it goes on once the page is
/// there.
#[test]
fn a_rep_movs_that_faults_midway_keeps_its_progress() {
    let (mut cpu, mut mem) = machine(&[0xF3, 0xA4]);
    mem.poke(DATA + 0x1FFC, &[1, 2, 3, 4]);
    cpu.gpr[reg::ESI] = DATA + 0x1FFC;
    cpu.gpr[reg::EDI] = DATA;
    cpu.gpr[reg::ECX] = 8;
    assert_eq!(cpu.step(&mut mem), Err(Exit::PageFault(Fault { address: DATA + 0x2000, access: Access::Read })));
    assert_eq!(cpu.rip, CODE);
    assert_eq!((cpu.gpr[reg::ECX], cpu.gpr[reg::ESI], cpu.gpr[reg::EDI]), (4, DATA + 0x2000, DATA + 4));
    assert_eq!(mem.peek(DATA, 4), [1, 2, 3, 4]);
    mem.map(DATA + 0x2000, 0x1000, R);
    mem.poke(DATA + 0x2000, &[5, 6, 7, 8]);
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.rip, CODE + 2);
    assert_eq!(mem.peek(DATA, 8), [1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(cpu.gpr[reg::ECX], 0);
}

/// A long `rep stos` gives the embedder a turn every `REP_CHUNK`
/// iterations, EIP staying at it.
#[test]
fn a_long_rep_stos_runs_in_chunks() {
    let (mut cpu, mut mem) = machine(&[0xF3, 0xAB]);
    mem.map(0x100000, 0x10000, R | W);
    cpu.gpr[reg::EDI] = 0x100000;
    cpu.gpr[reg::ECX] = 0x4000;
    cpu.gpr[reg::EAX] = 0xAABBCCDD;
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.rip, CODE, "not done");
    assert_eq!(cpu.gpr[reg::ECX], 0x4000 - crate::decode::REP_CHUNK as u64);
    assert_eq!(cpu.run(&mut mem, 3), Exit::Limit);
    assert_eq!(cpu.rip, CODE + 2);
    assert_eq!(mem.peek(0x10FFFC, 4), [0xDD, 0xCC, 0xBB, 0xAA]);
}

/// FS and GS add their bases; `mov eax, fs:[0x18]` reads the TEB's self
/// pointer.
#[test]
fn fs_and_gs_add_their_bases() {
    // mov eax, fs:[0x18] ; mov ebx, gs:[ecx+4] ; mov edx, [0x10018] ; mov si, fs
    let (mut cpu, mut mem) = machine(&[0x64, 0xA1, 0x18, 0, 0, 0, 0x65, 0x8B, 0x59, 0x04, 0x8B, 0x15, 0x18, 0, 1, 0, 0x8C, 0xE6]);
    cpu.base[Seg::Fs as usize] = DATA + 0x100;
    cpu.selector[Seg::Fs as usize] = 0x3B;
    cpu.base[Seg::Gs as usize] = DATA + 0x1000;
    mem.poke(DATA + 0x118, &0x1111_1111u32.to_le_bytes());
    mem.poke(DATA + 0x1008, &0x2222_2222u32.to_le_bytes());
    mem.poke(DATA + 0x18, &0x3333_3333u32.to_le_bytes());
    cpu.gpr[reg::ECX] = 4;
    cpu.run(&mut mem, 4);
    assert_eq!(cpu.r32(reg::EAX), 0x1111_1111);
    assert_eq!(cpu.r32(reg::EBX), 0x2222_2222);
    assert_eq!(cpu.r32(reg::EDX), 0x3333_3333, "DS is flat");
    assert_eq!(cpu.gpr[reg::ESI], 0x3B);
}

/// `lock` and `xchg` with memory reach the memory's lock hooks.
#[test]
fn locked_instructions_call_the_lock_hooks() {
    // lock add [eax], ecx ; xchg [eax], ecx ; add [eax], ecx ; xchg ecx, edx
    let (mut cpu, mut mem) = machine(&[0xF0, 0x01, 0x08, 0x87, 0x08, 0x01, 0x08, 0x87, 0xD1]);
    cpu.gpr[reg::EAX] = DATA;
    cpu.gpr[reg::ECX] = 5;
    cpu.run(&mut mem, 4);
    assert_eq!(mem.locks, 2);
    assert_eq!(mem.locked, 0);
    assert_eq!(mem.peek(DATA, 4), 10u32.to_le_bytes());
}

/// CPUID and RDTSC answer from the configuration.
#[test]
fn cpuid_and_rdtsc_answer_from_the_configuration() {
    let (mut cpu, mut mem) = machine(&[0x0F, 0xA2, 0x0F, 0xA2, 0x0F, 0x31]);
    cpu.run(&mut mem, 1);
    let vendor: std::vec::Vec<u8> = [reg::EBX, reg::EDX, reg::ECX].iter().flat_map(|r| cpu.r32(*r).to_le_bytes()).collect();
    assert_eq!(&vendor, b"Virtual CPU ", "Windows on ARM's emulated processor's (#1339)");
    cpu.gpr[reg::EAX] = 1;
    cpu.step(&mut mem).unwrap();
    assert_eq!(cpu.r32(reg::EDX) & (1 << 15 | 1 << 8 | 1 << 4), 1 << 15 | 1 << 8 | 1 << 4, "CMOV, CX8, TSC");
    let fpu_mmx_fxsr_sse_sse2 = 1 << 0 | 1 << 23 | 1 << 24 | 1 << 25 | 1 << 26;
    assert_eq!(cpu.r32(reg::EDX) & fpu_mmx_fxsr_sse_sse2, fpu_mmx_fxsr_sse_sse2, "FPU, MMX, FXSR, SSE, SSE2 (#1321)");
    assert_eq!(cpu.r32(reg::ECX), 1 << 0 | 1 << 9 | 1 << 19 | 1 << 20 | 1 << 23, "SSE3, SSSE3, SSE4.1, SSE4.2, POPCNT (#1330); no MONITOR, AVX or later");
    cpu.config.rdtsc = |retired| retired * 1000 + (5 << 32);
    cpu.step(&mut mem).unwrap();
    assert_eq!((cpu.r32(reg::EAX), cpu.r32(reg::EDX)), (2000, 5));
}

/// Instructions per second on a simple loop, printed (`--nocapture`):
/// the figure #1320 asks for. The memory is a flat buffer.
#[test]
fn speed_of_a_simple_loop() {
    struct Flat(std::vec::Vec<u8>);
    impl crate::Memory for Flat {
        fn read(&mut self, address: u64, buf: &mut [u8]) -> Result<(), Fault> {
            let a = address as usize;
            match self.0.get(a..a + buf.len()) {
                Some(s) => Ok(buf.copy_from_slice(s)),
                None => Err(Fault { address, access: Access::Read }),
            }
        }
        fn write(&mut self, address: u64, data: &[u8]) -> Result<(), Fault> {
            let a = address as usize;
            match self.0.get_mut(a..a + data.len()) {
                Some(s) => Ok(s.copy_from_slice(data)),
                None => Err(Fault { address, access: Access::Write }),
            }
        }
        fn fetch(&mut self, address: u64, buf: &mut [u8]) -> Result<usize, Fault> {
            let a = address as usize;
            let n = buf.len().min(self.0.len().saturating_sub(a));
            if n == 0 {
                return Err(Fault { address, access: Access::Execute });
            }
            buf[..n].copy_from_slice(&self.0[a..a + n]);
            Ok(n)
        }
    }
    // 0: mov ecx, N ; 5: add eax, [esi] ; 7: xor edx, eax ; 9: mov [esi+4], edx
    // c: shl eax, 1 ; e: dec ecx ; f: jnz 5 ; 11: int3
    const N: u32 = 1_000_000;
    let mut code = std::vec![0xB9];
    code.extend_from_slice(&N.to_le_bytes());
    code.extend_from_slice(&[0x03, 0x06, 0x31, 0xC2, 0x89, 0x56, 0x04, 0xD1, 0xE0, 0x49, 0x75, 0xF4, 0xCC]);
    let mut mem = Flat(std::vec![0; 0x10000]);
    mem.0[0x1000..0x1000 + code.len()].copy_from_slice(&code);
    let mut cpu = Cpu::new();
    cpu.rip = 0x1000;
    cpu.gpr[reg::ESI] = 0x8000;
    cpu.gpr[reg::ESP] = 0xF000;
    let started = std::time::Instant::now();
    assert_eq!(cpu.run(&mut mem, u64::MAX), Exit::Breakpoint);
    let seconds = started.elapsed().as_secs_f64();
    assert_eq!(cpu.retired, 1 + 6 * N as u64 + 1);
    std::println!("x86emu: {} instructions in {:.3} s: {:.1} million per second", cpu.retired, seconds, cpu.retired as f64 / seconds / 1e6);
}
