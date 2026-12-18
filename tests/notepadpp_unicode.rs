//! Notepad++ saves a document under a name the code page cannot say,
//! "Zażółć 漢字.txt", and opens it again (#706): its common item dialog
//! (IFileSaveDialog, IFileOpenDialog) hands the name to CreateFileW whole,
//! and the file is on the disk by that name. Started with that file on
//! its command line (#726), as a double-click on it and `notepad++.exe
//! "C:\TEMP\Zażółć 漢字.txt"` typed in the command prompt start it, it
//! opens it: its command line reaches it whole. A file named in Arabic
//! opens the same way, its name in the title (#798).
//!
//! The installer is not distributed with OTW. Put
//! `npp.8.9.9.1.Installer.exe` in the repository root or in
//! `binaries/apps/` to run this test. `OTW_TEST_DRIVE` names a drive C:
//! folder to keep between runs (the installer runs only once into it).

#[path = "common/notepadpp.rs"]
mod notepadpp;
#[path = "common/stubs.rs"]
mod stubs;

use std::{cell::RefCell, fs, path::PathBuf, rc::Rc};

use otw_vm::{vm::{NestedLauncher, Vm}, win32::SharedState};

const SETUP: &str = "npp.8.9.9.1.Installer.exe";
const PROGRAM: &str = "C:\\Program Files (x86)\\Notepad++\\notepad++.exe";
const NAME: &str = "Zażółć 漢字.txt";
/// A name in Arabic (#798): "salam".
const ARABIC: &str = "سلام.txt";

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

#[test]
#[ignore = "runs a real installer and Notepad++; `make test-real`"]
fn notepadpp_saves_and_opens_a_file_named_in_polish_and_japanese() {
    let Some(setup) = installer() else {
        return;
    };
    let _stubs = stubs::Watch::start();
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(900));
        eprintln!("did not finish in 15 minutes");
        std::process::exit(1);
    });
    let (drive, keep) = match std::env::var_os("OTW_TEST_DRIVE") {
        Some(path) => (PathBuf::from(path), true),
        None => {
            let path = std::env::temp_dir().join(format!("otw-notepadpp-unicode-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            (path, false)
        }
    };
    fs::create_dir_all(drive.join("TEMP")).unwrap();
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    if !drive.join("Program Files (x86)/Notepad++/notepad++.exe").is_file() {
        fs::copy(&setup, drive.join(SETUP)).unwrap();
        std::env::set_var("OTW_IDLE_EXIT", "3");
        assert_eq!(run(&format!("C:\\{SETUP}"), SETUP, &notepadpp::wizard()), (0, 0), "Finish ended the installer");
        assert!(drive.join("Program Files (x86)/Notepad++/notepad++.exe").is_file());
    }
    let shots = std::env::var("OTW_NPP_SHOTS").ok();
    let shot = |name: &str| shots.as_ref().map(|dir| format!("s {dir}/{name}.ppm; ")).unwrap_or_default();

    // A new document (Ctrl+N: the first run shows change.log), type,
    // Ctrl+S, the whole path in the Save dialog, Enter; Alt+F4.
    let path = format!("C:\\TEMP\\{NAME}");
    let _ = fs::remove_file(drive.join("TEMP").join(NAME));
    std::env::set_var("OTW_IDLE_EXIT", "30");
    let script = format!(
        "f Notepad++ 120; t 8; kd 0x11; k 0x4E #14; ku 0x11; t 2; {}t 2; kd 0x11; k 0x53 #19; ku 0x11; f #32770 60; t 2; {}{}k 13 #13; t 6; {}kd 0x12; k 0x73; ku 0x12",
        typing("gesla zolw"),
        typing(&path),
        shot("save"),
        shot("saved"),
    );
    let (code, idle) = run(PROGRAM, &format!("\"{PROGRAM}\" -multiInst -nosession"), &script);
    let names: Vec<String> = fs::read_dir(drive.join("TEMP")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    let text = fs::read_to_string(drive.join("TEMP").join(NAME));
    assert_eq!(text.ok().as_deref(), Some("gesla zolw"), "saved as {NAME:?}; C:\\TEMP has {names:?}");
    assert_eq!(idle, 0, "Alt+F4 ended Notepad++");
    assert_eq!(code, 0);

    // Open it again: Ctrl+O, its path, Enter; the document is its text and
    // the title its name. Ctrl+End, more text, Ctrl+S saves it in place.
    let script = format!(
        "f Notepad++ 120; t 8; kd 0x11; k 0x4F #15; ku 0x11; f #32770 60; t 2; {}k 13 #13; t 6; {}kd 0x11; k 0x23; ku 0x11; {}kd 0x11; k 0x53 #19; ku 0x11; t 4; kd 0x12; k 0x73; ku 0x12",
        typing(&path),
        shot("opened"),
        typing("x"),
    );
    let (code, idle) = run(PROGRAM, &format!("\"{PROGRAM}\" -multiInst -nosession"), &script);
    let text = fs::read_to_string(drive.join("TEMP").join(NAME));
    assert_eq!(text.ok().as_deref(), Some("gesla zolwx"), "opened by its name and saved in place");
    assert_eq!(idle, 0, "Alt+F4 ended Notepad++");
    assert_eq!(code, 0);

    // #726: the file on its command line: Notepad++ opens it (its text
    // gets "y" at its end and is saved in place).
    let edit = |more: &str, shot_name: &str| {
        format!(
            "f Notepad++ 120; t 8; {}kd 0x11; k 0x23; ku 0x11; {}kd 0x11; k 0x53 #19; ku 0x11; t 4; kd 0x12; k 0x73; ku 0x12",
            shot(shot_name),
            typing(more),
        )
    };
    let (code, idle) = run(PROGRAM, &format!("\"{PROGRAM}\" -multiInst -nosession \"{path}\""), &edit("y", "argument"));
    let text = fs::read_to_string(drive.join("TEMP").join(NAME));
    assert_eq!(text.ok().as_deref(), Some("gesla zolwxy"), "opened from its command line");
    assert_eq!(idle, 0, "Alt+F4 ended Notepad++");
    assert_eq!(code, 0);
    // And typed in the command prompt: cmd starts it with CreateProcessW,
    // the line whole.
    const CMD: &str = "C:\\WINDOWS\\system32\\cmd.exe";
    let (code, idle) = run(CMD, &format!("cmd.exe /c \"\"{PROGRAM}\" -multiInst -nosession \"{path}\"\""), &edit("z", "cmd"));
    let text = fs::read_to_string(drive.join("TEMP").join(NAME));
    assert_eq!(text.ok().as_deref(), Some("gesla zolwxyz"), "opened from the command prompt");
    assert_eq!(idle, 0, "Alt+F4 ended Notepad++");
    assert_eq!(code, 0);
    // #798: a file named in Arabic, on its command line: Notepad++ opens
    // it, its title bar showing the name joined and right to left (the
    // shot "arabic").
    let arabic = drive.join("TEMP").join(ARABIC);
    fs::write(&arabic, "salam").unwrap();
    let (code, idle) = run(PROGRAM, &format!("\"{PROGRAM}\" -multiInst -nosession \"C:\\TEMP\\{ARABIC}\""), &edit("!", "arabic"));
    assert_eq!(fs::read_to_string(&arabic).ok().as_deref(), Some("salam!"), "opened by its Arabic name");
    assert_eq!(idle, 0, "Alt+F4 ended Notepad++");
    assert_eq!(code, 0);
    if !keep {
        let _ = fs::remove_dir_all(&drive);
    }
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
