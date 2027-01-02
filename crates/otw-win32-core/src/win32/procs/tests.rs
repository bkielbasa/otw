#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::cell::Cell;

use super::api::{self, IDLE_PID, SYSTEM_PID};
use super::*;
use crate::win32::nt6::testing::{read_wide, Sparse};
use crate::win32::security::{Sid, Token};
use crate::win32::GuestWindow;

std::thread_local! {
    /// How far this test's clock is ahead (to let five seconds pass).
    pub static SKEW: Cell<u64> = const { Cell::new(0) };
}

fn later(us: u64) {
    SKEW.with(|s| s.set(s.get() + us));
}

const BUFFER: u32 = 0x10_0000;
const OUT: u32 = 0x2000;

fn user(name: &str, rid: u32, admin: bool, elevated: bool) -> Token {
    Token::user(name, Sid::new(5, &[21, 1, 2, 3, rid]), admin, &format!("C:\\Users\\{name}"), elevated)
}

/// A process of its own (a 32- or 64-bit one), with a program path and a
/// window titled `title`.
fn process(x64: bool, path: &str, title: &str) -> (ApiContext, Sparse) {
    let ctx = ApiContext::default();
    let pid = kobj::with(|k| k.new_pid(0, false));
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.pid = pid;
        shared.x64 = x64;
        shared.program_path = path.as_bytes().to_vec();
        shared.token = user("ann", 1001, false, false);
        shared.gui.windows.push(GuestWindow { hwnd: 0x10_0002 + pid, thread: 1, title: title.into(), visible: true, ..GuestWindow::default() });
    }
    (ctx, Sparse::new(if x64 { 8 } else { 4 }))
}

fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u64]) -> u64 {
    api::call(ctx, memory, name, args).unwrap_or_else(|| panic!("{name} not handled")).wide.unwrap()
}

/// Another process's description in the table, as it would publish it.
fn other(name: &str, token: Token, parent: u32) -> Info {
    let pid = kobj::with(|k| k.new_pid(parent, false));
    let info = Info {
        pid,
        parent,
        path: format!("C:\\Program Files\\{name}"),
        token,
        threads: vec![1, 2, 3],
        handles: 40,
        working_set: 8 << 20,
        private: 6 << 20,
        peak_working_set: 9 << 20,
        peak_private: 7 << 20,
        modules: vec![Module { name: name.into(), path: format!("C:\\Program Files\\{name}"), base: 0x40_0000, size: 0x2_0000 }],
        windows: vec![Window { hwnd: 0x20_0002 + pid, thread: 1, title: format!("{name} window"), visible: true }],
        ..Info::default()
    };
    put(info.clone());
    info
}

fn ended(pid: u32) {
    kobj::with(|k| k.end(pid, 0));
    forget(pid);
}

/// #932: the unit tests of one process shared the table, and a shell
/// test's launcher listed the window another test had put there for its
/// Task Manager. A test's table is its thread's.
pub(super) fn process_for_modules(x64: bool, path: &str) -> (ApiContext, Sparse) {
    process(x64, path, "")
}

#[test]
fn a_unit_tests_processes_are_its_own() {
    let mine = other("MINE.EXE", Token::legacy(), 0);
    let mine_pid = mine.pid;
    let theirs = ::std::thread::spawn(move || {
        let before: Vec<u32> = snapshot().iter().map(|i| i.pid).collect();
        let theirs = other("THEIRS.EXE", Token::legacy(), 0);
        (before, theirs.pid, find(mine_pid).is_some(), snapshot().len())
    })
    .join()
    .unwrap();
    assert!(theirs.0.is_empty(), "another test's thread starts with no processes: {:?}", theirs.0);
    assert!(!theirs.2, "and does not find this one's");
    assert_eq!(theirs.3, 1, "only its own");
    // Nor does this one see the other's.
    let pids: Vec<u32> = snapshot().iter().map(|i| i.pid).collect();
    assert_eq!(pids, [mine.pid]);
    assert!(find(theirs.1).is_none() && heartbeat_of(theirs.1).is_none());
    ended(mine.pid);
    assert!(snapshot().is_empty());
}

#[test]
fn a_thread_that_stops_looking_for_messages_is_not_responding_after_five_seconds() {
    let beat = Heartbeat::default();
    // Starting up: never looked yet.
    assert!(!beat.hung(1, 100 * HUNG_AFTER_US));
    beat.pumped(1, 1_000);
    assert!(!beat.hung(1, 1_000 + HUNG_AFTER_US - 1));
    assert!(beat.hung(1, 1_000 + HUNG_AFTER_US));
    // Waiting for a message is answering.
    beat.waits(1, 2_000);
    assert!(!beat.hung(1, 2_000 + 10 * HUNG_AFTER_US));
    // Windows of any thread: all of them must have stopped.
    beat.pumped(1, 0);
    beat.pumped(2, 50 * HUNG_AFTER_US);
    assert!(!beat.hung(0, 50 * HUNG_AFTER_US + 1), "thread 2 answers");
    assert!(beat.hung(0, 51 * HUNG_AFTER_US));
    beat.ended(2);
    beat.ended(1);
    assert!(!beat.hung(0, 100 * HUNG_AFTER_US));
}

/// #872: the window Alt+F4 would close does not answer when its thread
/// stopped looking for messages: the foreground window if it is the
/// process's, else its active window, else its topmost visible one.
#[test]
fn the_window_with_the_keyboard_does_not_answer_when_its_thread_stopped_looking() {
    let (ctx, _memory) = process(false, "C:\\HANG.EXE", "Hang");
    let (first, beat) = {
        let mut shared = ctx.shared.borrow_mut();
        let first = shared.gui.windows[0].hwnd;
        // A second window, of a thread that goes on looking.
        shared.gui.windows.push(GuestWindow { hwnd: first + 2, thread: 2, title: "Alive".into(), visible: true, ..GuestWindow::default() });
        (first, shared.procs.heartbeat.clone())
    };
    let second = first + 2;
    let at = 10 * HUNG_AFTER_US;
    beat.pumped(1, at - HUNG_AFTER_US);
    beat.pumped(2, at - 1);
    let hung = |front: u32| front_window_hung(&ctx.shared.borrow(), front, at);
    // The foreground window decides.
    assert!(hung(first), "thread 1 stopped looking five seconds ago");
    assert!(!hung(second), "thread 2 looks");
    // Not this process's (or none): its active window.
    ctx.shared.borrow_mut().gui.active_hwnd = first;
    assert!(hung(0) && hung(0x7777_0000));
    ctx.shared.borrow_mut().gui.active_hwnd = second;
    assert!(!hung(0));
    // No active window: the topmost visible one that is not minimized.
    ctx.shared.borrow_mut().gui.active_hwnd = 0;
    assert!(!hung(0), "the second window is on top");
    ctx.shared.borrow_mut().gui.windows[1].minimized = true;
    assert!(hung(0), "the first one is what shows");
    // A thread waiting for a message answers.
    beat.waits(1, at - HUNG_AFTER_US);
    assert!(!hung(first));
    // One hold keeps the process's lock from the desktop since `at` (#563):
    // thread 2, which looked before, does not answer; thread 1 waits for a
    // message and does (#2026).
    beat.set_kept(Some(at));
    assert!(hung(second) && !hung(first));
    beat.set_kept(None);
    // Nothing shown: nothing to close.
    for window in ctx.shared.borrow_mut().gui.windows.iter_mut() {
        window.visible = false;
    }
    beat.pumped(1, 0);
    assert!(!hung(0));
    ended(ctx.shared.borrow().pid);
}

/// #563, #2026: a process one hold of whose lock kept it from the
/// desktop for five seconds: its threads that did not look for messages
/// since the hold began (none could: a look needs the lock), or never
/// did, do not answer (their windows, the process in Task Manager, End
/// task ending it at once rather than asking it to close), until the
/// desktop has its lock again; a thread waiting for a message answers.
#[test]
fn a_process_that_keeps_its_lock_from_the_desktop_does_not_answer() {
    let beat = Heartbeat::default();
    beat.waits(1, 1_000);
    beat.pumped(2, 1_500);
    assert!(!beat.hung(1, 2_000) && !beat.hung(2, 2_000));
    beat.set_kept(Some(1_800));
    assert_eq!(beat.kept(), Some(1_800));
    assert!(!beat.hung(1, 2_000), "a thread waiting for messages answers, the lock kept or not");
    assert!(beat.hung(2, 2_000), "one that looked before the hold began does not");
    assert!(!beat.hung(0, 2_000), "windows any thread takes: thread 1 waits");
    assert!(beat.hung(7, 2_000), "a thread that never looked does not");
    beat.set_kept(None);
    assert!(!beat.hung(2, 2_000) && !beat.hung(7, 2_000));
    assert_eq!(beat.kept(), None);

    let info = other("BUSY.EXE", user("ann", 1001, false, false), 0);
    let at = now();
    assert!(!find(info.pid).unwrap().hung(at), "never looked for messages: starting");
    heartbeat_of(info.pid).unwrap().set_kept(Some(at));
    assert!(find(info.pid).unwrap().hung(at));
    assert!(window_hung(info.pid, info.windows[0].hwnd, at));
    heartbeat_of(info.pid).unwrap().set_kept(None);
    assert!(!find(info.pid).unwrap().hung(at));
    ended(info.pid);
}

/// #3038: what tells a program that asks the user something, inside a
/// message it has not answered, from a hung one.
#[test]
fn a_window_takes_messages_while_its_thread_looks_or_waits_for_them() {
    let info = other("EDITOR.EXE", user("ann", 1001, false, false), 0);
    let hwnd = info.windows[0].hwnd;
    let takes = |now: u64| window_takes_messages(info.pid, hwnd, now);
    let beat = heartbeat_of(info.pid).unwrap();
    assert!(!takes(1_000), "it never looked: nothing asked yet");
    beat.pumped(2, 1_000);
    assert!(!takes(1_000), "another thread's look");
    beat.pumped(1, 1_000);
    assert!(takes(1_000 + HUNG_AFTER_US - 1));
    assert!(!takes(1_000 + HUNG_AFTER_US));
    beat.waits(1, 1_000);
    assert!(takes(1_000 + 10 * HUNG_AFTER_US), "a question nobody answers");
    ended(info.pid);
    assert!(!takes(1_000));
}

#[test]
fn is_hung_app_window_follows_the_message_loop_of_this_and_other_processes() {
    let (ctx, mut memory) = process(true, "C:\\APP.EXE", "App");
    let hwnd = ctx.shared.borrow().gui.windows[0].hwnd;
    pumped(&ctx, &mut memory, 1);
    assert_eq!(call(&ctx, &mut memory, "IsHungAppWindow", &[hwnd as u64]), 0);
    later(HUNG_AFTER_US + 1);
    assert_eq!(call(&ctx, &mut memory, "IsHungAppWindow", &[hwnd as u64]), 1);
    // A thread waiting in GetMessage answers.
    waits(&ctx, 1);
    later(HUNG_AFTER_US + 1);
    assert_eq!(call(&ctx, &mut memory, "IsHungAppWindow", &[hwnd as u64]), 0);

    // Another process's window, as its process last told of it.
    let (asker, mut asker_memory) = process(false, "C:\\SPY.EXE", "Spy");
    pumped(&ctx, &mut memory, 1);
    publish(&ctx, &mut memory);
    kobj::with(|k| k.add_window(hwnd, ctx.shared.borrow().pid));
    assert_eq!(call(&asker, &mut asker_memory, "IsHungAppWindow", &[hwnd as u64]), 0);
    later(HUNG_AFTER_US + 1);
    assert_eq!(call(&asker, &mut asker_memory, "IsHungAppWindow", &[hwnd as u64]), 1);
    let pid = ctx.shared.borrow().pid;
    assert!(find(pid).unwrap().hung(now()));
    ended(pid);
    ended(asker.shared.borrow().pid);
}

#[test]
fn a_process_tells_of_its_program_windows_threads_and_memory() {
    let (ctx, mut memory) = process(false, "C:\\Program Files\\Notepad++\\notepad++.exe", "new 1 - Notepad++");
    publish(&ctx, &mut memory);
    let pid = ctx.shared.borrow().pid;
    let info = find(pid).expect("published");
    assert_eq!(info.name(), "notepad++.exe");
    assert_eq!(info.title(), Some("new 1 - Notepad++"));
    assert_eq!(info.threads, vec![1]);
    assert_eq!(info.token.user.name, "ann");
    assert!(info.created > 0);
    assert_eq!(info.modules[0].path, "C:\\Program Files\\Notepad++\\notepad++.exe");
    // An ended process leaves the list.
    ended(pid);
    kobj::with(|k| k.end(pid, 0));
    put(info);
    assert!(find(pid).is_none());
}

#[test]
fn enum_processes_lists_the_system_and_every_program() {
    let (ctx, mut memory) = process(false, "C:\\TASKS.EXE", "Tasks");
    let notepad = other("NOTEPAD.EXE", user("ann", 1001, false, false), 0);
    assert_eq!(call(&ctx, &mut memory, "K32EnumProcesses", &[BUFFER as u64, 4096, OUT as u64]), 1);
    let bytes = memory.read_u32(OUT).unwrap();
    let ids: Vec<u32> = (0..bytes / 4).map(|i| memory.read_u32(BUFFER + i * 4).unwrap()).collect();
    assert_eq!(&ids[..2], &[IDLE_PID, SYSTEM_PID]);
    assert!(ids.contains(&notepad.pid) && ids.contains(&ctx.shared.borrow().pid));
    // A buffer for two gets two.
    call(&ctx, &mut memory, "EnumProcesses", &[BUFFER as u64, 8, OUT as u64]);
    assert_eq!(memory.read_u32(OUT), Some(8));
    ended(notepad.pid);
    ended(ctx.shared.borrow().pid);
}

#[test]
fn toolhelp_snapshots_list_processes_threads_and_modules_in_each_layout() {
    for (x64, wide, size, exe) in [(false, false, 296, 36), (false, true, 556, 36), (true, false, 304, 44), (true, true, 568, 44)] {
        let (ctx, mut memory) = process(x64, "C:\\WALK.EXE", "Walk");
        let me = ctx.shared.borrow().pid;
        let child = other("CHILD.EXE", user("ann", 1001, false, false), me);
        let snap = call(&ctx, &mut memory, "CreateToolhelp32Snapshot", &[0x2 | 0x4, 0]);
        assert_ne!(snap, u64::MAX);
        let (first, next) = if wide { ("Process32FirstW", "Process32NextW") } else { ("Process32First", "Process32Next") };
        memory.write_u32(BUFFER, size).unwrap();
        let mut seen = Vec::new();
        let mut ok = call(&ctx, &mut memory, first, &[snap, BUFFER as u64]);
        while ok == 1 {
            let pid = memory.read_u32(BUFFER + 8).unwrap();
            let name = if wide {
                read_wide(&mut memory, BUFFER + exe)
            } else {
                String::from_utf8_lossy(&crate::win32::read_cstr(&mut memory, BUFFER + exe)).into_owned()
            };
            let (threads, parent) = if x64 { (memory.read_u32(BUFFER + 28).unwrap(), memory.read_u32(BUFFER + 32).unwrap()) } else { (memory.read_u32(BUFFER + 20).unwrap(), memory.read_u32(BUFFER + 24).unwrap()) };
            seen.push((pid, name, threads, parent));
            ok = call(&ctx, &mut memory, next, &[snap, BUFFER as u64]);
        }
        assert_eq!(ctx.shared.borrow().last_error, 18, "ERROR_NO_MORE_FILES");
        assert_eq!(seen[0].1, "System Idle Process");
        assert_eq!(seen[1].1, "System");
        assert!(seen.iter().any(|s| s.0 == me && s.1 == "WALK.EXE"));
        assert!(seen.iter().any(|s| *s == (child.pid, "CHILD.EXE".to_string(), 3, me)));
        // Threads: the child's three.
        assert_eq!(call(&ctx, &mut memory, "Thread32First", &[snap, BUFFER as u64]), 1);
        let mut threads = 0;
        loop {
            if memory.read_u32(BUFFER + 12) == Some(child.pid) {
                threads += 1;
            }
            if call(&ctx, &mut memory, "Thread32Next", &[snap, BUFFER as u64]) == 0 {
                break;
            }
        }
        assert_eq!(threads, 3);
        // The modules of the child (the user's own program).
        let modules = call(&ctx, &mut memory, "CreateToolhelp32Snapshot", &[0x8 | 0x10, child.pid as u64]);
        let first = if wide { "Module32FirstW" } else { "Module32First" };
        assert_eq!(call(&ctx, &mut memory, first, &[modules, BUFFER as u64]), 1);
        let (name_at, path_at) = match (x64, wide) {
            (false, false) => (32, 288),
            (false, true) => (32, 544),
            (true, false) => (48, 304),
            (true, true) => (48, 560),
        };
        let text = |memory: &mut Sparse, at: u32| if wide { read_wide(memory, BUFFER + at) } else { String::from_utf8_lossy(&crate::win32::read_cstr(memory, BUFFER + at)).into_owned() };
        assert_eq!(text(&mut memory, name_at), "CHILD.EXE");
        assert_eq!(text(&mut memory, path_at), "C:\\Program Files\\CHILD.EXE");
        ended(child.pid);
        ended(me);
    }
}

#[test]
fn another_users_modules_and_memory_are_closed_to_a_standard_user() {
    let (ctx, mut memory) = process(true, "C:\\WALK.EXE", "Walk");
    let theirs = other("SECRET.EXE", user("bob", 1002, false, false), 0);
    assert_eq!(call(&ctx, &mut memory, "CreateToolhelp32Snapshot", &[0x8, theirs.pid as u64]), u64::MAX);
    assert_eq!(ctx.shared.borrow().last_error, 5);
    let handle = crate::win32::sync::open_process(&ctx, theirs.pid);
    assert_eq!(call(&ctx, &mut memory, "K32GetProcessMemoryInfo", &[handle as u64, BUFFER as u64, 80]), 0);
    // Their program's name is no secret.
    let n = call(&ctx, &mut memory, "K32GetModuleFileNameExW", &[handle as u64, 0, BUFFER as u64, 260]);
    assert_eq!(read_wide(&mut memory, BUFFER), "C:\\Program Files\\SECRET.EXE");
    assert_eq!(n, 27);
    ended(theirs.pid);
    ended(ctx.shared.borrow().pid);
}

/// A DLL OTW provides, which another process's list does not hold, by its
/// handle: for a process of the caller's width, whose handles and system
/// folder are the caller's (#2545).
#[test]
fn a_system_dll_of_another_process_of_the_same_width_is_named() {
    for x64 in [false, true] {
        let (ctx, mut memory) = process(x64, "C:\\SPY.EXE", "Spy");
        let mut target = other("TARGET.EXE", user("ann", 1001, false, false), 0);
        target.x64 = x64;
        put(target.clone());
        let handle = crate::win32::sync::open_process(&ctx, target.pid) as u64;
        let kernel32 = u64::from(if x64 { crate::kernel::memory::KERNEL32_HANDLE64 } else { 0xBFF7_0000 });
        // (A 32-bit program that needs no NT: no WOW64 folder.)
        let path = "C:\\WINDOWS\\SYSTEM\\KERNEL32.dll";
        assert_eq!(call(&ctx, &mut memory, "K32GetModuleFileNameExW", &[handle, kernel32, BUFFER as u64, 260]), path.len() as u64, "x64 {x64}");
        assert_eq!(read_wide(&mut memory, BUFFER), path);
        assert_eq!(call(&ctx, &mut memory, "GetModuleBaseNameW", &[handle, kernel32, BUFFER as u64, 260]), 12);
        assert_eq!(read_wide(&mut memory, BUFFER), "KERNEL32.dll");
        // Of the other width: the handle is none of its modules'.
        target.x64 = !x64;
        put(target.clone());
        assert_eq!(call(&ctx, &mut memory, "K32GetModuleFileNameExW", &[handle, kernel32, BUFFER as u64, 260]), 0);
        assert_eq!(ctx.shared.borrow().last_error, 6);
        ended(target.pid);
        ended(ctx.shared.borrow().pid);
    }
}

#[test]
fn psapi_names_and_memory_of_another_process() {
    let (ctx, mut memory) = process(true, "C:\\SPY.EXE", "Spy");
    let target = other("TARGET.EXE", user("ann", 1001, false, false), 0);
    let handle = crate::win32::sync::open_process(&ctx, target.pid) as u64;
    assert_eq!(call(&ctx, &mut memory, "GetModuleBaseNameW", &[handle, 0, BUFFER as u64, 260]), 10);
    assert_eq!(read_wide(&mut memory, BUFFER), "TARGET.EXE");
    // Too small: cut, with ERROR_INSUFFICIENT_BUFFER.
    assert_eq!(call(&ctx, &mut memory, "K32GetModuleFileNameExW", &[handle, 0, BUFFER as u64, 5]), 4);
    assert_eq!(read_wide(&mut memory, BUFFER), "C:\\P");
    assert_eq!(ctx.shared.borrow().last_error, 122);
    assert_eq!(call(&ctx, &mut memory, "K32GetProcessImageFileNameW", &[handle, BUFFER as u64, 260]), 48);
    assert_eq!(read_wide(&mut memory, BUFFER), "\\Device\\HarddiskVolume1\\Program Files\\TARGET.EXE");
    memory.write_u32(OUT, 260).unwrap();
    assert_eq!(call(&ctx, &mut memory, "QueryFullProcessImageNameW", &[handle, 0, BUFFER as u64, OUT as u64]), 1);
    assert_eq!(memory.read_u32(OUT), Some(27));
    // PROCESS_MEMORY_COUNTERS_EX of a 64-bit process: 80 bytes.
    assert_eq!(call(&ctx, &mut memory, "K32GetProcessMemoryInfo", &[handle, BUFFER as u64, 80]), 1);
    assert_eq!(memory.read_u64(BUFFER + 16), Some(8 << 20), "WorkingSetSize");
    assert_eq!(memory.read_u64(BUFFER + 72), Some(6 << 20), "PrivateUsage");
    assert_eq!(call(&ctx, &mut memory, "GetProcessHandleCount", &[handle, OUT as u64]), 1);
    assert_eq!(memory.read_u32(OUT), Some(40));
    assert_eq!(call(&ctx, &mut memory, "K32EnumProcessModules", &[handle, BUFFER as u64, 64, OUT as u64]), 1);
    assert_eq!((memory.read_u64(BUFFER), memory.read_u32(OUT)), (Some(0x40_0000), Some(8)));
    // Its times: its start, no exit.
    assert_eq!(call(&ctx, &mut memory, "GetProcessTimes", &[handle, OUT as u64, OUT as u64 + 8, OUT as u64 + 16, OUT as u64 + 24]), 1);
    assert_eq!(memory.read_u64(OUT + 8), Some(0));
    ended(target.pid);
    ended(ctx.shared.borrow().pid);
}

#[test]
fn a_functions_give_program_names_in_the_code_page_as_their_best_fit() {
    // #716: Windows converts a name for an A caller with the ANSI code
    // page's best fits (RtlUnicodeToMultiByteN): "Żółw" is "Zólw" in
    // 1252, '?' for what has none (漢); W callers get it whole.
    let (ctx, mut memory) = process(false, "C:\\SPY.EXE", "Spy");
    let target = other("Żółw 漢.EXE", user("ann", 1001, false, false), 0);
    let handle = crate::win32::sync::open_process(&ctx, target.pid) as u64;
    let ansi = |memory: &mut Sparse| crate::win32::read_cstr(memory, BUFFER);
    let path = b"C:\\Program Files\\Z\xf3lw ?.EXE";
    assert_eq!(call(&ctx, &mut memory, "K32GetModuleFileNameExA", &[handle, 0, BUFFER as u64, 260]), path.len() as u64);
    assert_eq!(ansi(&mut memory), path);
    assert_eq!(call(&ctx, &mut memory, "GetModuleBaseNameA", &[handle, 0, BUFFER as u64, 260]), 10);
    assert_eq!(ansi(&mut memory), b"Z\xf3lw ?.EXE");
    assert_eq!(call(&ctx, &mut memory, "GetModuleBaseNameW", &[handle, 0, BUFFER as u64, 260]), 10);
    assert_eq!(read_wide(&mut memory, BUFFER), "Żółw 漢.EXE");
    memory.write_u32(OUT, 260).unwrap();
    assert_eq!(call(&ctx, &mut memory, "QueryFullProcessImageNameA", &[handle, 0, BUFFER as u64, OUT as u64]), 1);
    // QueryFullProcessImageNameA alone converts without best fit (#824):
    // WCTOMB.EXE run from C:\OTW\Żółw on Windows Server 2025
    // (10.0.26100.34034, windows-oracle run 50305170450; the same on
    // Server 2022) gets C:\OTW\?ó?w\WCTOMB.EXE from it and
    // C:\OTW\Zólw\WCTOMB.EXE from GetModuleFileNameA.
    let exact = b"C:\\Program Files\\?\xf3?w ?.EXE";
    assert_eq!((ansi(&mut memory), memory.read_u32(OUT)), (exact.to_vec(), Some(exact.len() as u32)));
    // Too small a buffer for it and its zero: ERROR_INSUFFICIENT_BUFFER.
    memory.write_u32(OUT, exact.len() as u32).unwrap();
    assert_eq!(call(&ctx, &mut memory, "QueryFullProcessImageNameA", &[handle, 0, BUFFER as u64, OUT as u64]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 122);
    assert_eq!(call(&ctx, &mut memory, "K32GetProcessImageFileNameA", &[handle, BUFFER as u64, 260]), 48);
    assert_eq!(ansi(&mut memory), b"\\Device\\HarddiskVolume1\\Program Files\\Z\xf3lw ?.EXE");
    // Toolhelp's PROCESSENTRY32 (szExeFile at 36 in a 32-bit one).
    let snap = call(&ctx, &mut memory, "CreateToolhelp32Snapshot", &[0x2, 0]);
    memory.write_u32(BUFFER, 296).unwrap();
    let mut names = Vec::new();
    let mut ok = call(&ctx, &mut memory, "Process32First", &[snap, BUFFER as u64]);
    while ok == 1 {
        names.push(crate::win32::read_cstr(&mut memory, BUFFER + 36));
        ok = call(&ctx, &mut memory, "Process32Next", &[snap, BUFFER as u64]);
    }
    assert!(names.contains(&b"Z\xf3lw ?.EXE".to_vec()), "{names:?}");
    ended(target.pid);
    ended(ctx.shared.borrow().pid);
}

#[test]
fn system_times_add_up_and_kernel_time_includes_idle() {
    let (ctx, mut memory) = process(false, "C:\\X.EXE", "X");
    assert_eq!(call(&ctx, &mut memory, "GetSystemTimes", &[OUT as u64, OUT as u64 + 8, OUT as u64 + 16]), 1);
    let (idle, kernel) = (memory.read_u64(OUT).unwrap(), memory.read_u64(OUT + 8).unwrap());
    assert!(kernel >= idle);
    ended(ctx.shared.borrow().pid);
}

fn u16_at(memory: &mut Sparse, va: u32) -> u16 {
    let b = memory.read_bytes(va, 2).unwrap();
    u16::from_le_bytes([b[0], b[1]])
}

/// Walk SYSTEM_PROCESS_INFORMATION entries: (pid, parent, name, threads).
fn walk(memory: &mut Sparse, x64: bool) -> Vec<(u32, u32, String, u32)> {
    let mut out = Vec::new();
    let mut at = BUFFER;
    loop {
        let next = memory.read_u32(at).unwrap();
        let threads = memory.read_u32(at + 4).unwrap();
        let (length, buffer, pid, parent) = if x64 {
            (u16_at(memory, at + 56), memory.read_u32(at + 64).unwrap(), memory.read_u32(at + 80).unwrap(), memory.read_u32(at + 88).unwrap())
        } else {
            (u16_at(memory, at + 56), memory.read_u32(at + 60).unwrap(), memory.read_u32(at + 68).unwrap(), memory.read_u32(at + 72).unwrap())
        };
        let name = if buffer == 0 { String::new() } else { read_wide(memory, buffer) };
        assert_eq!(name.encode_utf16().count() * 2, length as usize);
        out.push((pid, parent, name, threads));
        if next == 0 {
            return out;
        }
        at += next;
    }
}

#[test]
fn nt_query_system_information_lists_processes_with_their_threads() {
    for x64 in [false, true] {
        let (ctx, mut memory) = process(x64, "C:\\PROCEXP.EXE", "Process Explorer");
        let me = ctx.shared.borrow().pid;
        let child = other("FIREFOX.EXE", user("ann", 1001, false, false), me);
        // Too small: the length needed.
        assert_eq!(call(&ctx, &mut memory, "NtQuerySystemInformation", &[5, BUFFER as u64, 16, OUT as u64]), 0xC000_0004);
        let needed = memory.read_u32(OUT).unwrap();
        assert!(needed > 3 * if x64 { 256 } else { 184 });
        // (Room to spare: other tests' processes come and go meanwhile.)
        assert_eq!(call(&ctx, &mut memory, "NtQuerySystemInformation", &[5, BUFFER as u64, needed as u64 + 0x10000, OUT as u64]), 0);
        let list = walk(&mut memory, x64);
        assert_eq!((list[0].0, list[0].2.as_str()), (IDLE_PID, ""));
        assert_eq!(list[1].2, "System");
        assert!(list.iter().any(|e| *e == (child.pid, me, "FIREFOX.EXE".to_string(), 3)));
        assert!(list.iter().any(|e| e.0 == me && e.2 == "PROCEXP.EXE"));
        // A thread's client id names its process.
        let header = if x64 { 256 } else { 184 };
        let pid_at = if x64 { 40 } else { 32 };
        assert_eq!(memory.read_u32(BUFFER + header + pid_at), Some(IDLE_PID));
        // The processors, each.
        let cpus = crate::platform::load::cpu_count() as u64;
        assert_eq!(call(&ctx, &mut memory, "NtQuerySystemInformation", &[8, BUFFER as u64, 48 * cpus, OUT as u64]), 0);
        assert_eq!(memory.read_u32(OUT), Some(48 * cpus as u32));
        // SystemBasicInformation: the page size, the processors.
        assert_eq!(call(&ctx, &mut memory, "NtQuerySystemInformation", &[0, BUFFER as u64, 64, OUT as u64]), 0);
        assert_eq!(memory.read_u32(BUFFER + 8), Some(0x1000));
        assert_eq!(memory.read_u32(OUT), Some(if x64 { 64 } else { 44 }));
        assert_eq!(call(&ctx, &mut memory, "NtQuerySystemInformation", &[0x99, BUFFER as u64, 64, OUT as u64]), 0xC000_0002);
        ended(child.pid);
        ended(me);
    }
}

/// VLC's NSIS installer closes every process named `vlc.exe` before it
/// installs (nsProcess: NtQuerySystemInformation's process list, then
/// OpenProcess, EnumWindows, TerminateProcess). An installer saved as
/// `vlc.exe` finds itself and ends, exit code 0, with only the empty
/// install folder made: on Windows as on OTW (#579). This process is
/// listed by its file name as started, and a handle OpenProcess gives
/// for its own id ends it.
#[test]
fn an_installer_named_like_its_program_finds_and_ends_itself() {
    use crate::kernel::pe::ImportName;
    let (ctx, mut memory) = process(false, "C:\\inst\\vlc.exe", "");
    let me = ctx.shared.borrow().pid;
    assert_eq!(call(&ctx, &mut memory, "NtQuerySystemInformation", &[5, BUFFER as u64, 0x8_0000, OUT as u64]), 0);
    assert!(walk(&mut memory, false).iter().any(|e| e.0 == me && e.2 == "vlc.exe"));
    let kernel32 = |memory: &mut Sparse, name: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(&ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}"))
    };
    // PROCESS_TERMINATE | PROCESS_QUERY_INFORMATION | SYNCHRONIZE, as nsProcess asks.
    let handle = kernel32(&mut memory, "OpenProcess", &[0x0010_0401, 0, me]).value;
    assert_ne!(handle, 0);
    let outcome = kernel32(&mut memory, "TerminateProcess", &[handle, 0]);
    assert_eq!(outcome.exit_code, Some(0), "the process ends itself");
    ended(me);
}

#[test]
fn a_standard_user_ends_only_their_own_unelevated_programs() {
    let ann = user("ann", 1001, false, false);
    let bob = user("bob", 1002, true, false);
    let bob_elevated = user("bob", 1002, true, true);
    assert!(may_end(&ann, &ann));
    assert!(!may_end(&ann, &bob));
    assert!(!may_end(&bob, &bob_elevated), "an elevated program, by its own user unelevated");
    assert!(may_end(&bob_elevated, &ann), "an administrator with full rights");
    assert!(may_end(&Token::legacy(), &ann));
}

#[test]
fn terminate_process_is_denied_for_another_users_program() {
    let (ctx, mut memory) = process(false, "C:\\KILL.EXE", "Kill");
    let theirs = other("THEIRS.EXE", user("bob", 1002, false, false), 0);
    let mine = other("MINE.EXE", user("ann", 1001, false, false), 0);
    for (info, allowed) in [(&theirs, false), (&mine, true)] {
        let handle = kobj::with(|k| k.process_handle(ctx.shared.borrow().pid, info.pid).unwrap());
        let args: Vec<u64> = vec![handle as u64, 1];
        let outcome = crate::win32::ipc::call(&ctx, &mut memory, "TerminateProcess", &args).unwrap();
        assert_eq!(outcome.wide.unwrap_or(outcome.value as u64) != 0, allowed);
        assert_eq!(kobj::exit_code(info.pid).is_some(), allowed);
    }
    ended(theirs.pid);
    ended(ctx.shared.borrow().pid);
}

#[test]
fn ending_a_process_tree_takes_its_children_and_theirs() {
    let parent = other("A.EXE", Token::legacy(), 0);
    let child = other("B.EXE", Token::legacy(), parent.pid);
    let grandchild = other("C.EXE", Token::legacy(), child.pid);
    let stranger = other("D.EXE", Token::legacy(), 0);
    let all = snapshot();
    assert_eq!(tree(parent.pid, &all), vec![parent.pid, child.pid, grandchild.pid]);
    assert!(terminate(child.pid, 1));
    assert!(!terminate(child.pid, 1), "once");
    assert_eq!(kobj::exit_code(child.pid), Some(1));
    assert!(find(child.pid).is_none());
    for info in [parent, grandchild, stranger] {
        ended(info.pid);
    }
}

#[test]
fn asking_a_program_to_close_posts_wm_close_to_its_windows() {
    let info = other("ASKED.EXE", Token::legacy(), 0);
    assert!(ask_to_close(info.pid));
    let inbox = kobj::with(|k| k.inbox.get(&info.pid).cloned().unwrap_or_default());
    assert_eq!(inbox.len(), 1);
    assert_eq!((inbox[0].hwnd, inbox[0].message), (info.windows[0].hwnd, 0x0010));
    let windowless = Info { windows: Vec::new(), ..other("QUIET.EXE", Token::legacy(), 0) };
    put(windowless.clone());
    assert!(!ask_to_close(windowless.pid));
    ended(info.pid);
    ended(windowless.pid);
}

/// A program's memory whose `pump` (what a waiting thread does while
/// nothing is ready) notes how its thread's heartbeat looks meanwhile.
struct Waiting {
    memory: Sparse,
    beat: Arc<Heartbeat>,
    seen: Vec<Option<Pump>>,
}

impl GuestMemory for Waiting {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn has_host(&self) -> bool {
        true
    }
    fn pump(&mut self, _block: bool) {
        self.seen.push(self.beat.pump(1));
    }
}

#[test]
fn a_thread_waiting_in_msg_wait_for_multiple_objects_answers() {
    // Firefox's idle threads wait for their messages there, not in
    // GetMessage (#70): a click on its window found it "not responding"
    // and went to the dialog, never to Firefox.
    let (ctx, memory) = process(true, "C:\\FIREFOX.EXE", "Firefox");
    let beat = ctx.shared.borrow().procs.heartbeat.clone();
    let mut memory = Waiting { memory, beat: beat.clone(), seen: Vec::new() };
    pumped(&ctx, &mut memory, 1);
    later(HUNG_AFTER_US + 1);
    assert!(own_window_hung(&ctx, 1), "five seconds without looking");
    // (no handles, wait for any, 30 ms, QS_ALLINPUT)
    let result = crate::win32::sync::dispatch(&ctx, &mut memory, "MsgWaitForMultipleObjects", &[0, 0, 0, 30, 0x4FF]).unwrap().value;
    assert_eq!(result, 0x102, "WAIT_TIMEOUT");
    assert!(!memory.seen.is_empty(), "it waited");
    assert!(memory.seen.iter().all(|p| p.is_some_and(|p| p.waiting)), "waiting for messages all along: {:?}", memory.seen);
    assert!(!own_window_hung(&ctx, 1));
    assert!(!beat.pump(1).unwrap().waiting, "back at work: the five seconds count from its return");
    later(HUNG_AFTER_US + 1);
    assert!(own_window_hung(&ctx, 1));
    ended(ctx.shared.borrow().pid);
}

/// CloseHandle through KERNEL32: its value.
fn close_handle(ctx: &ApiContext, memory: &mut Sparse, handle: u64) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", crate::win32::ImportName::named("CloseHandle"), &[handle as u32], 0).unwrap().value
}

#[test]
fn past_the_snapshot_cap_the_oldest_snapshot_goes_not_the_lowest_value() {
    // #1490: closed snapshots' values are handed out again (#1466), so the
    // lowest value open can be a snapshot just made; past the cap the one
    // made first goes.
    let (ctx, mut memory) = process(true, "C:\\SNAP.EXE", "Snap");
    {
        // Values for 65 handles: the 65th snapshot takes one that went back.
        let mut shared = ctx.shared.borrow_mut();
        let limit = shared.kernel_handles.frontier() + 4 * 66;
        shared.kernel_handles.set_limit(limit);
    }
    let snap = |ctx: &ApiContext, memory: &mut Sparse| {
        let handle = call(ctx, memory, "CreateToolhelp32Snapshot", &[0x2, 0]);
        assert_ne!(handle, u64::MAX);
        handle
    };
    let first: Vec<u64> = (0..api::MAX_SNAPSHOTS).map(|_| snap(&ctx, &mut memory)).collect();
    for &handle in &first[..10] {
        assert_eq!(close_handle(&ctx, &mut memory, handle), 1);
        assert!(ctx.shared.borrow().kernel_handles.is_back(handle as u32), "a closed snapshot's value goes back");
    }
    let then: Vec<u64> = (0..10).map(|_| snap(&ctx, &mut memory)).collect();
    // (The last fresh value, then those that went back, oldest first.)
    assert_eq!(&then[1..], &first[..9]);
    assert_eq!(ctx.shared.borrow().procs.snapshots.len(), api::MAX_SNAPSHOTS);
    let last = snap(&ctx, &mut memory);
    assert_eq!(last, first[9]);
    let open: Vec<u64> = ctx.shared.borrow().procs.snapshots.keys().map(|&h| u64::from(h)).collect();
    assert_eq!(open.len(), api::MAX_SNAPSHOTS);
    assert!(!open.contains(&first[10]), "the oldest made went");
    for handle in first[11..].iter().chain(&then).chain([&last]) {
        assert!(open.contains(handle), "{handle:#x}");
    }
    // The lowest value, a snapshot of the last ten made, still lists.
    let lowest = *open.iter().min().unwrap();
    assert!(then.contains(&lowest));
    memory.write_u32(BUFFER, 304).unwrap();
    assert_eq!(call(&ctx, &mut memory, "Process32First", &[lowest, BUFFER as u64]), 1);
    ended(ctx.shared.borrow().pid);
}

#[test]
fn module_information_drivers_and_working_sets_as_windows_answers() {
    // WinSCP's JCL looks these up at start and calls them (#1850,
    // `psapi1850.c`): MODULEINFO of 12 or 24 bytes; no drivers in OTW;
    // a handle that is no process or module: ERROR_INVALID_HANDLE.
    let windows = include_str!("../testdata/psapi1850-windows.txt");
    for line in [
        "GetModuleInformation(kernel32, short) -> ret=0 err=122",
        "GetModuleInformation(bogus module) -> ret=0 err=6",
        "GetModuleInformation(bogus process) -> ret=0 err=6",
        "GetDeviceDriverBaseNameW(bogus) -> n=0 err=6",
        "GetDeviceDriverFileNameA(bogus) -> n=0 err=6",
        "EmptyWorkingSet(self) -> ret=1 err=0",
        "EmptyWorkingSet(bogus) -> ret=0 err=6",
        "InitializeProcessForWsWatch(self) -> ret=1 err=0",
        "InitializeProcessForWsWatch(bogus) -> ret=0 err=6",
    ] {
        assert!(windows.contains(line), "{line}");
    }
    for x64 in [false, true] {
        let (ctx, mut memory) = process(x64, "C:\\SPY.EXE", "Spy");
        let ptr = if x64 { 8 } else { 4 };
        let target = other("TARGET.EXE", user("ann", 1001, false, false), 0);
        let handle = crate::win32::sync::open_process(&ctx, target.pid) as u64;
        let error = |ctx: &ApiContext| ctx.shared.borrow().last_error;
        let _ = memory.write_bytes(BUFFER, &[0xCC; 32]);
        assert_eq!(call(&ctx, &mut memory, "K32GetModuleInformation", &[handle, 0x40_0000, BUFFER as u64, 3 * ptr]), 1);
        assert_eq!(memory.read_u32(BUFFER), Some(0x40_0000), "lpBaseOfDll");
        assert_eq!(memory.read_u32(BUFFER + ptr as u32), Some(0x2_0000), "SizeOfImage");
        assert_eq!(memory.read_u32(BUFFER + 2 * ptr as u32), Some(0), "another process's entry point is not read");
        assert_eq!(call(&ctx, &mut memory, "GetModuleInformation", &[handle, 0, BUFFER as u64, 3 * ptr]), 1, "NULL: a module of it");
        assert_eq!(call(&ctx, &mut memory, "GetModuleInformation", &[handle, 0x40_0000, BUFFER as u64, 3 * ptr - 1]), 0);
        assert_eq!(error(&ctx), 122);
        assert_eq!(call(&ctx, &mut memory, "GetModuleInformation", &[handle, 0x1234_0000, BUFFER as u64, 3 * ptr]), 0);
        assert_eq!(error(&ctx), 6);
        assert_eq!(call(&ctx, &mut memory, "GetModuleInformation", &[0x1234, 0x40_0000, BUFFER as u64, 3 * ptr]), 0);
        assert_eq!(error(&ctx), 6);
        // This process: its entry point from the headers in memory.
        let me = u64::MAX;
        if call(&ctx, &mut memory, "GetModuleInformation", &[me, 0, BUFFER as u64, 3 * ptr]) == 1 {
            let base = memory.read_u32(BUFFER).unwrap();
            memory.write_u32(base + 0x3C, 0x80).unwrap();
            memory.write_u32(base + 0x80, 0x4550).unwrap();
            memory.write_u32(base + 0x80 + 0x28, 0x1234).unwrap();
            assert_eq!(call(&ctx, &mut memory, "GetModuleInformation", &[me, u64::from(base), BUFFER as u64, 3 * ptr]), 1);
            assert_eq!(memory.read_u32(BUFFER + 2 * ptr as u32), Some(base + 0x1234), "EntryPoint");
        }
        // No drivers.
        memory.write_u32(OUT, 0x5555).unwrap();
        assert_eq!(call(&ctx, &mut memory, "EnumDeviceDrivers", &[0, 0, OUT as u64]), 1);
        assert_eq!(memory.read_u32(OUT), Some(0));
        for name in ["GetDeviceDriverBaseNameW", "K32GetDeviceDriverBaseNameA", "GetDeviceDriverFileNameA", "K32GetDeviceDriverFileNameW"] {
            assert_eq!(call(&ctx, &mut memory, name, &[0x1234, BUFFER as u64, 260]), 0, "{name}");
            assert_eq!(error(&ctx), 6);
        }
        for name in ["EmptyWorkingSet", "K32EmptyWorkingSet", "InitializeProcessForWsWatch", "K32InitializeProcessForWsWatch"] {
            assert_eq!(call(&ctx, &mut memory, name, &[me]), 1, "{name}");
            assert_eq!(call(&ctx, &mut memory, name, &[handle]), 1, "{name}");
            assert_eq!(call(&ctx, &mut memory, name, &[0x1234]), 0, "{name}");
            assert_eq!(error(&ctx), 6);
        }
        ended(target.pid);
        ended(ctx.shared.borrow().pid);
    }
}
