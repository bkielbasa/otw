//! Notepad++ installs silently into a folder named in Polish and
//! Japanese (`/D=`, #726), its registry strings name it whole (#728), and
//! started from there it opens a document so named on its command line.
//! (A file of its own: it runs in a process of its own, apart from
//! tests/notepadpp_unicode.rs's registry.)
//!
//! The installer is not distributed with OTW. Put
//! `npp.8.9.9.1.Installer.exe` in the repository root or in
//! `binaries/apps/` to run this test.

#[path = "common/stubs.rs"]
mod stubs;

use std::{cell::RefCell, fs, path::PathBuf, rc::Rc};

use otw_vm::{vm::{NestedLauncher, Vm}, win32::SharedState};

const SETUP: &str = "npp.8.9.9.1.Installer.exe";
const NAME: &str = "Zażółć 漢字.txt";

fn installer() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let found = [root.join(SETUP), root.join("binaries/apps").join(SETUP)].into_iter().find(|path| path.is_file());
    if found.is_none() {
        eprintln!("skipping: {SETUP} is not present");
    }
    found
}

/// Run `path` with `command_line` and the scripted input `input`: its
/// exit code and how many times the run ended only because it went idle.
fn run(path: &str, command_line: &str, input: &str) -> (u32, u32) {
    std::env::set_var("OTW_INPUT", input);
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let vm = Vm::from_drive(path.as_bytes(), command_line.as_bytes(), shared.clone()).unwrap();
    let code = vm.run().expect("it exits cleanly").exit_code;
    let idle = shared.borrow().gui.idle_exits;
    (code, idle)
}

/// Scripted key presses typing `text`: the key a US keyboard has for
/// each character, and for a letter it lacks the A key giving that
/// character (as an input method does).
fn typing(text: &str) -> String {
    text.chars()
        .map(|c| {
            let vk = match c {
                'a'..='z' | 'A'..='Z' | '0'..='9' => c.to_ascii_uppercase() as u32,
                '.' => 0xBE,
                ':' => 0xBA,
                '\\' => 0xDC,
                ' ' => 0x20,
                _ => 0x41,
            };
            format!("k {vk} #{}; ", c as u32)
        })
        .collect()
}

/// #726, #728: installed silently with `/D=` into a folder named in Polish
/// and Japanese (NSIS reads it from GetCommandLineW), Notepad++ is there,
/// its installer's registry strings name the folder whole, and started
/// from it with a document so named on its command line, it opens it.
#[test]
#[ignore = "runs a real installer and Notepad++; `make test-real`"]
fn notepadpp_installs_into_a_folder_named_in_polish_and_japanese() {
    let Some(setup) = installer() else {
        return;
    };
    let _stubs = stubs::Watch::start();
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(900));
        eprintln!("did not finish in 15 minutes");
        std::process::exit(1);
    });
    let drive = std::env::temp_dir().join(format!("otw-notepadpp-folder-{}", std::process::id()));
    let _ = fs::remove_dir_all(&drive);
    fs::create_dir_all(drive.join("TEMP")).unwrap();
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    fs::copy(&setup, drive.join(SETUP)).unwrap();
    const FOLDER: &str = "C:\\Programy\\Żółw 漢字";
    std::env::set_var("OTW_IDLE_EXIT", "10");
    assert_eq!(run(&format!("C:\\{SETUP}"), &format!("{SETUP} /S /D={FOLDER}"), "").0, 0, "the installer succeeds");
    let program = drive.join("Programy/Żółw 漢字/notepad++.exe");
    assert!(program.is_file(), "notepad++.exe in {FOLDER}");
    assert!(!drive.join("Program Files (x86)/Notepad++").exists() && !drive.join("Program Files/Notepad++").exists(), "not in the default folder");
    let string = |path: &str, value: &str| {
        ["HKEY_LOCAL_MACHINE\\SOFTWARE", "HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node"].into_iter().find_map(|root| {
            otw_vm::win32::registry::query(&format!("{root}\\{path}"), value).map(|(_, data)| String::from_utf8_lossy(data.strip_suffix(&[0]).unwrap_or(&data)).into_owned())
        })
    };
    assert_eq!(string("Notepad++", "").as_deref(), Some(FOLDER), "Notepad++'s own key names its folder");
    let uninstaller = string("Microsoft\\Windows\\CurrentVersion\\Uninstall\\Notepad++", "UninstallString");
    assert!(uninstaller.as_deref().is_some_and(|text| text.contains(&format!("{FOLDER}\\uninstall.exe"))), "UninstallString: {uninstaller:?}");

    // Started from there, a document so named on its command line: it
    // opens it (its text gets "y" and is saved in place).
    fs::write(drive.join("TEMP").join(NAME), "zolw").unwrap();
    let path = format!("C:\\TEMP\\{NAME}");
    let exe = format!("{FOLDER}\\notepad++.exe");
    std::env::set_var("OTW_IDLE_EXIT", "30");
    let script = format!("f Notepad++ 120; t 8; kd 0x11; k 0x23; ku 0x11; {}kd 0x11; k 0x53 #19; ku 0x11; t 4; kd 0x12; k 0x73; ku 0x12", typing("y"));
    let (code, idle) = run(&exe, &format!("\"{exe}\" -multiInst -nosession \"{path}\""), &script);
    assert_eq!(fs::read_to_string(drive.join("TEMP").join(NAME)).ok().as_deref(), Some("zolwy"), "opened from its command line");
    assert_eq!(idle, 0, "Alt+F4 ended Notepad++");
    assert_eq!(code, 0);
    let _ = fs::remove_dir_all(&drive);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
