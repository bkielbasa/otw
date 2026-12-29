//! SuspendThread, ResumeThread, GetThreadContext and SetThreadContext
//! (#642) on the headless runner: SUSPEND.EXE, SUSPEND32.EXE and
//! SUSPENDA.EXE (scripts/guests/suspend.c, built by
//! scripts/build-suspend-guest.sh) check what Windows answers
//! (scripts/windows-oracle/susp642.c) and exit with the number of the
//! first check that failed.
//!
//! `spin` needs a CPU per thread (OTW_PARALLEL_THREADS=1): a thread that
//! spins in its own code is stopped, read, moved and let go on there.
//! `wait` runs both ways: threads taking turns, and each on its own CPU.

use std::{fs, time::Instant};

#[path = "common/drive.rs"]
mod drive;
#[path = "common/limited.rs"]
mod limited;

use limited::Limited;

const GUESTS: [(&str, &[u8]); 3] = [
    ("SUSPEND.EXE", include_bytes!("../binaries/guests/SUSPEND.EXE")),
    ("SUSPEND32.EXE", include_bytes!("../binaries/guests/SUSPEND32.EXE")),
    ("SUSPENDA.EXE", include_bytes!("../binaries/guests/SUSPENDA.EXE")),
];

/// `otw-vm --run` of guest `program` with `checks` on its own drive, with
/// the settings `env`: its exit status and output.
fn run(program: &str, bytes: &[u8], checks: &str, env: &[(&str, &str)]) -> (u32, String) {
    let tag = format!("{program}-{checks}-{}", env.len());
    let drive = drive::own("suspend-vm").join(tag);
    fs::create_dir_all(drive.join("OTW")).unwrap();
    fs::write(drive.join("OTW").join(program), bytes).unwrap();
    let started = Instant::now();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
        .arg("--run")
        .arg(drive.join("OTW").join(program))
        .args(["--args", checks])
        .env("OTW_DRIVE_C", &drive)
        .env("OTW_HOST_CLIPBOARD", "0")
        .envs(env.iter().copied())
        .env_remove("OTW_INPUT")
        .env_remove("OTW_IDLE_EXIT")
        .output_in_time();
    let _ = fs::remove_dir_all(&drive);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "otw-vm failed ({:?}): {stderr}", output.status);
    assert!(started.elapsed().as_secs() < 60, "{program} {checks} took {:?}", started.elapsed());
    let status = stdout
        .lines()
        .find_map(|line| line.split("guest exited with status 0x").nth(1))
        .and_then(|rest| u32::from_str_radix(rest.split_whitespace().next()?, 16).ok())
        .unwrap_or_else(|| panic!("no exit status: {stdout}\n{stderr}"));
    (status, stdout)
}

#[test]
fn a_thread_spinning_on_a_cpu_of_its_own_is_suspended_read_moved_and_resumed() {
    for (program, bytes) in GUESTS {
        let (status, output) = run(program, bytes, "spin", &[("OTW_PARALLEL_THREADS", "1")]);
        assert_eq!(status, 0, "{program}: check {status} failed\n{output}");
    }
}

#[test]
fn suspend_counts_waits_and_self_suspend_as_on_windows() {
    for (program, bytes) in GUESTS {
        for env in [&[][..], &[("OTW_PARALLEL_THREADS", "1")][..]] {
            let (status, output) = run(program, bytes, "wait", env);
            assert_eq!(status, 0, "{program} {env:?}: check {status} failed\n{output}");
        }
    }
}
