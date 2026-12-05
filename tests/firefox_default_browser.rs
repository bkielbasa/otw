//! Firefox registers itself as a web browser the way Settings' Default
//! apps finds browsers, and choosing it there makes links open with it
//! (#118).
//!
//! Firefox's `uninstall\helper.exe /SetAsDefaultAppUser` (what Firefox
//! runs from "Set as default browser" when it cannot write the choice
//! itself) registers Firefox for the user: its classes, its
//! `Capabilities` under `Software\Clients\StartMenuInternet` and its
//! `RegisteredApplications` entry. This test runs it in the headless
//! runner on a drive of its own, then reads that drive's registry as the
//! shell does: Firefox must be among the browsers, and choosing it must
//! leave signed choices whose command is Firefox's.
//!
//! Firefox is not distributed with OTW. Put its program folder in
//! `binaries/apps/`, or name it in `OTW_FIREFOX_DIR`, to run this test.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn firefox() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let found = std::env::var_os("OTW_FIREFOX_DIR")
        .map(PathBuf::from)
        .into_iter()
        .chain([root.join("binaries/apps/Mozilla Firefox"), root.join("Mozilla Firefox")])
        .find(|dir| dir.join("uninstall/helper.exe").is_file());
    if found.is_none() {
        eprintln!("skipping: Firefox's program folder (with uninstall\\helper.exe) is not present");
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
#[ignore = "runs Firefox's helper; `make test-real`"]
fn firefox_is_a_browser_default_apps_offers_and_chooses() {
    let Some(folder) = firefox() else {
        return;
    };
    let drive = std::env::temp_dir().join(format!("otw-firefox-default-{}", std::process::id()));
    let _ = fs::remove_dir_all(&drive);
    let program = drive.join("Program Files/Mozilla Firefox");
    copy_dir(&folder, &program);
    let log = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("firefox_default_browser.log");
    let mut child = Command::new(env!("CARGO_BIN_EXE_otw-vm"))
        .arg("--run")
        .arg(program.join("uninstall/helper.exe"))
        .args(["--args", "/SetAsDefaultAppUser"])
        .env("OTW_DRIVE_C", &drive)
        .env("OTW_HOST_CLIPBOARD", "0")
        .env("OTW_STUB_MISSING", "1")
        .stdout(Stdio::null())
        .stderr(fs::File::create(&log).unwrap())
        .spawn()
        .expect("otw-vm starts");
    let started = Instant::now();
    let mut ended = None;
    while started.elapsed() < Duration::from_secs(240) && ended.is_none() {
        ended = child.try_wait().unwrap();
        std::thread::sleep(Duration::from_millis(500));
    }
    let _ = child.kill();
    let _ = child.wait();
    assert!(ended.is_some(), "the helper did not end; see {}", log.display());

    // The registry the helper left, read as the shell reads it.
    std::env::set_var("OTW_DRIVE_C", &drive);
    let hkcu = otw_vm::win32::security::Token::legacy().hkcu().join("\\");
    let browsers = otw_vm::win32::userchoice::browsers(&hkcu);
    let names: Vec<&str> = browsers.iter().map(|b| b.name.as_str()).collect();
    eprintln!("browsers: {names:?}");
    let firefox = browsers.iter().find(|b| b.command.to_ascii_lowercase().contains("firefox.exe")).unwrap_or_else(|| panic!("Firefox among the browsers {names:?}; see {}", log.display()));
    assert!(firefox.class("http").is_some() && firefox.class(".html").is_some(), "{firefox:?}");
    otw_vm::win32::userchoice::choose_browser(&hkcu, firefox);
    for assoc in otw_vm::win32::userchoice::BROWSER {
        assert!(otw_vm::win32::userchoice::signed(&hkcu, assoc), "{assoc}");
    }
    assert_eq!(otw_vm::win32::userchoice::default_browser(&hkcu).map(|b| b.app), Some(firefox.app.clone()));
    let (opens, arguments) = otw_vm::win32::assoc::open_command("https://example.com/", "open", "", &hkcu).expect("links open");
    assert!(opens.to_ascii_lowercase().ends_with("firefox.exe"), "{opens}");
    assert!(arguments.contains("https://example.com/"), "{arguments}");
    let _ = fs::remove_dir_all(&drive);
}
