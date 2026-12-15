//! Firefox's media-engine CDM process runs in its less privileged
//! AppContainer with what Windows gives one (#76, #396): its profile
//! folder under the user's `AppData\Local\Packages`, its `TEMP` and
//! `LOCALAPPDATA` in that folder, and the machine's registry keys read
//! through its `registryRead` capability. (Its named objects' namespace
//! is pinned by unit tests: Firefox 161's CDM process names none.) It
//! is not refused COM (it holds `lpacCom`) or a named object (#421).
//!
//! `about:support` asks every kind of process what media it can decode;
//! Firefox's parent (the sandbox broker) starts the CDM utility process
//! for it in the AppContainer `fx.sb.cdm<hash>`. The test signs in to an
//! account (Windows makes an AppContainer's folders in its user's
//! profile), runs Firefox in the headless runner (`otw-vm --run`) with
//! `about:support` for a while, stops it and checks the trace
//! (`OTW_TRACE_ACCESS`) and the drive.
//!
//! Firefox is not distributed with OTW. Put its program folder (a
//! `Mozilla Firefox` folder, win64, as an installation leaves it) in
//! `binaries/apps/`, or name it in `OTW_FIREFOX_DIR`, to run this test.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use otw_vm::win32::security::{store, AccountType, Accounts};

/// How long Firefox runs before it is stopped (the CDM process starts in
/// the first two minutes).
const RUN_FOR: Duration = Duration::from_secs(200);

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

/// The AppContainer profile folders on `drive` whose names start with
/// `prefix`.
fn packages(drive: &Path, prefix: &str) -> Vec<PathBuf> {
    fs::read_dir(drive.join("Users/Alice/AppData/Local/Packages"))
        .map(|d| d.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(prefix)).map(|e| e.path()).collect())
        .unwrap_or_default()
}

#[test]
#[ignore = "runs Firefox for a few minutes; `make test-real`"]
fn firefox_cdm_process_gets_its_app_container_profile_and_namespace() {
    let Some(folder) = firefox() else {
        return;
    };
    let drive = std::env::temp_dir().join(format!("otw-firefox-cdm-{}", std::process::id()));
    let _ = fs::remove_dir_all(&drive);
    let program = drive.join("Program Files/Mozilla Firefox");
    copy_dir(&folder, &program);
    // An account to run as, as the "Welcome to OTW" screen makes it.
    std::env::set_var("OTW_DRIVE_C", &drive);
    let mut accounts = Accounts::new([1, 2, 3]);
    accounts.create("Alice", "secret", AccountType::Administrator, b"salt").unwrap();
    store::save(&accounts).unwrap();
    fs::create_dir_all(drive.join("Users/Alice/profile")).unwrap();
    let log = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("firefox_cdm_app_container.log");

    let mut child = Command::new(env!("CARGO_BIN_EXE_otw-vm"))
        .arg("--run")
        .arg(program.join("firefox.exe"))
        .args(["--args", "-no-remote -profile C:\\Users\\Alice\\profile about:support"])
        .env("OTW_DRIVE_C", &drive)
        .env("OTW_USER", "Alice")
        // As the shell starts programs.
        .env("OTW_UNELEVATED", "1")
        .env("OTW_HOST_CLIPBOARD", "0")
        .env("OTW_STUB_MISSING", "1")
        .env("OTW_ENV_MOZ_CRASHREPORTER_DISABLE", "1")
        .env("OTW_TRACE_ACCESS", "1")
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
    let trace = fs::read_to_string(&log).unwrap_or_default();
    let cdm_folders = packages(&drive, "fx.sb.cdm");
    let keep = std::env::var_os("OTW_KEEP_DRIVE").is_some();
    if !keep {
        let _ = fs::remove_dir_all(&drive);
    }
    let lines = |what: &str| trace.lines().filter(|l| l.contains(what)).map(str::to_string).collect::<Vec<_>>();

    assert!(ended.is_none(), "otw-vm ended after {:?} ({ended:?}); see {}", started.elapsed(), log.display());
    // The broker started the CDM process in its less privileged
    // AppContainer (#76).
    let started_in = lines("started in AppContainer S-1-15-2-");
    assert!(started_in.iter().any(|l| l.contains("(less privileged)")), "no CDM process in an AppContainer; see {}", log.display());
    // Its profile folder, made when the broker registered the package,
    // in the user's profile (#396).
    assert_eq!(cdm_folders.len(), 1, "the CDM's profile folder: {cdm_folders:?}");
    // The process's TEMP and LOCALAPPDATA point into it.
    let environment = lines("AppContainer environment");
    assert!(
        environment.iter().any(|l| l.contains("\\AppData\\Local\\Packages\\fx.sb.cdm") && l.contains("\\AC\\Temp")),
        "the CDM's TEMP: {environment:#?}"
    );
    // Nothing it does in its own folder is refused.
    let denied: Vec<String> = lines("denies").into_iter().filter(|l| l.contains("in AppContainer") && l.contains("\\Packages\\")).collect();
    assert!(denied.is_empty(), "denied in its own folder: {denied:#?}");
    // It is given the registryRead capability, and reads the machine's
    // keys with it (a less privileged AppContainer is not one of ALL
    // APPLICATION PACKAGES, which the keys grant too).
    assert!(!lines("capability registryRead:").is_empty(), "no registryRead capability derived");
    let machine: Vec<String> = lines("denies HKEY_LOCAL_MACHINE").into_iter().filter(|l| l.contains("in AppContainer")).collect();
    assert!(machine.is_empty(), "the machine's keys denied: {machine:#?}");
    // It holds lpacCom: COM is not refused to it (#421).
    let com: Vec<String> = lines("no lpacCom");
    assert!(com.is_empty(), "COM refused: {com:#?}");
    // Named objects outside its own directory it opens only where its
    // package is granted (#421); Firefox's CDM opens none it is refused.
    let objects: Vec<String> = lines("denies").into_iter().filter(|l| l.contains("AppContainer S-1-15-2-") && l.contains("Global\\")).collect();
    assert!(objects.is_empty(), "named objects denied: {objects:#?}");
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
