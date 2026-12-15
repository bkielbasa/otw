//! NotepadNext is a single-instance Qt program (SingleApplication: a
//! shared memory block and a QLocalServer, which is a named pipe). Started
//! a second time while one runs, the new copy finds the first, hands it
//! its command line through the pipe and exits 0; the first opens the
//! file and comes to the front (#35).
//!
//! As a user does it, from a batch file in OTW's command prompt: `start`
//! NotepadNext, wait until its window is up, then run it again with a
//! file.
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
    time::{Duration, Instant},
};

use notepadnext::PROGRAM;

use otw_vm::{vm::{NestedLauncher, Vm}, win32::SharedState};

/// The first copy's window, with no file open.
const FIRST_WINDOW: &str = "New 1 - Notepad Next";

#[test]
#[ignore = "runs real installers and NotepadNext; `make test-real`"]
fn a_second_notepadnext_hands_its_file_to_the_first_and_exits() {
    let _stubs = stubs::Watch::start();
    let Some((drive, kept)) = notepadnext::installed("single") else {
        return;
    };

    let otw = drive.join("OTW");
    fs::create_dir_all(&otw).unwrap();
    for stale in ["second.txt", "ready", "opened"] {
        let _ = fs::remove_file(otw.join(stale));
    }
    fs::write(otw.join("handed.txt"), "handed over").unwrap();
    // The batch waits for events, not for a time (#446). While a program
    // alone slept 50 ms at most per Sleep (#448, since fixed: `timeout`
    // now counts real seconds), "wait 45 s, run the second, wait 20 s"
    // gave the first copy about two seconds to start and one to open the
    // file; fixed waits would now cost 65 s instead. Under load the first
    // was sometimes still drawing its window when the second came: the
    // second waits only 100 ms for an answer (SingleApplication's
    // sendMessage), then leaves without handing over its file, as it
    // would on a busy Windows. The test tells the batch when the first
    // copy's window is up (`ready`) and when the handed file is in front
    // (`opened`), or that it gave up waiting.
    let batch = format!(
        "@echo off\r\n\
         start \"\" \"{PROGRAM}\"\r\n\
         :ready\r\n\
         if exist C:\\OTW\\ready goto second\r\n\
         timeout /t 1 /nobreak > nul\r\n\
         goto ready\r\n\
         :second\r\n\
         \"{PROGRAM}\" C:\\OTW\\handed.txt\r\n\
         echo code %ERRORLEVEL% > C:\\OTW\\second.txt\r\n\
         :opened\r\n\
         if exist C:\\OTW\\opened goto end\r\n\
         timeout /t 1 /nobreak > nul\r\n\
         goto opened\r\n\
         :end\r\n"
    );
    fs::write(otw.join("SINGLE.BAT"), batch).unwrap();

    // The foreground window's titles, as they change; the batch's
    // signals, each given at its event or when its time is up.
    const FIRST_UP: Duration = Duration::from_secs(300);
    const HANDED_OVER: Duration = Duration::from_secs(120);
    let titles = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = titles.clone();
    let signals = otw.clone();
    std::thread::spawn(move || {
        let started = Instant::now();
        let (mut ready, mut second_ended) = (false, None::<Instant>);
        loop {
            std::thread::sleep(Duration::from_millis(100));
            if let Some((_, title)) = otw_vm::win32::kobj::with(|k| k.foreground_top_level()) {
                let mut seen = seen.lock().unwrap();
                if seen.last() != Some(&title) {
                    eprintln!("[test] foreground: {title:?}");
                    seen.push(title);
                }
            }
            if !ready {
                let up = otw_vm::win32::kobj::with(|k| k.find_top_level(0, 0, false, None, Some(FIRST_WINDOW))) != 0;
                if up || started.elapsed() > FIRST_UP {
                    eprintln!("[test] the first copy's window {}", if up { "is up" } else { "never came up" });
                    let _ = fs::write(signals.join("ready"), "");
                    ready = true;
                }
                continue;
            }
            let Some(ended) = second_ended else {
                if signals.join("second.txt").is_file() {
                    second_ended = Some(Instant::now());
                }
                continue;
            };
            let opened = seen.lock().unwrap().iter().any(|t| t.contains("handed.txt"));
            if opened || ended.elapsed() > HANDED_OVER {
                eprintln!("[test] after the second copy: {}", if opened { "the file is in front" } else { "gave up waiting" });
                let _ = fs::write(signals.join("opened"), "");
                return;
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

    let code = fs::read_to_string(otw.join("second.txt")).expect("the second NotepadNext ended");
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
