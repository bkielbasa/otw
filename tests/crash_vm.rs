//! A program that crashes (#28): CRASH.EXE (scripts/guests/crash.c, built
//! by scripts/build-crash-guest.sh) writes to address 0x10 with no
//! handler. As on Windows, the system reports it ("CRASH.EXE has stopped
//! working", with the code, the address and its module) and keeps a
//! minidump in the user's `%LOCALAPPDATA%\CrashDumps`, unless the program
//! took the crash itself (its top-level filter answered
//! EXCEPTION_EXECUTE_HANDLER) or asked for no report
//! (SEM_NOGPFAULTERRORBOX). The process ends with the exception's code
//! every time.

use std::{cell::RefCell, fs, rc::Rc};

use otw_vm::{
    vm::{NestedLauncher, Vm},
    win32::{werfault, SharedState},
};

#[path = "common/drive.rs"]
mod drive;

const CRASH_EXE: &[u8] = include_bytes!("../binaries/guests/CRASH.EXE");

/// Run `C:\OTW\CRASH.EXE` with `command_line`: its exit code, and the
/// crash reported for it.
fn run(command_line: &str) -> (u32, Option<werfault::Crash>) {
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let vm = Vm::from_drive(b"C:\\OTW\\CRASH.EXE", command_line.as_bytes(), shared.clone()).expect("loads");
    let code = vm.run().expect("runs to its end").exit_code;
    let pid = shared.borrow().pid;
    (code, werfault::take(pid))
}

#[test]
fn a_crash_nobody_handles_is_reported_with_a_minidump_unless_the_program_took_it() {
    let drive = drive::own("crash-vm");
    fs::create_dir_all(drive.join("OTW")).unwrap();
    fs::write(drive.join("OTW/CRASH.EXE"), CRASH_EXE).unwrap();
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");

    let (code, crash) = run("C:\\OTW\\CRASH.EXE");
    assert_eq!(code, 0xC000_0005);
    let crash = crash.expect("reported");
    assert_eq!((crash.program.as_str(), crash.code), ("CRASH.EXE", 0xC000_0005));
    let place = crash.place.clone().expect("in CRASH.EXE");
    assert!(place.starts_with("CRASH.EXE+0x"), "{place}");
    let (title, text) = werfault::dialog(&crash);
    assert_eq!(title, "CRASH.EXE");
    assert!(text.starts_with("CRASH.EXE has stopped working"), "{text}");
    // The minidump: where WER keeps them, with the exception and stack.
    let dump = crash.dump.expect("a minidump");
    assert!(dump.contains("\\CrashDumps\\CRASH.EXE."), "{dump}");
    let host = otw_vm::win32::crt::host_path(dump.as_bytes()).unwrap();
    let bytes = fs::read(&host).unwrap();
    assert_eq!(&bytes[0..4], b"MDMP");
    let streams = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    let directory = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let kinds: Vec<u32> = (0..streams).map(|i| u32::from_le_bytes(bytes[directory + 12 * i..directory + 12 * i + 4].try_into().unwrap())).collect();
    for kind in [3, 4, 5, 6, 7] {
        assert!(kinds.contains(&kind), "stream {kind} in {kinds:?}");
    }

    // Its own filter took it: no report from the system.
    let (code, crash) = run("C:\\OTW\\CRASH.EXE filter");
    assert_eq!((code, crash), (0xC000_0005, None));
    // It asked for none.
    let (code, crash) = run("C:\\OTW\\CRASH.EXE nobox");
    assert_eq!((code, crash), (0xC000_0005, None));
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
