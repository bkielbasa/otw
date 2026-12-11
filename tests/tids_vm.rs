//! A 32-bit program for Windows 2000 and later reads its process and
//! thread id from its thread block (fs:[0x20], fs:[0x24]), as NT's own
//! GetCurrentThreadId and MSVC's runtimes do, on its first thread and on a
//! second one (issue #112). Built by `scripts/build-tids-pe.py`; its exit
//! code says which check failed (0: none).

#[path = "common/drive.rs"]
mod drive;

use otw_vm::{kernel::pe::PeImage, vm::Vm};

const TIDS_EXE: &[u8] = include_bytes!("../binaries/guests/TIDS.EXE");

#[test]
fn an_nt_programs_threads_find_their_ids_in_their_thread_blocks() {
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    let image = PeImage::parse(TIDS_EXE.to_vec()).unwrap();
    drive::own("tids");
    let vm = Vm::new(image).expect("maps");
    let result = vm.run().expect("runs to ExitProcess");
    let why = ["", "first thread: fs:[0x24]", "first thread: fs:[0x20]", "second thread: fs:[0x24]", "second thread: the first thread's id", "second thread: fs:[0x20]"];
    assert_eq!(result.exit_code, 0, "{}", why.get(result.exit_code as usize).unwrap_or(&"?"));
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
