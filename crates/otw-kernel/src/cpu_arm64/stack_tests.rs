//! The stacks of an ARM64 program's threads (#2587), as
//! `cpu::stack_tests` for x86 and x64.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::cpu::stack_tests::{program, NoCalls};
use crate::pe::IMAGE_FILE_MACHINE_ARM64;

/// `ldr w0, [x18, #8]; ldr w1, [x18, #0x1478]; sub w0, w0, w1; sub x2,
/// sp, #0x700000; str w0, [x2]; ret`: StackBase - DeallocationStack,
/// written 7 MiB below the stack pointer, and returned.
const DEEP: [u32; 6] = [0xB940_0A40, 0xB954_7A41, 0x4B01_0000, 0xD15C_03E2, 0xB900_0040, 0xD65F_03C0];

fn bytes(code: &[u32]) -> Vec<u8> {
    code.iter().flat_map(|word| word.to_le_bytes()).collect()
}

#[test]
fn an_arm64_program_uses_the_stack_its_header_reserves() {
    let image = program(IMAGE_FILE_MACHINE_ARM64, 0x80_0000, &bytes(&DEEP));
    let result = run_arm64(&image, Rc::new(NoCalls), None).unwrap();
    assert_eq!(result.exit_code, 0x80_0000);
}

#[test]
fn an_arm64_threads_stack_is_as_large_as_asked_and_goes_as_it_ends() {
    const SIZE: u32 = 0x200_0000;
    let mut process = build(&program(IMAGE_FILE_MACHINE_ARM64, 0x10_0000, &bytes(&DEEP[5..])), Rc::new(NoCalls), None).unwrap();
    let state = process.state.clone();
    let mut memory = Arm64GuestMemory { uc: &mut process.uc, run: Some(&state) };
    let mut start = |ended: Option<u32>| {
        if let Some(id) = ended {
            assert!(memory.terminate_thread(id));
        }
        let id = memory.create_thread(0x40_1000, 0, SIZE).unwrap();
        let teb = state.borrow().process.tibs().iter().find(|t| t.0 == id).unwrap().1;
        (id, [8, 0x10, 0x1478].map(|at| memory.read_u32(teb + at).unwrap()))
    };
    let (first, stack) = start(None);
    assert_eq!((stack[0] - stack[2], stack[1]), (SIZE, stack[2]));
    assert_eq!(start(Some(first)).1, stack, "the ended thread's addresses");
}
