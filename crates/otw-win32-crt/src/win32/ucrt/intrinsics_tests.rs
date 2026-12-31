//! The compiler's helpers of `intrinsics` against Windows' answers to
//! `crt2256.c` (testdata/crt2256-windows.txt, its `x87` lines): the
//! import's machine code runs on the x86 interpreter, and its system
//! call, a `hlt` here, is made by the test.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::intrinsics;
use super::invalid2424_tests::{Program, Runtime};
use crate::kernel::syscall::placed;
use crate::kernel::x86emu::{reg, Access, Cpu, Exit, Fault, Memory};
use crate::win32::msvcrt;
use crate::win32::nt6::testing::{x86, Sparse};
use crate::win32::GuestMemory;

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/crt2256-windows.txt");

/// The program, the import's code, its system call, the numbers and the
/// stack.
const CODE: u32 = 0x1000;
const STUB: u32 = 0x1100;
const THUNK: u32 = 0x1200;
const DATA: u32 = 0x2000;
const STACK: u32 = 0x3F00;
/// What EDX holds before the call.
const KEPT: u64 = 0x5A5A_1234;

struct Flat(Vec<u8>);

impl Flat {
    fn put(&mut self, at: u32, bytes: &[u8]) {
        self.0[at as usize..][..bytes.len()].copy_from_slice(bytes);
    }
    fn dword(&self, at: u32) -> u32 {
        u32::from_le_bytes(self.0[at as usize..][..4].try_into().unwrap())
    }
    fn double(&self, at: u32) -> f64 {
        f64::from_le_bytes(self.0[at as usize..][..8].try_into().unwrap())
    }
}

impl Memory for Flat {
    fn read(&mut self, address: u64, buf: &mut [u8]) -> Result<(), Fault> {
        let at = address as usize;
        let bytes = self.0.get(at..at + buf.len()).ok_or(Fault { address, access: Access::Read })?;
        buf.copy_from_slice(bytes);
        Ok(())
    }
    fn write(&mut self, address: u64, data: &[u8]) -> Result<(), Fault> {
        let at = address as usize;
        let bytes = self.0.get_mut(at..at + data.len()).ok_or(Fault { address, access: Access::Write })?;
        bytes.copy_from_slice(data);
        Ok(())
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

/// `name` called as a compiler calls it, `numbers` on the x87 stack, the
/// first deepest: EDX:EAX and ST0 (0 where the stack is empty) after it.
fn run(name: &str, numbers: &[f64], returns: bool) -> (u64, f64) {
    let native = msvcrt::x87_native("msvcrt.dll", name).unwrap_or_else(|| panic!("no code for {name}"));
    assert_eq!(super::x86::native(name), Some(native), "{name}: ucrtbase's is the same");
    run_code(native, name, numbers, returns)
}

/// [`run`] with the code `native` for the import.
pub(super) fn run_code(native: crate::kernel::syscall::Native, name: &str, numbers: &[f64], returns: bool) -> (u64, f64) {
    let mut memory = Flat(vec![0; 0x4000]);
    // fld qword [ebx+8*i]...; call the import; fstp qword [ebx+0x40]; hlt
    let mut code = Vec::new();
    for (index, number) in numbers.iter().enumerate() {
        memory.put(DATA + 8 * index as u32, &number.to_le_bytes());
        code.extend([0xDD, 0x43, 8 * index as u8]);
    }
    code.push(0xE8);
    code.extend((STUB - (CODE + code.len() as u32 + 4)).to_le_bytes());
    if returns {
        code.extend([0xDD, 0x5B, 0x40]);
    }
    code.push(0xF4);
    let end = CODE + code.len() as u32 - 1;
    memory.put(CODE, &code);
    memory.put(STUB, &placed(native, STUB.into(), THUNK.into()));
    memory.put(THUNK, &[0xF4]);
    let mut cpu = Cpu::new();
    cpu.ext.fpu.cw = 0x027F;
    cpu.gpr[reg::ESP] = STACK.into();
    cpu.gpr[reg::EBX] = DATA.into();
    cpu.gpr[reg::ECX] = 0x1234_5678;
    cpu.gpr[reg::EDX] = KEPT;
    cpu.rip = CODE.into();
    assert_eq!(cpu.run(&mut memory, 10_000), Exit::Halt, "{name}");
    let stopped_at = |cpu: &Cpu, at: u32| [u64::from(at), u64::from(at) + 1].contains(&cpu.rip);
    if native.slow {
        assert!(stopped_at(&cpu, THUNK), "{name} reaches its system call: {:#x}", cpu.rip);
        // The system call: the arguments above the return address.
        let sp = cpu.gpr[reg::ESP] as u32;
        let count = intrinsics::arg_count(name).unwrap() as u32;
        let slots: Vec<u32> = (0..count).map(|i| memory.dword(sp + 4 + 4 * i)).collect();
        let (ctx, mut m): (_, Sparse) = x86();
        let result = super::x86::call(&ctx, &mut m, name, &slots).unwrap().wide.unwrap();
        cpu.gpr[reg::EAX] = result & 0xFFFF_FFFF;
        cpu.gpr[reg::EDX] = result >> 32;
        cpu.gpr[reg::ESP] = u64::from(sp + 4);
        cpu.rip = memory.dword(sp).into();
        assert_eq!(cpu.run(&mut memory, 10_000), Exit::Halt, "{name}");
    }
    assert!(stopped_at(&cpu, end), "{name} comes back: {:#x}", cpu.rip);
    assert_eq!(cpu.gpr[reg::ESP], u64::from(STACK), "{name}: the stack is the caller's again");
    assert_eq!(cpu.ext.fpu.cw, 0x027F, "{name}: the control word is kept");
    if !native.slow {
        assert_eq!(cpu.gpr[reg::ECX], 0x1234_5678, "{name}: ECX is kept");
    }
    let edx_eax = (cpu.gpr[reg::EDX] & 0xFFFF_FFFF) << 32 | (cpu.gpr[reg::EAX] & 0xFFFF_FFFF);
    (edx_eax, memory.double(DATA + 0x40))
}

#[test]
fn the_helpers_answer_as_windows_did() {
    let mut seen = 0;
    for line in WINDOWS.lines().filter_map(|line| line.strip_prefix("x87 ")) {
        let (call, answer) = line.split_once('=').unwrap();
        let (name, arguments) = call.strip_suffix(')').unwrap().split_once('(').unwrap();
        let numbers: Vec<f64> = arguments.split(',').map(|n| n.parse().unwrap()).collect();
        let (integer, number) = run(name, &numbers, name.starts_with("_CI"));
        if name.starts_with("_CI") {
            if answer == "nan" {
                assert!(number.is_nan(), "{line}: {number}");
            } else {
                let expected: f64 = answer.parse().unwrap();
                assert!((number - expected).abs() <= expected.abs() * 4.0 * f64::EPSILON, "{line}: {number:?}");
            }
        } else {
            let high = if integer >> 32 == KEPT { "kept".to_string() } else { format!("{:08x}", integer >> 32) };
            assert_eq!(format!("{high}:{:08x}", integer & 0xFFFF_FFFF), answer, "{line}");
        }
        seen += 1;
    }
    assert_eq!(seen, 60);
}

#[test]
fn chkesp_goes_back_when_the_stack_is_right_and_stops_when_it_is_not() {
    let native = msvcrt::x87_native("msvcrt.dll", "_chkesp").unwrap();
    for (difference, stops) in [(0u8, false), (4, true)] {
        let mut memory = Flat(vec![0; 0x4000]);
        // mov esi, esp; add esi, difference; cmp esi, esp; call _chkesp; hlt
        let mut code = vec![0x89, 0xE6, 0x83, 0xC6, difference, 0x39, 0xE6, 0xE8];
        code.extend((STUB - (CODE + code.len() as u32 + 4)).to_le_bytes());
        code.push(0xF4);
        memory.put(CODE, &code);
        memory.put(STUB, native.code);
        let mut cpu = Cpu::new();
        cpu.gpr[reg::ESP] = STACK.into();
        cpu.gpr[reg::EAX] = 7;
        cpu.rip = CODE.into();
        let exit = cpu.run(&mut memory, 100);
        assert_eq!(exit != Exit::Halt, stops, "{exit:?}");
        assert_eq!(cpu.gpr[reg::EAX], 7);
    }
}

#[test]
fn an_import_by_name_has_the_code_getprocaddress_gives() {
    // Imported statically `_EH_prolog` had none: a Visual C++ 6 program
    // stopped at its first function with an object to destroy.
    for name in ["_EH_prolog", "_ftol"] {
        let native = msvcrt::x87_native("msvcrt.dll", name).unwrap();
        assert!(!native.slow, "{name} makes no system call");
        assert_eq!(msvcrt::arg_count(name), Some(0));
        let (ctx, mut m) = x86();
        if let Some(at) = msvcrt::native_address(&ctx, &mut m, "msvcrt.dll", name) {
            // (After the prologue a detour copies, #2530.)
            let at = at + crate::kernel::thunk::Width::X86.call();
            assert_eq!(m.read_bytes(at, native.code.len()).unwrap(), native.code, "{name}");
        }
    }
    for name in ["_CIpow", "_EH_prolog", "_ftol", "_local_unwind2", "__libm_sse2_sin"] {
        assert!(super::arg_count(name).is_none(), "{name}: a 32-bit program's alone");
        assert!(crate::win32::msvcrt64::arg_count(name).is_none(), "{name}");
        assert!(super::x86::arg_count(name).is_some() && msvcrt::arg_count(name).is_some(), "{name}");
    }
}

#[test]
fn local_unwind_runs_the_finally_blocks_down_to_the_level() {
    let (ctx, m) = x86();
    let mut p = Blocks { m, ran: Vec::new() };
    // Levels 0, 1 and 2, each inside the one before; 1 is an __except.
    let (frame, table) = (0x6000u32, 0x6100u32);
    p.write_u32(frame + 8, table).unwrap();
    for (level, (outer, filter, handler)) in [(u32::MAX, 0, 0x7_1000), (0, 0x7_2000, 0x7_2100), (1, 0, 0x7_3000)].into_iter().enumerate() {
        for (field, value) in [outer, filter, handler].into_iter().enumerate() {
            p.write_u32(table + 12 * level as u32 + 4 * field as u32, value).unwrap();
        }
    }
    p.write_u32(frame + 12, 2).unwrap();
    super::x86::call(&ctx, &mut p, "_local_unwind2", &[frame, 0]).unwrap();
    assert_eq!(p.read_u32(frame + 12), Some(0));
    assert_eq!(p.ran, [(0x7_3000, Some(frame + 16))], "level 2's block with the function's EBP, not the __except's");
    super::x86::call(&ctx, &mut p, "_local_unwind2", &[frame, u32::MAX]).unwrap();
    assert_eq!(p.read_u32(frame + 12), Some(u32::MAX));
    assert_eq!(p.ran[1..], [(0x7_1000, Some(frame + 16))]);
}

/// A program's memory, and the blocks run in it with their EBP.
struct Blocks {
    m: Sparse,
    ran: Vec<(u32, Option<u32>)>,
}

impl GuestMemory for Blocks {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.m.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.m.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.m.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        4
    }
    fn call_guest_ex(&mut self, func: u32, _args: &[u32], ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
        self.ran.push((func, ebp));
        Some(0)
    }
}

#[test]
fn beginthread_of_no_function_is_refused_in_a_32_bit_msvcrt_too() {
    let mut p = Program::new(false, Runtime::Msvcrt);
    p.set_errno(0);
    assert_eq!(p.value("_beginthread", &[0, 0, 0]), 0xFFFF_FFFF);
    assert_eq!(p.errno(), 22);
}

#[test]
fn set_controlfp_changes_the_word_controlfp_reads() {
    for runtime in [Runtime::Ucrt, Runtime::Msvcrt] {
        for wide in [false, true] {
            let mut p = Program::new(wide, runtime);
            p.value("_set_controlfp", &[0x100, 0x300]);
            assert_eq!(p.value("_controlfp", &[0, 0]) & 0x300, 0x100);
        }
    }
}
