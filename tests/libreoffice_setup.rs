//! LibreOffice's installer (the official Windows x86_64 MSI) installs
//! through Windows Installer, from an administrator's unelevated session,
//! as a user does it (#482): `msiexec /i` on the package, the user agrees
//! to elevate (User Account Control), a progress window shows the install
//! going, and a message box says it is done.
//!
//! The package keeps its 6000 files in one cabinet folder that unpacks to
//! 1.5 GB: it is unpacked a block at a time, each file written as it is
//! complete, and the package is cached without its cabinet.
//!
//! The installer is not distributed with OTW. Put
//! `LibreOffice_26.8.3_Win_x86-64.msi` (from
//! https://download.documentfoundation.org/libreoffice/stable/26.8.3/win/x86_64/)
//! in the repository root or in `binaries/apps/` to run this test.

#[path = "common/stubs.rs"]
mod stubs;

use std::{cell::RefCell, fs, path::PathBuf, rc::Rc};

use otw_vm::{vm::{NestedLauncher, Vm}, win32::SharedState};

const NAME: &str = "LibreOffice_26.8.3_Win_x86-64.msi";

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

#[test]
#[ignore = "runs a real installer; `make test-real`"]
fn libreoffice_installs_through_msiexec_after_the_user_agrees_to_elevate() {
    let Some(setup) = installer() else {
        return;
    };
    let _stubs = stubs::Watch::start();
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(1200));
        eprintln!("the installer did not finish in 20 minutes");
        std::process::exit(1);
    });
    // OTW_LIBREOFFICE_DRIVE keeps the installed drive there (to start
    // LibreOffice from it afterwards).
    let keep = std::env::var_os("OTW_LIBREOFFICE_DRIVE").map(PathBuf::from);
    let drive = keep.clone().unwrap_or_else(|| std::env::temp_dir().join(format!("otw-libreoffice-{}", std::process::id())));
    let _ = fs::remove_dir_all(&drive);
    fs::create_dir_all(&drive).unwrap();
    accounts(&drive);
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_IDLE_EXIT", "30");
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    std::env::set_var("OTW_USER", "admin");
    std::env::set_var("OTW_UNELEVATED", "1");
    std::env::set_var("OTW_ELEVATE", "yes");
    // The message box at the end: Enter closes it.
    let mut script = String::from("t 5");
    for _ in 0..400 {
        script.push_str("; t 3; k 13");
    }
    std::env::set_var("OTW_INPUT", script);
    fs::copy(&setup, drive.join(NAME)).unwrap();

    let started = std::time::Instant::now();
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let command = format!("msiexec /i \"C:\\{NAME}\"");
    let vm = Vm::from_drive(b"C:\\WINDOWS\\SYSTEM\\msiexec.exe", command.as_bytes(), shared).unwrap();
    let code = vm.run().expect("msiexec exits cleanly").exit_code;
    eprintln!("msiexec returned {code} after {:?}", started.elapsed());
    assert_eq!(code, 0);

    let program = drive.join("Program Files/LibreOffice/program");
    for file in ["soffice.exe", "soffice.bin", "swriter.exe", "mergedlo.dll", "bootstrap.ini"] {
        assert!(program.join(file).is_file(), "{file} was not installed");
    }
    // The whole of mergedlo.dll, from the one cabinet folder the package's
    // files are in.
    assert!(fs::metadata(program.join("mergedlo.dll")).unwrap().len() > 50 << 20);
    // The Visual C++ runtime, both of them, from the last third of the
    // 1.5 GB cabinet folder, where LZX translates no CALLs (#482): their
    // export tables are whole.
    for dir in ["WINDOWS/SYSTEM", "WINDOWS/SysWOW64"] {
        let path = drive.join(dir).join("msvcp140.dll");
        let bytes = fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        if let Err(e) = otw_vm::kernel::pe::PeImage::parse(bytes) {
            panic!("{}: {e}", path.display());
        }
    }
    // Cached without its cabinet, as Windows Installer caches it.
    let cached: Vec<u64> = fs::read_dir(drive.join("WINDOWS/Installer")).unwrap().flatten().map(|e| e.metadata().unwrap().len()).collect();
    assert!(cached.len() == 1 && cached[0] < 50 << 20, "the cached package: {cached:?}");
    let apps = otw_vm::shell::apps::installed("HKEY_USERS\\.DEFAULT");
    assert!(apps.iter().any(|a| a.name.starts_with("LibreOffice")), "not listed in Apps: {apps:?}");
    if keep.is_none() {
        let _ = fs::remove_dir_all(&drive);
    }
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
