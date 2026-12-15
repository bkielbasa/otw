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
#[path = "common/notepadnext.rs"]
mod notepadnext;

use std::{
    cell::RefCell,
    fs,
    rc::Rc,
    sync::{Arc, Mutex},
};

use notepadnext::PROGRAM;

use otw_vm::{vm::{NestedLauncher, Vm}, win32::SharedState};

#[test]
#[ignore = "runs real installers and NotepadNext; `make test-real`"]
fn a_second_notepadnext_hands_its_file_to_the_first_and_exits() {
    let _stubs = stubs::Watch::start();
    let Some((drive, kept)) = notepadnext::installed("single") else {
        return;
    };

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
    if !kept {
        let _ = fs::remove_dir_all(&drive);
    }
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
