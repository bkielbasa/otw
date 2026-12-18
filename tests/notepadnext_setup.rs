//! The NotepadNext 0.14 installer (NSIS with the UAC and MultiUser
//! plug-ins) installs for all users, from an administrator's unelevated
//! session, as on Windows with User Account Control: the installer starts
//! an elevated copy of itself (ShellExecute "runas", `/UAC:<window>`),
//! which runs alongside it and talks to it through window messages to
//! its window, a section and two events the unelevated one shares with it
//! (DuplicateHandle). The elevated copy goes on with the wizard and
//! installs into Program Files, with shortcuts for every user.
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

fn installer() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let found = [root.join(NAME), root.join("binaries/apps").join(NAME)].into_iter().find(|path| path.is_file());
    if found.is_none() {
        eprintln!("skipping: {NAME} is not present");
    }
    found
}

/// A drive with an administrator, `admin`, and a standard user.
fn accounts(drive: &std::path::Path) {
    use otw_vm::win32::security::accounts::{AccountType, Accounts};
    let mut accounts = Accounts::new([1, 2, 3]);
    accounts.iterations = 3;
    accounts.create("admin", "pw", AccountType::Administrator, &[7; 16]).unwrap();
    accounts.create("bob", "pw", AccountType::Standard, &[8; 16]).unwrap();
    let sam = drive.join("WINDOWS/system32/config/SAM");
    fs::create_dir_all(sam.parent().unwrap()).unwrap();
    fs::write(sam, accounts.serialize()).unwrap();
}

#[test]
#[ignore = "runs a real installer; `make test-real`"]
fn notepadnext_installs_for_all_users_through_its_elevated_copy() {
    let Some(setup) = installer() else {
        return;
    };
    // Functions OTW lacks: stubbed, as on bare metal, and checked (#88).
    let _stubs = stubs::Watch::start();
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(900));
        eprintln!("the installer did not finish in 15 minutes");
        std::process::exit(1);
    });
    let drive = test_dir::TestDir::new("notepadnext");
    fs::create_dir_all(&drive).unwrap();
    accounts(&drive);
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_IDLE_EXIT", "3");
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    // The administrator's programs run unelevated; asked, they agree to
    // elevate.
    std::env::set_var("OTW_USER", "admin");
    std::env::set_var("OTW_UNELEVATED", "1");
    std::env::set_var("OTW_ELEVATE", "yes");
    // Next, I Agree, Next on "Choose Users" (all users: the elevated copy
    // starts and takes over the rest of the input); tick the desktop
    // shortcut on "Choose Components"; Next, Install; untick "Run Notepad
    // Next" and Finish.
    const BUTTON: &str = "m 643 516; d; u";
    const DESKTOP_SHORTCUT: &str = "m 449 340; d; u";
    const RUN_BOX: &str = "m 449 332; d; u";
    let mut script = format!("t 6; {BUTTON}; t 3; {BUTTON}; t 3; {BUTTON}; t 10; {DESKTOP_SHORTCUT}; t 1; {BUTTON}; t 4; {BUTTON}; t 4; {BUTTON}");
    for _ in 0..60 {
        script.push_str(&format!("; t 5; {RUN_BOX}; t 1; {BUTTON}"));
    }
    std::env::set_var("OTW_INPUT", script);

    fs::copy(&setup, drive.join(NAME)).unwrap();
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let vm = Vm::from_drive(format!("C:\\{NAME}").as_bytes(), NAME.as_bytes(), shared.clone()).unwrap();
    assert_eq!(vm.run().expect("setup exits cleanly").exit_code, 0);

    let install = drive.join("Program Files/Notepad Next");
    for file in ["NotepadNext.exe", "Qt6Core.dll", "Qt6Widgets.dll", "platforms/qwindows.dll", "uninstall.exe"] {
        assert!(install.join(file).is_file(), "{file} was not installed");
    }
    for shortcut in ["ProgramData/Microsoft/Windows/Start Menu/Programs/Notepad Next.lnk", "Users/Public/Desktop/Notepad Next.lnk"] {
        assert!(drive.join(shortcut).is_file(), "no shortcut {shortcut}");
    }
    // Settings' Apps page lists it machine-wide, to uninstall (#54).
    let apps = otw_vm::shell::apps::installed("HKEY_USERS\\.DEFAULT");
    let app = apps.iter().find(|a| a.name.starts_with("Notepad Next")).unwrap_or_else(|| panic!("not listed in Apps: {apps:?}"));
    assert!(app.machine && app.program.uninstall.as_deref().is_some_and(|u| u.contains("uninstall.exe")), "{app:?}");
    let quiet = app.program.quiet.clone().expect("a quiet uninstall command");
    assert!(quiet.ends_with("/allusers /S"), "{quiet}");

    // Settings > Apps > Uninstall (quietly), as an administrator: Settings
    // elevates first.
    std::env::remove_var("OTW_UNELEVATED");
    std::env::set_var("OTW_INPUT", "");
    let (program, arguments) = otw_vm::win32::assoc::split_command(&quiet);
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let vm = Vm::from_drive(program.as_bytes(), format!("\"{program}\" {arguments}").as_bytes(), shared).unwrap();
    // NSIS's uninstaller goes on from a copy of itself in TEMP: the run
    // waits for it (#762).
    assert_eq!(vm.run_then(Leftovers::Wait).expect("the uninstaller exits cleanly").exit_code, 0);
    let listed = || otw_vm::shell::apps::installed("HKEY_USERS\\.DEFAULT").iter().any(|a| a.name.starts_with("Notepad Next"));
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
