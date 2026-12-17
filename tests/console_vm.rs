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
echo arch %PROCESSOR_ARCHITECTURE%\r\n\
exit /b 0\r\n";

#[test]
fn a_batch_file_runs_in_the_command_prompt_on_its_console() {
    batch_file_runs(false);
}

/// #535: the command prompt a program for Windows NT starts from System32
/// is a 64-bit process; it runs the same batch file: its pipe and
/// redirection, the program it starts on the same console, its exit codes.
#[test]
fn a_batch_file_runs_in_a_64_bit_command_prompt() {
    batch_file_runs(true);
}

fn batch_file_runs(x64: bool) {
    let _one = DRIVE.lock().unwrap_or_else(|e| e.into_inner());
    let drive = std::env::temp_dir().join(format!("otw-console-vm-{}-{x64}", std::process::id()));
    let _ = fs::remove_dir_all(&drive);
    fs::create_dir_all(drive.join("OTW")).unwrap();
    fs::write(drive.join("OTW/HELLO.EXE"), HELLO_EXE).unwrap();
    fs::write(drive.join("OTW/TEST.BAT"), BATCH).unwrap();
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");

    let shared = Rc::new(RefCell::new(SharedState::default()));
    let pid = otw_vm::win32::kobj::with(|k| k.new_pid(0, false));
    shared.borrow_mut().pid = pid;
    // (As a 64-bit program, or one under WOW64, starts it.)
    shared.borrow_mut().started_by_nt = x64;
    NestedLauncher::new().install(&shared);
    let id = console::with(|s| {
        let id = s.create("test");
        s.attach(pid, id);
        id
    });
    let vm = Vm::from_drive(b"C:\\WINDOWS\\SYSTEM\\CMD.EXE", b"CMD.EXE /c C:\\OTW\\TEST.BAT", shared.clone()).expect("loads");
    assert_eq!(vm.run().expect("runs").exit_code, 0);
    assert_eq!(shared.borrow().x64, x64, "a 64-bit process");

    let lines: Vec<String> = console::with(|s| {
        let screen = s.consoles[&id].screen();
        (0..screen.cursor.1 + 1).map(|y| screen.line_text(y)).collect()
    });
    let text = lines.join("\n");
    // Its processor, as a 64-bit process is told it (a Windows 95 one has
    // none).
    assert_eq!(text.contains("arch AMD64"), x64, "{text}");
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

/// What a command prompt sees of the system folder: SysWOW64's file
/// (through a 32-bit program's file system redirector) or System32's.
const WHICH_BATCH: &str = "@echo off\r\n\
if exist C:\\WINDOWS\\System32\\only32.txt echo %1 sees SysWOW64\r\n\
if exist C:\\WINDOWS\\System32\\only64.txt echo %1 sees System32\r\n\
echo %1 runs on %PROCESSOR_ARCHITECTURE%\r\n";

const WOW64_BATCH: &str = "@echo off\r\n\
call C:\\OTW\\WHICH.BAT self\r\n\
C:\\WINDOWS\\System32\\cmd.exe /c C:\\OTW\\WHICH.BAT system32\r\n\
C:\\WINDOWS\\Sysnative\\cmd.exe /c C:\\OTW\\WHICH.BAT sysnative\r\n\
cmd /c C:\\OTW\\WHICH.BAT bare\r\n\
exit /b 0\r\n";

#[test]
fn a_32_bit_command_prompt_starts_the_kind_its_redirector_shows() {
    // #511: SysWOW64's command prompt is a 32-bit program under WOW64.
    // The command prompt it starts by its System32 path, or by name, is
    // SysWOW64's again (it sees SysWOW64 as System32); the one it starts
    // through Sysnative sees the 64-bit System32.
    let _one = DRIVE.lock().unwrap_or_else(|e| e.into_inner());
    let drive = std::env::temp_dir().join(format!("otw-console-wow64-{}", std::process::id()));
    let _ = fs::remove_dir_all(&drive);
    for dir in ["OTW", "WINDOWS/SysWOW64", "WINDOWS/system32"] {
        fs::create_dir_all(drive.join(dir)).unwrap();
    }
    fs::write(drive.join("WINDOWS/SysWOW64/only32.txt"), "32").unwrap();
    fs::write(drive.join("WINDOWS/system32/only64.txt"), "64").unwrap();
    fs::write(drive.join("OTW/WHICH.BAT"), WHICH_BATCH).unwrap();
    fs::write(drive.join("OTW/TEST.BAT"), WOW64_BATCH).unwrap();
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    otw_vm::win32::crt::prepare_drive();

    let shared = Rc::new(RefCell::new(SharedState::default()));
    let pid = otw_vm::win32::kobj::with(|k| k.new_pid(0, false));
    shared.borrow_mut().pid = pid;
    NestedLauncher::new().install(&shared);
    let id = console::with(|s| {
        let id = s.create("test");
        s.attach(pid, id);
        id
    });
    let vm = Vm::from_drive(b"C:\\WINDOWS\\SysWOW64\\cmd.exe", b"cmd.exe /c C:\\OTW\\TEST.BAT", shared).expect("loads");
    assert_eq!(vm.run().expect("runs").exit_code, 0);

    let lines: Vec<String> = console::with(|s| {
        let screen = s.consoles[&id].screen();
        (0..screen.cursor.1 + 1).map(|y| screen.line_text(y)).collect()
    });
    let text = lines.join("\n");
    for (who, sees) in [("self", "SysWOW64"), ("system32", "SysWOW64"), ("sysnative", "System32"), ("bare", "SysWOW64")] {
        assert!(text.contains(&format!("{who} sees {sees}")), "{who}: {text}");
        // #535: Sysnative's is the 64-bit command prompt.
        let arch = if who == "sysnative" { "AMD64" } else { "x86" };
        assert!(text.contains(&format!("{who} runs on {arch}")), "{who}: {text}");
    }
    assert_eq!(text.matches(" sees ").count(), 4, "each sees one: {text}");
    let _ = fs::remove_dir_all(&drive);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
