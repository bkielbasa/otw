//! The NotepadNext 0.14 installer (NSIS with the UAC and MultiUser
//! plug-ins) installs for the user alone ("For me" on its Choose Users
//! page): no elevation, into the user's AppData, its Uninstall entry under
//! the user's own key, so Settings' Apps page lists it for that user and
//! uninstalls it from there (#54).
//!
//! The installer is not distributed with OTW. Put
//! `NotepadNext-v0.14-Installer.exe` in the repository root or in
//! `binaries/apps/` to run this test.

#[path = "common/test_dir.rs"]
mod test_dir;

#[path = "common/stubs.rs"]
mod stubs;

use std::{cell::RefCell, fs, path::PathBuf, rc::Rc};

use otw_vm::{vm::{NestedLauncher, Vm}, win32::{spawn::Leftovers, SharedState}};

const NAME: &str = "NotepadNext-v0.14-Installer.exe";
/// The administrator's `HKEY_CURRENT_USER` (the first account made by
/// `Accounts::new([1, 2, 3])`).
const HKCU: &str = "HKEY_USERS\\S-1-5-21-1-2-3-1000";

fn installer() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let found = [root.join(NAME), root.join("binaries/apps").join(NAME)].into_iter().find(|path| path.is_file());
    if found.is_none() {
        eprintln!("skipping: {NAME} is not present");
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

fn run(path: &str, command_line: &str) -> u32 {
    run_then(path, command_line, Leftovers::Stop)
}

/// [`run`], with what it left running stopped or waited for
/// (`leftovers`, #762).
fn run_then(path: &str, command_line: &str, leftovers: Leftovers) -> u32 {
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let vm = Vm::from_drive(path.as_bytes(), command_line.as_bytes(), shared).unwrap();
    vm.run_then(leftovers).expect("it exits cleanly").exit_code
}

#[test]
#[ignore = "runs a real installer; `make test-real`"]
fn notepadnext_installs_for_the_user_alone_and_uninstalls_from_apps() {
    let Some(setup) = installer() else {
        return;
    };
    let _stubs = stubs::Watch::start();
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(900));
        eprintln!("the installer did not finish in 15 minutes");
        std::process::exit(1);
    });
    let drive = test_dir::TestDir::new("notepadnext-user");
    fs::create_dir_all(&drive).unwrap();
    accounts(&drive);
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_IDLE_EXIT", "3");
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    std::env::set_var("OTW_USER", "admin");
    std::env::set_var("OTW_UNELEVATED", "1");
    // Nothing should ask: a "For me" install does not elevate.
    std::env::set_var("OTW_ELEVATE", "no");
    // Next, I Agree, "For me (admin)" and Next on "Choose Users", Next on
    // "Choose Components"; Next, Install; untick "Run Notepad Next" and
    // Finish.
    const BUTTON: &str = "m 643 516; d; u";
    const FOR_ME: &str = "m 337 360; d; u";
    const RUN_BOX: &str = "m 449 332; d; u";
    let mut script = format!("t 6; {BUTTON}; t 3; {BUTTON}; t 3; {FOR_ME}; t 1; {BUTTON}; t 3; {BUTTON}; t 4; {BUTTON}; t 4; {BUTTON}");
    for _ in 0..60 {
        script.push_str(&format!("; t 5; {RUN_BOX}; t 1; {BUTTON}"));
    }
    std::env::set_var("OTW_INPUT", script);
    fs::copy(&setup, drive.join(NAME)).unwrap();
    assert_eq!(run(&format!("C:\\{NAME}"), NAME), 0);

    // Settings' Apps page lists it for the user (not for everyone).
    let apps = otw_vm::shell::apps::installed(HKCU);
    let app = apps.iter().find(|a| a.name.starts_with("Notepad Next")).unwrap_or_else(|| panic!("not listed in Apps: {apps:?}"));
    assert!(!app.machine, "{app:?}");
    let quiet = app.program.quiet.clone().expect("a quiet uninstall command");
    assert!(quiet.ends_with("/currentuser /S"), "{quiet}");
    assert!(!otw_vm::shell::apps::installed("HKEY_USERS\\.DEFAULT").iter().any(|a| a.name.starts_with("Notepad Next")), "listed for everyone");
    // Where the user's programs go: in the user's own folder.
    let location = app.location.clone().expect("InstallLocation");
    let relative = location.strip_prefix("C:\\Users\\admin\\").unwrap_or_else(|| panic!("installed outside the user's folder: {location}"));
    let install = drive.join("Users/admin").join(relative.replace('\\', "/"));
    for file in ["NotepadNext.exe", "Qt6Core.dll", "uninstall.exe"] {
        assert!(install.join(file).is_file(), "{file} was not installed in {location}");
    }
    assert!(!drive.join("Program Files/Notepad Next").exists(), "installed for everyone");

    // Settings > Apps > Uninstall (quietly): the user's own, unelevated.
    std::env::set_var("OTW_INPUT", "");
    let (program, arguments) = otw_vm::win32::assoc::split_command(&quiet);
    // NSIS's uninstaller goes on from a copy of itself in TEMP: the run
    // waits for it (#762).
    assert_eq!(run_then(&program, &format!("\"{program}\" {arguments}"), Leftovers::Wait), 0);
    let listed = || otw_vm::shell::apps::installed(HKCU).iter().any(|a| a.name.starts_with("Notepad Next"));
    for _ in 0..600 {
        if !install.join("NotepadNext.exe").exists() && !listed() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    assert!(!install.join("NotepadNext.exe").exists(), "NotepadNext.exe is still there");
    assert!(!listed(), "still listed in Apps");
    let _ = fs::remove_dir_all(&drive);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
