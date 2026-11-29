//! Programs starting programs, on the headless runner: a program reads
//! the output of the one it started through a pipe while that runs, and a
//! program that starts another and exits leaves it running (an installer's
//! "Run <program>" on its Finish page). `SPAWN.EXE` is built by
//! `scripts/build-spawn-pe.py`.

use std::{cell::RefCell, fs, rc::Rc, time::Instant};

use otw_vm::{
    vm::{NestedLauncher, Vm},
    win32::SharedState,
};

const SPAWN_EXE: &[u8] = include_bytes!("../binaries/guests/SPAWN.EXE");

/// Run `C:\OTW\SPAWN.EXE` with `command_line` to its end: its exit code.
fn run(command_line: &str) -> u32 {
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let vm = Vm::from_drive(b"C:\\OTW\\SPAWN.EXE", command_line.as_bytes(), shared).expect("loads");
    vm.run().expect("runs to ExitProcess").exit_code
}

#[test]
fn programs_started_run_alongside_the_one_that_started_them() {
    let drive = std::env::temp_dir().join(format!("otw-spawn-vm-{}", std::process::id()));
    let _ = fs::remove_dir_all(&drive);
    fs::create_dir_all(drive.join("OTW")).unwrap();
    fs::write(drive.join("OTW/SPAWN.EXE"), SPAWN_EXE).unwrap();
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");

    // The parent reads "hello from the child\r\n" (22 bytes) from the pipe
    // that is its child's standard output, until the child's end breaks
    // it; the child exits with 7.
    assert_eq!(run("C:\\OTW\\SPAWN.EXE"), 7 * 1000 + 22);

    // A program that starts one (which takes 3 seconds) and exits ends at
    // once; the one it started runs on.
    let started = Instant::now();
    assert_eq!(run("C:\\OTW\\SPAWN.EXE r"), 0, "CreateProcess succeeded");
    assert!(started.elapsed().as_secs_f32() < 2.5, "the parent did not wait for its child");
    let running = otw_vm::win32::kobj::with(|k| k.processes.values().filter(|p| p.exit.is_none()).count());
    assert_eq!(running, 1, "the child still runs");
}
