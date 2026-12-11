//! Firefox's full installer started the way a person starts it on OTW:
//! signed in to an account (the first one, made on the "Welcome to OTW"
//! screen: an administrator, running unelevated), from the account's
//! Downloads folder, with the command line the desktop and Files give a
//! program whose name has a space.
//!
//! `tests/firefox_setup.rs` runs the installer on a drive without
//! accounts (the legacy user, `C:\TEMP`); here everything goes through the
//! account's profile: the self-extractor unpacks into
//! `C:\Users\Alice\AppData\Local\Temp` and Firefox's setup runs as the
//! account, unelevated, as the shell starts programs (were it to ask for
//! elevation, the user agrees: `OTW_ELEVATE=yes`).
//!
//! Issue #94: started as `Firefox Setup.exe` (the name unquoted, as the
//! desktop did before d1fd540), the self-extractor passed `Setup.exe` on
//! to Firefox's setup, which took it for a configuration file it could
//! not find and quit with 2 (ERROR_FILE_NOT_FOUND) at once.
//!
//! The installer is not distributed with OTW. Put `Firefox Setup.exe` (the
//! full installer, win64, from https://www.mozilla.org/firefox/all/) in the
//! repository root or in `binaries/apps/` to run this test.

#[path = "common/stubs.rs"]
mod stubs;

use std::{cell::RefCell, fs, path::PathBuf, rc::Rc};

use otw_vm::{
    vm::{NestedLauncher, Vm},
    win32::{
        security::{store, AccountType, Accounts},
        SharedState,
    },
};

const NAME: &str = "Firefox Setup.exe";

fn installer() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let found = [root.join(NAME), root.join("binaries/apps").join(NAME)].into_iter().find(|path| path.is_file());
    if found.is_none() {
        eprintln!("skipping: {NAME} is not present");
    }
    found
}

#[test]
#[ignore = "runs a real installer; `make test-real`"]
fn firefox_installs_for_a_signed_in_account_from_its_downloads() {
    let Some(setup) = installer() else {
        return;
    };
    // Functions OTW lacks: stubbed, as on bare metal, and checked (#88).
    let _stubs = stubs::Watch::start();
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(1800));
        eprintln!("the installer did not finish in 30 minutes");
        std::process::exit(1);
    });
    let drive = std::env::temp_dir().join(format!("otw-firefox-account-{}", std::process::id()));
    let _ = fs::remove_dir_all(&drive);
    fs::create_dir_all(&drive).unwrap();
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_IDLE_EXIT", "30");
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    // The shell starts programs unelevated; the user agrees when asked.
    std::env::set_var("OTW_UNELEVATED", "1");
    std::env::set_var("OTW_ELEVATE", "yes");

    // The first account, as the "Welcome to OTW" screen makes it.
    let mut accounts = Accounts::new([1, 2, 3]);
    accounts.create("Alice", "secret", AccountType::Administrator, b"salt").unwrap();
    store::save(&accounts).unwrap();
    let downloads = drive.join("Users/Alice/Downloads");
    fs::create_dir_all(&downloads).unwrap();
    fs::copy(&setup, downloads.join(NAME)).unwrap();

    let shared = Rc::new(RefCell::new(SharedState::default()));
    let token = shared.borrow().token.clone();
    assert_eq!(token.user.profile.as_deref(), Some("C:\\Users\\Alice"), "runs as the account");
    assert!(!token.elevated, "unelevated, as the shell starts it");
    NestedLauncher::new().install(&shared);
    shared.borrow_mut().current_dir = b"C:\\Users\\Alice\\Downloads".to_vec();
    // What the desktop and Files give it: the name quoted (it has a space).
    let command = otw_vm::shell::launch::command_line(NAME, "/S /InstallDirectoryPath=C:\\Firefox /MaintenanceService=false");
    assert!(command.starts_with("\"Firefox Setup.exe\" "), "{command}");
    let vm = Vm::from_drive(b"C:\\Users\\Alice\\Downloads\\Firefox Setup.exe", command.as_bytes(), shared).unwrap();
    let code = vm.run().expect("exits cleanly").exit_code;
    assert_eq!(code, 0, "Firefox Setup.exe exited with code {code}");

    for file in ["firefox.exe", "xul.dll", "omni.ja", "browser/omni.ja", "uninstall/helper.exe"] {
        assert!(drive.join("Firefox").join(file).is_file(), "{file} was not installed");
    }
    // It unpacked into the account's temporary folder, not Windows 95's.
    assert!(drive.join("Users/Alice/AppData/Local/Temp").is_dir());
    assert!(!drive.join("TEMP").exists(), "the legacy C:\\TEMP was used");
    // A shortcut on the desktop: the public one or the account's own.
    let shortcut = ["Users/Public/Desktop/Firefox.lnk", "Users/Alice/Desktop/Firefox.lnk"].iter().find(|p| drive.join(p).is_file());
    assert!(shortcut.is_some(), "no Firefox shortcut on the desktop");
    let _ = fs::remove_dir_all(&drive);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
