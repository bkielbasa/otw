//! The system calling back into a program through a function pointer of
//! 0 (#543, #541): NULLCB.EXE and NULLCB32.EXE (built from
//! scripts/guests/nullcb.c by scripts/build-nullcb-guests.sh) give
//! EnumThreadWindows no enumeration procedure. As on Windows the call is
//! an access violation at address 0 in the program's context, which its
//! handlers see: a vectored handler that returns from the procedure for
//! it, an `__except` two frames up with a `__finally` between, and the
//! same while the handlers catch exceptions of their own on the way. With
//! nothing to handle it, the system's crash report (#28).

use std::{cell::RefCell, fs, rc::Rc};

use otw_vm::{
    vm::{NestedLauncher, Vm},
    win32::{werfault, SharedState},
};

#[path = "common/drive.rs"]
mod drive;

const NULLCB_EXE: &[u8] = include_bytes!("../binaries/guests/NULLCB.EXE");
const NULLCB32_EXE: &[u8] = include_bytes!("../binaries/guests/NULLCB32.EXE");

/// Run `C:\OTW\<name>` with `arguments` on a thread of its own (a run
/// that does not end in a minute fails rather than holding the test): its
/// exit code and the crash reported for it.
fn run(name: &'static str, exe: &'static [u8], arguments: &'static str) -> (u32, Option<werfault::Crash>) {
    // One at a time: the crash reports are kept by process id, which each
    // test's program has the same of.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let drive = drive::own("nullcb-vm");
    fs::create_dir_all(drive.join("OTW")).unwrap();
    fs::write(drive.join("OTW").join(name), exe).unwrap();
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    let (ended, end) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let shared = Rc::new(RefCell::new(SharedState::default()));
        NestedLauncher::new().install(&shared);
        let program = format!("C:\\OTW\\{name}");
        let line = format!("{program} {arguments}");
        let vm = Vm::from_drive(program.as_bytes(), line.trim_end().as_bytes(), shared.clone()).expect("loads");
        let code = vm.run().map(|r| r.exit_code).map_err(|e| format!("{e:?}"));
        let pid = shared.borrow().pid;
        let _ = ended.send(code.map(|code| (code, werfault::take(pid))));
    });
    end.recv_timeout(std::time::Duration::from_secs(60)).expect("ends").expect("runs to its end")
}

fn handled(name: &'static str, exe: &'static [u8]) {
    let (code, crash) = run(name, exe, "");
    assert_eq!(code, 0, "{name}: 100 * first failed check + failed checks");
    assert!(crash.is_none(), "{crash:?}");
}

fn unhandled(name: &'static str, exe: &'static [u8]) {
    let (code, crash) = run(name, exe, "crash");
    assert_eq!(code, 0xC000_0005);
    let crash = crash.expect("reported");
    assert_eq!((crash.program.as_str(), crash.code, crash.address), (name, 0xC000_0005, 0));
    assert!(crash.dump.is_some(), "{crash:?}");
}

#[test]
fn a_callback_through_0_is_an_access_violation_the_program_handles_64_bit() {
    handled("NULLCB.EXE", NULLCB_EXE);
}

#[test]
fn a_callback_through_0_is_an_access_violation_the_program_handles_32_bit() {
    handled("NULLCB32.EXE", NULLCB32_EXE);
}

#[test]
fn a_callback_through_0_nobody_handles_is_reported_64_bit() {
    unhandled("NULLCB.EXE", NULLCB_EXE);
}

#[test]
fn a_callback_through_0_nobody_handles_is_reported_32_bit() {
    unhandled("NULLCB32.EXE", NULLCB32_EXE);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
