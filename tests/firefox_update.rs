//! Firefox's updater stages a real partial update (#148, #157).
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
//! (`update.status` "applied").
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

#[test]
#[ignore = "patches Firefox for several minutes; `make test-real`"]
fn firefox_updater_stages_a_partial_update() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let apps = root.join("binaries/apps");
    let Some(folder) = found("OTW_FIREFOX_DIR", &[apps.join("Mozilla Firefox")], "Firefox's program folder") else {
        return;
    };
    let Some(update) = found("OTW_FIREFOX_UPDATE", &[apps.join(UPDATE)], "Firefox's partial update") else {
        return;
    };
    let version = fs::read_to_string(folder.join("application.ini")).unwrap_or_default();
    if !version.lines().any(|line| line == "Version=161.0") {
        eprintln!("skipping: the update is for Firefox 161.0");
        return;
    }
    let drive = std::env::temp_dir().join(format!("otw-firefox-update-{}", std::process::id()));
    let _ = fs::remove_dir_all(&drive);
    let program = drive.join("Program Files/Mozilla Firefox");
    copy_dir(&folder, &program);
    let patch = drive.join("updates/0");
    fs::create_dir_all(&patch).unwrap();
    fs::copy(&update, patch.join("update.mar")).unwrap();
    fs::write(patch.join("update.status"), "pending").unwrap();
    let log = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("firefox_update.log");

    let mut child = Command::new(env!("CARGO_BIN_EXE_otw-vm"))
        .arg("--run")
        .arg(program.join("updater.exe"))
        // As Firefox stages an update: protocol 3, the patch folder, the
        // installation, where the patched copy goes, its first invocation, and
        // -1 for "stage, wait for no process".
        .args(["--args", r#"3 C:\updates\0 "C:\Program Files\Mozilla Firefox" "C:\Program Files\Mozilla Firefox\updated" first -1"#])
        .env("OTW_DRIVE_C", &drive)
        .env("OTW_HOST_CLIPBOARD", "0")
        .env("OTW_STUB_MISSING", "1")
        .stdout(Stdio::null())
        .stderr(fs::File::create(&log).unwrap())
        .spawn()
        .expect("otw-vm starts");
    let started = Instant::now();
    let mut ended = None;
    while started.elapsed() < LIMIT && ended.is_none() {
        ended = child.try_wait().unwrap();
        std::thread::sleep(Duration::from_secs(1));
    }
    let _ = child.kill();
    let _ = child.wait();

    let status = fs::read_to_string(patch.join("update.status")).unwrap_or_default();
    let update_log = fs::read_to_string(patch.join("update.log")).unwrap_or_default();
    let staged = program.join("updated/application.ini");
    let staged_version = fs::read_to_string(&staged).unwrap_or_default();
    let _ = fs::remove_dir_all(&drive);
    let tail: Vec<&str> = update_log.lines().rev().take(20).collect();
    assert!(ended.is_some(), "the updater ran for {:?}; see {}", started.elapsed(), log.display());
    assert_eq!(status.trim(), "applied", "update.log ends:\n{}", tail.into_iter().rev().collect::<Vec<_>>().join("\n"));
    // Every file the update patches was patched, xul.dll among them.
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
    assert!(staged_version.lines().any(|line| line == "Version=161.0.1"), "staged application.ini:\n{staged_version}");
}
