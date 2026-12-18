//! Notepad++'s toolbar tooltips (#729): installed silently (NSIS's /S),
//! Notepad++ starts and the pointer rests on its toolbar's New button.
//! The toolbar (TBSTYLE_TOOLTIPS) makes its own tooltip, which asks the
//! toolbar's parent chain for the text (TTN_GETDISPINFOW). Notepad++
//! answers only when RealChildWindowFromPoint finds its rebar under the
//! pointer (it keeps hidden dialogs and editors at (0, 0) of its main
//! window, which that call skips), with the command's menu text from
//! GetMenuString (File > "New", not the "＋" with the same command at the
//! end of its menu bar). The tip shows below the pointer on COLOR_INFOBK.
//!
//! The installer is not distributed with OTW. Put
//! `npp.8.9.9.1.Installer.exe` in the repository root or in
//! `binaries/apps/` to run this test. OTW_TIP_SHOTS keeps the screenshot.

#[path = "common/stubs.rs"]
mod stubs;
#[path = "common/tooltip.rs"]
mod tooltip;

use std::{cell::RefCell, fs, path::PathBuf, rc::Rc};

use otw_vm::{
    kernel::pe::PeImage,
    vm::{NestedLauncher, Vm},
    win32::SharedState,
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
#[ignore = "runs a real installer and Notepad++; `make test-real`"]
fn notepadpp_shows_its_toolbar_tooltips() {
    let Some(setup) = installer() else {
        return;
    };
    let _stubs = stubs::Watch::start();
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(900));
        eprintln!("did not finish in 15 minutes");
        std::process::exit(1);
    });
    let drive = std::env::temp_dir().join(format!("otw-npp-tips-{}", std::process::id()));
    let _ = fs::remove_dir_all(&drive);
    fs::create_dir_all(&drive).unwrap();
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");

    // Installed silently: no pages, nothing started at the end.
    std::env::set_var("OTW_IDLE_EXIT", "3");
    std::env::set_var("OTW_INPUT", "");
    let image = PeImage::parse(fs::read(&setup).unwrap()).unwrap();
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let vm = Vm::with_modules_shared(vec![(NAME.into(), image)], shared, format!("{NAME} /S")).unwrap();
    fs::copy(&setup, drive.join(NAME)).unwrap();
    vm.set_program_path(format!("C:\\{NAME}").as_bytes());
    assert_eq!(vm.run().expect("setup exits cleanly").exit_code, 0);
    assert!(drive.join("Program Files (x86)/Notepad++/notepad++.exe").is_file(), "installed");

    // The pointer on the New button (its first), then Alt+F4.
    let shot = drive.join("tip.ppm");
    let at = tooltip::point((12, 62));
    std::env::set_var("OTW_IDLE_EXIT", "30");
    std::env::set_var("OTW_INPUT", format!("t 20; {}; kd 0x12; k 0x73; ku 0x12", tooltip::hover(at, &shot)));
    let npp = "C:\\Program Files (x86)\\Notepad++\\notepad++.exe";
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let vm = Vm::from_drive(npp.as_bytes(), format!("\"{npp}\" -nosession").as_bytes(), shared.clone()).unwrap();
    assert_eq!(vm.run().expect("Notepad++ exits cleanly").exit_code, 0);
    assert_eq!(shared.borrow().gui.idle_exits, 0, "Alt+F4 ended Notepad++, not the end of the script");
    tooltip::keep(&shot, "notepadpp-tip.ppm");
    assert_eq!(tooltip::texts(&shared), ["New"], "the New button's tip");
    let count = tooltip::infobk_below(&shot, at);
    assert!(count > 100, "the tip's background below the pointer ({count} pixels)");
    let _ = fs::remove_dir_all(&drive);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
