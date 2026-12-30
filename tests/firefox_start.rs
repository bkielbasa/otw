//! Firefox as a user has it starts, shows a page, scrolls it, opens a
//! second tab, closes with exit code 0, and calls no function OTW lacks
//! beyond the reviewed ones (#88, #2966).
//!
//! The bare-metal kernel stubs functions OTW lacks (a failure of the
//! function's kind, `OTW_STUB_MISSING`), so a program goes on where the
//! headless runner would end it. This test starts Firefox the way the
//! kernel does, in the headless runner (`otw-vm --run`) with stubs on and
//! `OTW_STUB_REPORT` naming a file, plays a script to it (`OTW_INPUT`:
//! the pages' titles say when to go on) and reads in the log how each of
//! its processes ended. It fails when one crashed, or needed a function
//! that is not in `tests/stubs-allowed.txt`.
//!
//! Its processes, drawing, sandbox and motion are Firefox's own choice:
//! the copy of the program folder leaves out OTW's old prefs, and the
//! profile (`tests/firefox/user.js`) only keeps the run offline and quiet.
//!
//! Firefox is not distributed with OTW. Put its program folder (a
//! `Mozilla Firefox` folder, win64, as an installation leaves it) in
//! `binaries/apps/`, or name it in `OTW_FIREFOX_DIR`, to run this test.

#[path = "common/firefox.rs"]
mod firefox;

#[path = "common/test_dir.rs"]
mod test_dir;

#[path = "common/stubs.rs"]
mod stubs;

use std::{
    fs,
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// How long the whole run may take (about 80 s on a host with little
/// else to do, three times that on one with too much).
const LIMIT: Duration = Duration::from_secs(600);

/// What the user does: PageDown and End in the first page, Ctrl+T, the
/// second page's address and Enter, a while of nothing (what Firefox puts
/// off until it is idle), Ctrl+Shift+W.
fn script() -> String {
    let address: Vec<String> = "file:///C:/two.html"
        .chars()
        .map(|c| match c {
            '/' => "k 191 /".to_string(),
            ':' => "k 186 :".to_string(),
            '.' => "k 190 .".to_string(),
            letter => format!("k {} {letter}", letter.to_ascii_uppercase() as u32),
        })
        .collect();
    [
        "f One-ready 300; t 1; k 34; f One-scrolled 60; t 1; k 35; f One-end 60",
        "kd 17; k 84; ku 17; f Mozilla 60; t 5",
        &address.join("; "),
        "t 1; k 13 #13; f Two-ready 120; t 30",
        "kd 17; kd 16; k 87; ku 16; ku 17",
    ]
    .join("; ")
}

fn program_folder() -> Option<PathBuf> {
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

#[test]
#[ignore = "runs Firefox for a minute or two; `make test-real`"]
fn firefox_starts_without_new_missing_functions() {
    let Some(folder) = program_folder() else {
        return;
    };
    let drive = test_dir::TestDir::new("firefox-start");
    let program = drive.join("Program Files/Mozilla Firefox");
    firefox::copy_program(&folder, &program);
    fs::create_dir_all(drive.join("profile")).unwrap();
    fs::write(drive.join("profile/user.js"), firefox::USER_JS).unwrap();
    fs::write(drive.join("one.html"), include_str!("firefox/one.html")).unwrap();
    fs::write(drive.join("two.html"), include_str!("firefox/two.html")).unwrap();
    let report = drive.join("stubs.txt");
    // The step of the script that never came true, if one did not.
    let stuck = drive.join("stuck.txt");
    // Its log, kept next to the test's build when it fails.
    let log = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("firefox_start.log");

    let mut child = Command::new(env!("CARGO_BIN_EXE_otw-vm"))
        .arg("--run")
        .arg(program.join("firefox.exe"))
        // Its launcher process starts the browser process and exits: the
        // run goes on until the browser (and every process it started)
        // ends too (#238).
        .args(["--args", "-no-remote -profile C:\\profile file:///C:/one.html"])
        .env("OTW_DRIVE_C", &drive)
        .env("OTW_HOST_CLIPBOARD", "0")
        .env("OTW_STUB_MISSING", "1")
        .env("OTW_STUB_REPORT", &report)
        .env("OTW_ENV_MOZ_CRASHREPORTER_DISABLE", "1")
        .env("OTW_INPUT", script())
        .env("OTW_INPUT_FAIL_FAST", "1")
        .env("OTW_INPUT_FAIL_FILE", &stuck)
        .env_remove("OTW_IDLE_EXIT")
        // The pages' titles.
        .env("OTW_TRACE_TITLES", "1")
        // GetProcAddress misses go to the log (`LOOKED_UP`).
        .env("OTW_TRACE_MODULES", "1")
        // Which processes start and how they end; where each thread
        // starts, and whether the code there was detoured (#115).
        .env("OTW_TRACE_THREADS", "1")
        .stdout(Stdio::null())
        .stderr(fs::File::create(&log).unwrap())
        .spawn()
        .expect("otw-vm starts");
    let started = Instant::now();
    let mut ended = None;
    while started.elapsed() < LIMIT && ended.is_none() && !stuck.exists() {
        ended = child.try_wait().unwrap();
        std::thread::sleep(Duration::from_secs(1));
    }
    let _ = child.kill();
    let _ = child.wait();

    let lines = fs::read_to_string(&report).unwrap_or_default();
    eprintln!("ran for {:?}; stubbed:\n{lines}", started.elapsed());
    let step = fs::read_to_string(&stuck).ok();
    let _ = fs::remove_dir_all(&drive);
    // (Not all of what Firefox writes to the log is UTF-8.)
    let trace = String::from_utf8_lossy(&fs::read(&log).unwrap_or_default()).into_owned();
    let log = log.display();
    // A crash first: it is why a step of the script never came true.
    let crash: Vec<&str> = trace.lines().filter(|line| line.contains("[eh] unhandled exception")).collect();
    assert!(crash.is_empty(), "a process of Firefox's crashed: {crash:#?}; see {log}");
    assert_eq!(step, None, "Firefox did not get to this step of the script; see {log}");
    assert!(ended.is_some_and(|status| status.success()), "otw-vm: {ended:?} after {:?}; see {log}", started.elapsed());
    let processes = firefox::processes(&trace);
    let badly: Vec<_> = processes.iter().filter(|p| !firefox::ended_well(p)).collect();
    assert!(badly.is_empty(), "processes that did not end well: {badly:#?}; see {log}");
    // The launcher's child is the browser; a GPU process is what a user's
    // Firefox has and the old prefs did not.
    for kind in ["firefox.exe", "firefox.exe gpu", "firefox.exe tab"] {
        assert!(processes.iter().any(|p| p.kind == kind), "no {kind} process: {processes:#?}; see {log}");
    }
    assert!(trace.contains("One-ready reduced-motion=false"), "Firefox was told to reduce motion; see {log}");
    stubs::check(lines.lines().filter_map(|line| line.rsplit(' ').next()));
    // Functions Firefox looks up with GetProcAddress at start and takes a
    // fallback for when they are missing (#108): all found.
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

/// The profile leaves Firefox's processes, drawing, sandbox and motion
/// alone (#2966).
#[test]
fn the_profile_only_keeps_firefox_offline_and_quiet() {
    let names: Vec<&str> = firefox::USER_JS
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix("user_pref(\"")?.split('"').next())
        .collect();
    assert!(names.contains(&"network.proxy.type") && names.contains(&"app.update.auto"), "{names:?}");
    const NOT_OURS: &[&str] = &[
        "browser.launcherProcess.", "browser.tabs.remote.", "dom.ipc.", "fission.", "general.smoothScroll", "gfx.", "layers.",
        "media.gpu-process", "media.rdd-process", "media.utility-process", "network.process.", "security.sandbox.",
        "toolkit.cosmeticAnimations.", "ui.", "webgl.",
    ];
    let changed: Vec<_> = names.iter().filter(|name| NOT_OURS.iter().any(|prefix| name.starts_with(prefix))).collect();
    assert!(changed.is_empty(), "{changed:?}");
}

/// The program folder's copy has everything but OTW's old prefs.
#[test]
fn the_copy_of_firefox_leaves_the_old_prefs_out() {
    let dir = test_dir::TestDir::new("firefox-copy");
    let (from, to) = (dir.join("from"), dir.join("to"));
    fs::create_dir_all(from.join("defaults/pref")).unwrap();
    for file in ["firefox.exe", "otw.js", "defaults/pref/channel-prefs.js", firefox::OLD_PREFS] {
        fs::write(from.join(file), file).unwrap();
    }
    firefox::copy_program(&from, &to);
    for file in ["firefox.exe", "otw.js", "defaults/pref/channel-prefs.js"] {
        assert_eq!(fs::read_to_string(to.join(file)).unwrap(), file);
    }
    assert!(!to.join(firefox::OLD_PREFS).exists());
    assert!(from.join(firefox::OLD_PREFS).exists(), "the folder itself stays as it is");
}

/// How each process ended, from a run's log.
#[test]
fn a_runs_log_says_how_each_process_ended() {
    let log = "\
[process] firefox.exe starts as process 0x20 alongside 0x10: \"C:\\Program Files\\Mozilla Firefox\\firefox.exe\" -no-remote file:///C:/one.html
[process] firefox.exe starts as process 0x30 alongside 0x20: \"C:\\Program Files\\Mozilla Firefox\\firefox.exe\" -contentproc -appDir \"C:\\x\" - 1 gpu
[process] firefox.exe starts as process 0x40 alongside 0x20: \"C:\\Program Files\\Mozilla Firefox\\firefox.exe\" -contentproc -isForBrowser - 2 tab
[process] firefox.exe starts as process 0x50 alongside 0x20: \"C:\\Program Files\\Mozilla Firefox\\firefox.exe\" -contentproc -isForBrowser - 3 tab
a program's own words [process] firefox.exe (process 0x40) exited with 0xc0000005
[process] firefox.exe (process 0x30) exited with 0x1
[process] firefox.exe (process 0x20) exited with 0x0
";
    let processes = firefox::processes(log);
    let seen: Vec<_> = processes.iter().map(|p| (p.kind.as_str(), p.exit, firefox::ended_well(p))).collect();
    assert_eq!(
        seen,
        [
            ("firefox.exe", Some(0), true),
            ("firefox.exe gpu", Some(1), true),
            ("firefox.exe tab", Some(0xC000_0005), false),
            ("firefox.exe tab", None, false),
        ]
    );
    let browser = firefox::Process { id: "0x20".into(), kind: "firefox.exe".into(), exit: Some(1) };
    assert!(!firefox::ended_well(&browser), "only the processes the browser stops may end with 1");
}
