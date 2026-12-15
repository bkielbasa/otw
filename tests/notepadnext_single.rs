//! NotepadNext is a single-instance Qt program (SingleApplication: a
//! shared memory block and a QLocalServer, which is a named pipe). Started
//! a second time while one runs, the new copy finds the first, hands it
//! its command line through the pipe and exits 0; the first opens the
//! file and comes to the front (#35).
//!
//! As a user does it, from a batch file in OTW's command prompt: `start`
//! NotepadNext, wait, then run it again with a file.
//!
//! Neither installer is distributed with OTW. Put `vc_redist.x64.exe` and
//! `NotepadNext-v0.14-Installer.exe` in the repository root or in
//! `binaries/apps/` to run this test.

#[path = "common/stubs.rs"]
mod stubs;

use std::{
    cell::RefCell,
    fs,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, Mutex},
};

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

fn run(path: &str, command_line: &str, input: &str) -> u32 {
    std::env::set_var("OTW_INPUT", input);
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let vm = Vm::from_drive(path.as_bytes(), command_line.as_bytes(), shared).unwrap();
    vm.run().expect("it exits cleanly").exit_code
}

#[test]
#[ignore = "runs real installers and NotepadNext; `make test-real`"]
fn a_second_notepadnext_hands_its_file_to_the_first_and_exits() {
    let (Some(redist), Some(setup)) = (find(REDIST), find(SETUP)) else {
        return;
    };
    let _stubs = stubs::Watch::start();
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(1200));
        eprintln!("did not finish in 20 minutes");
        std::process::exit(1);
    });
    // OTW_NOTEPADNEXT_DRIVE: a drive kept between runs (installed once).
    let kept = std::env::var_os("OTW_NOTEPADNEXT_DRIVE").map(PathBuf::from);
    let drive = kept.clone().unwrap_or_else(|| std::env::temp_dir().join(format!("otw-notepadnext-single-{}", std::process::id())));
    if kept.is_none() {
        let _ = fs::remove_dir_all(&drive);
    }
    fs::create_dir_all(&drive).unwrap();
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    std::env::set_var("OTW_USER", "admin");
    std::env::set_var("OTW_UNELEVATED", "1");
    std::env::set_var("OTW_ELEVATE", "yes");
    std::env::set_var("OTW_ENV_QT_QPA_PLATFORM", "windows:fontengine=directwrite");
    if !drive.join("Program Files/Notepad Next/NotepadNext.exe").is_file() {
        accounts(&drive);
        fs::copy(&redist, drive.join(REDIST)).unwrap();
        fs::copy(&setup, drive.join(SETUP)).unwrap();
        std::env::set_var("OTW_IDLE_EXIT", "40");
        assert_eq!(run(&format!("C:\\{REDIST}"), &format!("{REDIST} /install /quiet /norestart"), ""), 0);
        // As tests/notepadnext_runtime.rs clicks through the wizard.
        std::env::set_var("OTW_IDLE_EXIT", "3");
        const BUTTON: &str = "m 643 516; d; u";
        const RUN_BOX: &str = "m 438 332; d; u";
        let script = format!("t 6; {BUTTON}; t 3; {BUTTON}; t 3; {BUTTON}; t 10; {BUTTON}; t 4; {BUTTON}; t 120; {RUN_BOX}; t 1; {BUTTON}");
        assert_eq!(run(&format!("C:\\{SETUP}"), SETUP, &script), 0);
        assert!(drive.join("Program Files/Notepad Next/NotepadNext.exe").is_file());
    }
    std::env::remove_var("OTW_IDLE_EXIT");

    fs::create_dir_all(drive.join("OTW")).unwrap();
    let _ = fs::remove_file(drive.join("OTW/second.txt"));
    fs::write(drive.join("OTW/handed.txt"), "handed over").unwrap();
    let batch = format!(
        "@echo off\r\n\
         start \"\" \"{PROGRAM}\"\r\n\
         timeout /t 45 /nobreak > nul\r\n\
         \"{PROGRAM}\" C:\\OTW\\handed.txt\r\n\
         echo code %ERRORLEVEL% > C:\\OTW\\second.txt\r\n\
         timeout /t 20 /nobreak > nul\r\n"
    );
    fs::write(drive.join("OTW/SINGLE.BAT"), batch).unwrap();

    // The foreground window's titles, as they change.
    let titles = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = titles.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(200));
        if let Some((_, title)) = otw_vm::win32::kobj::with(|k| k.foreground_top_level()) {
            let mut seen = seen.lock().unwrap();
            if seen.last() != Some(&title) {
                eprintln!("[test] foreground: {title:?}");
                seen.push(title);
            }
        }
    });

    std::env::set_var("OTW_INPUT", "");
    let shared = Rc::new(RefCell::new(SharedState::default()));
    let pid = otw_vm::win32::kobj::with(|k| k.new_pid(0, false));
    shared.borrow_mut().pid = pid;
    NestedLauncher::new().install(&shared);
    let id = otw_vm::win32::console::with(|s| {
        let id = s.create("test");
        s.attach(pid, id);
        id
    });
    let _ = id;
    let vm = Vm::from_drive(b"C:\\WINDOWS\\SYSTEM\\CMD.EXE", b"CMD.EXE /c C:\\OTW\\SINGLE.BAT", shared).expect("loads");
    assert_eq!(vm.run().expect("runs").exit_code, 0);

    let code = fs::read_to_string(drive.join("OTW/second.txt")).expect("the second NotepadNext ended");
    assert_eq!(code.trim(), "code 0", "the second NotepadNext's exit code");
    let titles = titles.lock().unwrap().clone();
    assert!(titles.iter().any(|t| t.contains("handed.txt")), "the first opened the file and came forward: {titles:?}");
    if kept.is_none() {
        let _ = fs::remove_dir_all(&drive);
    }
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
