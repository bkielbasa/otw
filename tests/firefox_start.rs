//! Firefox starts and calls no function OTW lacks beyond the reviewed
//! ones (#88).
//!
//! The bare-metal kernel stubs functions OTW lacks (a failure of the
//! function's kind, `OTW_STUB_MISSING`), so a program goes on where the
//! headless runner would end it. This test starts Firefox the way the
//! kernel does, in the headless runner (`otw-vm --run`) with stubs on and
//! `OTW_STUB_REPORT` naming a file, lets it run for a while (its parent
//! process starts its content, GPU and utility processes), stops it, and
//! fails when any of its processes needed a function that is not in
//! `tests/stubs-allowed.txt`.
//!
//! Firefox checks for an update in its first minutes and, when Mozilla
//! offers one, downloads it and starts its updater to stage it (#148):
//! the updater checks the archive's signature (CryptoAPI) and patches a
//! copy of the program in `updated`. The test lets it: it works on the
//! test's own copy of the program folder, and an updater that ends in the
//! run reports what it needed like any other process.
//!
//! Firefox is not distributed with OTW. Put its program folder (a
//! `Mozilla Firefox` folder, win64, as an installation leaves it) in
//! `binaries/apps/`, or name it in `OTW_FIREFOX_DIR`, to run this test.

#[path = "common/stubs.rs"]
mod stubs;

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// How long Firefox runs before it is stopped.
const RUN_FOR: Duration = Duration::from_secs(150);

fn firefox() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let found = std::env::var_os("OTW_FIREFOX_DIR")
        .map(PathBuf::from)
        .into_iter()
        .chain([root.join("binaries/apps/Mozilla Firefox"), root.join("Mozilla Firefox")])
        .find(|dir| dir.join("firefox.exe").is_file());
    if found.is_none() {
        eprintln!("skipping: Firefox's program folder is not present");
    }
    found
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[test]
#[ignore = "runs Firefox for a few minutes; `make test-real`"]
fn firefox_starts_without_new_missing_functions() {
    let Some(folder) = firefox() else {
        return;
    };
    let drive = std::env::temp_dir().join(format!("otw-firefox-start-{}", std::process::id()));
    let _ = fs::remove_dir_all(&drive);
    let program = drive.join("Program Files/Mozilla Firefox");
    copy_dir(&folder, &program);
    fs::create_dir_all(drive.join("profile")).unwrap();
    let report = drive.join("stubs.txt");
    // Its log, kept next to the test's build when it fails.
    let log = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("firefox_start.log");

    let mut child = Command::new(env!("CARGO_BIN_EXE_otw-vm"))
        .arg("--run")
        .arg(program.join("firefox.exe"))
        // Its launcher process starts the browser process and exits, and
        // the headless run ends with the first process (#238):
        // `-wait-for-browser` keeps the launcher until the browser ends.
        .args(["--args", "-no-remote -wait-for-browser -profile C:\\profile about:blank"])
        .env("OTW_DRIVE_C", &drive)
        .env("OTW_HOST_CLIPBOARD", "0")
        .env("OTW_STUB_MISSING", "1")
        .env("OTW_STUB_REPORT", &report)
        .env("OTW_ENV_MOZ_CRASHREPORTER_DISABLE", "1")
        // GetProcAddress misses go to the log (`LOOKED_UP`).
        .env("OTW_TRACE_MODULES", "1")
        // Where each thread starts, and whether the code there was
        // detoured (#115).
        .env("OTW_TRACE_THREADS", "1")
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

    let lines = fs::read_to_string(&report).unwrap_or_default();
    eprintln!("stubbed:\n{lines}");
    let _ = fs::remove_dir_all(&drive);
    // Firefox runs until it is stopped: one that ended (a function OTW
    // lacks in a 32-bit program, a crash) did not show what it needs.
    assert!(ended.is_none(), "otw-vm ended after {:?} ({ended:?}); see {}", started.elapsed(), log.display());
    stubs::check(lines.lines().filter_map(|line| line.rsplit(' ').next()));
    // Functions Firefox looks up with GetProcAddress at start and takes a
    // fallback for when they are missing (#108): all found.
    let trace = fs::read_to_string(&log).unwrap_or_default();
    let missed: Vec<&str> = trace
        .lines()
        .filter(|line| line.contains("GetProcAddress(") && line.ends_with("not found"))
        .filter(|line| LOOKED_UP.iter().any(|name| line.contains(&format!(", {name})"))))
        .collect();
    assert!(missed.is_empty(), "GetProcAddress missed: {missed:#?}");
    // Its threads start in BaseThreadInitThunk, and Firefox's DLL
    // blocklist detours it (patched_BaseThreadInitThunk refuses threads
    // started at LoadLibrary): the hook is on the path every thread
    // takes (#115).
    let starts = trace.lines().filter(|line| line.contains("through BaseThreadInitThunk")).count();
    let hooked = trace.lines().filter(|line| line.contains("through BaseThreadInitThunk") && line.contains("(hooked)")).count();
    assert!(starts > 0 && hooked > 0, "threads through BaseThreadInitThunk: {starts}, hooked: {hooked}");
}

/// What Firefox looks up at start (#108, and later in it: #114).
const LOOKED_UP: &[&str] = &[
    "GetCurrentPackageId", "GetCurrentPackageFamilyName", "VirtualAlloc2", "ApiSetQueryApiSetPresence",
    "SetProcessDEPPolicy", "IsUserCetAvailableInEnvironment", "QueryInterruptTime", "PrefetchVirtualMemory",
    "GetCurrentThreadStackLimits", "SetProcessInformation", "BaseThreadInitThunk", "D3DKMTQueryStatistics",
    "CoIncrementMTAUsage", "GetPointerInfo", "GetPointerPenInfo", "IsWindowArranged", "MiniDumpWriteDump",
    "getnameinfo", "SetInputScopes", "DllGetActivationFactory", "IsValidLocaleName", "FlsGetValue2",
];
