//! OTW's CMD.EXE on the headless runner, with a console of the test's own:
//! a batch file with a pipe and a redirection, and a program it starts
//! (HELLO.EXE, a console program) writing to the same console.

use std::{cell::RefCell, fs, rc::Rc};

use otw_vm::{
    vm::{NestedLauncher, Vm},
    win32::{console, SharedState},
};

/// The tests set OTW_DRIVE_C, which all of them share: one at a time.
static DRIVE: std::sync::Mutex<()> = std::sync::Mutex::new(());

const HELLO_EXE: &[u8] = include_bytes!("../binaries/guests/HELLO.EXE");

const BATCH: &str = "@echo off\r\n\
echo hello world | find \"world\" > C:\\OTW\\out.txt\r\n\
type C:\\OTW\\out.txt\r\n\
C:\\OTW\\HELLO.EXE\r\n\
echo code %ERRORLEVEL%\r\n\
nothere.exe 2>nul\r\n\
echo missing %ERRORLEVEL%\r\n\
for %%f in (C:\\OTW\\*.txt) do echo found %%~nxf\r\n\
exit /b 0\r\n";

#[test]
fn a_batch_file_runs_in_the_command_prompt_on_its_console() {
    let _one = DRIVE.lock().unwrap_or_else(|e| e.into_inner());
    let drive = std::env::temp_dir().join(format!("otw-console-vm-{}", std::process::id()));
    let _ = fs::remove_dir_all(&drive);
    fs::create_dir_all(drive.join("OTW")).unwrap();
    fs::write(drive.join("OTW/HELLO.EXE"), HELLO_EXE).unwrap();
    fs::write(drive.join("OTW/TEST.BAT"), BATCH).unwrap();
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");

    let shared = Rc::new(RefCell::new(SharedState::default()));
    let pid = otw_vm::win32::kobj::with(|k| k.new_pid(0, false));
    shared.borrow_mut().pid = pid;
    NestedLauncher::new().install(&shared);
    let id = console::with(|s| {
        let id = s.create("test");
        s.attach(pid, id);
        id
    });
    let vm = Vm::from_drive(b"C:\\WINDOWS\\SYSTEM\\CMD.EXE", b"CMD.EXE /c C:\\OTW\\TEST.BAT", shared).expect("loads");
    assert_eq!(vm.run().expect("runs").exit_code, 0);

    let lines: Vec<String> = console::with(|s| {
        let screen = s.consoles[&id].screen();
        (0..screen.cursor.1 + 1).map(|y| screen.line_text(y)).collect()
    });
    let text = lines.join("\n");
    assert!(text.contains("hello world"), "{text}");
    assert!(text.contains("Hello from the OTW Win95 VM!"), "the child wrote to the console: {text}");
    assert!(text.contains("code 0"), "{text}");
    assert!(text.contains("missing 9009"), "{text}");
    assert!(text.contains("found out.txt"), "{text}");
    assert_eq!(fs::read_to_string(drive.join("OTW/out.txt")).unwrap().trim_end(), "hello world");
    let _ = fs::remove_dir_all(&drive);
}

const KEYS_BATCH: &str = "@echo off\r\n\
choice /c abc /n /m \"Pick:\"\r\n\
echo chose %ERRORLEVEL%\r\n\
pause\r\n\
timeout /t 30\r\n\
echo timed %ERRORLEVEL%\r\n";

#[test]
fn choice_pause_and_timeout_take_a_key_without_enter() {
    // #50: the keys are typed (each going down and up) before the batch
    // file runs, with no Enter anywhere: `choice` takes the `b`, `pause`
    // the `x` and `timeout` the `q`, long before its 30 seconds.
    let _one = DRIVE.lock().unwrap_or_else(|e| e.into_inner());
    let drive = std::env::temp_dir().join(format!("otw-console-keys-{}", std::process::id()));
    let _ = fs::remove_dir_all(&drive);
    fs::create_dir_all(drive.join("OTW")).unwrap();
    fs::write(drive.join("OTW/TEST.BAT"), KEYS_BATCH).unwrap();
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");

    let shared = Rc::new(RefCell::new(SharedState::default()));
    let pid = otw_vm::win32::kobj::with(|k| k.new_pid(0, false));
    shared.borrow_mut().pid = pid;
    NestedLauncher::new().install(&shared);
    let id = console::with(|s| {
        let id = s.create("test");
        s.attach(pid, id);
        let keys: Vec<u16> = "bxq".encode_utf16().collect();
        s.consoles.get_mut(&id).unwrap().type_text(&keys);
        id
    });
    let started = std::time::Instant::now();
    let vm = Vm::from_drive(b"C:\\WINDOWS\\SYSTEM\\CMD.EXE", b"CMD.EXE /c C:\\OTW\\TEST.BAT", shared).expect("loads");
    assert_eq!(vm.run().expect("runs").exit_code, 0);
    assert!(started.elapsed() < std::time::Duration::from_secs(20), "timeout ended at the key");

    let lines: Vec<String> = console::with(|s| {
        let screen = s.consoles[&id].screen();
        (0..screen.cursor.1 + 1).map(|y| screen.line_text(y)).collect()
    });
    let text = lines.join("\n");
    assert!(text.contains("Pick:B\nchose 2"), "{text}");
    assert!(text.contains("Press any key to continue . . .\n"), "{text}");
    assert!(text.contains("press a key to continue ...\ntimed 0"), "{text}");
    assert!(!text.contains("bxq"), "nothing echoed: {text}");
    let _ = fs::remove_dir_all(&drive);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
