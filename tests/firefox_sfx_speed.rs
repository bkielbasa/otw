//! How long the emulated CPU takes to unpack Firefox's full installer
//! (#147).
//!
//! `Firefox Setup.exe` is a 7-Zip self-extractor: it unpacks an NSIS
//! installer (about 90 MB of LZMA) into a folder in TEMP and then starts its
//! `setup.exe`. Firefox's stub installer waits 240 s for the install it
//! started to finish, so the unpacking alone has to take well under that.
//! This test times the unpacking only: the launcher it installs notes when
//! the self-extractor asks to start `setup.exe`, and does not start it.
//!
//! The installer is not distributed with OTW: name it in
//! `OTW_FIREFOX_SETUP`, or put it in the repository root or in
//! `binaries/apps/`. `OTW_SFX_BOUND` (seconds) overrides the bound.

use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    sync::Mutex,
    time::{Duration, Instant},
};

use otw_vm::{
    vm::Vm,
    win32::{ApiContext, LaunchOptions, Launcher, LauncherSlot, SharedState},
};

const NAME: &str = "Firefox Setup.exe";

/// The bound the unpacking has to meet: the stub's 240 s, with room to
/// spare for its download, its signature check and the install itself.
const BOUND: Duration = Duration::from_secs(120);

fn installer() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let given = std::env::var_os("OTW_FIREFOX_SETUP").map(PathBuf::from);
    let found = given.into_iter().chain([root.join(NAME), root.join("binaries/apps").join(NAME)]).find(|path| path.is_file());
    if found.is_none() {
        eprintln!("skipping: {NAME} is not present");
    }
    found
}

/// When the self-extractor asked to start the program it unpacked.
/// and how many bytes its folder held then.
static STARTED: Mutex<Option<(Instant, String, u64)>> = Mutex::new(None);

/// Notes the start of `setup.exe` and refuses it.
struct Timer;

impl Launcher for Timer {
    fn start(&self, _parent: &ApiContext, path: &[u8], _command_line: &[u8], _directory: &[u8], _options: LaunchOptions) -> Result<u32, String> {
        let at = Instant::now();
        let path = String::from_utf8_lossy(path).into_owned();
        let drive = PathBuf::from(std::env::var_os("OTW_DRIVE_C").unwrap());
        let folder = path.get(3..).unwrap_or("").rsplit_once('\\').map_or("", |(dir, _)| dir).replace('\\', "/");
        let unpacked = size_of_dir(&drive.join(folder));
        STARTED.lock().unwrap().get_or_insert((at, path, unpacked));
        Err("timed: not started".into())
    }
}

fn size_of_dir(dir: &std::path::Path) -> u64 {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => size_of_dir(&entry.path()),
            _ => entry.metadata().map_or(0, |m| m.len()),
        })
        .sum()
}

#[test]
#[ignore = "unpacks Firefox's full installer on the emulated CPU (a minute or more); `make test-real`"]
fn firefox_setup_unpacks_well_within_the_stub_installers_wait() {
    let Some(setup) = installer() else {
        return;
    };
    let bound = std::env::var("OTW_SFX_BOUND").ok().and_then(|s| s.parse().ok()).map(Duration::from_secs).unwrap_or(BOUND);
    let drive = std::env::temp_dir().join(format!("otw-firefox-sfx-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&drive);
    std::fs::create_dir_all(&drive).unwrap();
    std::fs::copy(&setup, drive.join(NAME)).unwrap();
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_STUB_MISSING", "1");
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    // The self-extractor says it could not start setup.exe: answered.
    std::env::set_var("OTW_IDLE_EXIT", "10");

    let shared = Rc::new(RefCell::new(SharedState::default()));
    shared.borrow_mut().launcher = LauncherSlot(Some(Rc::new(Timer)));
    let program = format!("C:\\{NAME}");
    let begin = Instant::now();
    let vm = Vm::from_drive(program.as_bytes(), format!("\"{program}\" /S").as_bytes(), shared).unwrap();
    let _ = vm.run();
    let started = STARTED.lock().unwrap().clone();
    let _ = std::fs::remove_dir_all(&drive);
    let (at, path, unpacked) = started.expect("the self-extractor never started setup.exe");
    let took = at.duration_since(begin);
    eprintln!("unpacked {unpacked} bytes and started {path} after {took:?} (bound {bound:?})");
    assert!(path.to_ascii_lowercase().ends_with("setup.exe"), "{path}");
    assert!(unpacked > 50 << 20, "only {unpacked} bytes were unpacked");
    assert!(took < bound, "unpacking took {took:?}, more than {bound:?}");
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
