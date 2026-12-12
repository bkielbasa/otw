//! A 32-bit program whose threads must run at the same time
//! (`scripts/build-threads32-pe.py`, #373): a ping-pong of flags without
//! system calls, then four threads adding to one counter with `lock inc`
//! and kernel32!InterlockedIncrement. On the bare-metal kernel its threads
//! have tasks of their own and it exits with 0; this runner keeps a 32-bit
//! process's threads on one CPU, taking turns, so the first thread gets no
//! answer while it spins (exit code 2), and the counter must still be
//! right.

#[path = "common/drive.rs"]
mod drive;

use otw_vm::{kernel::pe::PeImage, vm::Vm};

const THREADS32_EXE: &[u8] = include_bytes!("../binaries/guests/THREADS32.EXE");

#[test]
fn a_32_bit_program_s_threads_count_right_when_they_take_turns() {
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    let image = PeImage::parse(THREADS32_EXE.to_vec()).unwrap();
    drive::own("threads32");
    let vm = Vm::new(image).expect("maps");
    let result = vm.run().expect("runs to ExitProcess");
    assert_eq!(result.exit_code & 1, 0, "InterlockedIncrement and `lock inc` lost increments");
    assert_eq!(result.exit_code, 2, "threads taking turns: no answer while the first one spins");
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
