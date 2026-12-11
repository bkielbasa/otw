//! A console program started with `start` gets its console window on the
//! headless runner too: the window of the console host (CONHOST.EXE) is
//! made while the console lives.

use std::{
    cell::RefCell,
    fs,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

use otw_vm::{
    vm::{NestedLauncher, Vm},
    win32::{console, SharedState},
};

const HELLO_EXE: &[u8] = include_bytes!("../binaries/guests/HELLO.EXE");

#[test]
fn a_console_started_with_start_gets_its_window_on_the_headless_runner() {
    let drive = std::env::temp_dir().join(format!("otw-console-window-{}", std::process::id()));
    let _ = fs::remove_dir_all(&drive);
    fs::create_dir_all(drive.join("OTW")).unwrap();
    fs::write(drive.join("OTW/HELLO.EXE"), HELLO_EXE).unwrap();
    fs::write(drive.join("OTW/TEST.BAT"), "@echo off\r\nstart \"Second\" C:\\OTW\\HELLO.EXE\r\nexit /b 0\r\n").unwrap();
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");

    // The consoles are shared state: a watcher sees the window while the
    // started console lives (the program it runs is short).
    let title: Vec<u16> = "Second".encode_utf16().collect();
    let (stop, seen) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    let watcher = {
        let (stop, seen) = (stop.clone(), seen.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                if console::with(|s| s.consoles.values().any(|c| c.title == title && c.window != 0)) {
                    seen.store(true, Ordering::SeqCst);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        })
    };

    let shared = Rc::new(RefCell::new(SharedState::default()));
    let pid = otw_vm::win32::kobj::with(|k| k.new_pid(0, false));
    shared.borrow_mut().pid = pid;
    NestedLauncher::new().install(&shared);
    console::with(|s| {
        let id = s.create("test");
        s.attach(pid, id);
    });
    let vm = Vm::from_drive(b"C:\\WINDOWS\\SYSTEM\\CMD.EXE", b"CMD.EXE /c C:\\OTW\\TEST.BAT", shared).expect("loads");
    assert_eq!(vm.run().expect("runs").exit_code, 0);
    // The started console's processes may still be running.
    for _ in 0..400 {
        if seen.load(Ordering::SeqCst) {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    stop.store(true, Ordering::SeqCst);
    watcher.join().unwrap();
    assert!(seen.load(Ordering::SeqCst), "the started console got its window");
    let _ = fs::remove_dir_all(&drive);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
