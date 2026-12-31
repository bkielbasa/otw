//! Slim reader/writer locks, waits on addresses and condition variables.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::GuestMemoryAt;

/// Take a slim reader/writer lock if it is free. The lock's word is
/// shared with the program's own code for it (native.rs): bit 0 an
/// exclusive owner, bit 1 waiters here, readers from bit 2. (Each lock
/// at its whole address: a 64-bit program's may be above 4 GiB, #1982.)
pub(super) fn srw_take(memory: &mut dyn GuestMemory, lock: u64, exclusive: bool) -> bool {
    use crate::win32::native::{SRW_EXCLUSIVE, SRW_READER};
    let mut current = memory.read_u32_at(lock).unwrap_or(0);
    loop {
        if !srw_word_free(current, exclusive) {
            return false;
        }
        let new = if exclusive { current | SRW_EXCLUSIVE } else { current.wrapping_add(SRW_READER) };
        match memory.compare_exchange_u32_at(lock, current, new) {
            Some(Ok(_)) => return true,
            Some(Err(found)) => current = found,
            None => return false,
        }
    }
}

fn srw_word_free(word: u32, exclusive: bool) -> bool {
    use crate::win32::native::{SRW_EXCLUSIVE, SRW_READER};
    word & SRW_EXCLUSIVE == 0 && (!exclusive || word / SRW_READER == 0)
}

pub(super) fn srw_free(memory: &mut dyn GuestMemory, lock: u64, exclusive: bool) -> bool {
    srw_word_free(memory.read_u32_at(lock).unwrap_or(0), exclusive)
}

/// One more (`true`) or one fewer thread waits here for a lock: the
/// lock's waiters bit is set while any do.
pub(super) fn srw_waiting(ctx: &ApiContext, memory: &mut dyn GuestMemory, lock: impl Into<u64>, more: bool) {
    let lock = lock.into();
    use crate::win32::native::SRW_WAITERS;
    let any = {
        let mut shared = ctx.shared.borrow_mut();
        let count = shared.sync.srw_waiters.entry(lock).or_default();
        if more {
            *count += 1;
        } else {
            *count = count.saturating_sub(1);
        }
        let any = *count > 0;
        if !any {
            shared.sync.srw_waiters.remove(&lock);
        }
        any
    };
    let _ = memory.update_u32_at(lock, &mut |word| if any { word | SRW_WAITERS } else { word & !SRW_WAITERS });
}

/// Whether a wake-up came for a wait (taking a single one).
pub(super) fn woken(sync: &mut SyncState, wait: &Wait) -> bool {
    if wait.wake_key == 0 {
        return false;
    }
    let Some(wakes) = sync.wakes.get_mut(&wait.wake_key) else {
        return wait.wake_count != 0;
    };
    wakes.all != wait.wake_count || wakes.take(wait.arrival)
}

/// Whether a wake-up came for a wait of a thread off the CPU (left for it
/// to take, [`woken`]).
pub(super) fn would_wake(sync: &SyncState, wait: &Wait) -> bool {
    match sync.wakes.get(&wait.wake_key) {
        Some(wakes) => wakes.all != wait.wake_count || wakes.has_one_for(wait.arrival),
        None => wait.wake_count != 0,
    }
}

/// `thread`'s wait on the condition or address `key` is over: no wake-up
/// is for it any more, and with no thread left waiting nothing is kept.
pub(super) fn leave(sync: &mut SyncState, key: u64, thread: u32) {
    if let Some(wakes) = sync.wakes.get_mut(&key) {
        wakes.leave(thread);
        if wakes.nobody_waits() {
            sync.wakes.remove(&key);
        }
    }
}

/// AcquireSRWLock*: take the lock, waiting while another holds it.
pub fn srw_acquire(ctx: &ApiContext, memory: &mut dyn GuestMemory, lock: impl Into<u64>, exclusive: bool) -> bool {
    let lock = lock.into();
    if srw_take(memory, lock, exclusive) {
        return true;
    }
    if crate::win32::dll_notices::lock_lost(ctx, memory) {
        return false;
    }
    // Set the waiters bit first, so that the holder's release (in the
    // program) comes here to wake this thread; the wait looks at the lock
    // again before it sleeps.
    srw_waiting(ctx, memory, lock, true);
    let spec = Wait { srw: lock, srw_exclusive: exclusive, ..Wait::default() };
    let taken = matches!(wait(ctx, memory, spec, INFINITE), Outcome::Signaled(_));
    srw_waiting(ctx, memory, lock, false);
    taken
}

/// TryAcquireSRWLock*.
pub fn srw_try(memory: &mut dyn GuestMemory, lock: impl Into<u64>, exclusive: bool) -> bool {
    srw_take(memory, lock.into(), exclusive)
}

/// ReleaseSRWLock*.
pub fn srw_release(ctx: &ApiContext, memory: &mut dyn GuestMemory, lock: impl Into<u64>, exclusive: bool) {
    let lock = lock.into();
    use crate::win32::native::{SRW_EXCLUSIVE, SRW_READER};
    let _ = memory.update_u32_at(lock, &mut |word| {
        if exclusive {
            word & !SRW_EXCLUSIVE
        } else if word / SRW_READER > 0 {
            word - SRW_READER
        } else {
            word
        }
    });
    if ctx.shared.borrow().sync.srw_waiters.contains_key(&lock) {
        wake_key(ctx, crate::win32::kobj::KEY_SRW | lock);
    }
}

/// WakeConditionVariable / WakeByAddressSingle (`all` false) and the
/// wake-all forms. With no thread waiting (or, for a single wake, none
/// that has none yet) it is lost, as on Windows (#2525).
pub fn wake(ctx: &ApiContext, key: impl Into<u64>, all: bool) {
    let key = key.into();
    {
        let mut shared = ctx.shared.borrow_mut();
        let Some(wakes) = shared.sync.wakes.get_mut(&key) else {
            note(key, || format!("wake (all {all}): nobody waits"));
            return;
        };
        if all {
            wakes.wake_all();
        } else if !wakes.wake_one() {
            return;
        }
        note(key, || format!("wake (all {all}): {wakes:?}"));
    }
    if all {
        wake_key(ctx, crate::win32::kobj::KEY_WAKE | key);
    } else {
        // One waiter takes a single wake: one is woken for it (#2318),
        // and passes on what it leaves (`pass_on`).
        let pid = ctx.shared.borrow().pid;
        crate::win32::kobj::wake_one(pid, crate::win32::kobj::KEY_WAKE | key);
    }
}

/// A thread's wait on the condition or address `key` is over: if single
/// wakes are still there to take (it took one of several, or it ended
/// for another reason, its time up, while the one meant for it came),
/// another waiter is woken for them. Each single wake wakes one thread
/// (`wake`): without this, two that woke the same thread, or one that
/// woke a thread already on its way out, left a waiter asleep. (With a
/// thread among the waiters that came after the wake and may not take it,
/// all are woken: woken alone, that one would sleep again and leave the
/// one it is for asleep.)
pub(super) fn pass_on(ctx: &ApiContext, key: u64) {
    let (pid, left) = {
        let shared = ctx.shared.borrow();
        (shared.pid, shared.sync.wakes.get(&key).and_then(|wakes| wakes.left()))
    };
    match left {
        Some(true) => crate::win32::kobj::wake_one(pid, crate::win32::kobj::KEY_WAKE | key),
        Some(false) => crate::win32::kobj::wake(pid, crate::win32::kobj::KEY_WAKE | key),
        None => {}
    }
}

/// Sleep on a condition variable (or address) until woken or the timeout
/// passes. Returns whether it was woken.
pub fn sleep_on(ctx: &ApiContext, memory: &mut dyn GuestMemory, key: impl Into<u64>, timeout: u32) -> bool {
    let key = key.into();
    let wake_count = ctx.shared.borrow().sync.wakes.get(&key).map(|w| w.all).unwrap_or(0);
    let spec = Wait { wake_key: key, wake_count, ..Wait::default() };
    !matches!(wait(ctx, memory, spec, timeout), Outcome::Timeout)
}

/// How [`nap`] ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nap {
    Woken,
    Timeout,
    /// The thread came off the CPU: the API call is made again later.
    OffCpu,
}

/// [`sleep_on`], telling a wake-up from the thread coming off the CPU.
pub fn nap(ctx: &ApiContext, memory: &mut dyn GuestMemory, key: impl Into<u64>, timeout: u32) -> Nap {
    let key = key.into();
    let wake_count = ctx.shared.borrow().sync.wakes.get(&key).map(|w| w.all).unwrap_or(0);
    nap_in(ctx, memory, Wait { wake_key: key, wake_count, ..Wait::default() }, timeout)
}

/// Sleep until the console read `waiting` has something to do
/// (`console_base::reads`, #2633) or the timeout passes.
pub fn nap_for_console(ctx: &ApiContext, memory: &mut dyn GuestMemory, waiting: crate::win32::console_base::Waiting, timeout: u32) -> Nap {
    nap_in(ctx, memory, Wait { console: Some(waiting), ..Wait::default() }, timeout)
}

/// Sleep until something on the screen changed since `seen`
/// (`gdi::duplicate::moment`, #2754) or the timeout passes.
pub fn nap_for_screen(ctx: &ApiContext, memory: &mut dyn GuestMemory, seen: u64, timeout: u32) -> Nap {
    nap_in(ctx, memory, Wait { screen: Some(seen), ..Wait::default() }, timeout)
}

fn nap_in(ctx: &ApiContext, memory: &mut dyn GuestMemory, spec: Wait, timeout: u32) -> Nap {
    match wait(ctx, memory, spec, timeout) {
        Outcome::Signaled(_) | Outcome::Abandoned(_) | Outcome::Alerted | Outcome::ThreadAlerted => Nap::Woken,
        // (No handles: never fails.)
        Outcome::Timeout | Outcome::Failed | Outcome::IdleEnd => Nap::Timeout,
        Outcome::Suspended => Nap::OffCpu,
    }
}

/// SleepConditionVariable*, `args` (condition variable, lock, timeout,
/// mode): give the lock up (`release`), sleep on the condition variable
/// until woken or the timeout passes, take the lock again (`acquire`:
/// whether it has it; not, the thread came off the CPU waiting for it).
/// Whether it was woken, or `None`: the thread came off the CPU, and the
/// call is made again when it next runs. That call goes on from where the
/// first one stopped: it does not give up a second time a lock it no
/// longer holds (perhaps another thread's by then), it does not sleep
/// again once woken, and the thread does not hold the lock while it is
/// off the CPU sleeping (#130).
pub fn sleep_condition(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    call: &'static str,
    args: &[u64; 4],
    release: impl FnOnce(&ApiContext, &mut dyn GuestMemory),
    acquire: impl FnOnce(&ApiContext, &mut dyn GuestMemory) -> bool,
) -> Option<bool> {
    // The steps it comes off the CPU at: sleeping, or taking the lock
    // back after a wake-up or after its time was up.
    const SLEEPING: u32 = 0;
    const WOKEN: u32 = 1;
    const TIMED_OUT: u32 = 2;
    let thread = memory.current_thread();
    // (The call made again told by its whole arguments, each in halves.)
    let key: Vec<u32> = args.iter().flat_map(|&a| [a as u32, (a >> 32) as u32]).collect();
    let step = made_again(ctx, thread, call, &key);
    note(args[0], || format!("thread {thread} {call} step {step:?}, lock {:#x} owner {:?}", args[1], memory.read_u32_at(args[1] + u64::from(crate::win32::native::CS_OWNER))));
    if step.is_none() {
        release(ctx, memory);
    }
    let timeout = args[2] as u32;
    let woken = match step {
        Some(WOKEN) => true,
        Some(TIMED_OUT) => false,
        _ => match nap(ctx, memory, args[0], timeout) {
            Nap::Woken => true,
            Nap::Timeout => false,
            Nap::OffCpu => {
                note(args[0], || format!("thread {thread} off the CPU sleeping"));
                came_off_in(ctx, thread, call, &key, SLEEPING);
                return None;
            }
        },
    };
    if !acquire(ctx, memory) {
        note(args[0], || format!("thread {thread} woken {woken}, off the CPU for the lock"));
        came_off_in(ctx, thread, call, &key, if woken { WOKEN } else { TIMED_OUT });
        return None;
    }
    note(args[0], || format!("thread {thread} returns woken {woken}"));
    Some(woken)
}

/// EnterCriticalSection (`wait`) or TryEnterCriticalSection of `section`
/// at its whole address (#1982: Chromium's are in its heap above 4 GiB):
/// 1 when the running thread owns it, 0 when it does not (taken by
/// another, a try; or the thread came off the CPU waiting, the call made
/// again later). The owner is taken and given back at once
/// (compare-exchange): 64-bit programs do both in their own code
/// (native.rs), coming here only to wait, or to wake the threads waiting
/// here (counted at +16, +24 in a 64-bit process).
pub fn enter_section(ctx: &ApiContext, memory: &mut dyn GuestMemory, section: u64, wait_for_it: bool) -> u32 {
    use crate::win32::native::{cs_waiters, CS_OWNER, CS_RECURSION};
    let thread = memory.current_thread();
    let (owner, recursion) = (section + u64::from(CS_OWNER), section + u64::from(CS_RECURSION));
    let waiters = section + u64::from(cs_waiters(memory.ptr_size()));
    loop {
        match memory.compare_exchange_u32_at(owner, 0, thread) {
            Some(Ok(_)) => {
                let _ = memory.write_u32_at(recursion, 1);
                return 1;
            }
            Some(Err(found)) if found == thread => {
                let count = memory.read_u32_at(recursion).unwrap_or(0);
                let _ = memory.write_u32_at(recursion, count + 1);
                return 1;
            }
            Some(Err(_)) if wait_for_it => {}
            _ => return 0,
        }
        if crate::win32::dll_notices::lock_lost(ctx, memory) {
            return 0;
        }
        // Counted as waiting before looking again, so that the owner
        // giving it back (in the program) has this wake us.
        let _ = memory.update_u32_at(waiters, &mut |n| n + 1);
        let spec = Wait { section, ..Wait::default() };
        let outcome = wait(ctx, memory, spec, INFINITE);
        let _ = memory.update_u32_at(waiters, &mut |n| n.saturating_sub(1));
        // (No time limit, so a timeout says that the process ends, #2802: the
        // section's owner may be gone, and the call went round for good.)
        if let Outcome::Suspended | Outcome::Timeout = outcome {
            return 0;
        }
    }
}

/// LeaveCriticalSection of `section` at its whole address: the running
/// thread gives it up once its recursion count is down to 0 (or the
/// program gave it back itself and asks for the wake-up), waking the
/// threads waiting for it here.
pub fn leave_section(ctx: &ApiContext, memory: &mut dyn GuestMemory, section: u64) {
    use crate::win32::native::{cs_waiters, CS_OWNER, CS_RECURSION};
    let thread = memory.current_thread();
    let (owner, recursion) = (section + u64::from(CS_OWNER), section + u64::from(CS_RECURSION));
    let mut released = false;
    if memory.read_u32_at(owner).unwrap_or(0) == thread {
        let count = memory.read_u32_at(recursion).unwrap_or(1).saturating_sub(1);
        let _ = memory.write_u32_at(recursion, count);
        if count == 0 {
            let _ = memory.compare_exchange_u32_at(owner, thread, 0);
            released = true;
        }
    } else {
        // The program gave it back itself and asks for the wake-up.
        released = true;
    }
    let waiting = memory.read_u32_at(section + u64::from(cs_waiters(memory.ptr_size()))).unwrap_or(0) > 0;
    if released && waiting {
        wake_key(ctx, crate::win32::kobj::KEY_SECTION | section);
    }
}
