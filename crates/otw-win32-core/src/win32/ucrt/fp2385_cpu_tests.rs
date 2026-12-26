//! The floating-point control functions' machine code run by a processor
//! (#2385): a program calls `_controlfp` or `fesetround` through the code
//! its import is bound to and then divides, with SSE and on the x87, and
//! the quotients are rounded as Windows rounded them (the `fpround` lines
//! of testdata/fp2385-windows-x64.txt and -x86). On both processors that
//! run x86 programs: the x86 interpreter (the ARM64 kernel's, and here
//! every host's) and the runner's Unicorn.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::fp2385_tests::{arguments, hex, lines, X64, X86};
use super::fpenv;
use crate::kernel::syscall::{placed, Native};
use crate::kernel::x86emu::{reg, Access, Cpu, Exit, Fault, Memory, Mode};
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

/// The program, the import's code, its system call (a `hlt`, where the
/// test does the function's part), the numbers and the stack.
const CODE: u64 = 0x1000;
const STUB: u64 = 0x1100;
const THUNK: u64 = 0x1200;
const DATA: u64 = 0x2000;
const STACK: u64 = 0x3F00;
const SIZE: usize = 0x4000;

/// 1.0 / 3.0 and -1.0 / 3.0 with SSE into [ebx+0x20] and [ebx+0x28], on
/// the x87 into [ebx+0x30] and [ebx+0x38]; the same bytes in both modes:
/// `movsd xmm0, [ebx]; divsd xmm0, [ebx+8]; movsd [ebx+0x20], xmm0;
/// movsd xmm0, [ebx+0x10]; divsd xmm0, [ebx+8]; movsd [ebx+0x28], xmm0;
/// fld qword [ebx]; fdiv qword [ebx+8]; fstp qword [ebx+0x30];
/// fld qword [ebx+0x10]; fdiv qword [ebx+8]; fstp qword [ebx+0x38]; hlt`.
const DIVIDE: [u8; 47] = [
    0xF2, 0x0F, 0x10, 0x03, 0xF2, 0x0F, 0x5E, 0x43, 0x08, 0xF2, 0x0F, 0x11, 0x43, 0x20, 0xF2, 0x0F, 0x10, 0x43, 0x10, 0xF2, 0x0F, 0x5E,
    0x43, 0x08, 0xF2, 0x0F, 0x11, 0x43, 0x28, 0xDD, 0x03, 0xDC, 0x73, 0x08, 0xDD, 0x5B, 0x30, 0xDD, 0x43, 0x10, 0xDC, 0x73, 0x08, 0xDD,
    0x5B, 0x38, 0xF4,
];

/// The program: the function called with `args` as a compiler calls it
/// (`mov ecx, a; mov edx, b; sub rsp, 0x28; call; add rsp, 0x28`, or
/// `push b; push a; call; add esp, 8`), then the divisions.
fn program(wide: bool, args: [u32; 2]) -> Vec<u8> {
    let mut code = Vec::new();
    if wide {
        code.push(0xB9);
        code.extend(args[0].to_le_bytes());
        code.push(0xBA);
        code.extend(args[1].to_le_bytes());
        code.extend([0x48, 0x83, 0xEC, 0x28]);
    } else {
        code.push(0x68);
        code.extend(args[1].to_le_bytes());
        code.push(0x68);
        code.extend(args[0].to_le_bytes());
    }
    code.push(0xE8);
    let next = CODE + code.len() as u64 + 4;
    code.extend(((STUB - next) as u32).to_le_bytes());
    code.extend(if wide { [0x48, 0x83, 0xC4, 0x28].as_slice() } else { [0x83, 0xC4, 0x08].as_slice() });
    code.extend(DIVIDE);
    code
}

/// The memory a run starts with.
fn image(wide: bool, args: [u32; 2]) -> Vec<u8> {
    let mut memory = vec![0u8; SIZE];
    let code = program(wide, args);
    memory[CODE as usize..][..code.len()].copy_from_slice(&code);
    let native = Native { code: if wide { &fpenv::STUB_X64 } else { &fpenv::STUB_X86 }, slow: true };
    let stub = placed(native, STUB, THUNK);
    memory[STUB as usize..][..stub.len()].copy_from_slice(&stub);
    memory[THUNK as usize] = 0xF4;
    for (index, number) in [1.0f64, 3.0, -1.0].iter().enumerate() {
        memory[DATA as usize + 8 * index..][..8].copy_from_slice(&number.to_le_bytes());
    }
    memory
}

/// A processor that runs the program.
trait Machine {
    /// Runs from `pc` to the next `hlt`: where it is.
    fn run(&mut self, pc: u64) -> u64;
    fn register(&mut self, index: usize) -> u64;
    fn set_register(&mut self, index: usize, value: u64);
    fn read(&mut self, at: u64, bytes: &mut [u8]);
    fn write(&mut self, at: u64, bytes: &[u8]);
}

/// The system call of the import's code: the function called with the
/// caller's arguments and the block of the processor's words, its result
/// in EAX and the words it left in the block; where the call returns.
fn system_call(machine: &mut dyn Machine, ctx: &ApiContext, m: &mut Sparse, wide: bool, name: &str) -> u64 {
    let sp = machine.register(reg::ESP);
    let pointer = if wide { 8 } else { 4 };
    let slot = |machine: &mut dyn Machine, at: u64| {
        let mut bytes = [0u8; 8];
        machine.read(at, &mut bytes[..pointer]);
        u64::from_le_bytes(bytes)
    };
    let args: Vec<u64> = if wide {
        vec![machine.register(reg::ECX), machine.register(reg::EDX), machine.register(reg::R8), machine.register(reg::R8 + 1), slot(machine, sp + 0x28)]
    } else {
        (1..=5).map(|index| slot(machine, sp + 4 * index)).collect()
    };
    let block = args[4];
    let mut words = [0u8; 0x24];
    machine.read(block, &mut words);
    m.write_bytes_at(block, &words).unwrap();
    let outcome = if wide {
        super::call(ctx, m, name, &args)
    } else {
        super::x86::call(ctx, m, name, &args.iter().map(|&a| a as u32).collect::<Vec<u32>>())
    };
    for (index, dword) in words.chunks_mut(4).enumerate() {
        dword.copy_from_slice(&m.read_u32_at(block + 4 * index as u64).unwrap().to_le_bytes());
    }
    machine.write(block, &words);
    machine.set_register(reg::EAX, u64::from(outcome.unwrap().value));
    machine.set_register(reg::ESP, sp + pointer as u64);
    slot(machine, sp)
}

/// The program run with `name(args)`: the function's result and the four
/// quotients (SSE's 1/3 and -1/3, the x87's).
fn quotients(machine: &mut dyn Machine, wide: bool, name: &str) -> (u32, [u64; 4]) {
    let (ctx, mut m) = if wide { x64() } else { x86() };
    machine.set_register(reg::ESP, STACK);
    machine.set_register(reg::EBX, DATA);
    let stop = machine.run(CODE);
    assert_eq!(stop, THUNK, "the import's code reaches its system call");
    let back = system_call(machine, &ctx, &mut m, wide, name);
    let result = machine.register(reg::EAX) as u32;
    let end = machine.run(back);
    assert_eq!(end, CODE + program(wide, [0, 0]).len() as u64 - 1, "the program runs to its end");
    assert_eq!(machine.register(reg::ESP), STACK, "the stack is the caller's again");
    let mut bytes = [0u8; 32];
    machine.read(DATA + 0x20, &mut bytes);
    (result, core::array::from_fn(|index| u64::from_le_bytes(bytes[8 * index..][..8].try_into().unwrap())))
}

/// Windows' `fpround` lines of a width: (function, its arguments, the
/// quotients).
fn rounding(wide: bool) -> Vec<(&'static str, [u32; 2], [u64; 4])> {
    let kept: Vec<_> = lines(if wide { X64 } else { X86 }).into_iter().filter(|line| line.0 == "fpround").collect();
    assert!(kept.len() >= 7);
    kept.into_iter()
        .map(|(_, _, what, answer)| {
            let args = arguments(what);
            let args = [hex(args[0]), args.get(1).map_or(0, |a| hex(a))];
            let wide_number = |text: &str| u64::from_str_radix(text, 16).unwrap();
            let (sse, x87) = answer.split_once(" x87 ").unwrap();
            let pair = |text: &str| {
                let third = &text[text.find("1/3=").unwrap() + 4..];
                let minus = &text[text.find("-1/3=").unwrap() + 5..];
                [wide_number(third.split(' ').next().unwrap()), wide_number(minus.split(' ').next().unwrap())]
            };
            let (sse, x87) = (pair(sse), pair(x87));
            (what.split('(').next().unwrap(), args, [sse[0], sse[1], x87[0], x87[1]])
        })
        .collect()
}

/// Every `fpround` line on a processor made by `machine`.
fn replay(wide: bool, mut machine: impl FnMut(Vec<u8>) -> Box<dyn Machine>) {
    let mut differ = false;
    for (name, args, expected) in rounding(wide) {
        let mut cpu = machine(image(wide, args));
        let (result, got) = quotients(cpu.as_mut(), wide, name);
        assert_eq!(got.map(|q| format!("{q:016x}")), expected.map(|q| format!("{q:016x}")), "{name}({args:x?}), a {}-bit program", if wide { 64 } else { 32 });
        if name == "_controlfp" {
            assert_eq!(result & 0x300, args[0], "{name}({args:x?})");
        }
        differ |= expected[1] != 0xBFD5_5555_5555_5555 || expected[0] != 0x3FD5_5555_5555_5555;
    }
    assert!(differ, "some line rounds another way than to the nearest");
}

/// `_controlfp(_RC_CHOP, _MCW_RC)`, then 2/3 as a single with SSE: toward
/// zero, 0x3F2AAAAA, where the nearest is 0x3F2AAAAB. The same program
/// without the call's change rounds to the nearest.
fn chop(wide: bool, mut machine: impl FnMut(Vec<u8>) -> Box<dyn Machine>) {
    // movss xmm0, [ebx+0x40]; divss xmm0, [ebx+0x44]; movss [ebx+0x48], xmm0; hlt
    let divide: [u8; 16] = [0xF3, 0x0F, 0x10, 0x43, 0x40, 0xF3, 0x0F, 0x5E, 0x43, 0x44, 0xF3, 0x0F, 0x11, 0x43, 0x48, 0xF4];
    for (mode, expected) in [(0x300u32, 0x3F2A_AAAAu32), (0, 0x3F2A_AAAB)] {
        let mut memory = image(wide, [mode, 0x300]);
        let at = CODE as usize + program(wide, [0, 0]).len() - DIVIDE.len();
        memory[at..at + divide.len()].copy_from_slice(&divide);
        memory[DATA as usize + 0x40..][..4].copy_from_slice(&2.0f32.to_le_bytes());
        memory[DATA as usize + 0x44..][..4].copy_from_slice(&3.0f32.to_le_bytes());
        let mut cpu = machine(memory);
        let (ctx, mut m) = if wide { x64() } else { x86() };
        cpu.set_register(reg::ESP, STACK);
        cpu.set_register(reg::EBX, DATA);
        assert_eq!(cpu.run(CODE), THUNK);
        let back = system_call(cpu.as_mut(), &ctx, &mut m, wide, "_controlfp");
        assert_eq!(cpu.run(back), (at + divide.len() - 1) as u64);
        let mut bytes = [0u8; 4];
        cpu.read(DATA + 0x48, &mut bytes);
        assert_eq!(u32::from_le_bytes(bytes), expected, "_controlfp({mode:#x}, _MCW_RC), a {}-bit program", if wide { 64 } else { 32 });
    }
}

/// The x86 interpreter over flat memory.
struct Interpreted(Cpu, Flat);

struct Flat(Vec<u8>);

impl Memory for Flat {
    fn read(&mut self, address: u64, buf: &mut [u8]) -> Result<(), Fault> {
        let at = address as usize;
        match self.0.get(at..at + buf.len()) {
            Some(bytes) => {
                buf.copy_from_slice(bytes);
                Ok(())
            }
            None => Err(Fault { address, access: Access::Read }),
        }
    }

    fn write(&mut self, address: u64, data: &[u8]) -> Result<(), Fault> {
        let at = address as usize;
        match self.0.get_mut(at..at + data.len()) {
            Some(bytes) => {
                bytes.copy_from_slice(data);
                Ok(())
            }
            None => Err(Fault { address, access: Access::Write }),
        }
    }

    fn fetch(&mut self, address: u64, buf: &mut [u8]) -> Result<usize, Fault> {
        let at = address as usize;
        let count = buf.len().min(self.0.len().saturating_sub(at));
        if count == 0 {
            return Err(Fault { address, access: Access::Execute });
        }
        buf[..count].copy_from_slice(&self.0[at..at + count]);
        Ok(count)
    }
}

fn interpreted(wide: bool, memory: Vec<u8>) -> Box<dyn Machine> {
    let mut cpu = Cpu::new();
    if wide {
        cpu.mode = Mode::Long64;
    }
    // As a Windows thread starts.
    cpu.ext.fpu.cw = 0x027F;
    Box::new(Interpreted(cpu, Flat(memory)))
}

impl Machine for Interpreted {
    fn run(&mut self, pc: u64) -> u64 {
        self.0.rip = pc;
        let exit = self.0.run(&mut self.1, 10_000);
        assert_eq!(exit, Exit::Halt, "at {:#x}", self.0.rip);
        self.0.rip
    }

    fn register(&mut self, index: usize) -> u64 {
        self.0.gpr[index]
    }

    fn set_register(&mut self, index: usize, value: u64) {
        self.0.gpr[index] = value;
    }

    fn read(&mut self, at: u64, bytes: &mut [u8]) {
        Memory::read(&mut self.1, at, bytes).unwrap();
    }

    fn write(&mut self, at: u64, bytes: &[u8]) {
        Memory::write(&mut self.1, at, bytes).unwrap();
    }
}

#[test]
fn a_program_the_interpreter_runs_rounds_as_it_asked_through_the_crt() {
    for wide in [true, false] {
        replay(wide, |memory| interpreted(wide, memory));
        chop(wide, |memory| interpreted(wide, memory));
    }
}

/// Two threads of one process, each with registers of its own (as the
/// ARM64 kernel keeps an interpreted thread's), their calls crossing:
/// the function keeps nothing of the one for the other. The thread that
/// asked for rounding upward divides so, the other to the nearest.
#[test]
fn two_interpreted_threads_whose_calls_cross_keep_their_own_rounding() {
    let (ctx, mut m) = x64();
    let mut first = interpreted(true, image(true, [0x200, 0x300]));
    let mut second = interpreted(true, image(true, [0, 0]));
    for cpu in [&mut first, &mut second] {
        cpu.set_register(reg::ESP, STACK);
        cpu.set_register(reg::EBX, DATA);
    }
    // Both are in the call at once; the second's is answered first.
    assert_eq!((first.run(CODE), second.run(CODE)), (THUNK, THUNK));
    let second_back = system_call(second.as_mut(), &ctx, &mut m, true, "_controlfp");
    let first_back = system_call(first.as_mut(), &ctx, &mut m, true, "_controlfp");
    assert_eq!((first.register(reg::EAX), second.register(reg::EAX)), (0x8021F, 0x8001F));
    first.run(first_back);
    second.run(second_back);
    let third = |cpu: &mut Box<dyn Machine>| {
        let mut bytes = [0u8; 8];
        cpu.read(DATA + 0x20, &mut bytes);
        u64::from_le_bytes(bytes)
    };
    assert_eq!((third(&mut first), third(&mut second)), (0x3FD5_5555_5555_5556, 0x3FD5_5555_5555_5555));
}

#[cfg(feature = "emulator")]
mod unicorn {
    use super::*;
    use unicorn_engine::{unicorn_const::{Arch, Mode as UcMode}, Prot, RegisterX86 as Reg, Unicorn};

    /// The runner's processor.
    struct Emulated(Unicorn<'static, ()>, bool);

    fn emulated(wide: bool, memory: Vec<u8>) -> Box<dyn Machine> {
        let mut uc = Unicorn::new(Arch::X86, if wide { UcMode::MODE_64 } else { UcMode::MODE_32 }).unwrap();
        uc.mem_map(0, SIZE as u64, Prot::ALL).unwrap();
        uc.mem_write(0, &memory).unwrap();
        // As a Windows thread starts (`start_registers`).
        uc.reg_write(Reg::MXCSR, 0x1F80).unwrap();
        uc.reg_write(Reg::FPCW, 0x027F).unwrap();
        Box::new(Emulated(uc, wide))
    }

    fn of(index: usize, wide: bool) -> Reg {
        if wide {
            [Reg::RAX, Reg::RCX, Reg::RDX, Reg::RBX, Reg::RSP, Reg::RBP, Reg::RSI, Reg::RDI, Reg::R8, Reg::R9][index]
        } else {
            [Reg::EAX, Reg::ECX, Reg::EDX, Reg::EBX, Reg::ESP, Reg::EBP, Reg::ESI, Reg::EDI][index]
        }
    }

    impl Machine for Emulated {
        fn run(&mut self, pc: u64) -> u64 {
            // To the `hlt`: the processor stops there, or just past it.
            let _ = self.0.emu_start(pc, 0, 0, 10_000);
            let at = self.0.reg_read(if self.1 { Reg::RIP } else { Reg::EIP }).unwrap();
            let mut byte = [0u8; 1];
            self.0.mem_read(at.wrapping_sub(1), &mut byte).unwrap();
            if byte[0] == 0xF4 { at - 1 } else { at }
        }

        fn register(&mut self, index: usize) -> u64 {
            self.0.reg_read(of(index, self.1)).unwrap() & if self.1 { u64::MAX } else { 0xFFFF_FFFF }
        }

        fn set_register(&mut self, index: usize, value: u64) {
            self.0.reg_write(of(index, self.1), value).unwrap();
        }

        fn read(&mut self, at: u64, bytes: &mut [u8]) {
            self.0.mem_read(at, bytes).unwrap();
        }

        fn write(&mut self, at: u64, bytes: &[u8]) {
            self.0.mem_write(at, bytes).unwrap();
        }
    }

    #[test]
    fn a_program_the_runner_s_processor_runs_rounds_as_it_asked_through_the_crt() {
        for wide in [true, false] {
            replay(wide, |memory| emulated(wide, memory));
            chop(wide, |memory| emulated(wide, memory));
        }
    }
}
