//! NotepadNext started while an elevated NotepadNext runs (#434).
//!
//! The first copy runs elevated (high integrity, "Run as administrator"),
//! the second as the shell starts programs (unelevated), with a file. On
//! bare metal a second copy was once said to die with "data cannot run as
//! code (DEP)": that line is what every program with DEP logged as it
//! started, not a fault; the second copy had handed over and exited 0. The
//! second must not crash: it hands its file to the first and exits, or
//! runs as an instance of its own.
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
fn a_second_notepadnext_next_to_an_elevated_first_does_not_crash() {
    let _stubs = stubs::Watch::start();
    let Some((drive, kept)) = notepadnext::installed("elevated") else {
        return;
    };
    std::env::set_var("OTW_INPUT", "");
    fs::create_dir_all(drive.join("OTW")).unwrap();
    fs::write(drive.join("OTW/handed.txt"), "handed over").unwrap();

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

    // A copy run as the admin account, elevated or not, as the shell
    // starts it.
    let start = |command_line: &'static str, elevated: bool| {
        std::thread::spawn(move || {
            use otw_vm::win32::security::store;
            let shared = Rc::new(RefCell::new(SharedState::default()));
            let accounts = store::load();
            let admin = accounts.find("admin").expect("the admin account");
            shared.borrow_mut().token = store::token_for(&accounts, admin, elevated);
            let pid = otw_vm::win32::kobj::with(|k| k.new_pid(0, false));
            shared.borrow_mut().pid = pid;
            NestedLauncher::new().install(&shared);
            let vm = Vm::from_drive(PROGRAM.as_bytes(), command_line.as_bytes(), shared).expect("loads");
            let ended = vm.run().map(|e| e.exit_code).map_err(|e| format!("{e:?}"));
            eprintln!("[test] {command_line} (elevated {elevated}) ended: {ended:?}");
            ended
        })
    };
    let _first = start("NotepadNext.exe", true);
    std::thread::sleep(std::time::Duration::from_secs(45));
    let second = start("NotepadNext.exe C:\\OTW\\handed.txt", false);
    std::thread::sleep(std::time::Duration::from_secs(30));

    let titles = titles.lock().unwrap().clone();
    let outcome = if second.is_finished() {
        Some(second.join().expect("the second NotepadNext's thread"))
    } else {
        None
    };
    if !kept {
        let _ = fs::remove_dir_all(&drive);
    }
    match outcome {
        // Ended: on its own (an exit code it chose), not by a fault (an
        // NTSTATUS error such as 0xC0000005).
        Some(ended) => assert!(ended.as_ref().is_ok_and(|&code| code < 0xC000_0000), "the second NotepadNext crashed: {ended:?}"),
        // Runs: as an instance of its own, with the file.
        None => assert!(titles.iter().any(|t| t.contains("handed.txt")), "{titles:?}"),
    }
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
