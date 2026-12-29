//! The stacks of a program's threads in the headless runner (#2587): the
//! first one as large as the header asks and usable down to its bottom, a
//! new thread's as large as asked, and an ended thread's given back.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::layout::{STACK_BASE, STACK_END, TIB32_DEALLOCATION_STACK};
use crate::memory::ApiOutcome;
use crate::pe::testing::pe_for_machine;
use crate::pe::{ImportName, PeImage, IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_MACHINE_I386};
use crate::syscall::{Args, GenuineFirst};

/// A subsystem without a call: these programs make none.
pub(crate) struct NoCalls;

impl SystemCalls for NoCalls {
    fn arg_count(&self, _dll: &str, _name: &ImportName) -> Option<usize> {
        None
    }

    fn call(&self, _memory: &mut dyn GuestMemory, _dll: &str, _name: &ImportName, _args: &Args, _caller: u32) -> Option<ApiOutcome> {
        None
    }

    /// The program's own entry point, called with the thread's end to
    /// return to (which an x86 or x64 stack has only this way; an ARM64
    /// thread has it in LR).
    fn thread_start(&self, memory: &mut dyn GuestMemory) -> Option<u64> {
        (!memory.is_arm64()).then_some(0x40_1000)
    }
}

/// A program that runs `code`, its header's stack reserve `reserve`.
pub(crate) fn program(machine: u16, reserve: u32, code: &[u8]) -> Image {
    let is64 = machine != IMAGE_FILE_MACHINE_I386;
    let mut file = pe_for_machine(machine, is64, false, &[], &[]);
    let optional = 0x58;
    file[optional + 16..optional + 20].copy_from_slice(&0x1000u32.to_le_bytes());
    file[optional + 72..optional + 76].copy_from_slice(&reserve.to_le_bytes());
    let commit = optional + if is64 { 80 } else { 76 };
    file[commit..commit + 4].copy_from_slice(&0x1000u32.to_le_bytes());
    file[0x200..0x200 + code.len()].copy_from_slice(code);
    let image = PeImage::parse(file).unwrap();
    Image::load(vec![("STACK.EXE".into(), image)], "STACK.EXE", &GenuineFirst, &[]).unwrap()
}

/// StackBase - DeallocationStack, written `depth` bytes below the stack
/// pointer, and returned.
fn code(x64: bool, depth: u32) -> Vec<u8> {
    let mut code = if x64 {
        // mov eax, gs:[8]; sub eax, gs:[0x1478]
        vec![0x65, 0x8B, 0x04, 0x25, 8, 0, 0, 0, 0x65, 0x2B, 0x04, 0x25, 0x78, 0x14, 0, 0]
    } else {
        // mov eax, fs:[4]; sub eax, fs:[0xE0C]
        vec![0x64, 0xA1, 4, 0, 0, 0, 0x64, 0x2B, 0x05, 0x0C, 0x0E, 0, 0]
    };
    code.extend([0x89, 0x84, 0x24]); // mov [esp-depth], eax
    code.extend((depth as i32).wrapping_neg().to_le_bytes());
    code.push(0xC3);
    code
}

const WIDTHS: [(u16, bool); 2] = [(IMAGE_FILE_MACHINE_I386, false), (IMAGE_FILE_MACHINE_AMD64, true)];

#[test]
fn a_program_uses_the_whole_stack_its_header_reserves() {
    for (machine, x64) in WIDTHS {
        for (reserve, depth) in [(0x10_0000, 0xF_0000), (0x80_0000, 0x7F_0000), (0x1000_0000, 0xFFF_0000)] {
            let image = program(machine, reserve, &code(x64, depth));
            let result = run(&image, Rc::new(NoCalls), None).unwrap_or_else(|e| panic!("x64 {x64}, {reserve:#x}: {e}"));
            assert_eq!(result.exit_code, reserve, "x64 {x64}: StackBase - DeallocationStack");
        }
    }
}

/// A thread block's (StackBase, StackLimit, DeallocationStack).
fn bounds(memory: &mut dyn GuestMemory, tib: u32, x64: bool) -> [u32; 3] {
    let at = if x64 { [8, 0x10, 0x1478] } else { [4, 8, TIB32_DEALLOCATION_STACK as u32] };
    at.map(|at| memory.read_u32(tib + at).unwrap())
}

#[test]
fn the_first_threads_block_says_where_its_stack_is() {
    for (machine, x64) in WIDTHS {
        for reserve in [0x10_0000u32, 0x80_0000] {
            let mut process = build(&program(machine, reserve, &[0xC3]), Rc::new(NoCalls), None).unwrap();
            let state = process.state.clone();
            let sp = stack_pointer(&process.uc) as u32;
            let mut memory = UnicornGuestMemory { uc: &mut process.uc, run: Some(&state) };
            let [base, limit, bottom] = bounds(&mut memory, TIB_BASE, x64);
            assert_eq!((base - bottom, limit), (reserve, bottom));
            assert!(bottom < sp && sp < base, "{sp:#x} in {bottom:#x}..{base:#x}");
            assert!(memory.read_bytes(bottom, 16).is_some() && memory.read_bytes(base - 16, 16).is_some());
            if reserve == 0x10_0000 {
                assert_eq!((bottom, base), (STACK_BASE, STACK_END), "where it always was");
            }
        }
    }
}

#[test]
fn a_threads_stack_is_as_large_as_asked_and_goes_as_it_ends() {
    // (16 MiB was the most.)
    const SIZE: u32 = 0x200_0000;
    for (machine, x64) in WIDTHS {
        let mut process = build(&program(machine, 0x10_0000, &[0xC3]), Rc::new(NoCalls), None).unwrap();
        let state = process.state.clone();
        let mut memory = UnicornGuestMemory { uc: &mut process.uc, run: Some(&state) };
        let mut start = || {
            let id = memory.create_thread(0x40_1000, 0, SIZE).unwrap();
            let tib = state.borrow().process.tib_of(id).unwrap();
            (id, bounds(&mut memory, tib, x64))
        };
        let (first, stack) = start();
        assert_eq!((stack[0] - stack[2], stack[1]), (SIZE, stack[2]), "x64 {x64}");
        let (_, other) = start();
        assert!(other[2] >= stack[0] || other[0] <= stack[2], "beside the first's: {other:x?}");
        let mut memory = UnicornGuestMemory { uc: &mut process.uc, run: Some(&state) };
        assert!(memory.terminate_thread(first));
        let id = memory.create_thread(0x40_1000, 0, SIZE).unwrap();
        let tib = state.borrow().process.tib_of(id).unwrap();
        assert_eq!(bounds(&mut memory, tib, x64), stack, "x64 {x64}: the ended thread's addresses");
    }
}

#[test]
fn a_thread_whose_stack_has_no_room_is_not_made_and_leaves_nothing() {
    for (machine, _) in WIDTHS {
        let mut process = build(&program(machine, 0x10_0000, &[0xC3]), Rc::new(NoCalls), None).unwrap();
        let state = process.state.clone();
        let mut memory = UnicornGuestMemory { uc: &mut process.uc, run: Some(&state) };
        let before = memory.mapped();
        assert_eq!(memory.create_thread(0x40_1000, 0, 0xF000_0000), None);
        assert_eq!(memory.create_thread(0x40_1000, 0, u32::MAX), None);
        assert_eq!(memory.mapped(), before);
    }
}
