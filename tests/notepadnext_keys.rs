//! Key combinations reach a Qt program as on Windows (#34, #55):
//! NotepadNext (Qt 6) saves on Ctrl+S, through its Save As dialog, and
//! ends with exit code 0 on Alt+F4.
//!
//! Qt's key mapper looks its key map up by the scan code in lParam bits
//! 16-23 and asks GetKeyState for the modifiers held; Alt+F4 it hands to
//! DefWindowProc, which posts WM_SYSCOMMAND SC_CLOSE.
//!
//! Neither installer is distributed with OTW. Put `vc_redist.x64.exe` and
//! `NotepadNext-v0.14-Installer.exe` in the repository root or in
//! `binaries/apps/` to run this test. `OTW_TEST_DRIVE` names a drive C:
//! folder to keep between runs (the installers run only once into it).

#[path = "common/stubs.rs"]
mod stubs;

use std::{cell::RefCell, fs, path::{Path, PathBuf}, rc::Rc};

use otw_vm::{vm::{NestedLauncher, Vm}, win32::SharedState};

const REDIST: &str = "vc_redist.x64.exe";
const SETUP: &str = "NotepadNext-v0.14-Installer.exe";
const PROGRAM: &str = "C:\\Program Files\\Notepad Next\\NotepadNext.exe";

fn find(name: &str) -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let found = [root.join(name), root.join("binaries/apps").join(name)].into_iter().find(|path| path.is_file());
    if found.is_none() {
        eprintln!("skipping: {name} is not present");
    }
    found
}

fn accounts(drive: &Path) {
    use otw_vm::win32::security::accounts::{AccountType, Accounts};
    let sam = drive.join("WINDOWS/system32/config/SAM");
    if sam.is_file() {
        return;
    }
    let mut accounts = Accounts::new([1, 2, 3]);
    accounts.iterations = 3;
    accounts.create("admin", "pw", AccountType::Administrator, &[7; 16]).unwrap();
    fs::create_dir_all(sam.parent().unwrap()).unwrap();
    fs::write(sam, accounts.serialize()).unwrap();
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

/// Scripted key presses typing `text` (letters, digits, `.`, `:`, `\`).
fn typing(text: &str) -> String {
    text.chars()
        .map(|c| {
            let vk = match c {
                'a'..='z' | 'A'..='Z' | '0'..='9' => c.to_ascii_uppercase() as u32,
                '.' => 0xBE,
                ':' => 0xBA,
                '\\' => 0xDC,
                _ => panic!("cannot type {c:?}"),
            };
            format!("k {vk} {c}; ")
        })
        .collect()
}

#[test]
#[ignore = "runs real installers and NotepadNext; `make test-real`"]
fn notepadnext_saves_on_ctrl_s_and_closes_on_alt_f4() {
    let (Some(redist), Some(setup)) = (find(REDIST), find(SETUP)) else {
        return;
    };
    let _stubs = stubs::Watch::start();
    std::thread::spawn(|| {
        // Passes take about 3.5 minutes: a run that goes wrong fails rather
        // than outlasting the check's own limit (#408).
        std::thread::sleep(std::time::Duration::from_secs(540));
        eprintln!("did not finish in 9 minutes");
        std::process::exit(1);
    });
    let (drive, keep) = match std::env::var_os("OTW_TEST_DRIVE") {
        Some(path) => (PathBuf::from(path), true),
        None => {
            let path = std::env::temp_dir().join(format!("otw-notepadnext-keys-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            (path, false)
        }
    };
    fs::create_dir_all(&drive).unwrap();
    accounts(&drive);
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    std::env::set_var("OTW_USER", "admin");
    std::env::set_var("OTW_UNELEVATED", "1");
    std::env::set_var("OTW_ELEVATE", "yes");
    std::env::set_var("OTW_ENV_QT_QPA_PLATFORM", "windows:fontengine=directwrite");

    if !drive.join("WINDOWS/SYSTEM/msvcp140.dll").is_file() {
        fs::copy(&redist, drive.join(REDIST)).unwrap();
        std::env::set_var("OTW_IDLE_EXIT", "40");
        assert_eq!(run(&format!("C:\\{REDIST}"), &format!("{REDIST} /install /quiet /norestart"), "").0, 0);
    }
    if !drive.join("Program Files/Notepad Next/NotepadNext.exe").is_file() {
        // As tests/notepadnext_runtime.rs clicks through the wizard.
        fs::copy(&setup, drive.join(SETUP)).unwrap();
        std::env::set_var("OTW_IDLE_EXIT", "3");
        const BUTTON: &str = "m 643 516; d; u";
        const DESKTOP_SHORTCUT: &str = "m 437 341; d; u";
        const RUN_BOX: &str = "m 438 332; d; u";
        let script = format!(
            "t 6; {BUTTON}; t 3; {BUTTON}; t 3; {BUTTON}; t 10; {DESKTOP_SHORTCUT}; t 1; {BUTTON}; t 4; {BUTTON}; t 120; {RUN_BOX}; t 1; {BUTTON}"
        );
        assert_eq!(run(&format!("C:\\{SETUP}"), SETUP, &script).0, 0);
        assert!(drive.join("Program Files/Notepad Next/NotepadNext.exe").is_file());
    }

    // Type, Ctrl+S (with the control character the keyboard gives),
    // the file's name in the Save As dialog, Enter. Once that dialog has
    // closed, type more and Alt+F4: "Save file?" comes up, Escape cancels
    // it. Then Ctrl+S again (#136: Qt runs its shortcuts only for the window
    // that is active again, after a common dialog and after a message box
    // of its own), and Alt+F4 ends it.
    //
    // Each key meant for a window waits for that window (`f`: by its class,
    // or how its title starts; "*" first while there are changes): on a
    // busy host the Save As dialog came more than 4 s after Ctrl+S, the
    // file name went into the document, and NotepadNext, never closed, ran
    // on for good (#408).
    let saved = "C:\\Users\\admin\\Documents\\keys.txt";
    let _ = fs::remove_file(drive.join("Users/admin/Documents/keys.txt"));
    std::env::set_var("OTW_IDLE_EXIT", "60");
    let script = format!(
        "f New 120; t 10; {}t 2; kd 0x11; k 0x53 #19; ku 0x11; f #32770; t 1; {}k 13 #13; f C:\\Users; t 1; {}t 2; f *C:\\Users; kd 0x12; k 0x73; ku 0x12; f Save; t 1; k 0x1B #27; f *C:\\Users; t 1; kd 0x11; k 0x53 #19; ku 0x11; f C:\\Users; t 1; kd 0x12; k 0x73; ku 0x12",
        typing("hello"),
        typing(saved),
        typing("again")
    );
    let (code, idle) = run(PROGRAM, &format!("\"{PROGRAM}\""), &script);
    let text = fs::read_to_string(drive.join("Users/admin/Documents/keys.txt"));
    assert_eq!(text.ok().as_deref(), Some("helloagain"), "Ctrl+S saved the document, and again after Save As and a message box closed");
    assert_eq!(idle, 0, "Alt+F4 ended NotepadNext, not the end of the script");
    assert_eq!(code, 0, "NotepadNext ends cleanly");

    // Left open with unsaved changes once the script is over, it ends
    // all the same: idle in Qt's MsgWaitForMultipleObjectsEx, it is told
    // WM_QUIT (its "Save file?" box comes up), and is ended if it goes on
    // (#412: it ran on for good, and a script that went wrong hung the
    // test instead of failing it).
    let (code, idle) = run(PROGRAM, &format!("\"{PROGRAM}\""), &format!("f New 120; t 10; {}t 2", typing("more")));
    assert!(idle >= 1, "the idle exit ended NotepadNext");
    assert_eq!(code, 0);
    if !keep {
        let _ = fs::remove_dir_all(&drive);
    }
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
