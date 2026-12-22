//! The instruction fetch and the state a fault puts back (#1340): every
//! instruction starts with one [`Memory::fetch_window`], and what it may
//! and may not do; R8-R15 put back only where they can change.

use std::vec::Vec;

use super::pure::{machine, CODE, DATA};
use super::{TestMemory, R};
use crate::{reg, Access, Cpu, Exit, Fault, Memory, Mode};

/// A memory whose first fetch of an instruction gives 16 bytes as the
/// kernel's does (`whole`; the 16th is the next byte in memory, which the
/// interpreter must not take), or a single byte, as an embedder may.
struct Windowed {
    mem: TestMemory,
    whole: bool,
    windows: u32,
    fetches: u32,
}

impl Windowed {
    fn new(mem: TestMemory, whole: bool) -> Self {
        Windowed { mem, whole, windows: 0, fetches: 0 }
    }
}

impl Memory for Windowed {
    fn read(&mut self, address: u64, buf: &mut [u8]) -> Result<(), Fault> {
        self.mem.read(address, buf)
    }

    fn write(&mut self, address: u64, data: &[u8]) -> Result<(), Fault> {
        self.mem.write(address, data)
    }

    fn fetch(&mut self, address: u64, buf: &mut [u8]) -> Result<usize, Fault> {
        self.fetches += 1;
        let n = if self.whole { buf.len() } else { 1 };
        self.mem.fetch(address, &mut buf[..n])
    }

    fn fetch_window(&mut self, address: u64, buf: &mut [u8; 16]) -> Result<usize, Fault> {
        self.windows += 1;
        if !self.whole {
            return self.mem.fetch(address, &mut buf[..1]);
        }
        let n = self.mem.fetch(address, buf)?;
        Ok(n.min(15))
    }
}

/// Each instruction is fetched with one window when it lies in a page:
/// no other fetch.
#[test]
fn every_instruction_starts_with_one_window_fetch() {
    // mov eax, 0x12345678 ; add eax, [ebx+ecx*4+8] ; nop
    let (mut cpu, mem) = machine(&[0xB8, 0x78, 0x56, 0x34, 0x12, 0x03, 0x44, 0x8B, 0x08, 0x90]);
    let mut mem = Windowed::new(mem, true);
    cpu.gpr[reg::EBX] = DATA;
    assert_eq!(cpu.run(&mut mem, 3), Exit::Limit);
    assert_eq!((mem.windows, mem.fetches), (3, 0));
    assert_eq!(cpu.rip, CODE + 10);
}

/// The window's 16th byte is fetched but never decoded: 15 prefixes and
/// an opcode are still `#GP`, 14 and an opcode a 15-byte instruction.
#[test]
fn the_window_s_sixteenth_byte_is_never_part_of_an_instruction() {
    let mut code = [0x66u8; 16];
    code[14] = 0x90;
    let (mut cpu, mem) = machine(&code[..15]);
    let mut mem = Windowed::new(mem, true);
    assert_eq!(cpu.step(&mut mem), Ok(()));
    assert_eq!(cpu.rip, CODE + 15);
    code[14] = 0x66;
    code[15] = 0x90;
    let (mut cpu, mem) = machine(&code);
    let mut mem = Windowed::new(mem, true);
    assert_eq!(cpu.step(&mut mem), Err(Exit::GeneralProtection));
    assert_eq!(cpu.rip, CODE);
}

/// The same program fetched a byte at a time (each instruction's first
/// fetch one byte, the decoder asking for the rest) runs to the same
/// state as with whole windows: prefixes, ModRM, SIB, displacements and
/// immediates of every length.
#[test]
fn instructions_fetched_a_byte_at_a_time_run_as_with_whole_windows() {
    let code: &[u8] = &[
        0xB8, 0x78, 0x56, 0x34, 0x12, // mov eax, 0x12345678
        0x03, 0x44, 0x8B, 0x08, // add eax, [ebx+ecx*4+8]
        0x66, 0x81, 0xC2, 0x34, 0x12, // add dx, 0x1234
        0x69, 0x8C, 0x8B, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00, // imul ecx, [ebx+ecx*4+0x100], 5
        0x50, 0x5E, // push eax ; pop esi
        0x0F, 0xAF, 0xC6, // imul eax, esi
        0x67, 0x8B, 0x87, 0x00, 0x10, // mov eax, [bx+0x1000]
        0xF4, // hlt
    ];
    let run = |whole: bool| {
        let (mut cpu, mut mem) = machine(code);
        mem.poke(DATA, &(0..64u8).collect::<Vec<_>>());
        mem.poke(DATA + 0x100, &(64..128u8).collect::<Vec<_>>());
        cpu.gpr[reg::EBX] = DATA;
        cpu.gpr[reg::ECX] = 1;
        let mut mem = Windowed::new(mem, whole);
        assert_eq!(cpu.run(&mut mem, 100), Exit::Halt);
        (cpu.gpr, cpu.eflags, cpu.rip, cpu.retired, mem.windows, mem.fetches)
    };
    let (whole, single) = (run(true), run(false));
    assert_eq!((whole.0, whole.1, whole.2, whole.3), (single.0, single.1, single.2, single.3));
    assert_eq!(whole.2, CODE + code.len() as u64 - 1);
    assert_eq!(whole.5, 0, "no fetch past the window");
    assert!(single.5 > 20, "the rest a byte at a time: {}", single.5);
}

/// An instruction in a page's last byte runs though the next page is not
/// there (the window stops at the page); one running into that page
/// faults there, on fetch.
#[test]
fn a_window_at_a_page_s_end_does_not_reach_the_next_page() {
    let (mut cpu, mut mem) = machine(&[]);
    // inc eax at the page's last byte; then the next page, unmapped.
    mem.poke(CODE + 0xFFF, &[0x40]);
    cpu.rip = CODE + 0xFFF;
    let mut mem = Windowed::new(mem, true);
    assert_eq!(cpu.step(&mut mem), Ok(()));
    assert_eq!((cpu.r32(reg::EAX), cpu.rip), (1, CODE + 0x1000));
    assert_eq!(cpu.step(&mut mem), Err(Exit::PageFault(Fault { address: CODE + 0x1000, access: Access::Execute })));
    // mov eax, imm32 in the last three bytes: its immediate's end faults.
    mem.mem.poke(CODE + 0xFFD, &[0xB8, 1, 2]);
    cpu.rip = CODE + 0xFFD;
    assert_eq!(cpu.step(&mut mem), Err(Exit::PageFault(Fault { address: CODE + 0x1000, access: Access::Execute })));
    assert_eq!((cpu.rip, cpu.r32(reg::EAX)), (CODE + 0xFFD, 1));
}

/// A read-only page at 0x30000 besides `machine`'s.
fn with_read_only(code: &[u8]) -> (Cpu, TestMemory) {
    let (cpu, mut mem) = machine(code);
    mem.map(0x30000, 0x1000, R);
    (cpu, mem)
}

/// `xadd` sets its register before it stores: a store that faults puts
/// the register back, ECX in 32-bit mode, R9 in 64-bit mode (the only
/// mode whose R8-R15 a fault puts back).
#[test]
fn a_fault_puts_back_a_register_written_before_it() {
    // xadd [eax], ecx
    let (mut cpu, mut mem) = with_read_only(&[0x0F, 0xC1, 0x08]);
    cpu.gpr[reg::EAX] = 0x30000;
    cpu.gpr[reg::ECX] = 3;
    assert_eq!(cpu.step(&mut mem), Err(Exit::PageFault(Fault { address: 0x30000, access: Access::Write })));
    assert_eq!((cpu.r32(reg::ECX), cpu.rip), (3, CODE));

    // xadd [rax], r9
    let (mut cpu, mut mem) = with_read_only(&[0x4C, 0x0F, 0xC1, 0x08]);
    cpu.mode = Mode::Long64;
    cpu.gpr[reg::EAX] = 0x30000;
    cpu.gpr[9] = 0x1_0000_0003;
    assert_eq!(cpu.step(&mut mem), Err(Exit::PageFault(Fault { address: 0x30000, access: Access::Write })));
    assert_eq!((cpu.gpr[9], cpu.rip), (0x1_0000_0003, CODE));
}

/// A locked step another CPU spoiled runs again from R8-R15 as they were:
/// `lock xadd [rax], r8` adds R8's value to what that CPU left.
#[test]
fn a_locked_step_run_again_starts_from_r8_as_it_was() {
    let (mut cpu, mut mem) = machine(&[0xF0, 0x4C, 0x0F, 0xC1, 0x00]);
    cpu.mode = Mode::Long64;
    mem.poke(DATA, &5u64.to_le_bytes());
    mem.interfere.push((DATA, 100u64.to_le_bytes().to_vec()));
    cpu.gpr[reg::EAX] = DATA;
    cpu.gpr[reg::R8] = 3;
    cpu.step(&mut mem).unwrap();
    assert_eq!(mem.locks, 2, "run twice");
    assert_eq!(mem.peek(DATA, 8), 103u64.to_le_bytes());
    assert_eq!(cpu.gpr[reg::R8], 100);
}
