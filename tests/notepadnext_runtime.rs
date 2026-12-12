//! NotepadNext (a 64-bit Qt 6 program built with Visual C++) runs on the
//! Visual C++ runtime the real Redistributable installed, as a user gets
//! it: `vc_redist.x64.exe /install /quiet /norestart`, then NotepadNext's
//! own installer (for all users), then NotepadNext itself from where it
//! was installed. Typing shows in its document, File > Save writes the
//! file through the Save As dialog (Qt takes the chosen file in the
//! dialog's OnFileOk event), and File > Exit ends it cleanly.
//!
//! Neither installer is distributed with OTW. Put `vc_redist.x64.exe` and
//! `NotepadNext-v0.14-Installer.exe` in the repository root or in
//! `binaries/apps/` to run this test.

#[path = "common/stubs.rs"]
mod stubs;

use std::{cell::RefCell, fs, path::PathBuf, rc::Rc};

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

fn accounts(drive: &std::path::Path) {
    use otw_vm::win32::security::accounts::{AccountType, Accounts};
    let mut accounts = Accounts::new([1, 2, 3]);
    accounts.iterations = 3;
    accounts.create("admin", "pw", AccountType::Administrator, &[7; 16]).unwrap();
    let sam = drive.join("WINDOWS/system32/config/SAM");
    fs::create_dir_all(sam.parent().unwrap()).unwrap();
    fs::write(sam, accounts.serialize()).unwrap();
}

/// Run `path` with `command_line` and the scripted input `input`; its
/// exit code.
fn run(path: &str, command_line: &str, input: &str) -> u32 {
    std::env::set_var("OTW_INPUT", input);
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let vm = Vm::from_drive(path.as_bytes(), command_line.as_bytes(), shared).unwrap();
    vm.run().expect("it exits cleanly").exit_code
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
fn notepadnext_runs_on_the_runtime_vc_redist_installed() {
    let (Some(redist), Some(setup)) = (find(REDIST), find(SETUP)) else {
        return;
    };
    // Functions OTW lacks: stubbed, as on bare metal, and checked (#88).
    let _stubs = stubs::Watch::start();
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(1200));
        eprintln!("did not finish in 20 minutes");
        std::process::exit(1);
    });
    let drive = std::env::temp_dir().join(format!("otw-notepadnext-runtime-{}", std::process::id()));
    let _ = fs::remove_dir_all(&drive);
    fs::create_dir_all(&drive).unwrap();
    accounts(&drive);
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    std::env::set_var("OTW_USER", "admin");
    std::env::set_var("OTW_UNELEVATED", "1");
    std::env::set_var("OTW_ELEVATE", "yes");
    // As OTW starts programs on the computer (Qt's DirectWrite fonts).
    std::env::set_var("OTW_ENV_QT_QPA_PLATFORM", "windows:fontengine=directwrite");
    // OTW's own fonts (bare metal's C:\WINDOWS\FONTS), whatever the host
    // has: the menu's rows are as tall as its font, and the clicks below
    // are where its items are with these. (mini2's shell named only
    // DejaVu and Liberation: Exit was a row higher there, and on the Mac
    // the click opened Recent Files instead, #383.)
    std::env::set_var("OTW_FONT_DIRS", PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fonts"));
    fs::copy(&redist, drive.join(REDIST)).unwrap();
    fs::copy(&setup, drive.join(SETUP)).unwrap();

    // The runtime, quietly.
    std::env::set_var("OTW_IDLE_EXIT", "40");
    assert_eq!(run(&format!("C:\\{REDIST}"), &format!("{REDIST} /install /quiet /norestart"), ""), 0);
    assert!(drive.join("WINDOWS/SYSTEM/msvcp140.dll").is_file());

    // NotepadNext, for all users (as tests/notepadnext_setup.rs clicks
    // through its wizard). The last page's "Run Notepad Next" is unticked
    // only once the files are surely in (the box must not be clicked
    // while the page changes: NotepadNext would start from the installer
    // and take the input).
    std::env::set_var("OTW_IDLE_EXIT", "3");
    const BUTTON: &str = "m 643 516; d; u";
    const DESKTOP_SHORTCUT: &str = "m 437 341; d; u";
    const RUN_BOX: &str = "m 438 332; d; u";
    let script = format!(
        "t 6; {BUTTON}; t 3; {BUTTON}; t 3; {BUTTON}; t 10; {DESKTOP_SHORTCUT}; t 1; {BUTTON}; t 4; {BUTTON}; t 120; {RUN_BOX}; t 1; {BUTTON}"
    );
    assert_eq!(run(&format!("C:\\{SETUP}"), SETUP, &script), 0);
    assert!(drive.join("Program Files/Notepad Next/NotepadNext.exe").is_file());

    // NotepadNext: type, File > Save to Documents, File > Exit.
    std::env::set_var("OTW_IDLE_EXIT", "60");
    const FILE_MENU: &str = "m 20 29; d; u; t 2";
    let saved = "C:\\Users\\admin\\Documents\\hello.txt";
    let script = format!(
        "t 30; {}t 2; {FILE_MENU}; m 45 135; d; u; t 4; {}k 13; t 5; {FILE_MENU}; m 45 402; d; u",
        typing("hello"),
        typing(saved)
    );
    assert_eq!(run(PROGRAM, &format!("\"{PROGRAM}\""), &script), 0, "NotepadNext ends cleanly");
    let text = fs::read_to_string(drive.join("Users/admin/Documents/hello.txt")).expect("File > Save wrote the file");
    assert_eq!(text, "hello");
    let _ = fs::remove_dir_all(&drive);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
