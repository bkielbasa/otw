//! A thread that leaves a callback without returning from it (#459):
//! LEFTCB.EXE and LEFTCB32.EXE (built from scripts/guests/leftcb.c by
//! scripts/build-leftcb-guests.sh) start a second thread that jumps out of
//! a vectored exception handler (as CoreCLR goes on after a catch,
//! restoring the catching frame's registers itself), and another that
//! jumps out of its window procedure; each then sets an event and waits
//! for the first thread's answer. The first thread runs under the second
//! on the runner's host stack while it waits, so the second has to come
//! off the CPU: once it is out of the callback, it is no longer counted
//! inside it. Before, it was until it returned to the callback's caller,
//! which it never does: it could not come off the CPU and its wait timed
//! out (exit code 22). .NET's finalizer thread so kept a WPF program from
//! ever ending (scripts/guests/dotnet/wpf, run by hand).

use std::{cell::RefCell, rc::Rc};

use otw_vm::{kernel::pe::PeImage, vm::Vm, win32::SharedState};

const LEFTCB_EXE: &[u8] = include_bytes!("../binaries/guests/LEFTCB.EXE");
const LEFTCB32_EXE: &[u8] = include_bytes!("../binaries/guests/LEFTCB32.EXE");

/// Its exit code, run on a thread of its own: a run that does not end in
/// a minute fails rather than holding the test.
fn run(name: &'static str, exe: &'static [u8]) -> u32 {
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    let (ended, end) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let shared = Rc::new(RefCell::new(SharedState::default()));
        let image = PeImage::parse(exe.to_vec()).unwrap();
        let vm = Vm::with_modules_shared(vec![(name.to_string(), image)], shared, name.to_string()).expect("maps");
        let _ = ended.send(vm.run().map(|r| r.exit_code).map_err(|e| format!("{e:?}")));
    });
    end.recv_timeout(std::time::Duration::from_secs(60)).expect("ends").expect("runs to ExitProcess")
}

#[test]
fn a_thread_out_of_its_callback_by_a_jump_comes_off_the_cpu_64_bit() {
    assert_eq!(run("LEFTCB.EXE", LEFTCB_EXE), 0, "10 * the exception handler's result + the window procedure's");
}

#[test]
fn a_thread_out_of_its_callback_by_a_jump_comes_off_the_cpu_32_bit() {
    assert_eq!(run("LEFTCB32.EXE", LEFTCB32_EXE), 0, "10 * the exception handler's result + the window procedure's");
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
