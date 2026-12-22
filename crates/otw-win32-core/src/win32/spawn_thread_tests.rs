//! A started program's first thread: its handle, and its id (#1220):
//! PROCESS_INFORMATION's dwThreadId and everything else that names it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use super::tests::{call, create_process, exit_code, parent, BUFFER, INFINITE, INFO, OUT, STILL_ACTIVE, WAIT_TIMEOUT};
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::Sparse, ApiContext, GuestMemory};

/// #1220: PROCESS_INFORMATION.dwThreadId is the child's first
/// thread's own id (on Windows from the namespace process ids come
/// from, never the process's), and everything that names that thread
/// agrees: the id it runs as (the TEB's ClientId, GetCurrentThreadId),
/// GetThreadId and GetProcessIdOfThread of hThread, OpenThread,
/// PostThreadMessage into its queue, AttachThreadInput and a Toolhelp
/// thread snapshot.
#[test]
fn a_started_programs_first_thread_id_is_its_own_and_names_it_everywhere() {
    static RUNS_AS: AtomicU32 = AtomicU32::new(0);
    static READY: AtomicBool = AtomicBool::new(false);
    static POSTED: AtomicBool = AtomicBool::new(false);
    static RECEIVED: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];
    static GO: AtomicBool = AtomicBool::new(false);
    static DESCRIBED: std::sync::Mutex<Option<crate::win32::procs::Info>> = std::sync::Mutex::new(None);
    fn wait(flag: &AtomicBool) {
        while !flag.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
    fn child(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
        // The id the kernel starts its first thread as.
        let id = ctx.first_thread_id();
        RUNS_AS.store(id, Ordering::SeqCst);
        // It looks for messages (a queue of its own) and is listed.
        crate::win32::user::made_call(ctx, id, "USER32.dll", &ImportName::ByName("PeekMessageA".into()));
        *DESCRIBED.lock().unwrap() = Some(crate::win32::procs::describe(ctx, memory));
        READY.store(true, Ordering::SeqCst);
        wait(&POSTED);
        crate::win32::xmsg::take(ctx);
        if let Some((thread, message)) = ctx.shared.borrow().gui.thread_posted.front() {
            RECEIVED[0].store(*thread, Ordering::SeqCst);
            RECEIVED[1].store(message.message, Ordering::SeqCst);
        }
        wait(&GO);
        0
    }
    let user = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| {
        let args = Args::new(args.iter().map(|&a| u64::from(a)).collect(), false);
        SystemCalls::call(ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value
    };
    let (ctx, mut memory) = parent(child);
    let me = ctx.shared.borrow().pid;
    let (process, thread) = create_process(&ctx, &mut memory, false, 0, None);
    let (pid, first) = (memory.read_u32(INFO + 8).unwrap(), memory.read_u32(INFO + 12).unwrap());
    assert!(first != pid && first % 4 == 0, "{first:#x} is no id of the process {pid:#x}");
    assert_eq!(crate::win32::tid::process_of(first), Some(pid), "a thread of the child");
    wait(&READY);
    assert_eq!(RUNS_AS.load(Ordering::SeqCst), first, "the id its first thread runs as");
    // The thread handle names it; the process handle names no thread.
    assert_eq!(call(&ctx, &mut memory, "GetThreadId", &[thread]), first);
    assert_eq!(call(&ctx, &mut memory, "GetThreadId", &[process]), 0);
    assert_eq!(call(&ctx, &mut memory, "GetProcessIdOfThread", &[thread]), pid);
    assert_eq!(call(&ctx, &mut memory, "GetProcessIdOfThread", &[process]), 0);
    // OpenThread of the id: that thread, the child's.
    let opened = call(&ctx, &mut memory, "OpenThread", &[0x0010_0040, 0, first]);
    assert_ne!(opened, 0);
    assert_eq!(call(&ctx, &mut memory, "GetThreadId", &[opened]), first);
    assert_eq!(call(&ctx, &mut memory, "GetProcessIdOfThread", &[opened]), pid);
    // A Toolhelp snapshot lists it as the child's (from what the
    // child tells of itself: the tests' table is each host thread's).
    crate::win32::procs::put(DESCRIBED.lock().unwrap().take().unwrap());
    let snap = call(&ctx, &mut memory, "CreateToolhelp32Snapshot", &[4, 0]);
    let _ = memory.write_u32(BUFFER, 28);
    let mut listed = Vec::new();
    let mut more = call(&ctx, &mut memory, "Thread32First", &[snap, BUFFER]);
    while more == 1 {
        listed.push((memory.read_u32(BUFFER + 8).unwrap(), memory.read_u32(BUFFER + 12).unwrap()));
        more = call(&ctx, &mut memory, "Thread32Next", &[snap, BUFFER]);
    }
    assert!(listed.contains(&(first, pid)), "{listed:x?}");
    assert!(!listed.iter().any(|&(id, _)| id == pid), "the process's id is no thread's");
    // AttachThreadInput of a GUI thread of the parent to it, and back.
    let mine = crate::win32::tid::new_thread(me);
    crate::win32::tid::became_gui(mine);
    assert_eq!(user(&ctx, &mut memory, "AttachThreadInput", &[mine, first, 1]), 1);
    assert_eq!(user(&ctx, &mut memory, "AttachThreadInput", &[mine, first, 0]), 1);
    // PostThreadMessage to the id reaches the child's first thread.
    assert_eq!(user(&ctx, &mut memory, "PostThreadMessageA", &[first, 0x8001, 1, 2]), 1);
    POSTED.store(true, Ordering::SeqCst);
    let since = std::time::Instant::now();
    while RECEIVED[0].load(Ordering::SeqCst) == 0 && since.elapsed() < std::time::Duration::from_secs(10) {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!((RECEIVED[0].load(Ordering::SeqCst), RECEIVED[1].load(Ordering::SeqCst)), (first, 0x8001));
    GO.store(true, Ordering::SeqCst);
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, INFINITE]), 0);
    crate::win32::tid::thread_ended(mine);
}

/// #1327: a started program's process and thread handles as Windows
/// tells of them (`tid1327.c`, the 32-bit run: `nt::thread_info_tests`):
/// GetProcessId of the thread handle and GetThreadId and
/// GetProcessIdOfThread of the process handle fail with
/// ERROR_INVALID_HANDLE; NtQueryInformationThread of the thread handle
/// gives the child's ids, its TEB (asked of the child) and its entry
/// point while it runs, its exit code once it ended; the process handle
/// is no thread. Windows' child was suspended: running, it tells the
/// same. Handles opened with too few rights fail with access denied
/// (#1336). Not replayed: the start address and the process's basic
/// information once the child ended (OTW asks the child for them).
#[test]
fn a_started_programs_handles_name_its_process_and_first_thread_as_on_windows() {
    use crate::win32::nt::thread_info_tests::{image, replay, Probe, X86};
    static FIRST: AtomicU32 = AtomicU32::new(0);
    static READY: AtomicBool = AtomicBool::new(false);
    static GO: AtomicBool = AtomicBool::new(false);
    fn child(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
        image(memory);
        // Its first thread's TEB, as the kernel keeps it.
        let first = ctx.first_thread_id();
        ctx.shared.borrow_mut().sync.tebs.insert(first, 0x7FFD_E000);
        FIRST.store(first, Ordering::SeqCst);
        READY.store(true, Ordering::SeqCst);
        // It runs, in calls (where it answers what it is asked).
        while !GO.load(Ordering::SeqCst) {
            call(ctx, memory, "Sleep", &[1]);
        }
        7
    }
    let (ctx, mut memory) = parent(child);
    let (process, thread) = create_process(&ctx, &mut memory, false, 0, None);
    let (pid, first) = (memory.read_u32(INFO + 8).unwrap(), memory.read_u32(INFO + 12).unwrap());
    while !READY.load(Ordering::SeqCst) {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(FIRST.load(Ordering::SeqCst), first);
    let mut probe = Probe::new(&ctx, &mut memory);
    probe.names.extend([(u64::from(pid), "child.pid"), (u64::from(first), "child.tid")]);
    let (process, thread) = (u64::from(process), u64::from(thread));
    let mut ours = vec![probe.ids("child process", process), probe.ids("child thread", thread)];
    ours.extend(probe.classes("child thread suspended", thread));
    ours.push(probe.query("child process basic", process, 0, 28, false));
    ours.push(probe.process_basic("child process", process));
    // Its thread and process opened with a query right, and with
    // SYNCHRONIZE only (#1336).
    let (limited, _) = probe.call("KERNEL32.dll", "OpenThread", &[0x800, 0, u64::from(first)]);
    ours.push(probe.ids("child thread limited", limited));
    ours.push(probe.query("child thread limited basic", limited, 0, 28, false));
    let (query, _) = probe.call("KERNEL32.dll", "OpenThread", &[0x40, 0, u64::from(first)]);
    ours.push(probe.ids("child thread query", query));
    let (synchronize, _) = probe.call("KERNEL32.dll", "OpenThread", &[0x0010_0000, 0, u64::from(first)]);
    ours.push(probe.ids("child thread synchronize", synchronize));
    ours.push(probe.query("child thread synchronize basic", synchronize, 0, 28, false));
    ours.push(probe.query("child thread synchronize start", synchronize, 9, 4, false));
    for (what, rights) in [("limited", 0x1000), ("synchronize", 0x0010_0000)] {
        let (opened, _) = probe.call("KERNEL32.dll", "OpenProcess", &[rights, 0, u64::from(pid)]);
        ours.push(probe.ids(&format!("child process {what}"), opened));
    }
    GO.store(true, Ordering::SeqCst);
    assert_eq!(probe.call("KERNEL32.dll", "WaitForSingleObject", &[process, u64::from(INFINITE)]).0, 0);
    ours.push(probe.ids("child process exited", process));
    ours.push(probe.ids("child thread exited", thread));
    ours.push(probe.query("child thread exited basic", thread, 0, 28, false));
    ours.push(probe.query("child thread exited io pending", thread, 16, 4, false));
    assert_eq!(probe.call("KERNEL32.dll", "CloseHandle", &[thread]).0, 1);
    ours.push(probe.ids("child thread closed", thread));
    replay(X86, &ours);
}

#[test]
fn create_process_returns_at_once_and_waiting_on_the_process_waits_for_its_end() {
    static GO: AtomicBool = AtomicBool::new(false);
    fn child(_: &ApiContext, _: &mut Sparse) -> u32 {
        while !GO.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        7
    }
    let (ctx, mut memory) = parent(child);
    let (process, thread) = create_process(&ctx, &mut memory, false, 0, None);
    // The child runs (and waits) while the parent goes on.
    assert_eq!(exit_code(&ctx, &mut memory, "GetExitCodeProcess", process), STILL_ACTIVE);
    assert_eq!(exit_code(&ctx, &mut memory, "GetExitCodeThread", thread), STILL_ACTIVE);
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, 0]), WAIT_TIMEOUT);
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, 20]), WAIT_TIMEOUT);
    GO.store(true, Ordering::SeqCst);
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, INFINITE]), 0);
    assert_eq!(exit_code(&ctx, &mut memory, "GetExitCodeProcess", process), 7);
    assert_eq!(exit_code(&ctx, &mut memory, "GetExitCodeThread", thread), 7);
    // WaitForMultipleObjects (all) on both handles is satisfied too.
    let _ = memory.write_bytes(OUT + 16, &[process.to_le_bytes(), thread.to_le_bytes()].concat());
    assert_eq!(call(&ctx, &mut memory, "WaitForMultipleObjects", &[2, OUT + 16, 1, INFINITE]), 0);
}
