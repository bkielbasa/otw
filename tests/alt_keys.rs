//! Alt key combinations reach real programs as on Windows (#55, #36, #34).
//!
//! Alt+F4 on a focused window is WM_SYSKEYDOWN VK_F4 (Alt held), which
//! DefWindowProc turns into WM_SYSCOMMAND SC_CLOSE posted to the top-level
//! window, then WM_CLOSE: Notepad++ (whose focus is its Scintilla child)
//! ends with exit code 0.
//!
//! Enter in a dialog presses the default push button from a control that
//! doesn't take Enter (WM_GETDLGCODE): on the installer's last page, an
//! nsDialogs page inside the wizard (DS_CONTROL), Enter on the "Run
//! Notepad++" check box presses the wizard's Finish (#36).
//!
//! The installer is not distributed with OTW. Put
//! `npp.8.9.9.1.Installer.exe` in the repository root or in
//! `binaries/apps/` to run this test. `OTW_TEST_DRIVE` names a drive C:
//! folder to keep between runs (the installer runs only once into it).

#[path = "common/stubs.rs"]
mod stubs;

use std::{cell::RefCell, fs, path::PathBuf, rc::Rc};

use otw_vm::{kernel::pe::PeImage, vm::{NestedLauncher, Vm}, win32::SharedState};

const NPP_SETUP: &str = "npp.8.9.9.1.Installer.exe";
/// The 32-bit Notepad++ installs into Program Files (x86) (#483).
const NPP: &str = "C:\\Program Files (x86)\\Notepad++\\notepad++.exe";

fn find(name: &str) -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let found = [root.join(name), root.join("binaries/apps").join(name)].into_iter().find(|path| path.is_file());
    if found.is_none() {
        eprintln!("skipping: {name} is not present");
    }
    found
}

fn drive(name: &str) -> (PathBuf, bool) {
    match std::env::var_os("OTW_TEST_DRIVE") {
        Some(path) => {
            let path = PathBuf::from(path);
            fs::create_dir_all(&path).unwrap();
            (path, true)
        }
        None => {
            let path = std::env::temp_dir().join(format!("otw-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            (path, false)
        }
    }
}

/// Notepad++ installed into `drive` by its own installer (as
/// tests/notepadpp_setup.rs clicks through it). On the last page "Run
/// Notepad++" is unticked with a click, which gives the check box the
/// focus, and Enter presses the default button, Finish (#36): NSIS's
/// wizard is a dialog whose pages are dialogs inside it.
fn install_notepadpp(setup: &PathBuf, drive: &std::path::Path) {
    if drive.join("Program Files (x86)/Notepad++/notepad++.exe").is_file() {
        return;
    }
    std::env::set_var("OTW_IDLE_EXIT", "3");
    const BUTTON: &str = "m 643 516; d; u";
    const RUN_BOX: &str = "m 449 332; d; u";
    let mut script = format!("t 6; k 13; t 3; {BUTTON}; t 3; {BUTTON}; t 3; {BUTTON}; t 3; {BUTTON}; t 3; {BUTTON}; t 3; {BUTTON}");
    for _ in 0..120 {
        script.push_str(&format!("; t 4; {RUN_BOX}; t 1; k 13 #13"));
    }
    std::env::set_var("OTW_INPUT", script);
    let image = PeImage::parse(fs::read(setup).unwrap()).unwrap();
    let shared = Rc::new(RefCell::new(SharedState::default()));
    let vm = Vm::with_modules_shared(vec![(NPP_SETUP.into(), image)], shared.clone(), NPP_SETUP.into()).unwrap();
    fs::copy(setup, drive.join(NPP_SETUP)).unwrap();
    vm.set_program_path(format!("C:\\{NPP_SETUP}").as_bytes());
    assert_eq!(vm.run().expect("setup exits cleanly").exit_code, 0);
    assert_eq!(shared.borrow().gui.idle_exits, 0, "Enter pressed Finish, not the end of the script");
    assert!(drive.join("Program Files (x86)/Notepad++/notepad++.exe").is_file());
}

/// Run `path` with the scripted input `input`: its exit code and whether
/// it ended only because the run went idle.
fn run(path: &str, input: &str) -> (u32, u32) {
    std::env::set_var("OTW_INPUT", input);
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let vm = Vm::from_drive(path.as_bytes(), format!("\"{path}\"").as_bytes(), shared.clone()).unwrap();
    let code = vm.run().expect("it exits cleanly").exit_code;
    let idle = shared.borrow().gui.idle_exits;
    (code, idle)
}

#[test]
#[ignore = "runs a real installer and Notepad++; `make test-real`"]
fn notepadpp_closes_on_alt_f4() {
    let Some(setup) = find(NPP_SETUP) else {
        return;
    };
    let _stubs = stubs::Watch::start();
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(1200));
        eprintln!("did not finish in 20 minutes");
        std::process::exit(1);
    });
    let (drive, keep) = drive("alt-f4-npp");
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    install_notepadpp(&setup, &drive);

    // Alt+F4 while the Scintilla child has the focus.
    std::env::set_var("OTW_IDLE_EXIT", "30");
    let shot = std::env::var("OTW_TEST_SHOT").unwrap_or_default();
    let shot = if shot.is_empty() { String::new() } else { format!("s {shot}; ") };
    let (code, idle) = run(NPP, &format!("t 20; {shot}kd 0x12; k 0x73; ku 0x12"));
    assert_eq!(idle, 0, "Alt+F4 ended Notepad++, not the end of the script");
    assert_eq!(code, 0, "Notepad++ exits normally");
    if !keep {
        let _ = fs::remove_dir_all(&drive);
    }
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
