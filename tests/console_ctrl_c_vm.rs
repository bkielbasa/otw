//! Ctrl+C and Ctrl+Break interrupt a console guest stuck in a pure CPU busy
//! loop (including a child process awaited by CMD.EXE) and run registered
//! console control handlers last-to-first on a separate guest thread (#48),
//! where a handler may wait for the thread it interrupted (#245).

#[path = "common/test_dir.rs"]
mod test_dir;

use std::{
    cell::RefCell,
    fs,
    rc::Rc,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use otw_vm::{
    vm::{NestedLauncher, Vm},
    win32::{console, SharedState},
};

const CTRLC_EXE: &[u8] = include_bytes!("../binaries/guests/CTRLC.EXE");
const STATUS_CONTROL_C_EXIT: u32 = 0xC000_013A;
const CTRL_C_EVENT: u32 = 0;
const CTRL_BREAK_EVENT: u32 = 1;

/// How long a wait for the guest (its READY line, its exit after a Ctrl+C)
/// may take before the test calls it a hang. Every wait returns the moment
/// its event happens, so this only ever runs out on a real hang, never on a
/// loaded host (#1418). Each wait starts after the previous event (READY
/// seen, then the Ctrl+C raised), so a slow start is not charged to the
/// Ctrl+C's budget.
const HANG_GUARD: Duration = Duration::from_secs(300);

fn console_text(id: u32) -> String {
    console::with(|s| {
        let Some(c) = s.consoles.get(&id) else {
            return String::new();
        };
        let screen = c.screen();
        (0..=screen.cursor.1)
            .map(|y| screen.line_text(y))
            .collect::<Vec<_>>()
            .join("\n")
    })
}

fn wait_for_ready(console_id: u32) {
    let deadline = Instant::now() + HANG_GUARD;
    while Instant::now() < deadline {
        if console_text(console_id).contains("READY") {
            // Let the guest settle millions of instructions into its spin loop.
            thread::sleep(Duration::from_millis(25));
            return;
        }
        thread::sleep(Duration::from_millis(5));
    }
    panic!(
        "guest did not reach READY on console {console_id}; text={:?}",
        console_text(console_id)
    );
}

fn spawn_console_vm(program: &'static [u8], cmdline: &'static [u8]) -> (u32, mpsc::Receiver<u32>) {
    let pid = otw_vm::win32::kobj::with(|k| k.new_pid(0, false));
    let console_id = console::with(|s| {
        let id = s.create("ctrlc-vm");
        s.attach(pid, id);
        id
    });
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let shared = Rc::new(RefCell::new(SharedState::default()));
        shared.borrow_mut().pid = pid;
        NestedLauncher::new().install(&shared);
        let vm = Vm::from_drive(program, cmdline, shared).expect("loads guest");
        let code = vm.run().expect("runs guest").exit_code;
        let _ = tx.send(code);
    });
    (console_id, rx)
}

#[test]
fn ctrl_c_interrupts_spinning_guest_and_handlers_run_on_another_thread() {
    let drive = test_dir::TestDir::new("ctrlc-vm");
    fs::create_dir_all(drive.join("OTW")).unwrap();
    fs::write(drive.join("OTW/CTRLC.EXE"), CTRLC_EXE).unwrap();
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");

    // 1. Pure busy loop (`jmp $`, zero API calls): Ctrl+C interrupts and exits with 0xC000013A.
    let (con0, rx0) = spawn_console_vm(b"C:\\OTW\\CTRLC.EXE", b"CTRLC.EXE 0");
    wait_for_ready(con0);
    console::raise(con0, CTRL_C_EVENT);
    let code0 = rx0
        .recv_timeout(HANG_GUARD)
        .expect("spinning guest must be interrupted by Ctrl+C");
    assert_eq!(code0, STATUS_CONTROL_C_EXIT);

    // 2. Registered handlers H1 then H2 while main thread spins on memory (`while (done == 0) {}`):
    //    H2 runs first on CtrlRoutine thread (!= main thread, matching fs:[0x24]) and returns FALSE;
    //    H1 runs second on same CtrlRoutine thread, sets done=1 and returns TRUE; main thread exits 0.
    let (con1, rx1) = spawn_console_vm(b"C:\\OTW\\CTRLC.EXE", b"CTRLC.EXE 1");
    wait_for_ready(con1);
    console::raise(con1, CTRL_C_EVENT);
    let code1 = rx1
        .recv_timeout(HANG_GUARD)
        .expect("spinning guest with handler must be interrupted by Ctrl+C");
    assert_eq!(code1, 0, "handler check failure code: {code1}");

    // 3. Handler returning FALSE on separate thread falls through to default 0xC000013A exit.
    let (con2, rx2) = spawn_console_vm(b"C:\\OTW\\CTRLC.EXE", b"CTRLC.EXE 2");
    wait_for_ready(con2);
    console::raise(con2, CTRL_C_EVENT);
    let code2 = rx2
        .recv_timeout(HANG_GUARD)
        .expect("spinning guest with FALSE handler must exit on Ctrl+C");
    assert_eq!(code2, STATUS_CONTROL_C_EXIT);
    assert!(
        console_text(con2).contains("RAN"),
        "handler returning FALSE must have run on separate thread: {:?}",
        console_text(con2)
    );

    // 4. (The 120 ms below is a check that nothing happens: a slow host
    //    only makes it weaker, never fails it.) SetConsoleCtrlHandler(NULL, TRUE) ignores Ctrl+C while spinning, but Ctrl+Break ends it.
    let (con3, rx3) = spawn_console_vm(b"C:\\OTW\\CTRLC.EXE", b"CTRLC.EXE 3");
    wait_for_ready(con3);
    console::raise(con3, CTRL_C_EVENT);
    assert!(
        rx3.recv_timeout(Duration::from_millis(120)).is_err(),
        "Ctrl+C must be ignored after SetConsoleCtrlHandler(NULL, TRUE)"
    );
    console::raise(con3, CTRL_BREAK_EVENT);
    let code3 = rx3
        .recv_timeout(HANG_GUARD)
        .expect("Ctrl+Break must interrupt guest even when Ctrl+C is ignored");
    assert_eq!(code3, STATUS_CONTROL_C_EXIT);

    // 4b. A handler that waits for the thread it interrupted (#245): it
    //     sets a flag and waits for an event the main thread sets when it
    //     sees the flag. The event arrives inside the main thread's Sleep,
    //     so the handler's thread runs nested in that call; made from
    //     inside OTW's code, the handler could not come off the CPU in its
    //     wait, which then "succeeded" at once with the event never set
    //     (the program's code 43).
    let (con5, rx5) = spawn_console_vm(b"C:\\OTW\\CTRLC.EXE", b"CTRLC.EXE 4");
    wait_for_ready(con5);
    console::raise(con5, CTRL_C_EVENT);
    let code5 = rx5
        .recv_timeout(HANG_GUARD)
        .expect("a handler waiting for the main thread must not hang both");
    assert_eq!(code5, 0, "handler check failure code: {code5}");

    // 5. CMD.EXE waiting on a spinning child: Ctrl+C terminates the child with 0xC000013A
    //    (-1073741510) while CMD.EXE survives and runs the next command.
    let (con4, rx4) = spawn_console_vm(
        b"C:\\WINDOWS\\SYSTEM\\CMD.EXE",
        b"CMD.EXE /v:on /c \"C:\\OTW\\CTRLC.EXE 0 & echo CHILD_CODE=!ERRORLEVEL! > C:\\OTW\\after.txt & exit /b 0\"",
    );
    wait_for_ready(con4);
    console::raise(con4, CTRL_C_EVENT);
    let code4 = rx4
        .recv_timeout(HANG_GUARD)
        .expect("CMD.EXE waiting on spinning child must wake when Ctrl+C kills child");
    assert_eq!(code4, 0);
    let after = fs::read_to_string(drive.join("OTW/after.txt")).unwrap();
    assert_eq!(after.trim(), format!("CHILD_CODE={}", STATUS_CONTROL_C_EXIT as i32));

    let _ = fs::remove_dir_all(&drive);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
