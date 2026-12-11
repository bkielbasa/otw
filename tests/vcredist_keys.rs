//! The Visual C++ 2015-2022 Redistributable's user interface driven by
//! keys alone (#134, #135): Alt+A ticks "I agree", Alt+I presses
//! "Install", and once the elevated engine has installed the runtime,
//! Alt+C presses "Close" on the "Setup Successful" page.
//!
//! WiX Burn starts an elevated copy of its engine that has a hidden
//! message window and lives as long as the user interface. The keys must
//! keep going to the window in front (the user interface), not to that
//! windowless process started later.
//!
//! The installer is not distributed with OTW. Put `vc_redist.x64.exe` in
//! the repository root or in `binaries/apps/` to run this test.

#[path = "common/stubs.rs"]
mod stubs;

use std::{cell::RefCell, fs, path::{Path, PathBuf}, rc::Rc};

use otw_vm::{vm::{NestedLauncher, Vm}, win32::SharedState};

const NAME: &str = "vc_redist.x64.exe";

fn installer() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let found = [root.join(NAME), root.join("binaries/apps").join(NAME)].into_iter().find(|path| path.is_file());
    if found.is_none() {
        eprintln!("skipping: {NAME} is not present");
    }
    found
}

fn accounts(drive: &Path) {
    use otw_vm::win32::security::accounts::{AccountType, Accounts};
    let mut accounts = Accounts::new([1, 2, 3]);
    accounts.iterations = 3;
    accounts.create("admin", "pw", AccountType::Administrator, &[7; 16]).unwrap();
    let sam = drive.join("WINDOWS/system32/config/SAM");
    fs::create_dir_all(sam.parent().unwrap()).unwrap();
    fs::write(sam, accounts.serialize()).unwrap();
}

#[test]
#[ignore = "runs a real installer; `make test-real`"]
fn vcredist_installs_and_closes_on_keys_alone() {
    let Some(setup) = installer() else {
        return;
    };
    let _stubs = stubs::Watch::start();
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(900));
        eprintln!("the installer did not end in 15 minutes: Alt+C did not reach it");
        std::process::exit(1);
    });
    let drive = std::env::temp_dir().join(format!("otw-vcredist-keys-{}", std::process::id()));
    let _ = fs::remove_dir_all(&drive);
    fs::create_dir_all(&drive).unwrap();
    accounts(&drive);
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    std::env::set_var("OTW_USER", "admin");
    std::env::set_var("OTW_UNELEVATED", "1");
    std::env::set_var("OTW_ELEVATE", "yes");
    // No end when idle: the installer ends only if Alt+C reaches it (else
    // the guard above fails the test).
    std::env::remove_var("OTW_IDLE_EXIT");
    // Alt+A, Alt+I; the install (with the elevated engine); Alt+C. Each
    // letter with the character the keyboard gives (its WM_SYSCHAR is what
    // IsDialogMessage looks the mnemonic up by).
    std::env::set_var("OTW_INPUT", "t 15; kd 0x12; k 0x41 a; ku 0x12; t 2; kd 0x12; k 0x49 i; ku 0x12; t 150; kd 0x12; k 0x43 c; ku 0x12");
    fs::copy(&setup, drive.join(NAME)).unwrap();

    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let command = format!("\"C:\\{NAME}\"");
    let vm = Vm::from_drive(format!("C:\\{NAME}").as_bytes(), command.as_bytes(), shared.clone()).unwrap();
    let code = vm.run().expect("the installer exits cleanly").exit_code;
    assert!(drive.join("WINDOWS/SYSTEM/msvcp140.dll").is_file(), "Alt+A and Alt+I installed the runtime");
    assert_eq!(code, 0);
    let _ = fs::remove_dir_all(&drive);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
