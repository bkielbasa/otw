//! A 32-bit program whose threads must run at the same time
//! (`scripts/build-threads32-pe.py`, #373): a ping-pong of flags without
//! system calls, then four threads adding to one counter with `lock inc`
//! and kernel32!InterlockedIncrement. With `OTW_PARALLEL_THREADS=1` this
//! runner gives each of its threads a CPU and a host thread of its own
//! (#395), as the bare-metal kernel gives them tasks: the first thread
//! gets its answer while it spins and the counter is right (exit code 0).
//! Taking turns on one CPU, it would get no answer (exit code 2).

#[path = "common/drive.rs"]
mod drive;

use otw_vm::{kernel::pe::PeImage, vm::Vm};

const THREADS32_EXE: &[u8] = include_bytes!("../binaries/guests/THREADS32.EXE");

#[test]
fn a_32_bit_program_s_threads_run_at_once_on_cpus_of_their_own() {
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    std::env::set_var("OTW_PARALLEL_THREADS", "1");
    for _ in 0..3 {
        let image = PeImage::parse(THREADS32_EXE.to_vec()).unwrap();
        drive::own("threads32");
        let vm = Vm::new(image).expect("maps");
        let result = vm.run().expect("runs to ExitProcess");
        assert_eq!(result.exit_code & 1, 0, "InterlockedIncrement and `lock inc` lost increments");
        assert_eq!(result.exit_code, 0, "no answer while the first thread spun: its threads took turns");
    }
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
