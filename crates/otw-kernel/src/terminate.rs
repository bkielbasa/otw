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
/// as a thread, end its whole process (the first thread alone on the
/// CPU: OTW's processes end with it, as with ExitThread there), or go on
/// for now (inside a callback the program's code runs, until the call
/// that made it returns: it ends there).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ends {
    Thread(u32),
    Process(u32),
    Later,
}

/// [`Ends`] for a thread marked with `code`: `own_cpu`, a thread on a CPU
/// of its own (a worker); `beneath`, how many threads are under it on the
/// host stack (it runs nested in their waits); `levels`, the callbacks it
/// is in.
pub fn ends(code: u32, own_cpu: bool, beneath: usize, levels: usize) -> Ends {
    if levels > 0 {
        Ends::Later
    } else if own_cpu || beneath > 0 {
        Ends::Thread(code)
    } else {
        Ends::Process(code)
    }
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
        // The first thread, alone on the CPU: its process ends with it,
        // as with ExitThread there.
        assert_eq!(ends(5, false, 0, 0), Ends::Process(5));
        // Inside a callback: once the call that made it returns.
        assert_eq!(ends(5, true, 0, 1), Ends::Later);
        assert_eq!(ends(5, false, 2, 1), Ends::Later);
    }
}
