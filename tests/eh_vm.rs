//! Win32 SEH and MSVC C++ exception handling, exercised by a hand-built
//! guest whose exception tables use the MSVC 2.x layout, and frame handlers
//! that work the way the MSVC 14 runtime's do (see scripts/build-eh-pe.py
//! for the scenarios it checks).

#[path = "common/drive.rs"]
mod drive;

use otw_vm::{kernel::pe::PeImage, vm::Vm};

const EHTEST_EXE: &[u8] = include_bytes!("../binaries/guests/EHTEST.EXE");

#[test]
fn cxx_and_seh_exceptions_are_dispatched_unwound_and_resumed() {
    let image = PeImage::parse(EHTEST_EXE.to_vec()).expect("EH guest must parse");
    drive::own("eh");
    let vm = Vm::new(image).expect("EH guest must map");
    let result = vm.run().expect("EH guest must exit");
    // Non-zero is a bitmask of failed checks: 1 catch(int), 2 destructors,
    // 4 catch(...), 8 rethrow, 16 __except, 32 __finally, 64 continue,
    // 128 read fault, 256 repaired write fault, 512 divide by zero,
    // 1024 catch(...) of a fault, 2048 its destructor, 4096 a catch in the
    // raising frame (MSVC 14 runtime), 8192 a nested exception whose
    // handler long-jumps back into the outer handler.
    assert_eq!(
        result.exit_code, 0,
        "failed checks bitmask {:#x}",
        result.exit_code
    );
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
