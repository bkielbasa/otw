//! The time limit of a call that waits, kept while its thread is off the
//! CPU.
//!
//! A thread that comes off the CPU in a wait makes its whole call again
//! when it runs next (`schedule`). The wait itself goes on with its
//! deadline, but only as the same wait, its timeout included. A call that
//! works its limit out at each call (from the clock and a system time, from
//! when it began, or in steps) was another wait each time: it began its
//! time anew and never ended, or ended late, or was refused a handle closed
//! meanwhile (#2288, #2631). Such a call waits in [`limited`], which works
//! the limit out once and gives the call made again the first call's.

use super::*;

/// How long a call may wait, from its first call on.
#[derive(Clone, Debug)]
pub struct Limit {
    ms: u32,
    /// When it is over, in microseconds of the uptime; None: never.
    until: Option<u64>,
    again: bool,
}

impl Limit {
    fn new(ms: u32) -> Self {
        let until = (ms != INFINITE).then(|| crate::win32::clock::uptime_us() + u64::from(ms) * 1000);
        Self { ms, until, again: false }
    }

    /// The timeout to give a wait for the whole of it: the same number each
    /// time the call is made again, so that its wait stays the same one.
    pub fn ms(&self) -> u32 {
        self.ms
    }

    /// Whether this is the call made again, its thread back on the CPU.
    pub fn again(&self) -> bool {
        self.again
    }

    /// Milliseconds left now, a part of one counted whole (INFINITE for a
    /// wait without a limit).
    pub fn left(&self) -> u32 {
        let Some(until) = self.until else { return INFINITE };
        let us = until.saturating_sub(crate::win32::clock::uptime_us());
        u32::try_from(us.div_ceil(1000)).unwrap_or(INFINITE - 1)
    }

    /// Whether the time is out.
    pub fn over(&self) -> bool {
        self.left() == 0
    }

    /// Its wait ended for something that was not for this call, which
    /// waits on: the next wait is for what is left ([`Limit::ms`]).
    pub fn go_on(&mut self) {
        self.ms = self.left();
    }
}

/// The limits of the calls a thread came off the CPU in (more than one when
/// one of them is made by another), by the call and what tells it from the
/// next one.
pub(super) type Limits = HashMap<u32, Vec<(&'static str, Vec<u64>, Limit)>>;

/// Carry out `work`, which waits, with its time limit: `reckon`'s
/// milliseconds (INFINITE: none) from now, or, if this is `call(args)` made
/// again after its thread came off the CPU in it, that call's limit.
///
/// `args` are the caller's as given, not what is worked out from them (a
/// scratch buffer's address, a system time in milliseconds): they are the
/// same when the call is made again. The limit is kept only while the
/// thread is off the CPU in the call; the next call has its own.
pub fn limited<R>(ctx: &ApiContext, memory: &mut dyn GuestMemory, call: &'static str, args: &[u64], reckon: impl FnOnce(&mut dyn GuestMemory) -> u32, work: impl FnOnce(&mut dyn GuestMemory, &mut Limit) -> R) -> R {
    let thread = memory.current_thread();
    let kept = {
        let mut shared = ctx.shared.borrow_mut();
        let sync = &mut shared.sync;
        if !sync.waits.contains_key(&thread) && !sync.resumed.contains_key(&thread) {
            // (Off the CPU in a call it never made again.)
            sync.limits.remove(&thread);
        }
        sync.limits.get_mut(&thread).and_then(|kept| {
            let at = kept.iter().position(|(c, a, _)| *c == call && a == args)?;
            Some(kept.swap_remove(at).2)
        })
    };
    let mut limit = match kept {
        Some(limit) => Limit { again: true, ..limit },
        None => Limit::new(reckon(&mut *memory)),
    };
    let result = work(&mut *memory, &mut limit);
    let mut shared = ctx.shared.borrow_mut();
    if shared.sync.waits_for_thread(thread) {
        shared.sync.limits.entry(thread).or_default().push((call, args.to_vec(), limit));
    } else {
        shared.sync.limits.remove(&thread);
        // (Made again, it may have ended without waiting: the wait it came
        // off the CPU in is over, and its deadline not the next call's.)
        if limit.again {
            if let Some(over) = shared.sync.resumed.remove(&thread) {
                leave(&mut shared.sync, over.wake_key, thread);
            }
            drop(shared);
            super::asleep::wait_ended(&*memory, thread);
            return result;
        }
    }
    result
}

/// Whether `thread` is off the CPU in a call, or back on it and about to
/// make that call again.
pub(crate) fn in_a_call(sync: &SyncState, thread: u32) -> bool {
    sync.waits.contains_key(&thread) || sync.resumed.contains_key(&thread)
}

/// The limit of `thread`'s `call(args)`, off the CPU, becomes `ms`: a test
/// tells it so from one worked out anew.
#[cfg(any(test, feature = "testing"))]
pub(super) fn change(ctx: &ApiContext, thread: u32, call: &'static str, args: &[u64], ms: u32) {
    let mut shared = ctx.shared.borrow_mut();
    let kept = shared.sync.limits.get_mut(&thread).expect("a call off the CPU");
    kept.iter_mut().find(|(c, a, _)| *c == call && a == args).expect("this call").2 = Limit::new(ms);
}

#[cfg(test)]
#[path = "limits_tests.rs"]
mod tests;
