//! TerminateThread's word to a thread (#582), by its system-wide id: the
//! exit code it ends with, until it has ended.
//!
//! On Windows TerminateThread ends a thread wherever it is in user mode;
//! a thread inside a system call ends where the call next waits or as it
//! returns to user mode (the kernel finishes or abandons the call first).
//! OTW does the same: the thread that calls TerminateThread leaves its
//! word here, and the thread marked ends at the next point where it may
//! (its runner looks here when it comes back to the kernel from program
//! code, and as each call returns; a call that waits sees its thread
//! `stopping` and returns). A thread off the CPU in its process (waiting
//! to be run again) is ended at once by the process that marks it.
//! ExitThread inside a callback leaves the same word for the thread that
//! called it (#2655): it has to leave its callbacks first.
//!
//! The list is shared by every process (thread ids are system-wide), so
//! that another process's TerminateThread reaches the thread too. A
//! thread's mark goes once it has ended (`forget`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

/// The threads TerminateThread was called on that have not ended yet,
/// and their exit codes.
static MARKED: Mutex<Vec<(u32, u32)>> = Mutex::new(Vec::new());
/// How many there are: looked at without the lock (every return to the
/// kernel looks, and there is usually none).
static COUNT: AtomicUsize = AtomicUsize::new(0);

/// Thread `thread` is to end with `code`. A thread already marked keeps
/// the code it was first given (as on Windows: the first TerminateThread
/// decides). Returns whether this mark is the first.
pub fn mark(thread: u32, code: u32) -> bool {
    let mut marked = MARKED.lock().unwrap_or_else(|p| p.into_inner());
    if marked.iter().any(|&(t, _)| t == thread) {
        return false;
    }
    marked.push((thread, code));
    COUNT.store(marked.len(), Ordering::SeqCst);
    true
}

/// The exit code thread `thread` is to end with, if TerminateThread was
/// called on it.
pub fn code_of(thread: u32) -> Option<u32> {
    if COUNT.load(Ordering::SeqCst) == 0 {
        return None;
    }
    MARKED.lock().unwrap_or_else(|p| p.into_inner()).iter().find(|&&(t, _)| t == thread).map(|&(_, code)| code)
}

/// Whether any thread is marked (no lock taken).
pub fn any() -> bool {
    COUNT.load(Ordering::SeqCst) != 0
}

/// Thread `thread` has ended: its mark goes (a later thread given the
/// same id is not ended for it).
pub fn forget(thread: u32) {
    if COUNT.load(Ordering::SeqCst) == 0 {
        return;
    }
    let mut marked = MARKED.lock().unwrap_or_else(|p| p.into_inner());
    marked.retain(|&(t, _)| t != thread);
    COUNT.store(marked.len(), Ordering::SeqCst);
}

/// What a thread marked does where its runner looks ([`code_of`]): end
/// as a thread, end as the process's first thread (alone on the CPU, the
/// others run nested in its waits: it ends as with ExitThread, and the
/// process goes on while it has other threads, #594:
/// `SystemCalls::first_thread_ended`), or, inside a callback, leave it
/// (#2655): none of the program's code runs on, the call that made the
/// callback gets no answer and lets go of what it holds, and the runner
/// looks again as that call returns, one level further out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ends {
    Thread(u32),
    First(u32),
    Level(u32),
}

/// [`Ends`] for a thread marked with `code`: `own_cpu`, a thread on a CPU
/// of its own (a worker); `beneath`, how many threads are under it on the
/// host stack (it runs nested in their waits); `levels`, the callbacks it
/// is in.
pub fn ends(code: u32, own_cpu: bool, beneath: usize, levels: usize) -> Ends {
    if levels > 0 {
        Ends::Level(code)
    } else if own_cpu || beneath > 0 {
        Ends::Thread(code)
    } else {
        Ends::First(code)
    }
}

/// A call that ends the whole process it is made in (#583), and the exit
/// code it ends it with: ExitProcess(code), RtlExitUserProcess(code), the
/// C runtime's exit(code); TerminateProcess(GetCurrentProcess(), code)
/// and NtTerminateProcess on the process itself. `args`: its first two
/// arguments.
pub fn exit_call(name: &str, args: [u64; 2]) -> Option<u32> {
    // GetCurrentProcess(): -1, in either width.
    let own = args[0] as u32 == u32::MAX;
    match name {
        "ExitProcess" | "RtlExitUserProcess" | "exit" | "_exit" | "_Exit" | "quick_exit" => Some(args[0] as u32),
        "TerminateProcess" | "NtTerminateProcess" | "ZwTerminateProcess" if own => Some(args[1] as u32),
        _ => None,
    }
}

/// A TerminateThread call (TerminateThread, NtTerminateThread) on a
/// handle (#595), and the exit code it ends the thread with: `args`, its
/// first two arguments. Not for the calling thread itself (the pseudo
/// handle, or NtTerminateThread's NULL): that one ends as its call
/// returns, which needs nothing before the lock.
pub fn terminate_call(name: &str, args: [u64; 2]) -> Option<(u32, u32)> {
    let handle = args[0] as u32;
    match name {
        "TerminateThread" | "NtTerminateThread" | "ZwTerminateThread" if handle != 0 && handle != 0xFFFF_FFFE => Some((handle, args[1] as u32)),
        _ => None,
    }
}

/// The handles each process holds to its own threads that have not
/// ended, as (process, handle, thread), readable without the process's
/// lock (#595): the handle table is behind that lock, and a thread
/// keeping it in a call for good left TerminateThread from another
/// thread of the process waiting for it for good. Before its call waits
/// for the lock, a TerminateThread looks its handle up here and marks
/// the thread ([`mark`]): once marked, a thread that keeps the lock in a
/// call has its process given up by the watch over ending processes, as
/// for another process's TerminateThread (#582). Handles are never given
/// out twice, so an entry never names another thread.
static HANDLES: Mutex<Vec<(u32, u32, u32)>> = Mutex::new(Vec::new());

fn handles() -> std::sync::MutexGuard<'static, Vec<(u32, u32, u32)>> {
    HANDLES.lock().unwrap_or_else(|p| p.into_inner())
}

/// Process `pid` has `handle` to its thread `thread`.
pub fn note_handle(pid: u32, handle: u32, thread: u32) {
    let mut handles = handles();
    handles.retain(|&(p, h, _)| p != pid || h != handle);
    handles.push((pid, handle, thread));
}

/// Process `pid` closed `handle`.
pub fn forget_handle(pid: u32, handle: u32) {
    handles().retain(|&(p, h, _)| p != pid || h != handle);
}

/// Thread `thread` ended: its handles name no thread to end any more.
pub fn forget_thread_handles(thread: u32) {
    handles().retain(|&(_, _, t)| t != thread);
}

/// Process `pid` ended: its handles go.
pub fn forget_process(pid: u32) {
    handles().retain(|&(p, _, _)| p != pid);
}

/// The thread of process `pid` that `handle` names, if it is one of its
/// own threads' handles and the thread has not ended.
pub fn thread_of_handle(pid: u32, handle: u32) -> Option<u32> {
    handles().iter().find(|&&(p, h, _)| p == pid && h == handle).map(|&(_, _, t)| t)
}

/// Before the lock is taken for a call of thread `caller` of process
/// `pid` (#595): a TerminateThread on another of its threads, by a handle
/// of the process, marks that thread now. Returns the thread marked, if
/// any.
pub fn note_terminate_call(pid: u32, caller: u32, name: &str, args: [u64; 2]) -> Option<u32> {
    let (handle, code) = terminate_call(name, args)?;
    let thread = thread_of_handle(pid, handle).filter(|&t| t != caller)?;
    mark(thread, code);
    Some(thread)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_marked_ends_with_the_first_code_it_was_given() {
        // (Ids far from other tests': the list is the whole system's.)
        assert_eq!(code_of(0x5820_0001), None);
        assert!(mark(0x5820_0001, 7));
        assert!(!mark(0x5820_0001, 9));
        assert_eq!(code_of(0x5820_0001), Some(7));
        assert!(any());
        forget(0x5820_0001);
        assert_eq!(code_of(0x5820_0001), None);
    }

    #[test]
    fn a_mark_names_one_thread_and_goes_with_it() {
        assert!(mark(0x5820_0002, 1));
        assert!(mark(0x5820_0003, 2));
        assert_eq!(code_of(0x5820_0002), Some(1));
        assert_eq!(code_of(0x5820_0003), Some(2));
        forget(0x5820_0002);
        assert_eq!(code_of(0x5820_0002), None);
        assert_eq!(code_of(0x5820_0003), Some(2));
        forget(0x5820_0003);
        // A thread later given the same id is not ended for it.
        assert_eq!(code_of(0x5820_0003), None);
    }

    #[test]
    fn where_a_thread_marked_ends() {
        // On a CPU of its own, or run nested in another's wait: the
        // thread alone ends.
        assert_eq!(ends(5, true, 0, 0), Ends::Thread(5));
        assert_eq!(ends(5, false, 1, 0), Ends::Thread(5));
        // The first thread, alone on the CPU: it ends as with ExitThread,
        // the process going on while it has other threads (#594).
        assert_eq!(ends(5, false, 0, 0), Ends::First(5));
        // Inside a callback: out of it first (#2655).
        assert_eq!(ends(5, true, 0, 1), Ends::Level(5));
        assert_eq!(ends(5, false, 2, 1), Ends::Level(5));
        assert_eq!(ends(5, false, 0, 3), Ends::Level(5));
    }

    #[test]
    fn the_calls_that_end_their_own_process_and_their_codes() {
        assert_eq!(exit_call("ExitProcess", [43, 0]), Some(43));
        assert_eq!(exit_call("exit", [3, 0]), Some(3));
        assert_eq!(exit_call("RtlExitUserProcess", [0xC000_0005, 0]), Some(0xC000_0005));
        // On the process itself (GetCurrentProcess(), 32- or 64-bit).
        assert_eq!(exit_call("TerminateProcess", [0xFFFF_FFFF, 44]), Some(44));
        assert_eq!(exit_call("TerminateProcess", [u64::MAX, 45]), Some(45));
        assert_eq!(exit_call("NtTerminateProcess", [u64::MAX, 46]), Some(46));
        // Another process, or every thread but the caller's: not itself.
        assert_eq!(exit_call("TerminateProcess", [0x48, 44]), None);
        assert_eq!(exit_call("NtTerminateProcess", [0, 46]), None);
        assert_eq!(exit_call("ExitThread", [1, 0]), None);
        assert_eq!(exit_call("GetTickCount", [0, 0]), None);
    }

    #[test]
    fn the_calls_that_end_a_thread_by_its_handle() {
        assert_eq!(terminate_call("TerminateThread", [0x48, 7]), Some((0x48, 7)));
        assert_eq!(terminate_call("NtTerminateThread", [0x4C, 0xC000_0001]), Some((0x4C, 0xC000_0001)));
        // The calling thread itself: nothing to do before the lock.
        assert_eq!(terminate_call("TerminateThread", [0xFFFF_FFFE, 7]), None);
        assert_eq!(terminate_call("TerminateThread", [u64::MAX - 1, 7]), None);
        assert_eq!(terminate_call("NtTerminateThread", [0, 7]), None);
        assert_eq!(terminate_call("ExitThread", [7, 0]), None);
        assert_eq!(terminate_call("TerminateProcess", [0x48, 7]), None);
    }

    #[test]
    fn a_terminate_thread_call_marks_its_thread_before_the_lock() {
        // #595: TerminateThread from a thread of the same process, while
        // another keeps the process's lock in a call for good, finds the
        // thread its handle names without that lock and marks it.
        let (pid, caller, target) = (0x5950_0001, 0x5950_0010, 0x5950_0011);
        note_handle(pid, 0x48, target);
        note_handle(pid, 0x4C, caller);
        assert_eq!(thread_of_handle(pid, 0x48), Some(target));
        assert_eq!(thread_of_handle(0x5950_0002, 0x48), None, "another process's handle");
        assert_eq!(note_terminate_call(pid, caller, "TerminateThread", [0x48, 9]), Some(target));
        assert_eq!(code_of(target), Some(9));
        // Its own handle: it ends as the call returns, not marked here.
        assert_eq!(note_terminate_call(pid, caller, "TerminateThread", [0x4C, 9]), None);
        assert_eq!(code_of(caller), None);
        // Another call, or a handle unknown: nothing.
        assert_eq!(note_terminate_call(pid, caller, "CloseHandle", [0x48, 0]), None);
        assert_eq!(note_terminate_call(pid, caller, "TerminateThread", [0x50, 1]), None);
        forget(target);
    }

    #[test]
    fn a_thread_handle_goes_when_closed_when_its_thread_ends_or_its_process() {
        let pid = 0x5950_0003;
        note_handle(pid, 0x10, 0x5950_0020);
        note_handle(pid, 0x14, 0x5950_0020);
        note_handle(pid, 0x18, 0x5950_0021);
        note_handle(pid, 0x1C, 0x5950_0022);
        forget_handle(pid, 0x10);
        assert_eq!(thread_of_handle(pid, 0x10), None);
        assert_eq!(thread_of_handle(pid, 0x14), Some(0x5950_0020));
        forget_thread_handles(0x5950_0020);
        assert_eq!(thread_of_handle(pid, 0x14), None);
        assert_eq!(thread_of_handle(pid, 0x18), Some(0x5950_0021));
        forget_process(pid);
        assert_eq!(thread_of_handle(pid, 0x18), None);
        assert_eq!(thread_of_handle(pid, 0x1C), None);
    }
}
