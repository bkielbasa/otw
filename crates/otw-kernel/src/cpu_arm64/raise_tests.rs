//! KERNELBASE's code for RaiseException in an ARM64 process
//! (`memory::raise_arm64`, #1703), run by the processor.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::cpu::stack_tests::{program, NoCalls};
use crate::memory::{raise_arm64::RAISE_ENTRY_ARM64, KERNELBASE_HANDLE64};
use crate::pe::IMAGE_FILE_MACHINE_ARM64;

#[test]
fn raise_exceptions_function_keeps_its_callers_frame() {
    // stp x29, x30, [sp, #-16]!; mov x29, sp; ldr x9, target; blr x9;
    // mov x1, sp; sub x0, x1, x29; add x0, x0, #42; ldp x29, x30, [sp],
    // #16; ret; nop; target: the function in KERNELBASE's image, whose
    // end a continued exception's thread goes on at.
    let entry = KERNELBASE_HANDLE64 + RAISE_ENTRY_ARM64;
    let code: [u32; 12] = [
        0xA9BF_7BFD, 0x9100_03FD, 0x5800_0109, 0xD63F_0120, 0x9100_03E1, 0xCB1D_0020, 0x9100_A800, 0xA8C1_7BFD, 0xD65F_03C0, 0xD503_201F,
        entry, 0,
    ];
    let bytes: Vec<u8> = code.iter().flat_map(|word| word.to_le_bytes()).collect();
    let result = run_arm64(&program(IMAGE_FILE_MACHINE_ARM64, 0x10_0000, &bytes), Rc::new(NoCalls), None).unwrap();
    assert_eq!(result.exit_code, 42, "Sp and Fp as before the call");
}
