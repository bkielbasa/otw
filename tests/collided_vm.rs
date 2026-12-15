//! An exception raised inside a `__finally` while an earlier exception
//! unwinds through it, a collided unwind (#437): COLLIDED.EXE (built from
//! scripts/guests/collided.c by scripts/build-collided-guest.sh) notes
//! which filters, `__finally` and `__except` blocks ran, in four
//! scenarios, and ends with 0 when each matched what Windows x64 does
//! (the traces from a run on real Windows), else 100 * the first that did
//! not plus the number that did not. On Windows the new exception's
//! dispatch and unwind go on from the frame the first unwind was in, with
//! its scope index, and never visit the frames it had already left. A
//! fifth scenario leaves a vectored handler by a jump into an outer call
//! of it, which then returns (as CoreCLR goes on after a catch): the outer
//! call's return is that call's, not the inner one's.

use std::{cell::RefCell, rc::Rc};

use otw_vm::{
    kernel::pe::PeImage,
    vm::Vm,
    win32::{console, SharedState},
};

const COLLIDED_EXE: &[u8] = include_bytes!("../binaries/guests/COLLIDED.EXE");

#[test]
fn an_exception_raised_in_a_finally_while_unwinding_goes_on_from_the_frame_being_unwound() {
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    let shared = Rc::new(RefCell::new(SharedState::default()));
    let pid = otw_vm::win32::kobj::with(|k| k.new_pid(0, false));
    shared.borrow_mut().pid = pid;
    let id = console::with(|s| {
        let id = s.create("collided");
        s.attach(pid, id);
        id
    });
    let image = PeImage::parse(COLLIDED_EXE.to_vec()).unwrap();
    let vm = Vm::with_modules_shared(vec![("COLLIDED.EXE".to_string(), image)], shared, "COLLIDED.EXE".to_string()).expect("maps");
    let exit = vm.run().expect("runs to ExitProcess").exit_code;
    let text: String = console::with(|s| {
        let screen = s.consoles[&id].screen();
        (0..screen.cursor.1 + 1).map(|y| screen.line_text(y)).collect::<Vec<_>>().join("\n")
    });
    // What Windows printed (windows-latest, 2026-12-15).
    for line in ["one: rm1Am2BCX2", "two: ri1m1Ai2BY2nk", "three: rm1BAm2CX2", "four: rm1Ai2Y2BX2", "five: 34jk"] {
        assert!(text.contains(line), "{line:?} in {text}");
    }
    assert_eq!(exit, 0, "100 * first failed scenario + failed scenarios\n{text}");
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
