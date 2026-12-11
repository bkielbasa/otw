//! OutputDebugString with no debugger, as the process's vectored exception
//! handlers see it: DBGSTR.EXE and DBGSTR32.EXE (built from
//! scripts/guests/dbgstr.c by scripts/build-dbgstr-guests.sh) register a
//! handler and check DBG_PRINTEXCEPTION_C, DBG_PRINTEXCEPTION_WIDE_C and
//! their parameters, their order, EXCEPTION_CONTINUE_EXECUTION ending
//! OutputDebugStringW at the wide one, and the last error kept; then a
//! division by zero going round the vectored exception handlers, the
//! top-level filter and the vectored continue handlers in Windows' order
//! (#284); NTDLL's Rtl names of the handler functions on the same lists
//! (#311); UnhandledExceptionFilter calling the top-level filter, directly
//! and from an `__except` as the C runtime's start-up frame has it (#310);
//! MSVCRT's `signal`, `raise` and `_XcptFilter` calling a SIGSEGV handler
//! (#332). They end
//! with 0 when every check passed, else 100 times the first failed check
//! plus the number failed (#263).

use std::{cell::RefCell, rc::Rc};

use otw_vm::{kernel::pe::PeImage, session::Session, vm::Vm, win32::SharedState};

const DBGSTR_EXE: &[u8] = include_bytes!("../binaries/guests/DBGSTR.EXE");
const DBGSTR32_EXE: &[u8] = include_bytes!("../binaries/guests/DBGSTR32.EXE");

fn run(name: &'static str, exe: &'static [u8]) {
    let session = Session::new();
    let load = move |shared: Rc<RefCell<SharedState>>| {
        let image = PeImage::parse(exe.to_vec()).map_err(|e| e.to_string())?;
        Vm::with_modules_shared(vec![(name.to_string(), image)], shared, name.to_string()).map_err(|e| e.to_string())
    };
    session.spawn(name, (640, 480), load).unwrap();
    let mut exits = Vec::new();
    for _ in 0..16 {
        session.run_programs();
        exits.extend(session.take_exits());
        if !exits.is_empty() {
            break;
        }
    }
    assert_eq!(exits.len(), 1, "{name} ended");
    assert_eq!(exits[0].result.as_ref().map(|r| r.exit_code), Ok(0), "{name}: 100 * first failed check + failed checks");
}

#[test]
fn output_debug_string_raises_to_the_vectored_handlers_64_bit() {
    run("DBGSTR.EXE", DBGSTR_EXE);
}

#[test]
fn output_debug_string_raises_to_the_vectored_handlers_32_bit() {
    run("DBGSTR32.EXE", DBGSTR32_EXE);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
