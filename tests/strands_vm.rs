//! Threads that wait inside a callback for work only another thread can
//! do (#489), and threads that spin in their own code (#1107), on the
//! headless runner: STRANDS.EXE, STRANDS32.EXE and STRANDSA.EXE (ARM64)
//! (scripts/guests/strands.c, built by scripts/build-strands-guest.sh)
//! run one scenario each and exit with the number of the first check
//! that failed.
//!
//! The runner's threads take turns on one CPU. Each has a host stack of
//! its own: one that waits inside a callback (where its call cannot be
//! made again later) waits there, off the CPU, and the others go on. Run
//! nested on one host stack instead, as they were, the thread a waiting
//! callback was run over could not go on before the callback returned:
//! `wndproc` and `dll` then failed a check (the wait gave up after its 5
//! seconds), `exit` never ended, and the 32-bit `exception` waited for
//! good.

use std::{fs, time::Instant};

#[path = "common/drive.rs"]
mod drive;
#[path = "common/limited.rs"]
mod limited;

use limited::Limited;

const GUESTS: [(&str, &[u8], &str, &[u8]); 3] = [
    ("STRANDS.EXE", include_bytes!("../binaries/guests/STRANDS.EXE"), "STRANDSD.DLL", include_bytes!("../binaries/guests/STRANDSD.DLL")),
    ("STRANDS32.EXE", include_bytes!("../binaries/guests/STRANDS32.EXE"), "STRANDSD32.DLL", include_bytes!("../binaries/guests/STRANDSD32.DLL")),
    ("STRANDSA.EXE", include_bytes!("../binaries/guests/STRANDSA.EXE"), "STRANDSDA.DLL", include_bytes!("../binaries/guests/STRANDSDA.DLL")),
];

/// `otw-vm --run` of guest `program` with `scenario` on a drive of its
/// own (`tag`), with the settings `env`: its exit status, its output and
/// what the runner said.
fn run(program: &str, tag: &str, scenario: &str, env: &[(&str, &str)]) -> (u32, String, String) {
    let drive = drive::own("strands-vm").join(format!("{program}-{scenario}-{tag}-{}", env.len()));
    fs::create_dir_all(drive.join("OTW")).unwrap();
    for (exe, bytes, dll, dll_bytes) in GUESTS {
        if exe == program {
            fs::write(drive.join("OTW").join(exe), bytes).unwrap();
            fs::write(drive.join("OTW").join(dll), dll_bytes).unwrap();
        }
    }
    let started = Instant::now();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
        .arg("--run")
        .arg(drive.join("OTW").join(program))
        .args(["--args", scenario])
        .env("OTW_DRIVE_C", &drive)
        .env("OTW_HOST_CLIPBOARD", "0")
        .envs(env.iter().copied())
        .env_remove("OTW_INPUT")
        .env_remove("OTW_IDLE_EXIT")
        .output_in_time();
    let _ = fs::remove_dir_all(&drive);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(output.status.success(), "otw-vm failed ({:?}): {stderr}", output.status);
    // (Every wait a scenario makes is answered within a few hundred
    // milliseconds; one that is not gives up after 5 seconds.)
    assert!(started.elapsed().as_secs() < 30, "{program} {scenario} took {:?}", started.elapsed());
    let status = stdout
        .lines()
        .find_map(|line| line.split("guest exited with status 0x").nth(1))
        .and_then(|rest| u32::from_str_radix(rest.split_whitespace().next()?, 16).ok())
        .unwrap_or_else(|| panic!("no exit status: {stdout}\n{stderr}"));
    (status, stdout, stderr)
}

/// `scenario` passes in each guest, threads taking turns and each on a
/// CPU of its own, and nothing waited for good on the way.
fn passes(scenario: &str) {
    for (program, ..) in GUESTS {
        for env in [&[][..], &[("OTW_PARALLEL_THREADS", "1")][..]] {
            let (status, output, said) = run(program, "", scenario, env);
            assert_eq!(status, 0, "{program} {scenario} {env:?}: check {status} failed\n{output}\n{said}");
            assert!(output.contains(&format!("{scenario} ok")), "{program} {scenario} {env:?}:\n{output}");
            assert!(!said.contains("for good"), "{program} {scenario} {env:?}:\n{said}");
        }
    }
}

#[test]
fn a_window_procedure_waits_for_work_of_the_thread_it_was_run_over() {
    passes("wndproc");
}

#[test]
fn apc_timer_and_wait_callbacks_wait_for_work_of_the_first_thread() {
    passes("apc");
}

#[test]
fn a_tls_callback_and_dllmain_wait_for_work_of_the_first_thread() {
    passes("dll");
}

#[test]
fn threads_in_callbacks_wait_for_each_other_in_turn_while_the_first_waits_in_one() {
    passes("cross");
}

#[test]
fn an_exception_over_a_thread_that_holds_a_section_is_dispatched_at_once() {
    passes("exception");
}

#[test]
fn a_process_exits_with_threads_waiting_inside_callbacks() {
    passes("exit");
    passes("exit2");
}

/// The same 200 times over (25 runs on each of 8 threads): no run hangs
/// or dies, whichever thread calls ExitProcess.
#[test]
fn a_process_exits_with_threads_waiting_inside_callbacks_every_time() {
    let threads: Vec<_> = (0..8)
        .map(|thread| {
            std::thread::spawn(move || {
                for round in 0..25 {
                    let (program, ..) = GUESTS[(thread + round) % GUESTS.len()];
                    let scenario = if round % 2 == 0 { "exit" } else { "exit2" };
                    let (status, output, said) = run(program, &format!("{thread}-{round}"), scenario, &[]);
                    assert_eq!(status, 0, "{program} {scenario}, run {round} of thread {thread}\n{output}\n{said}");
                    assert!(!said.contains("leaked"), "{program} {scenario}:\n{said}");
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
}

/// #1107: a thread that spins in its own code, making no calls, and the
/// first thread spinning until the other has got somewhere: each has the
/// CPU for a time slice. Without slices the first to spin kept it for
/// good.
#[test]
fn threads_spinning_in_their_own_code_take_turns() {
    passes("spin");
}
