//! 32-bit Firefox gets its browser window up and keeps running (#236,
//! #248).
//!
//! Its browser process titles its window `Mozilla Firefox`; then the
//! IPC and AudioIPC threads (mio over a completion port) take several
//! packets at a time with `GetQueuedCompletionStatusEx`. When OTW wrote
//! a 32-bit program's `OVERLAPPED_ENTRY`s 20 bytes apart instead of 16,
//! about 30 s in, xul locked a mutex at 0xffffffff and the browser
//! process died (#248). The test runs it in the headless runner for two
//! minutes and fails on any unhandled exception.
//!
//! Firefox is not distributed with OTW. Name a 32-bit (win32) `Mozilla
//! Firefox` program folder in `OTW_FIREFOX32_DIR`, or have one in
//! `~/otw-assets/C32/Program Files`, to run this test.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// How long Firefox runs before it is stopped (the fault came at ~30 s).
const RUN_FOR: Duration = Duration::from_secs(120);

fn firefox32() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let found = std::env::var_os("OTW_FIREFOX32_DIR")
        .map(PathBuf::from)
        .into_iter()
        .chain([home.join("otw-assets/C32/Program Files/Mozilla Firefox")])
        .find(|dir| dir.join("firefox.exe").is_file());
    if found.is_none() {
        eprintln!("skipping: no 32-bit Firefox program folder");
    }
    found
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[test]
#[ignore = "runs 32-bit Firefox for two minutes; `make test-real`"]
fn firefox32_shows_its_window_and_keeps_running() {
    let Some(folder) = firefox32() else {
        return;
    };
    let drive = std::env::temp_dir().join(format!("otw-firefox32-start-{}", std::process::id()));
    let _ = fs::remove_dir_all(&drive);
    let program = drive.join("Program Files/Mozilla Firefox");
    copy_dir(&folder, &program);
    fs::create_dir_all(drive.join("profile")).unwrap();
    let log = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("firefox32_start.log");

    let mut child = Command::new(env!("CARGO_BIN_EXE_otw-vm"))
        .arg("--run")
        .arg(program.join("firefox.exe"))
        .args(["--args", "-no-remote -profile C:\\profile about:blank"])
        .env("OTW_DRIVE_C", &drive)
        .env("OTW_HOST_CLIPBOARD", "0")
        .env("OTW_STUB_MISSING", "1")
        .env("OTW_ENV_MOZ_CRASHREPORTER_DISABLE", "1")
        .env("OTW_TRACE_TITLES", "1")
        .env("UC_IGNORE_REG_BREAK", "1")
        .stdout(Stdio::null())
        .stderr(fs::File::create(&log).unwrap())
        .spawn()
        .expect("otw-vm starts");
    let started = Instant::now();
    let mut ended = None;
    while started.elapsed() < RUN_FOR && ended.is_none() {
        ended = child.try_wait().unwrap();
        std::thread::sleep(Duration::from_secs(1));
    }
    let _ = child.kill();
    let _ = child.wait();
    let _ = fs::remove_dir_all(&drive);

    let trace = fs::read_to_string(&log).unwrap_or_default();
    let faults: Vec<&str> = trace.lines().filter(|line| line.contains("unhandled exception")).collect();
    assert!(faults.is_empty(), "unhandled exceptions: {faults:#?}; see {}", log.display());
    assert!(
        trace.lines().any(|line| line.starts_with("[title]") && line.ends_with(" Mozilla Firefox")),
        "the browser window got no title; see {}",
        log.display()
    );
    assert!(ended.is_none(), "otw-vm ended after {:?} ({ended:?}); see {}", started.elapsed(), log.display());
}
