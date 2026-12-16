//! The Visual C++ 2015-2022 Redistributable (x64) installs, is found
//! installed, and goes again.
//!
//! `vc_redist.x64.exe` is a WiX Burn bundle: a 32-bit engine that copies
//! itself to a clean folder and runs from there (handing the copy its own
//! file as an inherited handle), unpacks its user interface (WiX's
//! standard bootstrapper application, which reads its theme with MSXML and
//! shows its logo with GDI+), starts an elevated copy of itself (the user
//! agrees through User Account Control) that it talks to through named
//! pipes, extracts its payload with CABINET.DLL's FDI, checks it with
//! CryptoAPI's SHA-1, and has Windows Installer install two packages
//! (MSI.DLL, with its own user interface handler). OTW's Windows Installer
//! puts the runtime DLLs in the system folder and writes the registry
//! keys programs look for (`...\VC\Runtimes\x64`), and registers the
//! products, so that a second run finds them installed and `/uninstall`
//! takes them away.
//!
//! The installer is not distributed with OTW. Put `vc_redist.x64.exe`
//! (from https://aka.ms/vs/17/release/vc_redist.x64.exe) in the
//! repository root or in `binaries/apps/` to run this test.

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

/// Run the installer with `arguments`; its exit code.
fn run(arguments: &str) -> u32 {
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let command = format!("\"C:\\{NAME}\" {arguments}");
    let vm = Vm::from_drive(format!("C:\\{NAME}").as_bytes(), command.as_bytes(), shared).unwrap();
    vm.run().expect("the installer exits cleanly").exit_code
}

/// Whether `path` is the bundle's own log (`dd_vcredist_amd64_<time>.log`),
/// not one of its packages' (`..._000_vcRuntimeMinimum_x64.log`). Only the
/// file's name counts: the folder may have underscores of its own (the
/// Mac's temporary folder, `/var/folders/pk/k63332_j2.../T/`).
fn bundle_log(path: &Path) -> bool {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    name.starts_with("dd_vcredist_amd64_") && name.matches('_').count() == 3
}

#[test]
fn the_bundle_log_is_found_in_a_folder_with_underscores() {
    let temp = Path::new("/var/folders/pk/k63332_j2wl3qszb1g3bf1ph0000gp/T/otw-vcredist-1/Users/admin/AppData/Local/Temp");
    assert!(bundle_log(&temp.join("dd_vcredist_amd64_20261211211159.log")));
    assert!(!bundle_log(&temp.join("dd_vcredist_amd64_20261211211158_000_vcRuntimeMinimum_x64.log")));
    assert!(!bundle_log(&temp.join("other_20261211211159.log")));
}

/// Burn's log of the last run.
fn last_log(drive: &Path) -> String {
    let mut logs: Vec<PathBuf> = [drive.join("TEMP"), drive.join("Users/admin/AppData/Local/Temp")]
        .iter()
        .filter_map(|dir| fs::read_dir(dir).ok())
        .flat_map(|entries| entries.flatten())
        .map(|e| e.path())
        .filter(|p| bundle_log(p))
        .collect();
    logs.sort_by_key(|p| p.file_name().map(|n| n.to_owned()));
    logs.last().map(|p| String::from_utf8_lossy(&fs::read(p).unwrap()).into_owned()).unwrap_or_default()
}

const RUNTIME: [&str; 6] = ["vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll", "msvcp140_1.dll", "msvcp140_2.dll", "concrt140.dll"];

#[test]
#[ignore = "runs a real installer; `make test-real`"]
fn vcredist_installs_is_found_installed_and_uninstalls() {
    let Some(setup) = installer() else {
        return;
    };
    // Functions OTW lacks: stubbed, as on bare metal, and checked (#88).
    let _stubs = stubs::Watch::start();
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(600));
        eprintln!("the installer did not finish in 10 minutes");
        std::process::exit(1);
    });
    let drive = std::env::temp_dir().join(format!("otw-vcredist-{}", std::process::id()));
    let _ = fs::remove_dir_all(&drive);
    fs::create_dir_all(&drive).unwrap();
    accounts(&drive);
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_IDLE_EXIT", "40");
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    // An administrator, unelevated, who agrees when asked to elevate.
    std::env::set_var("OTW_USER", "admin");
    std::env::set_var("OTW_UNELEVATED", "1");
    std::env::set_var("OTW_ELEVATE", "yes");
    fs::copy(&setup, drive.join(NAME)).unwrap();

    assert_eq!(run("/install /quiet /norestart"), 0, "{}", last_log(&drive));
    let system = drive.join("WINDOWS/SYSTEM");
    for dll in RUNTIME {
        let bytes = fs::read(system.join(dll)).unwrap_or_else(|_| panic!("{dll} was not installed"));
        let image = otw_vm::kernel::pe::PeImage::parse(bytes).unwrap();
        assert!(image.is64, "{dll} is the x64 one");
    }
    let key = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\VisualStudio\\14.0\\VC\\Runtimes\\x64";
    let (_, installed) = otw_vm::win32::registry::query(key, "Installed").expect("the runtime's key");
    assert_eq!(installed, 1u32.to_le_bytes());
    let (_, version) = otw_vm::win32::registry::query(key, "Version").unwrap();
    assert!(String::from_utf8_lossy(&version).starts_with("v14."));
    // Both packages are registered products, the bundle is in Add or
    // Remove Programs, and the packages are cached for removal.
    let uninstall = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall";
    for product in ["{43B0D101-A022-48F4-9D04-BA404CEB1D53}", "{86AB2CC9-08BD-4643-B0F9-F82D006D72FF}"] {
        assert!(otw_vm::win32::registry::query(&format!("{uninstall}\\{product}"), "DisplayName").is_some(), "{product} is registered");
    }
    // Burn's engine is a 32-bit program: the bundle's entry is in the
    // 32-bit view, as on 64-bit Windows (#465).
    let bundles = "HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall";
    let (_, bundle) = otw_vm::win32::registry::query(&format!("{bundles}\\{{d8bbe9f9-7c5b-42c6-b715-9ee898a2e515}}"), "DisplayName").expect("the bundle is registered");
    assert!(String::from_utf8_lossy(&bundle).contains("Visual C++"));
    // Burn registers itself to go on after a restart (a RunOnce value,
    // `/burn.runonce`) and takes that away once the bundle is done: the
    // next logon (`shell::startup`) must not start the installer again
    // (#547).
    let mut users = otw_vm::win32::registry::subkeys("HKEY_USERS");
    users.push(".DEFAULT".into());
    for user in users {
        let places = otw_vm::shell::startup::Places { hkcu: format!("HKEY_USERS\\{user}"), ..Default::default() };
        let left: Vec<_> = otw_vm::shell::startup::entries(&places).into_iter().filter(|e| e.command.to_ascii_lowercase().contains("burn")).collect();
        assert!(left.is_empty(), "left for the next logon: {left:?}");
    }

    // Again: everything is there already.
    assert_eq!(run("/install /quiet /norestart"), 0);
    let log = last_log(&drive);
    assert!(log.contains("Detected package: vcRuntimeMinimum_x64, state: Present"), "{log}");

    // And away.
    assert_eq!(run("/uninstall /quiet /norestart"), 0, "{}", last_log(&drive));
    for dll in RUNTIME {
        assert!(!system.join(dll).exists(), "{dll} was removed");
    }
    assert!(otw_vm::win32::registry::query(key, "Installed").is_none());
    let _ = fs::remove_dir_all(&drive);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
