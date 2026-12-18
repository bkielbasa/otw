//! NotepadNext installed for its real-program tests (#35, #434):
//! Microsoft's VC++ runtime, then NotepadNext's installer, clicked
//! through as a user does.
//!
//! Include it with `#[path = "common/notepadnext.rs"] mod notepadnext;`.

#![allow(dead_code)]

#[path = "test_dir.rs"]
pub mod test_dir;

use std::{cell::RefCell, fs, path::PathBuf, rc::Rc};

use otw_vm::{vm::{NestedLauncher, Vm}, win32::SharedState};

const REDIST: &str = "vc_redist.x64.exe";
const SETUP: &str = "NotepadNext-v0.14-Installer.exe";
pub const PROGRAM: &str = "C:\\Program Files\\Notepad Next\\NotepadNext.exe";

fn find(name: &str) -> Option<PathBuf> {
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

pub fn run(path: &str, command_line: &str, input: &str) -> u32 {
    std::env::set_var("OTW_INPUT", input);
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let vm = Vm::from_drive(path.as_bytes(), command_line.as_bytes(), shared).unwrap();
    vm.run().expect("it exits cleanly").exit_code
}

/// Drive C: with the runtime and NotepadNext installed (as the user does,
/// unelevated, agreeing to elevate the installers), the settings both
/// tests run with, and whether it is kept between runs
/// (OTW_NOTEPADNEXT_DRIVE). None when the installers are missing.
pub fn installed(name: &str) -> Option<(test_dir::TestDir, bool)> {
    let (Some(redist), Some(setup)) = (find(REDIST), find(SETUP)) else {
        return None;
    };
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(1200));
        eprintln!("did not finish in 20 minutes");
        std::process::exit(1);
    });
    // OTW_NOTEPADNEXT_DRIVE: a drive kept between runs (installed once).
    let kept = std::env::var_os("OTW_NOTEPADNEXT_DRIVE").map(PathBuf::from);
    let drive = test_dir::TestDir::users_or_new(kept.clone(), &format!("notepadnext-{name}"));
    if kept.is_none() {
        let _ = fs::remove_dir_all(&drive);
    }
    fs::create_dir_all(&drive).unwrap();
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    std::env::set_var("OTW_USER", "admin");
    std::env::set_var("OTW_UNELEVATED", "1");
    std::env::set_var("OTW_ELEVATE", "yes");
    std::env::set_var("OTW_ENV_QT_QPA_PLATFORM", "windows:fontengine=directwrite");
    if !drive.join("Program Files/Notepad Next/NotepadNext.exe").is_file() {
        accounts(&drive);
        fs::copy(&redist, drive.join(REDIST)).unwrap();
        fs::copy(&setup, drive.join(SETUP)).unwrap();
        std::env::set_var("OTW_IDLE_EXIT", "40");
        assert_eq!(run(&format!("C:\\{REDIST}"), &format!("{REDIST} /install /quiet /norestart"), ""), 0);
        // As tests/notepadnext_runtime.rs clicks through the wizard.
        std::env::set_var("OTW_IDLE_EXIT", "3");
        const BUTTON: &str = "m 643 516; d; u";
        const RUN_BOX: &str = "m 449 332; d; u";
        let script = format!("t 6; {BUTTON}; t 3; {BUTTON}; t 3; {BUTTON}; t 10; {BUTTON}; t 4; {BUTTON}; t 120; {RUN_BOX}; t 1; {BUTTON}");
        assert_eq!(run(&format!("C:\\{SETUP}"), SETUP, &script), 0);
        assert!(drive.join("Program Files/Notepad Next/NotepadNext.exe").is_file());
    }
    std::env::remove_var("OTW_IDLE_EXIT");
    Some((drive, kept.is_some()))
}

