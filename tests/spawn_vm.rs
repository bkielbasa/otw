//! Programs starting programs, on the headless runner: a program reads
//! the output of the one it started through a pipe while that runs, and a
//! program that starts another and exits leaves it running (an installer's
//! "Run <program>" on its Finish page). `SPAWN.EXE` is built by
//! `scripts/build-spawn-pe.py`.

use std::{cell::RefCell, fs, rc::Rc, time::Instant};

use otw_vm::{
    vm::{NestedLauncher, Vm},
    win32::{spawn::Leftovers, SharedState},
};

#[path = "common/drive.rs"]
mod drive;

const SPAWN_EXE: &[u8] = include_bytes!("../binaries/guests/SPAWN.EXE");

/// Run `C:\OTW\SPAWN.EXE` with `command_line` to its end, doing with
/// what it left running as `leftovers` says: its exit code.
fn run(command_line: &str, leftovers: Leftovers) -> u32 {
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let vm = Vm::from_drive(b"C:\\OTW\\SPAWN.EXE", command_line.as_bytes(), shared).expect("loads");
    vm.run_then(leftovers).expect("runs to ExitProcess").exit_code
}

/// The programs started in this test process after process `after`, as
/// (exit code, whether another process ended it), by id.
fn started_after(after: u32) -> Vec<(Option<u32>, bool)> {
    otw_vm::win32::kobj::with(|k| {
        let mut found: Vec<_> = k.processes.iter().filter(|(&pid, _)| pid > after).map(|(&pid, p)| (pid, p.exit, p.terminated)).collect();
        found.sort_unstable();
        found.into_iter().map(|(_, exit, terminated)| (exit, terminated)).collect()
    })
}

/// The last process id given out so far in this test process.
fn last_pid() -> u32 {
    otw_vm::win32::kobj::with(|k| k.processes.keys().copied().max().unwrap_or(0))
}

/// The process's own drive C: (OTW_DRIVE_C, removed as it exits), with
/// `C:\OTW\SPAWN.EXE` on it (written once), for a test that runs it in
/// this process: one at a time, so that the processes each starts are
/// its own (`started_after`).
fn in_process() -> std::sync::MutexGuard<'static, ()> {
    static INSTALLED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let guard = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    INSTALLED.get_or_init(|| {
        let drive = drive::own("spawn-vm");
        fs::create_dir_all(drive.join("OTW")).unwrap();
        fs::write(drive.join("OTW/SPAWN.EXE"), SPAWN_EXE).unwrap();
        std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    });
    guard
}

#[test]
fn programs_started_run_alongside_the_one_that_started_them() {
    let _one = in_process();

    // The parent reads "hello from the child\r\n" (22 bytes) from the pipe
    // that is its child's standard output, until the child's end breaks
    // it; the child exits with 7.
    assert_eq!(run("C:\\OTW\\SPAWN.EXE", Leftovers::Stop), 7 * 1000 + 22);

    // #762: a program that starts one (which takes 3 seconds) and exits
    // ends at once (an installer's "Run <program>" on its Finish page).
    // By default the run ends with it and stops what it left, as a job
    // object would: the next run starts with nothing of this one running.
    let before = last_pid();
    let started = Instant::now();
    assert_eq!(run("C:\\OTW\\SPAWN.EXE r", Leftovers::Stop), 0, "CreateProcess succeeded");
    assert!(started.elapsed().as_secs_f32() < 2.5, "the run waited for the child ({:?})", started.elapsed());
    assert_eq!(started_after(before), [(Some(1), true)], "the child was stopped, with exit code 1");

    // Asked to, the run waits for it to end on its own instead.
    let before = last_pid();
    let started = Instant::now();
    assert_eq!(run("C:\\OTW\\SPAWN.EXE r", Leftovers::Wait), 0);
    assert!(started.elapsed().as_secs_f32() >= 3.0, "the run did not wait for its child ({:?})", started.elapsed());
    assert_eq!(started_after(before), [(Some(0), false)], "the child ended on its own");

    // Or leaves it running, as on Windows: the caller decides.
    let before = last_pid();
    let started = Instant::now();
    assert_eq!(run("C:\\OTW\\SPAWN.EXE r", Leftovers::Leave), 0);
    assert!(started.elapsed().as_secs_f32() < 2.5, "the parent did not wait for its child");
    assert_eq!(started_after(before), [(None, false)], "the child still runs");
}

/// This test process's threads and resident memory (KiB), from /proc.
fn threads_and_rss() -> (usize, u64) {
    let threads = fs::read_dir("/proc/self/task").map_or(0, |tasks| tasks.count());
    let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
    let rss = status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        .and_then(|rest| rest.split_whitespace().next()?.parse().ok())
        .unwrap_or(0);
    (threads, rss)
}

#[test]
fn a_program_ended_while_it_waits_lets_its_thread_and_vm_go() {
    // #770: SPAWN.EXE `u` starts `SPAWN.EXE f`, which waits for good for
    // an event nobody sets, and `v` starts `SPAWN.EXE g`, in
    // Sleep(INFINITE); each ends its child with TerminateProcess(child,
    // 42), waits for it (it returns: else 0x99), ends it again with 43
    // (harmless) and exits with its exit code, 42. The child's runner
    // unwinds out of its wait as with ExitProcess: its host thread
    // returns and its VM goes. (It used to park the thread for good, with
    // its 256 MiB stack, its Unicorn engine and its guest memory, for as
    // long as the process running it lived.)
    let _one = in_process();
    let (threads_before, rss_before) = threads_and_rss();
    let mut children = Vec::new();
    for round in 0..4 {
        let mode = if round % 2 == 0 { "u" } else { "v" };
        let before = last_pid();
        assert_eq!(run(&format!("C:\\OTW\\SPAWN.EXE {mode}"), Leftovers::Leave), 42, "SPAWN.EXE {mode}");
        assert_eq!(started_after(before), [(Some(42), true)], "SPAWN.EXE {mode}: the child ended with 42, by another");
        let child = otw_vm::win32::kobj::with(|k| k.processes.keys().copied().filter(|&pid| pid > before).min()).unwrap();
        children.push((mode, child));
    }
    let deadline = Instant::now() + std::time::Duration::from_secs(10);
    while children.iter().any(|&(_, pid)| otw_vm::vm::nested_running(pid)) && Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let (threads_after, rss_after) = threads_and_rss();
    eprintln!("[#770] threads {threads_before} -> {threads_after}, RSS {rss_before} KiB -> {rss_after} KiB, after ending {} waiting children", children.len());
    for (mode, pid) in children {
        assert!(!otw_vm::vm::nested_running(pid), "SPAWN.EXE {mode}: the runner thread of child {pid:#x} did not return");
        assert!(otw_vm::win32::kobj::with(|k| k.processes[&pid].released), "SPAWN.EXE {mode}: child {pid:#x} let go");
    }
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

/// `otw-vm --run C:\OTW\SPAWN.EXE` with the last letter `mode` on its own
/// drive (named `tag`) and the settings `env`: the guest's exit status,
/// and how long the run took.
fn run_mode(tag: &str, mode: &str, env: &[(&str, &str)]) -> (u32, std::time::Duration) {
    let (status, elapsed, _) = run_mode_output(tag, mode, env);
    (status, elapsed)
}

/// [`run_mode`], with the guest's standard output too.
fn run_mode_output(tag: &str, mode: &str, env: &[(&str, &str)]) -> (u32, std::time::Duration, String) {
    let drive = drive::own("spawn-vm").join(tag);
    fs::create_dir_all(drive.join("OTW")).unwrap();
    fs::write(drive.join("OTW/SPAWN.EXE"), SPAWN_EXE).unwrap();
    let started = Instant::now();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
        .arg("--run")
        .arg(drive.join("OTW/SPAWN.EXE"))
        .args(["--args", mode])
        .env("OTW_DRIVE_C", &drive)
        .env("OTW_HOST_CLIPBOARD", "0")
        .envs(env.iter().copied())
        .env_remove("OTW_INPUT")
        .env_remove("OTW_IDLE_EXIT")
        .output()
        .expect("otw-vm runs");
    let elapsed = started.elapsed();
    let _ = fs::remove_dir_all(&drive);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "otw-vm failed ({:?}): {stderr}", output.status);
    let status = stdout
        .lines()
        .find_map(|line| line.split("guest exited with status 0x").nth(1))
        .and_then(|rest| u32::from_str_radix(rest.split_whitespace().next()?, 16).ok())
        .unwrap_or_else(|| panic!("no exit status: {stdout}\n{stderr}"));
    (status, elapsed, stdout.into_owned())
}

#[test]
fn terminate_thread_ends_threads_waiting_off_the_cpu_at_once() {
    // #582: SPAWN.EXE `j` ends three of its threads with TerminateThread:
    // one sleeping a millisecond again and again, one sleeping for good,
    // one created suspended (codes 3, 4, 5). With threads taking turns on
    // one CPU each is off it, waiting: ended at once. Each one's handle is
    // signalled (else 0x99), GetExitCodeThread gives its code, and the
    // first thread ending itself with TerminateThread(GetCurrentThread(),
    // 0x345) ends the process with that code.
    let (status, elapsed) = run_mode("terminate-thread", "j", &[]);
    assert_eq!(status, 0x345);
    assert!(elapsed.as_secs_f32() < 20.0, "the run took {elapsed:?}");
}

#[test]
fn terminate_thread_ends_threads_on_cpus_of_their_own() {
    // #582: as above, with each thread on a CPU of its own
    // (OTW_PARALLEL_THREADS=1): `k`'s first thread runs its own code for
    // good (`jmp $`) and is taken back from it; the one sleeping for good
    // is woken from its wait and ends as the call returns; the suspended
    // one ends before it ran. `j`, sleeping in its calls, the same.
    for mode in ["k", "j"] {
        let (status, elapsed) = run_mode(&format!("terminate-parallel-{mode}"), mode, &[("OTW_PARALLEL_THREADS", "1")]);
        assert_eq!(status, 0x345, "SPAWN.EXE {mode}");
        assert!(elapsed.as_secs_f32() < 20.0, "SPAWN.EXE {mode}: the run took {elapsed:?}");
    }
}

#[test]
fn terminate_thread_on_a_childs_thread_ends_the_child() {
    // #582: SPAWN.EXE `z` starts `SPAWN.EXE s` (GetTickCount for good) and
    // ends its thread with TerminateThread(hThread, 44): its last thread
    // ended, the child ends with 44, which the parent exits with.
    let (status, elapsed) = run_mode("terminate-child-thread", "z", &[]);
    assert_eq!(status, 44);
    assert!(elapsed.as_secs_f32() < 20.0, "the run took {elapsed:?}: the child was not ended");
}

#[test]
fn a_program_exits_while_another_of_its_threads_is_in_its_calls() {
    // #583: SPAWN.EXE `x`'s second thread calls GetTickCount and sleeps
    // again and again while the first calls ExitProcess(43); `y` starts
    // it and exits with its code. (On bare metal OTW_TEST_SPIN makes the
    // second thread loop for good inside GetTickCount with the lock.)
    let (status, _) = run_mode("exit-while-ticking", "x", &[]);
    assert_eq!(status, 43);
    let (status, _) = run_mode("exit-while-ticking-parallel", "x", &[("OTW_PARALLEL_THREADS", "1")]);
    assert_eq!(status, 43);
    let (status, _) = run_mode("exit-while-ticking-parent", "y", &[]);
    assert_eq!(status, 43);
}

#[test]
fn a_process_goes_on_after_its_first_thread_calls_exit_thread() {
    // #594: SPAWN.EXE `e` starts a thread and ends its first thread with
    // ExitThread(1). As on Windows the process goes on while it has a
    // thread: that one sleeps 300 ms, writes "the last thread" and returns
    // 0x59, and the process ends with the last thread's code. Threads
    // taking turns (the first runs the other nested in its wait), and on
    // CPUs of their own (the first waits for the other).
    for (tag, env) in [("first-exits", &[][..]), ("first-exits-parallel", &[("OTW_PARALLEL_THREADS", "1")][..])] {
        let (status, elapsed, stdout) = run_mode_output(tag, "e", env);
        assert_eq!(status, 0x59, "{tag}: {stdout}");
        assert!(stdout.contains("the last thread"), "{tag}: {stdout}");
        assert!(elapsed.as_secs_f32() < 20.0, "{tag}: the run took {elapsed:?}");
    }
}

#[test]
fn a_process_goes_on_after_another_thread_ends_its_first_with_terminate_thread() {
    // #594: SPAWN.EXE `m` and `n`: another thread ends the first with
    // TerminateThread(handle, 2) while it sleeps for good (`m`) or runs its
    // own code for good (`n`, on CPUs of their own only: with threads
    // taking turns the other would never run). The first's handle is
    // signalled with code 2 (else 0x99, 0x97), and the process goes on
    // until the other returns 0x5A, its exit code.
    let runs = [
        ("first-ended-sleeping", "m", &[][..]),
        ("first-ended-sleeping-parallel", "m", &[("OTW_PARALLEL_THREADS", "1")][..]),
        ("first-ended-spinning-parallel", "n", &[("OTW_PARALLEL_THREADS", "1")][..]),
    ];
    for (tag, mode, env) in runs {
        let (status, elapsed, stdout) = run_mode_output(tag, mode, env);
        assert_eq!(status, 0x5A, "{tag}: {stdout}");
        assert!(stdout.contains("the last thread"), "{tag}: {stdout}");
        assert!(elapsed.as_secs_f32() < 20.0, "{tag}: the run took {elapsed:?}");
    }
}

#[test]
fn terminate_thread_ends_a_thread_of_its_own_in_its_calls() {
    // #595: SPAWN.EXE `q` ends its second thread, which calls GetTickCount
    // and sleeps again and again, with TerminateThread(handle, 46), and
    // exits with the code GetExitCodeThread gives; `p` starts it and exits
    // with its code. (On bare metal OTW_TEST_SPIN makes the second thread
    // loop for good inside GetTickCount with the lock: the TerminateThread
    // marks it before it waits for the lock, and the process is given up
    // with 46.)
    for (tag, mode, env) in [
        ("terminate-ticking", "q", &[][..]),
        ("terminate-ticking-parallel", "q", &[("OTW_PARALLEL_THREADS", "1")][..]),
        ("terminate-ticking-parent", "p", &[][..]),
    ] {
        let (status, elapsed) = run_mode(tag, mode, env);
        assert_eq!(status, 46, "{tag}");
        assert!(elapsed.as_secs_f32() < 20.0, "{tag}: the run took {elapsed:?}");
    }
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
