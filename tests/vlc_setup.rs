//! VLC media player 3.0.24 (64-bit; `VideoLAN.VLC` in the App Center)
//! installs silently with its NSIS installer (`/S`, for all users, run
//! elevated as its manifest asks), and vlc.exe, started from
//! where it was installed, shows its main window. A script host drives
//! its ActiveX control through IDispatch, reads vlc.exe's icons and draws
//! one through an OLE picture.
//!
//! The installer is not distributed with OTW. Put `vlc-3.0.24-win64.exe`
//! (from download.videolan.org, SHA-256 D711E1E1...2FF3 as in the winget
//! catalog) in the repository root or in `binaries/apps/` to run this test.

#[path = "common/stubs.rs"]
mod stubs;

use std::{
    cell::RefCell,
    fs,
    path::PathBuf,
    process::{Command, Stdio},
    rc::Rc,
    time::{Duration, Instant},
};

use otw_vm::{vm::{NestedLauncher, Vm}, win32::SharedState};

const SETUP: &str = "vlc-3.0.24-win64.exe";

fn find(name: &str) -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("OTW_VLC_SETUP").map(PathBuf::from).filter(|path| path.is_file()) {
        return Some(path);
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let found = [root.join(name), root.join("binaries/apps").join(name)].into_iter().find(|path| path.is_file());
    if found.is_none() {
        eprintln!("skipping: {name} is not present");
    }
    found
}

fn accounts(drive: &std::path::Path) {
    use otw_vm::win32::security::accounts::{AccountType, Accounts};
    let mut accounts = Accounts::new([1, 2, 3]);
    accounts.iterations = 3;
    accounts.create("admin", "pw", AccountType::Administrator, &[7; 16]).unwrap();
    let sam = drive.join("WINDOWS/system32/config/SAM");
    fs::create_dir_all(sam.parent().unwrap()).unwrap();
    fs::write(sam, accounts.serialize()).unwrap();
}

/// Run `path` with `command_line`: its exit code.
fn run(path: &str, command_line: &str) -> u32 {
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let vm = Vm::from_drive(path.as_bytes(), command_line.as_bytes(), shared.clone()).unwrap();
    vm.run().expect("it exits cleanly").exit_code
}

#[test]
#[ignore = "runs a real installer and VLC; `make test-real`"]
fn vlc_installs_silently_and_shows_its_main_window() {
    let Some(setup) = find(SETUP) else {
        return;
    };
    let _stubs = stubs::Watch::start();
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(1200));
        eprintln!("did not finish in 20 minutes");
        std::process::exit(1);
    });
    let drive = std::env::var_os("OTW_TEST_DRIVE")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join(format!("otw-vlc-{}", std::process::id())));
    let _ = fs::remove_dir_all(&drive);
    fs::create_dir_all(&drive).unwrap();
    accounts(&drive);
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    std::env::set_var("OTW_USER", "admin");
    fs::copy(&setup, drive.join(SETUP)).unwrap();

    std::env::set_var("OTW_IDLE_EXIT", "10");
    assert_eq!(run(&format!("C:\\{SETUP}"), &format!("{SETUP} /S")), 0, "the installer succeeds");
    let install = drive.join("Program Files/VideoLAN/VLC");
    for file in ["vlc.exe", "libvlc.dll", "libvlccore.dll", "plugins/gui/libqt_plugin.dll", "uninstall.exe"] {
        assert!(install.join(file).is_file(), "{file} was not installed");
    }
    // NSIS sets each file it extracts to the times it was packed with
    // (SetDateSave, through SetFileTime, #738): dated when VLC was built,
    // not when it was installed.
    let day_ago = std::time::SystemTime::now() - Duration::from_secs(86_400);
    for file in ["vlc.exe", "libvlc.dll"] {
        let written = fs::metadata(install.join(file)).and_then(|m| m.modified()).unwrap();
        assert!(written < day_ago, "{file} is dated {written:?}, when it was installed, not built");
    }
    // The installer ran vlc-cache-gen.exe (64-bit, linked without
    // relocations at 0x1_4000_0000: #129), which wrote the plugin cache.
    let cache = install.join("plugins/plugins.dat");
    assert!(cache.is_file(), "vlc-cache-gen.exe did not write plugins\\plugins.dat");
    assert!(fs::metadata(&cache).unwrap().len() > 10_000, "the plugin cache is cut short");
    // `regsvr32 /s axvlc.dll` registered VLC's ActiveX plug-in (#591):
    // its class, and its type library (LoadTypeLibEx with
    // REGKIND_REGISTER: before, a stub left axvlc a garbage ITypeLib to
    // release, and regsvr32 stopped working).
    let classes = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes";
    let string = |path: &str, value: &str| {
        otw_vm::win32::registry::query(path, value).map(|(_, data)| String::from_utf8_lossy(data.strip_suffix(&[0]).unwrap_or(&data)).into_owned())
    };
    let server = string(&format!("{classes}\\CLSID\\{{9BE31822-FDAD-461B-AD51-BE1D1C159921}}\\InprocServer32"), "");
    assert!(server.as_deref().is_some_and(|dll| dll.to_ascii_lowercase().ends_with("videolan\\vlc\\axvlc.dll")), "VLCPlugin2's class: {server:?}");
    let typelib = format!("{classes}\\TypeLib\\{{DF2BBE39-40A8-433B-A279-073F48DA94B6}}\\1.0");
    assert_eq!(string(&typelib, "").as_deref(), Some("VideoLAN VLC ActiveX Plugin"), "axvlc's type library is registered");
    assert!(string(&format!("{typelib}\\409\\win64"), "").is_some_and(|dll| dll.to_ascii_lowercase().ends_with("axvlc.dll")));
    // IVLCControl2, a dual interface: the universal marshaler.
    let control = format!("{classes}\\Interface\\{{2D719729-5333-406C-BF12-8DE787FD65E3}}");
    assert_eq!(string(&format!("{control}\\ProxyStubClsid32"), "").as_deref(), Some("{00020424-0000-0000-C000-000000000046}"));
    assert_eq!(string(&format!("{control}\\TypeLib"), "").as_deref(), Some("{DF2BBE39-40A8-433B-A279-073F48DA94B6}"));

    // VLC, in the headless runner (`otw-vm --run`, as Firefox's test does,
    // so that the script's `q` ends it). Its Qt interface runs on a thread
    // of its own, off the CPU until its messages come, while the first
    // thread waits for it. After a minute the first-start dialog ("Privacy
    // and Network Access Policy") is shown over the main window: Continue
    // is clicked (Qt takes the click only when its WH_GETMESSAGE hook is
    // called), then the windows are listed and OTW ends.
    let report = drive.join("stubs.txt");
    let log = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("vlc_setup.log");
    let shot = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("vlc_setup.ppm");
    let mut child = Command::new(env!("CARGO_BIN_EXE_otw-vm"))
        .arg("--run")
        .arg(install.join("vlc.exe"))
        .env("OTW_DRIVE_C", &drive)
        .env("OTW_HOST_CLIPBOARD", "0")
        .env("OTW_USER", "admin")
        .env("OTW_STUB_MISSING", "1")
        .env("OTW_STUB_REPORT", &report)
        .env("OTW_DEBUG_WINDOWS", "1")
        .env("OTW_INPUT", format!("t 60; m 462 385; t 1; d; t 1; u; t 10; s {}; q", shot.display()))
        .env_remove("OTW_IDLE_EXIT")
        .stdout(Stdio::null())
        .stderr(fs::File::create(&log).unwrap())
        .spawn()
        .expect("otw-vm starts");
    let started = Instant::now();
    let mut ended = None;
    while started.elapsed() < Duration::from_secs(600) && ended.is_none() {
        ended = child.try_wait().unwrap();
        std::thread::sleep(Duration::from_secs(1));
    }
    let _ = child.kill();
    let _ = child.wait();
    let trace = fs::read_to_string(&log).unwrap_or_default();
    let stubbed = fs::read_to_string(&report).unwrap_or_default();

    // Again with each thread on a host thread and CPU of its own
    // (OTW_PARALLEL_THREADS=1): the Qt thread, waiting for its messages on
    // its own CPU while the first thread waits for it, plays the script
    // (#139: nothing did, and the run never ended).
    let parallel_log = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("vlc_setup_parallel.log");
    let parallel_shot = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("vlc_setup_parallel.ppm");
    let mut child = Command::new(env!("CARGO_BIN_EXE_otw-vm"))
        .arg("--run")
        .arg(install.join("vlc.exe"))
        .env("OTW_DRIVE_C", &drive)
        .env("OTW_HOST_CLIPBOARD", "0")
        .env("OTW_USER", "admin")
        .env("OTW_STUB_MISSING", "1")
        .env("OTW_DEBUG_WINDOWS", "1")
        .env("OTW_PARALLEL_THREADS", "1")
        .env("OTW_INPUT", format!("t 60; s {}; q", parallel_shot.display()))
        .env_remove("OTW_IDLE_EXIT")
        .stdout(Stdio::null())
        .stderr(fs::File::create(&parallel_log).unwrap())
        .spawn()
        .expect("otw-vm starts");
    let started = Instant::now();
    let mut parallel_ended = None;
    while started.elapsed() < Duration::from_secs(300) && parallel_ended.is_none() {
        parallel_ended = child.try_wait().unwrap();
        std::thread::sleep(Duration::from_secs(1));
    }
    let _ = child.kill();
    let _ = child.wait();
    let parallel_trace = fs::read_to_string(&parallel_log).unwrap_or_default();

    // A script host's calls into VLC's ActiveX control, and a program's
    // icons (binaries/guests/AXHOST.EXE, scripts/guests/axhost.c): it
    // creates VLCPlugin2 and asks its IDispatch for VersionInfo, audio and
    // audio.volume, which axvlc.dll answers through its type library
    // (LoadRegTypeLib with LOCALE_USER_DEFAULT, GetTypeInfoOfGuid,
    // DispGetIDsOfNames, DispInvoke: #603), puts and gets input.rate, a
    // double (in XMM1 on x64, #610), releases it (its advise holders told
    // it closed), then ExtractIconExW's vlc.exe, a file it has not loaded
    // (#523), and wraps its icon in a picture (OleCreatePictureIndirect,
    // which axvlc.dll calls for its logo too: #612) that it renders.
    fs::create_dir_all(drive.join("OTW")).unwrap();
    fs::copy(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("binaries/guests/AXHOST.EXE"), drive.join("OTW/AXHOST.EXE")).unwrap();
    let host = Command::new(env!("CARGO_BIN_EXE_otw-vm"))
        .arg("--run")
        .arg(drive.join("OTW/AXHOST.EXE"))
        .env("OTW_DRIVE_C", &drive)
        .env("OTW_HOST_CLIPBOARD", "0")
        .env("OTW_USER", "admin")
        .env_remove("OTW_STUB_MISSING")
        .env_remove("OTW_IDLE_EXIT")
        .output()
        .expect("otw-vm starts");
    let host_output = String::from_utf8_lossy(&host.stdout).into_owned();

    if std::env::var_os("OTW_TEST_DRIVE").is_none() {
        // (A drive asked for is kept, with VLC installed.)
        let _ = fs::remove_dir_all(&drive);
    }
    assert!(!trace.contains("unhandled exception"), "vlc.exe crashed; see {}", log.display());
    assert!(ended.is_some_and(|status| status.success()), "otw-vm did not end through the script ({ended:?}); see {}", log.display());
    let shown_in = |trace: &str, title: &str| {
        trace
            .lines()
            .any(|line| line.starts_with("[window]") && line.contains(&format!("title=\"{title}\"")) && line.contains("parent=0x0") && line.contains("visible=true"))
    };
    let shown = |title: &str| shown_in(&trace, title);
    assert!(shown("VLC media player"), "VLC's main window is shown; see {} and {}", log.display(), shot.display());
    assert!(!shown("Privacy and Network Access Policy"), "Continue closed the first-start dialog; see {}", shot.display());
    assert!(!parallel_trace.contains("unhandled exception"), "vlc.exe crashed with threads in parallel; see {}", parallel_log.display());
    assert!(
        parallel_ended.is_some_and(|status| status.success()),
        "with threads in parallel, otw-vm did not end through the script ({parallel_ended:?}); see {}",
        parallel_log.display()
    );
    assert!(shown_in(&parallel_trace, "VLC media player"), "with threads in parallel, VLC's main window is shown; see {}", parallel_log.display());
    for line in [
        "CoCreateInstance(VLCPlugin2, IDispatch): 0",
        "VersionInfo: 3.0.24 Vetinari",
        "audio.volume: 100",
        "input.rate: 1",
        ", put 2.5): 0",
        "input.rate after the put: 2.5",
        "GetIDsOfNames(NoSuchName): 0x80020006",
        "released: 0 left",
        "ExtractIconExW(C:\\Program Files\\VideoLAN\\VLC\\vlc.exe): 1 icons, 1 extracted",
        "large icon: 32x32",
        "small icon: 16x16",
        "OleCreatePictureIndirect(icon): 0",
        "picture: type 3, 847x847 HIMETRIC, the icon kept",
        "IPictureDisp Type: 3",
        "IPictureDisp Width: 847",
        "picture released: 0 left",
        "result: 0",
    ] {
        assert!(host_output.contains(line), "AXHOST.EXE: {line:?} not in\n{host_output}");
    }
    stubs::check(stubbed.lines().filter_map(|line| line.rsplit(' ').next()));
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
