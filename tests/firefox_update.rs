//! Firefox's updater stages a real partial update (#148, #157), and run by
//! a standard user it handles Program Files as on Windows (#162).
//!
//! Firefox downloads an update and starts `updater.exe` to stage it: the
//! updater checks the archive's signature (CryptoAPI), copies the program
//! folder to `updated` and patches the copy there, file by file. Patching
//! xul.dll (172 MiB) needs the old file and bspatch's buffer for the patch
//! (174 MiB, uncompressed) in memory at once, more than OTW's fixed heap
//! holds (#157).
//!
//! This test gives `updater.exe` the update the way Firefox does: in a
//! patch folder (`update.mar`, `update.status` "pending") and with the
//! arguments Firefox passes, in the headless runner (`otw-vm --run`), and
//! checks that every file was patched and the update is staged
//! (`update.status` "applied"). Run unelevated, by an administrator the
//! shell started, staging falls back to an update at the next start, and
//! applying asks for elevation (agreed to) and updates the installation.
//!
//! Neither Firefox nor its update is distributed with OTW. Name Firefox
//! 161.0's program folder (win64, en-US) in `OTW_FIREFOX_DIR` (or put it in
//! `binaries/apps/`), and the partial update to 161.0.1
//! (`firefox-161.0-161.0.1.partial.mar`, from
//! archive.mozilla.org/pub/firefox/releases/161.0.1/update/win64/en-US/) in
//! `OTW_FIREFOX_UPDATE` (or `binaries/apps/`).

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const UPDATE: &str = "firefox-161.0-161.0.1.partial.mar";
/// How long the updater may take (patching xul.dll is most of it).
const LIMIT: Duration = Duration::from_secs(1500);
/// The updater's arguments as Firefox gives them: argument version, patch
/// folder, installation, folder to apply to, invocation, process to wait
/// for and, when applying, the program to start afterwards (folder, path).
/// Staging (`-1`: no process) patches a copy in `updated`; applying
/// patches the installation itself. Only with a program to start does the
/// updater check that it may write there and elevate when it may not, so
/// applying names one (pingsender.exe, which ends at once).
const STAGE: &str = r#"3 C:\updates\0 "C:\Program Files\Mozilla Firefox" "C:\Program Files\Mozilla Firefox\updated" first -1"#;
const APPLY: &str = r#"3 C:\updates\0 "C:\Program Files\Mozilla Firefox" "C:\Program Files\Mozilla Firefox" first 0 "C:\Program Files\Mozilla Firefox" "C:\Program Files\Mozilla Firefox\pingsender.exe""#;

fn found(variable: &str, names: &[PathBuf], what: &str) -> Option<PathBuf> {
    let found = std::env::var_os(variable).map(PathBuf::from).into_iter().chain(names.iter().cloned()).find(|path| path.exists());
    if found.is_none() {
        eprintln!("skipping: {what} is not present");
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

/// What one run of the updater left: whether it ended, `update.status`,
/// `update.log`, the staged `application.ini`, and the runner's log.
struct Staged {
    ended: bool,
    elapsed: Duration,
    status: String,
    update_log: String,
    staged_version: String,
    log: PathBuf,
}

/// Run `updater.exe` on the partial update as Firefox starts it: as the
/// runner's user, or (`unelevated`) as the drive's administrator started
/// by the shell, unelevated, who agrees to a UAC prompt. `None` when
/// Firefox 161.0 or its update is not present.
fn stage(tag: &str, unelevated: bool, staged: bool) -> Option<Staged> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let apps = root.join("binaries/apps");
    let folder = found("OTW_FIREFOX_DIR", &[apps.join("Mozilla Firefox")], "Firefox's program folder")?;
    let update = found("OTW_FIREFOX_UPDATE", &[apps.join(UPDATE)], "Firefox's partial update")?;
    let version = fs::read_to_string(folder.join("application.ini")).unwrap_or_default();
    if !version.lines().any(|line| line == "Version=161.0") {
        eprintln!("skipping: the update is for Firefox 161.0");
        return None;
    }
    let drive = std::env::temp_dir().join(format!("otw-firefox-update-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&drive);
    let program = drive.join("Program Files/Mozilla Firefox");
    copy_dir(&folder, &program);
    let patch = drive.join("updates/0");
    fs::create_dir_all(&patch).unwrap();
    fs::copy(&update, patch.join("update.mar")).unwrap();
    fs::write(patch.join("update.status"), "pending").unwrap();
    let log = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("firefox_update_{tag}.log"));

    let mut command = Command::new(env!("CARGO_BIN_EXE_otw-vm"));
    command
        .arg("--run")
        .arg(program.join("updater.exe"))
        .args(["--args", if staged { STAGE } else { APPLY }])
        .env("OTW_DRIVE_C", &drive)
        .env("OTW_HOST_CLIPBOARD", "0")
        .env("OTW_STUB_MISSING", "1")
        .env_remove("OTW_USER")
        .env_remove("OTW_UNELEVATED")
        .env_remove("OTW_ELEVATE");
    if unelevated {
        accounts(&drive);
        command.env("OTW_USER", "admin").env("OTW_UNELEVATED", "1").env("OTW_ELEVATE", "yes");
    }
    let mut child = command.stdout(Stdio::null()).stderr(fs::File::create(&log).unwrap()).spawn().expect("otw-vm starts");
    let started = Instant::now();
    let mut ended = None;
    while started.elapsed() < LIMIT && ended.is_none() {
        ended = child.try_wait().unwrap();
        std::thread::sleep(Duration::from_secs(1));
    }
    let _ = child.kill();
    let _ = child.wait();

    let staged = Staged {
        ended: ended.is_some(),
        elapsed: started.elapsed(),
        status: fs::read_to_string(patch.join("update.status")).unwrap_or_default(),
        update_log: fs::read_to_string(patch.join("update.log")).unwrap_or_default(),
        staged_version: fs::read_to_string(program.join(if staged { "updated/application.ini" } else { "application.ini" })).unwrap_or_default(),
        log,
    };
    let _ = fs::remove_dir_all(&drive);
    Some(staged)
}

/// One administrator on the drive (the runner's user with `OTW_USER`).
fn accounts(drive: &Path) {
    use otw_vm::win32::security::accounts::{AccountType, Accounts};
    let mut accounts = Accounts::new([1, 2, 3]);
    accounts.iterations = 3;
    accounts.create("admin", "pw", AccountType::Administrator, &[7; 16]).unwrap();
    let sam = drive.join("WINDOWS/system32/config/SAM");
    fs::create_dir_all(sam.parent().unwrap()).unwrap();
    fs::write(sam, accounts.serialize()).unwrap();
}

/// Every prepared patch was executed and finished, and 161.0.1 is staged.
fn check_applied(run: &Staged) {
    let update_log = &run.update_log;
    let tail: Vec<&str> = update_log.lines().rev().take(20).collect();
    assert!(run.ended, "the updater ran for {:?}; see {}", run.elapsed, run.log.display());
    assert_eq!(run.status.trim(), "applied", "update.log ends:\n{}", tail.into_iter().rev().collect::<Vec<_>>().join("\n"));
    let patched: Vec<&str> = update_log.lines().filter_map(|line| Some(line.split_once("EXECUTE PATCH ")?.1)).collect();
    let prepared: Vec<&str> = update_log.lines().filter_map(|line| Some(line.split_once("PREPARE PATCH ")?.1)).collect();
    assert!(patched.contains(&"xul.dll"), "patched: {patched:?}");
    assert_eq!(patched, prepared);
    let mut finished: Vec<&str> = update_log.lines().filter_map(|line| Some(line.split_once("FINISH PATCH ")?.1)).collect();
    let mut all = patched.clone();
    finished.sort_unstable();
    all.sort_unstable();
    assert_eq!(finished, all);
    assert!(update_log.contains("succeeded"), "{update_log}");
    assert!(run.staged_version.lines().any(|line| line == "Version=161.0.1"), "staged application.ini:\n{}", run.staged_version);
}

#[test]
#[ignore = "patches Firefox for several minutes; `make test-real`"]
fn firefox_updater_stages_a_partial_update() {
    if let Some(run) = stage("elevated", false, true) {
        check_applied(&run);
    }
}

/// #162: unelevated, the updater first removes a stale lock file in
/// Program Files that is not there. Windows says ENOENT, and the updater
/// goes on to open the lock file, which it may not: staging then falls
/// back to an update at the next start (`failed: 43`), as on Windows. OTW
/// said EACCES, and the updater stopped at once: "Update already in
/// progress", `failed: 44`.
#[test]
#[ignore = "runs Firefox's updater; `make test-real`"]
fn firefox_updater_staging_unelevated_falls_back_as_on_windows() {
    let Some(run) = stage("unelevated-staging", true, true) else {
        return;
    };
    let log = &run.update_log;
    assert!(run.ended, "the updater ran for {:?}; see {}", run.elapsed, run.log.display());
    assert!(!log.contains("Update already in progress"), "{log}");
    assert!(log.contains("Can't open lock file - seems like we need elevation"), "{log}");
    assert!(log.contains("Falling back to non-staged updates"), "{log}");
    assert_eq!(run.status.trim(), "failed: 43", "{log}");
}

/// Applying the update (at Firefox's next start) unelevated: the updater
/// finds it may not write in Program Files and starts its elevated copy
/// (`runas`: a UAC prompt, agreed to), which patches the installation.
#[test]
#[ignore = "patches Firefox for several minutes; `make test-real`"]
fn firefox_updater_applying_unelevated_asks_for_elevation_and_updates() {
    let Some(run) = stage("unelevated-apply", true, false) else {
        return;
    };
    let runner = fs::read_to_string(&run.log).unwrap_or_default();
    let log = &run.update_log;
    assert!(!log.contains("Update already in progress"), "{log}");
    assert!(runner.contains("agreed (OTW_ELEVATE)"), "no elevation asked for; see {}; update.log:\n{log}", run.log.display());
    assert!(run.ended, "the updater ran for {:?}; see {}", run.elapsed, run.log.display());
    assert_eq!(run.status.trim(), "succeeded", "update.log:\n{log}");
    assert!(run.staged_version.lines().any(|line| line == "Version=161.0.1"), "application.ini:\n{}", run.staged_version);
}
