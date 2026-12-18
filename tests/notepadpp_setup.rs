//! The Notepad++ 8.9.9.1 installer (NSIS with Modern UI and InstallOptions)
//! installs and finishes: its installing thread tells the wizard it is done
//! with SendMessage, which must run on the wizard's own thread (the
//! finish page, made then, gets its messages there), so the Next button
//! turns into a working Finish button.
//!
//! The installer is not distributed with OTW. Put
//! `npp.8.9.9.1.Installer.exe` in the repository root or in
//! `binaries/apps/` to run this test.

#[path = "common/stubs.rs"]
mod stubs;

use std::{cell::RefCell, fs, path::PathBuf, rc::Rc};

use otw_vm::{
    kernel::pe::PeImage,
    vm::{NestedLauncher, Vm},
    win32::{registry, SharedState},
};

const NAME: &str = "npp.8.9.9.1.Installer.exe";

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
fn notepadpp_installs_and_finish_closes_setup() {
    let Some(setup) = installer() else {
        return;
    };
    // Functions OTW lacks: stubbed, as on bare metal, and checked (#88).
    let _stubs = stubs::Watch::start();
    // A Finish button that does nothing leaves the installer waiting for
    // good: fail rather than hang.
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(900));
        eprintln!("the installer did not finish in 15 minutes");
        std::process::exit(1);
    });
    let drive = std::env::temp_dir().join(format!("otw-notepadpp-{}", std::process::id()));
    let _ = fs::remove_dir_all(&drive);
    fs::create_dir_all(&drive).unwrap();
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_IDLE_EXIT", "3");
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    // OK on the language box (Enter); Next, I Agree, Next, Next and Install
    // (all at the same place); then the same button again until it is
    // Finish and ends the installer. Clicks before that hit a disabled
    // Next. "Run Notepad++" is unticked first, so as not to start it.
    const BUTTON: &str = "m 643 516; d; u";
    const RUN_BOX: &str = "m 449 332; d; u";
    let mut script = format!("t 6; k 13; t 3; {BUTTON}; t 3; {BUTTON}; t 3; {BUTTON}; t 3; {BUTTON}; t 3; {BUTTON}; t 3; {BUTTON}");
    for _ in 0..120 {
        script.push_str(&format!("; t 4; {RUN_BOX}; t 1; {BUTTON}"));
    }
    std::env::set_var("OTW_INPUT", script);

    let image = PeImage::parse(fs::read(&setup).unwrap()).unwrap();
    let shared = Rc::new(RefCell::new(SharedState::default()));
    // Its children (SysWOW64\regsvr32 for NppShell.dll) run too.
    NestedLauncher::new().install(&shared);
    let vm = Vm::with_modules_shared(vec![(NAME.into(), image)], shared.clone(), NAME.into()).unwrap();
    // NSIS reads its payload from its own file.
    fs::copy(&setup, drive.join(NAME)).unwrap();
    vm.set_program_path(format!("C:\\{NAME}").as_bytes());
    assert_eq!(vm.run().expect("setup exits cleanly").exit_code, 0);
    assert_eq!(shared.borrow().gui.idle_exits, 0, "Finish ended the installer, not the end of the script");

    // The 32-bit Notepad++: in Program Files (x86), as on 64-bit Windows
    // (#483).
    let install = drive.join("Program Files (x86)/Notepad++");
    for file in ["notepad++.exe", "change.log", "langs.model.xml", "stylers.model.xml"] {
        assert!(install.join(file).is_file(), "{file} was not installed");
    }
    // NSIS sets each file it extracts to the times it was packed with
    // (SetDateSave, through SetFileTime, #738): dated when Notepad++ was
    // built, not when it was installed.
    let day_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(86_400);
    for file in ["notepad++.exe", "change.log"] {
        let written = fs::metadata(install.join(file)).and_then(|m| m.modified()).unwrap();
        assert!(written < day_ago, "{file} is dated {written:?}, when it was installed, not built");
    }
    // Settings' Apps page lists it, to uninstall; its programs can open
    // text files.
    let apps = otw_vm::shell::apps::installed("HKEY_USERS\\.DEFAULT");
    let app = apps.iter().find(|a| a.name.starts_with("Notepad++")).expect("listed in Apps");
    assert!(app.machine && app.program.uninstall.as_deref().is_some_and(|u| u.ends_with("uninstall.exe\"")), "{app:?}");
    let programs = otw_vm::win32::assoc::candidates(".txt", "HKEY_USERS\\.DEFAULT");
    assert!(programs.iter().any(|h| h.name == "Notepad++"), "{programs:?}");
    // NppShell.dll (#540). On a 64-bit system the 32-bit installer puts in
    // the x64 NppShell.dll (Explorer is 64-bit) and registers its class
    // twice: itself, as a 32-bit process, in the 32-bit view of the
    // classes; and through SysWOW64\regsvr32, which hands a 64-bit DLL to
    // the 64-bit regsvr32, whose DllRegisterServer writes the 64-bit view.
    // Both entries are there on Windows too.
    let shell = fs::read(install.join("contextMenu/NppShell.dll")).unwrap();
    assert_eq!(otw_vm::win32::spawn::headers_are_64bit(&shell), Some(true), "the x64 NppShell.dll");
    let clsid = "{B298D29A-A6ED-11DE-BA8C-A68E55D89593}";
    for classes in ["Classes\\WOW6432Node", "Classes"] {
        let key = format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\{classes}\\CLSID\\{clsid}\\InProcServer32");
        let server = registry::query(&key, "").map(|(_, data)| String::from_utf8_lossy(&data).into_owned());
        assert!(server.as_deref().is_some_and(|s| s.contains("Notepad++\\contextMenu\\NppShell.dll")), "{key}: {server:?}");
    }
    let _ = fs::remove_dir_all(&drive);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
