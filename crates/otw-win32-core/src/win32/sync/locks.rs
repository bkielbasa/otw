//! Slim reader/writer locks, waits on addresses and condition variables.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Take a slim reader/writer lock if it is free. The lock's word is
/// shared with the program's own code for it (native.rs): bit 0 an
/// exclusive owner, bit 1 waiters here, readers from bit 2.
pub(super) fn srw_take(memory: &mut dyn GuestMemory, lock: u32, exclusive: bool) -> bool {
    use crate::win32::native::{SRW_EXCLUSIVE, SRW_READER};
    let mut current = memory.read_u32(lock).unwrap_or(0);
    loop {
        if !srw_word_free(current, exclusive) {
            return false;
        }
        let new = if exclusive { current | SRW_EXCLUSIVE } else { current.wrapping_add(SRW_READER) };
        match memory.compare_exchange_u32(lock, current, new) {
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

pub(super) fn srw_free(memory: &mut dyn GuestMemory, lock: u32, exclusive: bool) -> bool {
    srw_word_free(memory.read_u32(lock).unwrap_or(0), exclusive)
}

/// One more (`true`) or one fewer thread waits here for a lock: the
/// lock's waiters bit is set while any do.
pub(super) fn srw_waiting(ctx: &ApiContext, memory: &mut dyn GuestMemory, lock: u32, more: bool) {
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
    let _ = memory.update_u32(lock, &mut |word| if any { word | SRW_WAITERS } else { word & !SRW_WAITERS });
}

/// Whether a wake-up came for a wait (taking a single one).
pub(super) fn woken(sync: &mut SyncState, wait: &Wait) -> bool {
    if wait.wake_key == 0 {
        return false;
    }
    let Some(wakes) = sync.wakes.get_mut(&wait.wake_key) else {
        return false;
    };
    if wakes.all != wait.wake_count {
        return true;
    }
    if wakes.single > 0 {
        wakes.single -= 1;
        return true;
    }
    false
}

/// AcquireSRWLock*: take the lock, waiting while another holds it.
pub fn srw_acquire(ctx: &ApiContext, memory: &mut dyn GuestMemory, lock: u32, exclusive: bool) -> bool {
    if srw_take(memory, lock, exclusive) {
        return true;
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
pub fn srw_try(memory: &mut dyn GuestMemory, lock: u32, exclusive: bool) -> bool {
    srw_take(memory, lock, exclusive)
}

/// ReleaseSRWLock*.
pub fn srw_release(ctx: &ApiContext, memory: &mut dyn GuestMemory, lock: u32, exclusive: bool) {
    use crate::win32::native::{SRW_EXCLUSIVE, SRW_READER};
    let _ = memory.update_u32(lock, &mut |word| {
        if exclusive {
            word & !SRW_EXCLUSIVE
        } else if word / SRW_READER > 0 {
            word - SRW_READER
        } else {
            word
        }
    });
    if ctx.shared.borrow().sync.srw_waiters.contains_key(&lock) {
        wake_key(ctx, crate::win32::kobj::KEY_SRW | lock as u64);
    }
}

/// WakeConditionVariable / WakeByAddressSingle (`all` false) and the
/// wake-all forms.
pub fn wake(ctx: &ApiContext, key: u32, all: bool) {
    {
        let mut shared = ctx.shared.borrow_mut();
        let wakes = shared.sync.wakes.entry(key).or_default();
        if all {
            wakes.all += 1;
            wakes.single = 0;
        } else {
            wakes.single = wakes.single.saturating_add(1).min(64);
        }
        let now = *wakes;
        note(key, || format!("wake (all {all}): {now:?}"));
    }
    wake_key(ctx, crate::win32::kobj::KEY_WAKE | key as u64);
}

/// Sleep on a condition variable (or address) until woken or the timeout
/// passes. Returns whether it was woken.
pub fn sleep_on(ctx: &ApiContext, memory: &mut dyn GuestMemory, key: u32, timeout: u32) -> bool {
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
pub fn nap(ctx: &ApiContext, memory: &mut dyn GuestMemory, key: u32, timeout: u32) -> Nap {
    let wake_count = ctx.shared.borrow().sync.wakes.get(&key).map(|w| w.all).unwrap_or(0);
    let spec = Wait { wake_key: key, wake_count, ..Wait::default() };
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
    args: &[u32; 4],
    release: impl FnOnce(&ApiContext, &mut dyn GuestMemory),
    acquire: impl FnOnce(&ApiContext, &mut dyn GuestMemory) -> bool,
) -> Option<bool> {
    // The steps it comes off the CPU at: sleeping, or taking the lock
    // back after a wake-up or after its time was up.
    const SLEEPING: u32 = 0;
    const WOKEN: u32 = 1;
    const TIMED_OUT: u32 = 2;
    let thread = memory.current_thread();
    let step = made_again(ctx, thread, call, args);
    note(args[0], || format!("thread {thread} {call} step {step:?}, lock {:#x} owner {:?}", args[1], memory.read_u32(args[1] + crate::win32::native::CS_OWNER)));
    if step.is_none() {
        release(ctx, memory);
    }
    let woken = match step {
        Some(WOKEN) => true,
        Some(TIMED_OUT) => false,
        _ => match nap(ctx, memory, args[0], args[2]) {
            Nap::Woken => true,
            Nap::Timeout => false,
            Nap::OffCpu => {
                note(args[0], || format!("thread {thread} off the CPU sleeping"));
                came_off_in(ctx, thread, call, args, SLEEPING);
                return None;
            }
        },
    };
    if !acquire(ctx, memory) {
        note(args[0], || format!("thread {thread} woken {woken}, off the CPU for the lock"));
        came_off_in(ctx, thread, call, args, if woken { WOKEN } else { TIMED_OUT });
        return None;
    }
    note(args[0], || format!("thread {thread} returns woken {woken}"));
    Some(woken)
}
