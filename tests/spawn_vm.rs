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

#[path = "common/drive.rs"]
mod drive;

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
    // The process's own drive C: (OTW_DRIVE_C), removed as it exits.
    let drive = drive::own("spawn-vm");
    fs::create_dir_all(drive.join("OTW")).unwrap();
    fs::write(drive.join("OTW/SPAWN.EXE"), SPAWN_EXE).unwrap();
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

/// `otw-vm --run C:\OTW\SPAWN.EXE r` with `input` as OTW_INPUT and the
/// runner's `options`: how long the run took and what it printed.
fn headless(tag: &str, input: Option<&str>, options: &[&str]) -> (std::time::Duration, String) {
    // A drive of its own, inside the process's (removed with it as the
    // process exits, whether or not this test passes).
    let drive = drive::own("spawn-vm").join(format!("headless-{tag}"));
    fs::create_dir_all(drive.join("OTW")).unwrap();
    fs::write(drive.join("OTW/SPAWN.EXE"), SPAWN_EXE).unwrap();
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"));
    command
        .arg("--run")
        .args(options)
        .arg(drive.join("OTW/SPAWN.EXE"))
        .args(["--args", "r"])
        .env("OTW_DRIVE_C", &drive)
        .env("OTW_HOST_CLIPBOARD", "0")
        .env_remove("OTW_IDLE_EXIT");
    match input {
        Some(input) => command.env("OTW_INPUT", input),
        None => command.env_remove("OTW_INPUT"),
    };
    let started = Instant::now();
    let output = command.output().expect("otw-vm runs");
    let elapsed = started.elapsed();
    let _ = fs::remove_dir_all(&drive);
    assert!(output.status.success(), "otw-vm failed: {}", String::from_utf8_lossy(&output.stderr));
    (elapsed, String::from_utf8_lossy(&output.stdout).into_owned())
}

#[test]
fn the_headless_runner_waits_for_the_program_its_first_one_lent_the_input() {
    // #87: SPAWN.EXE `r` starts `SPAWN.EXE w` (3 seconds) and exits at
    // once. With scripted input left, the program it started holds it: the
    // run ends only after that one does, with the first program's status.
    // (`--first-only`: the runner as it was before #238.)
    let (elapsed, stdout) = headless("input", Some("t 30"), &["--first-only"]);
    assert!(elapsed.as_secs_f32() >= 3.0, "the run ended after {elapsed:?}, before the program holding the input");
    assert!(stdout.contains("guest exited with status 0x00000000"), "{stdout}");
    // Without input to play, it ends with its first program.
    let (elapsed, stdout) = headless("none", None, &["--first-only"]);
    assert!(elapsed.as_secs_f32() < 2.5, "the run waited ({elapsed:?}) with no input lent");
    assert!(stdout.contains("guest exited with status 0x00000000"), "{stdout}");
}

#[test]
fn the_headless_runner_waits_for_every_program_its_first_one_started() {
    // #238: SPAWN.EXE `r` starts `SPAWN.EXE w` (3 seconds) and exits at
    // once, a launcher handing off to the real program: the run lasts
    // until that one ends, input or not, with the first program's status.
    let (elapsed, stdout) = headless("tree", None, &[]);
    assert!(elapsed.as_secs_f32() >= 3.0, "the run ended after {elapsed:?}, before the program the first one started");
    assert!(stdout.contains("guest exited with status 0x00000000"), "{stdout}");
}

#[test]
fn a_block_a_child_cannot_have_ends_the_child_not_the_run() {
    // #366: SPAWN.EXE starts `SPAWN.EXE c`, whose WriteFile asks (by
    // OTW_TEST_NO_MEMORY) for 2^60 bytes the host will not give, in the
    // middle of the call. Only the child ends, with STATUS_NO_MEMORY: its
    // pipe breaks, the parent reads nothing, waits for it, and exits with
    // its exit code * 1000 (wrapping), and the run ends as runs do rather
    // than aborting.
    let drive = drive::own("spawn-vm").join("no-memory");
    fs::create_dir_all(drive.join("OTW")).unwrap();
    fs::write(drive.join("OTW/SPAWN.EXE"), SPAWN_EXE).unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
        .arg("--run")
        .arg(drive.join("OTW/SPAWN.EXE"))
        .env("OTW_DRIVE_C", &drive)
        .env("OTW_HOST_CLIPBOARD", "0")
        .env("OTW_TEST_NO_MEMORY", "WriteFile")
        .env_remove("OTW_INPUT")
        .env_remove("OTW_IDLE_EXIT")
        .output()
        .expect("otw-vm runs");
    let _ = fs::remove_dir_all(&drive);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "otw-vm failed ({:?}): {stderr}", output.status);
    assert!(stderr.contains("is ended: out of memory in KERNEL32.dll!WriteFile: a block of 1073741824 GiB could not be had"), "{stderr}");
    let status = 0xC000_0017u32.wrapping_mul(1000);
    assert!(stdout.contains(&format!("guest exited with status {status:#010x}")), "{stdout}\n{stderr}");
}

#[test]
fn a_panic_in_a_childs_call_ends_the_child_not_the_run() {
    // #365: as above, but the child's WriteFile panics (OTW_TEST_PANIC:
    // an index out of range, as a bug in the call's code would) with the
    // process's state borrowed. Before, the panic aborted the whole run at
    // the Unicorn hook's C frame; now only the child ends, with
    // STATUS_INTERNAL_ERROR, and the parent sees that.
    let drive = drive::own("spawn-vm").join("panic");
    fs::create_dir_all(drive.join("OTW")).unwrap();
    fs::write(drive.join("OTW/SPAWN.EXE"), SPAWN_EXE).unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
        .arg("--run")
        .arg(drive.join("OTW/SPAWN.EXE"))
        .env("OTW_DRIVE_C", &drive)
        .env("OTW_HOST_CLIPBOARD", "0")
        .env("OTW_TEST_PANIC", "WriteFile")
        .env_remove("OTW_INPUT")
        .env_remove("OTW_IDLE_EXIT")
        .output()
        .expect("otw-vm runs");
    let _ = fs::remove_dir_all(&drive);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "otw-vm failed ({:?}): {stderr}", output.status);
    assert!(
        stderr.contains("BUG: process") && stderr.contains("is ended: a bug in OTW in KERNEL32.dll!WriteFile: index out of bounds: the len is 0 but the index is 8 (at "),
        "{stderr}"
    );
    let status = 0xC000_00E5u32.wrapping_mul(1000);
    assert!(stdout.contains(&format!("guest exited with status {status:#010x}")), "{stdout}\n{stderr}");
}

#[test]
fn a_program_ends_a_child_that_never_ends_of_itself() {
    // #572: SPAWN.EXE `t` starts `SPAWN.EXE s`, which calls GetTickCount
    // in a loop for good, lets it run half a second and ends it with
    // TerminateProcess(child, 42); its wait for the child returns and the
    // child's exit code is 42. (On bare metal OTW_TEST_SPIN=GetTickCount
    // makes the call itself loop inside OTW's code: the kernel then gives
    // the child up and stops its thread where the timer finds it.)
    let drive = drive::own("spawn-vm").join("terminate");
    fs::create_dir_all(drive.join("OTW")).unwrap();
    fs::write(drive.join("OTW/SPAWN.EXE"), SPAWN_EXE).unwrap();
    let started = Instant::now();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
        .arg("--run")
        .arg(drive.join("OTW/SPAWN.EXE"))
        .args(["--args", "t"])
        .env("OTW_DRIVE_C", &drive)
        .env("OTW_HOST_CLIPBOARD", "0")
        .env_remove("OTW_INPUT")
        .env_remove("OTW_IDLE_EXIT")
        .output()
        .expect("otw-vm runs");
    let elapsed = started.elapsed();
    let _ = fs::remove_dir_all(&drive);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "otw-vm failed ({:?}): {stderr}", output.status);
    assert!(stdout.contains("guest exited with status 0x0000002a"), "{stdout}\n{stderr}");
    assert!(elapsed.as_secs_f32() < 20.0, "the run took {elapsed:?}: the child was not ended");
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
