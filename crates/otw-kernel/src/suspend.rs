//! SuspendThread's word to a thread (#642), by its system-wide id: its
//! suspend count, and the registers it stopped with while it is held.
//!
//! On Windows SuspendThread raises a thread's suspend count and asks the
//! thread to stop (a kernel APC); the thread stops where it next is in a
//! position to (at once in user mode, or as a call into the system it is
//! in would return to user mode: a wait it is in takes nothing while it
//! is suspended) and stays there until ResumeThread brings the count back
//! to 0. SuspendThread returns at once; GetThreadContext on the thread
//! waits until it has stopped, and gives the registers it stopped with.
//!
//! OTW does the same. The caller raises the count here and has the thread
//! brought back to the kernel (the runner's kick, as for TerminateThread,
//! #582). A thread running its own code on a CPU of its own looks here as
//! it comes back to the kernel (the bare-metal timer and wake-up; the
//! headless runner's interrupted engine), as each of its calls returns to
//! its code, and in each round of a wait; asked to stop, it leaves its
//! registers here ([`park`]) and waits, without its process's lock,
//! until it is resumed (or ended), taking back the registers
//! SetThreadContext may have changed meanwhile ([`unpark`]).
//!
//! A thread taking turns with others on one CPU is simply not run while
//! its count is above 0 (the subsystem's scheduler looks here).
//!
//! The list is shared by every process (thread ids are system-wide), as
//! TerminateThread's (`terminate`) is.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::memory::FullRegisters;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

/// The most a thread's suspend count may be (winnt.h's
/// MAXIMUM_SUSPEND_COUNT, MAXCHAR): one SuspendThread more fails.
pub const MAXIMUM_SUSPEND_COUNT: u32 = 127;

/// The registers a thread stopped with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parked {
    pub registers: FullRegisters,
    /// Stopped inside one of its calls (a wait): the registers are where
    /// the call returns (`memory::at_call_return`), or where the
    /// subsystem says Windows has them ([`reshape`]: in NTDLL's system
    /// call stub, #1570). Changed, they are taken up as the call ends
    /// ([`call_ends`], [`take_landing`]), not before: on Windows the
    /// thread finishes its wait first.
    pub in_call: bool,
    /// SetThreadContext changed them: the thread goes on from these.
    pub changed: bool,
    /// The registers of a thread in a call as GetThreadContext first gave
    /// them (to tell a context set back unchanged from a moved one).
    pub reported: FullRegisters,
    /// The subsystem has put them in Windows' shape ([`reshape`]).
    pub reshaped: bool,
    /// The call they were changed in has ended: the thread goes on from
    /// them as it returns at this depth of callbacks ([`take_landing`]).
    pub due: Option<usize>,
}

struct Entry {
    thread: u32,
    count: u32,
    parked: Option<Parked>,
}

static LIST: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
/// How many threads have a count above 0: looked at without the lock
/// (every return to the kernel looks, and there is usually none).
static ASKED: AtomicUsize = AtomicUsize::new(0);
/// How many threads' registers are kept (the same).
static PARKED: AtomicUsize = AtomicUsize::new(0);

fn list() -> std::sync::MutexGuard<'static, Vec<Entry>> {
    LIST.lock().unwrap_or_else(|p| p.into_inner())
}

fn recount(list: &mut Vec<Entry>) {
    list.retain(|e| e.count > 0 || e.parked.is_some());
    ASKED.store(list.iter().filter(|e| e.count > 0).count(), Ordering::SeqCst);
    PARKED.store(list.iter().filter(|e| e.parked.is_some()).count(), Ordering::SeqCst);
}

/// SuspendThread: thread `thread`'s count goes up by one. Its count
/// before, or None when it is at [`MAXIMUM_SUSPEND_COUNT`] already (the
/// count stays).
pub fn suspend(thread: u32) -> Option<u32> {
    let mut list = list();
    let before = match list.iter_mut().find(|e| e.thread == thread) {
        Some(entry) if entry.count >= MAXIMUM_SUSPEND_COUNT => return None,
        Some(entry) => {
            entry.count += 1;
            entry.count - 1
        }
        None => {
            list.push(Entry { thread, count: 1, parked: None });
            0
        }
    };
    recount(&mut list);
    Some(before)
}

/// ResumeThread: thread `thread`'s count goes down by one (not below 0).
/// Its count before: 0 for a thread that was not suspended, 1 for one
/// that goes on now.
pub fn resume(thread: u32) -> u32 {
    let mut list = list();
    let Some(entry) = list.iter_mut().find(|e| e.thread == thread) else { return 0 };
    let before = entry.count;
    entry.count = before.saturating_sub(1);
    recount(&mut list);
    drop(list);
    if before == 1 {
        // (Its debug registers are loaded as it goes on, #1106.)
        crate::debugregs::resumed(thread);
    }
    before
}

/// Thread `thread`'s suspend count.
pub fn count(thread: u32) -> u32 {
    if ASKED.load(Ordering::SeqCst) == 0 {
        return 0;
    }
    list().iter().find(|e| e.thread == thread).map_or(0, |e| e.count)
}

/// Whether thread `thread` is to stop (its count is above 0).
pub fn asked(thread: u32) -> bool {
    count(thread) > 0
}

/// Whether any thread is to stop (no lock taken).
pub fn any() -> bool {
    ASKED.load(Ordering::SeqCst) != 0
}

/// Whether any thread's registers are kept (no lock taken).
pub fn any_parked() -> bool {
    PARKED.load(Ordering::SeqCst) != 0
}

/// Thread `thread` has stopped with `registers` (`in_call`: inside one
/// of its calls, given where it returns). Kept until [`unpark`]; a thread
/// in a call noted again keeps registers SetThreadContext could not
/// change anyway.
pub fn park(thread: u32, registers: FullRegisters, in_call: bool) {
    let mut list = list();
    let parked = Parked { reported: registers.clone(), registers, in_call, changed: false, reshaped: false, due: None };
    match list.iter_mut().find(|e| e.thread == thread) {
        Some(entry) => entry.parked = Some(parked),
        None => list.push(Entry { thread, count: 0, parked: Some(parked) }),
    }
    recount(&mut list);
}

/// The registers thread `thread` stopped with, if it has stopped.
pub fn parked(thread: u32) -> Option<Parked> {
    if PARKED.load(Ordering::SeqCst) == 0 {
        return None;
    }
    list().iter().find(|e| e.thread == thread).and_then(|e| e.parked.clone())
}

/// SetThreadContext on a stopped thread: it goes on from `registers`
/// (stopped in a call: once the call ends, see [`Parked::in_call`]).
/// False when it has not stopped.
pub fn set_parked(thread: u32, registers: FullRegisters) -> bool {
    let mut list = list();
    let Some(parked) = list.iter_mut().find(|e| e.thread == thread).and_then(|e| e.parked.as_mut()) else { return false };
    parked.registers = registers;
    parked.changed = true;
    true
}

/// Thread `thread`, stopped in a call, has its registers put in
/// Windows' shape by `shape` (once: a thread noted again keeps them),
/// as GetThreadContext then gives them.
pub fn reshape(thread: u32, shape: impl FnOnce(&mut FullRegisters)) {
    let mut list = list();
    let Some(parked) = list.iter_mut().find(|e| e.thread == thread).and_then(|e| e.parked.as_mut()) else { return };
    if !parked.in_call || parked.reshaped || parked.changed {
        return;
    }
    shape(&mut parked.registers);
    parked.reported = parked.registers.clone();
    parked.reshaped = true;
}

/// Thread `thread` goes on: its registers are no longer kept. The ones
/// SetThreadContext gave it, if it did. (Those changed in a call it is
/// still in stay, for the call's end: it went on inside it, in a
/// callback.)
pub fn unpark(thread: u32) -> Option<FullRegisters> {
    if PARKED.load(Ordering::SeqCst) == 0 {
        return None;
    }
    let mut list = list();
    let entry = list.iter_mut().find(|e| e.thread == thread)?;
    if entry.parked.as_ref().is_some_and(|p| p.in_call && p.changed) {
        return None;
    }
    let parked = entry.parked.take();
    recount(&mut list);
    parked.filter(|p| p.changed).map(|p| p.registers)
}

/// The wait thread `thread` was stopped in has ended, `level` callbacks
/// deep: registers SetThreadContext gave it meanwhile are due as that
/// call returns ([`take_landing`]); unchanged ones are no longer kept.
pub fn call_ends(thread: u32, level: impl FnOnce() -> usize) {
    if PARKED.load(Ordering::SeqCst) == 0 {
        return;
    }
    let mut list = list();
    let Some(entry) = list.iter_mut().find(|e| e.thread == thread) else { return };
    match entry.parked.as_mut() {
        Some(parked) if parked.in_call && parked.changed => {
            parked.due.get_or_insert_with(level);
        }
        Some(parked) if parked.in_call => {
            entry.parked = None;
            recount(&mut list);
        }
        _ => {}
    }
}

/// As thread `thread`'s call returns, `level` callbacks deep: the
/// registers it was given in the call that has ended there, and those
/// first reported, which are no longer kept.
pub fn take_landing(thread: u32, level: impl FnOnce() -> usize) -> Option<(FullRegisters, FullRegisters)> {
    if PARKED.load(Ordering::SeqCst) == 0 {
        return None;
    }
    let mut list = list();
    let entry = list.iter_mut().find(|e| e.thread == thread)?;
    let due = entry.parked.as_ref()?.due?;
    if due != level() {
        return None;
    }
    let parked = entry.parked.take()?;
    recount(&mut list);
    Some((parked.registers, parked.reported))
}

/// Thread `thread` has ended: its count and registers go (a later thread
/// given the same id starts afresh).
pub fn forget(thread: u32) {
    crate::debugregs::forget(thread);
    let mut list = list();
    if list.is_empty() {
        return;
    }
    list.retain(|e| e.thread != thread);
    recount(&mut list);
}

/// What a thread asked to stop does where its runner looks: stop, or go
/// on because its process ends or TerminateThread ended it (`ending`).
pub fn holds(thread: u32, ending: bool) -> bool {
    !ending && asked(thread) && super::terminate::code_of(thread).is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    // (Ids far from other tests': the list is the whole system's.)

    #[test]
    fn counts_go_up_to_the_limit_and_down_to_zero() {
        let t = 0x6420_0001;
        assert_eq!(count(t), 0);
        for before in 0..MAXIMUM_SUSPEND_COUNT {
            assert_eq!(suspend(t), Some(before));
        }
        // At the limit: refused, the count stays.
        assert_eq!(suspend(t), None);
        assert_eq!(count(t), MAXIMUM_SUSPEND_COUNT);
        assert_eq!(resume(t), MAXIMUM_SUSPEND_COUNT);
        assert_eq!(suspend(t), Some(MAXIMUM_SUSPEND_COUNT - 1));
        for before in (1..=MAXIMUM_SUSPEND_COUNT).rev() {
            assert_eq!(resume(t), before);
        }
        // Not suspended: 0, and again.
        assert_eq!(resume(t), 0);
        assert_eq!(resume(t), 0);
        assert!(!asked(t));
    }

    #[test]
    fn a_stopped_thread_keeps_its_registers_and_takes_back_those_set() {
        let t = 0x6420_0002;
        assert_eq!(suspend(t), Some(0));
        assert!(asked(t) && any());
        assert_eq!(parked(t), None, "not stopped yet");
        assert!(!set_parked(t, FullRegisters::default()), "nothing to set before it stops");
        let mut registers = FullRegisters { rip: 0x40_1000, ..FullRegisters::default() };
        registers.gpr[4] = 0x8_0000;
        park(t, registers.clone(), false);
        // Read twice: the same.
        assert_eq!(parked(t).unwrap().registers, registers);
        assert_eq!(parked(t).unwrap().registers, registers);
        let moved = FullRegisters { rip: 0x40_2000, ..registers.clone() };
        assert!(set_parked(t, moved.clone()));
        assert_eq!(parked(t).unwrap().registers.rip, 0x40_2000);
        assert_eq!(resume(t), 1);
        assert!(!asked(t));
        // It goes on from the registers set, and they are no longer kept.
        assert_eq!(unpark(t), Some(moved));
        assert_eq!(parked(t), None);
        assert_eq!(unpark(t), None);
    }

    #[test]
    fn registers_unchanged_are_not_given_back() {
        let t = 0x6420_0003;
        suspend(t);
        park(t, FullRegisters { rip: 0x40_1000, ..FullRegisters::default() }, false);
        resume(t);
        assert_eq!(unpark(t), None, "unchanged: the thread's own stay");
    }

    #[test]
    fn registers_set_in_a_call_wait_for_the_call_to_end_at_its_depth() {
        // ctx1108.c round 1570: a thread asleep in a wait whose PC is
        // moved finishes the wait first ("early 0 landed 1").
        let t = 0x6420_0004;
        suspend(t);
        park(t, FullRegisters { rip: 0x40_1000, ..FullRegisters::default() }, true);
        assert!(parked(t).unwrap().in_call);
        reshape(t, |r| r.rip = 0xFFF0_800A);
        reshape(t, |r| r.rip = 1);
        assert_eq!(parked(t).unwrap().registers.rip, 0xFFF0_800A, "shaped once");
        assert!(set_parked(t, FullRegisters { rip: 0x50_0000, ..FullRegisters::default() }));
        resume(t);
        // Resumed, still waiting: going on in a callback leaves them.
        assert_eq!(unpark(t), None);
        assert_eq!(take_landing(t, || 0), None, "the wait has not ended");
        call_ends(t, || 1);
        assert_eq!(take_landing(t, || 2), None, "a call made in a callback of the wait");
        let (set, reported) = take_landing(t, || 1).unwrap();
        assert_eq!((set.rip, reported.rip), (0x50_0000, 0xFFF0_800A));
        assert_eq!(parked(t), None);
    }

    #[test]
    fn registers_of_a_call_left_unchanged_go_as_it_ends() {
        let t = 0x6420_0008;
        suspend(t);
        park(t, FullRegisters { rip: 0x40_1000, ..FullRegisters::default() }, true);
        resume(t);
        call_ends(t, || 0);
        assert_eq!(parked(t), None);
        assert_eq!(take_landing(t, || 0), None);
    }

    #[test]
    fn a_thread_that_ends_is_forgotten() {
        let t = 0x6420_0005;
        suspend(t);
        suspend(t);
        park(t, FullRegisters::default(), false);
        forget(t);
        assert_eq!(count(t), 0);
        assert_eq!(parked(t), None);
        // A later thread with the same id starts afresh.
        assert_eq!(suspend(t), Some(0));
        resume(t);
    }

    #[test]
    fn a_thread_held_goes_on_when_its_process_ends_or_it_is_terminated() {
        let t = 0x6420_0006;
        suspend(t);
        assert!(holds(t, false));
        assert!(!holds(t, true), "its process ends");
        super::super::terminate::mark(t, 3);
        assert!(!holds(t, false), "TerminateThread ends it where it stopped");
        super::super::terminate::forget(t);
        resume(t);
        assert!(!holds(t, false));
    }

    #[test]
    fn suspends_from_two_threads_at_once_all_count() {
        let t = 0x6420_0007;
        let threads: Vec<_> = (0..2).map(|_| ::std::thread::spawn(move || (0..50).for_each(|_| { suspend(t); }))).collect();
        for thread in threads {
            thread.join().unwrap();
        }
        assert_eq!(resume(t), 100);
        while resume(t) > 0 {}
    }
}
