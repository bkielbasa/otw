//! The threads of timers and waits that are over, kept for the next one
//! (#3031).
//!
//! Each timer and wait has a thread (`timer_thread`), which was made with
//! it and ended with it. A program that has one one-shot timer after
//! another, as LibreOffice's scheduler does 24 times a second, made and
//! ended a thread each time, and spent most of its time in
//! CreateTimerQueueTimer. So a thread whose timer or wait is over stays a
//! while ([`stay`]), waiting for the next one made ([`take`], [`give`]),
//! whatever it is: a timer-queue or thread-pool timer, or a wait. Its events
//! and handle go on with it and the block is given back. (The timeSetEvent
//! timers have one thread for all of them, `mmtimer`.)
//!
//! As on Windows (`scripts/windows-oracle/notes/timer3031.md`):
//!
//! - One timer after another calls back on the same thread, and what a
//!   callback leaves on it is there for the next: thread-local data, its
//!   priority, name, locale and floating-point control, its apartment, the
//!   mutexes it owns. Only its last error is 0 again and it impersonates
//!   no one.
//! - A thread nothing came for in 30 s ends.
//! - These threads do not keep a process: when the last of the program's
//!   threads ends, they end first ([`dismiss`]), and it is the last with
//!   its exit code.
//!
//! At most [`MOST`] are kept: as many timers as there are at once still
//! have a thread each, and go back to these few when they are over.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeSet;

use super::{pools::IDLE_MS, set_error, win32, WAKE};
use crate::win32::waits::{COMPLETION, EXITED, STOP, THREAD};
use crate::win32::{dll_notices, sync, ApiContext, GuestMemory};

/// The most threads kept.
pub(super) const MOST: usize = 4;
/// How often, 10 ms apart, the last of the program's threads looks whether
/// the kept ones have ended before it ends without them: 5 s.
const LOOKS: u32 = 500;

/// A timer's or wait's thread and what is its own from one to the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Thread {
    id: u32,
    pub handle: u32,
    /// The stop event (manual reset).
    pub stop: u32,
    /// The event it waits on for its next timer; a timer's change event
    /// meanwhile (0: a registered wait's thread, which had no need of one).
    pub wake: u32,
}

/// What a kept thread is to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum For {
    /// Wait.
    Nothing,
    /// Go on with this block.
    Block(u32),
    /// End: the process does.
    End,
}

/// The kept threads, the one that came last at the end.
#[derive(Debug, Default)]
pub(super) struct Kept {
    threads: Vec<(Thread, For)>,
    /// How often the thread that ends the process looked for them.
    looks: u32,
    /// The timeSetEvent timers' thread, told to end with them.
    let_go: Vec<u32>,
}

impl Kept {
    /// Thread `id` ended, however it did.
    pub(super) fn ended(&mut self, id: u32) {
        self.threads.retain(|(thread, _)| thread.id != id);
        self.let_go.retain(|&other| other != id);
    }

    fn mark(&mut self, id: u32, to: For) {
        if let Some((_, state)) = self.threads.iter_mut().find(|(thread, _)| thread.id == id) {
            *state = to;
        }
    }

    #[cfg(test)]
    pub(super) fn count(&self) -> usize {
        self.threads.len()
    }
}

/// A kept thread for a new timer or wait: the one kept last, so that those
/// there is no use for get old. Its stop event is not set. It is the
/// caller's until [`give`].
pub(super) fn take(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<Thread> {
    if dll_notices::shutting_down(ctx).is_some() {
        return None;
    }
    // (One the program has suspended, or ended, would not come.)
    let comes = |id: u32| !crate::kernel::suspend::asked(id) && crate::kernel::terminate::code_of(id).is_none();
    let thread = {
        let mut shared = ctx.shared.borrow_mut();
        let kept = &mut shared.timer_queues.kept.threads;
        let (thread, state) = kept.iter_mut().rev().find(|(thread, state)| *state == For::Nothing && comes(thread.id))?;
        // (Nobody else's from here on; its block is not made yet.)
        *state = For::Block(0);
        *thread
    };
    win32(ctx, memory, "ResetEvent", &[thread.stop]);
    Some(thread)
}

/// The thread [`take`] gave goes on with `block`, which is whole.
pub(super) fn give(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: Thread, block: u32) {
    ctx.shared.borrow_mut().timer_queues.kept.mark(thread.id, For::Block(block));
    win32(ctx, memory, "SetEvent", &[thread.wake]);
    if std::env::var_os("OTW_TRACE_THREADS").is_some() {
        eprintln!("[thread] {}: kept, goes on with {block:#x}", thread.id);
    }
}

/// The running thread, whose timer or wait `block` is over.
pub(super) fn of_block(memory: &mut dyn GuestMemory, block: u32) -> Thread {
    let id = memory.current_thread();
    let mut field = |at: u32| memory.read_u32(block + at).unwrap_or(0);
    Thread { id, handle: field(THREAD), stop: field(STOP), wake: field(WAKE) }
}

/// Whether the running thread is kept for the next timer or wait. Not when
/// there are enough, nor when none of the program's own threads is left
/// that could make one: the other kept ones then end too, and the process
/// with them.
pub(super) fn stay(ctx: &ApiContext, memory: &mut dyn GuestMemory, mut thread: Thread) -> bool {
    if thread.handle == 0 || sync::alone(memory) || sync::ending(ctx, memory) || dismiss(ctx, memory).is_some() {
        return false;
    }
    if ctx.shared.borrow().timer_queues.kept.threads.len() >= MOST {
        return false;
    }
    if thread.wake == 0 {
        thread.wake = win32(ctx, memory, "CreateEventW", &[0, 0, 0, 0]);
    } else {
        // (A change of the timer that is over.)
        win32(ctx, memory, "ResetEvent", &[thread.wake]);
    }
    if thread.wake == 0 {
        return false;
    }
    ctx.shared.borrow_mut().timer_queues.kept.threads.push((thread, For::Nothing));
    true
}

/// What the running thread, a kept one, does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// Go on with this block `(stop_event, block)`.
    Go(u32, u32),
    /// End.
    End,
    /// It came off the CPU waiting; the call is made again.
    OffCpu,
}

/// The running thread waits for its next timer or wait.
pub(super) fn wait(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Step {
    let me = memory.current_thread();
    let look = || ctx.shared.borrow().timer_queues.kept.threads.iter().find(|(thread, _)| thread.id == me).copied();
    loop {
        let Some((thread, _)) = look() else { return Step::End };
        let result = win32(ctx, memory, "WaitForSingleObject", &[thread.wake, IDLE_MS]);
        if ctx.shared.borrow().sync.waits_for_thread(me) {
            return Step::OffCpu;
        }
        // (Looked at again: it may be given a timer as its time ran out.)
        match look() {
            Some((_, For::Nothing)) if result == 0 => {}
            Some((_, For::Block(block))) if block != 0 => {
                ctx.shared.borrow_mut().timer_queues.kept.ended(me);
                let pid = ctx.shared.borrow().pid;
                crate::win32::security::handles::set_thread_token(pid, me, None);
                set_error(ctx, 0);
                return Step::Go(thread.stop, block);
            }
            // (Known as a kept one until it has ended: `gone_before`.)
            _ => {
                ctx.shared.borrow_mut().timer_queues.kept.mark(me, For::End);
                leaves(ctx, memory, thread);
                return Step::End;
            }
        }
    }
}

/// The running thread ends: its events and its handle are closed. (Nobody
/// waits on them for a timer that is over: `waits::unregister`.)
pub(super) fn leaves(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: Thread) {
    for handle in [thread.stop, thread.wake, thread.handle].into_iter().filter(|&handle| handle != 0) {
        win32(ctx, memory, "CloseHandle", &[handle]);
    }
}

/// If the process's other threads are all kept ones (or the timeSetEvent
/// timers' with none set), or there is none, they are told to end: how many
/// there still are. None: another goes on.
fn dismiss(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<usize> {
    let others: BTreeSet<u32> = dll_notices::others(ctx, memory);
    let mm = ctx.shared.borrow().timer_queues.mm.idle_thread().filter(|id| others.contains(id));
    let helpers: Vec<u32> = ctx.shared.borrow().timer_queues.tq.idle_threads().filter(|id| others.contains(id)).collect();
    let wakes: Vec<u32> = {
        let mut shared = ctx.shared.borrow_mut();
        let Kept { threads, let_go, .. } = &mut shared.timer_queues.kept;
        let_go.extend(mm);
        let_go.extend(&helpers);
        let idle = |id: &u32| let_go.contains(id) || threads.iter().any(|(thread, state)| thread.id == *id && !matches!(state, For::Block(_)));
        if !others.iter().all(idle) {
            let_go.retain(|&id| mm != Some(id) && !helpers.contains(&id));
            return None;
        }
        threads.iter_mut().filter(|(thread, _)| others.contains(&thread.id)).map(|(thread, state)| {
            *state = For::End;
            thread.wake
        }).collect()
    };
    for wake in wakes {
        win32(ctx, memory, "SetEvent", &[wake]);
    }
    if mm.is_some() {
        super::mmtimer::let_go(ctx, memory);
    }
    if !helpers.is_empty() {
        super::timers::let_go_idle(ctx, memory);
    }
    Some(others.len())
}

/// The running thread, one of the program's, ends: if only kept ones are
/// left, they end before it does. False: it came off the CPU waiting for
/// them, and the call is made again.
pub(crate) fn gone_before(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    while dismiss(ctx, memory).is_some_and(|left| left != 0) {
        {
            let looks = &mut ctx.shared.borrow_mut().timer_queues.kept.looks;
            *looks += 1;
            // (The program has suspended one, say.)
            if *looks > LOOKS {
                break;
            }
        }
        if sync::ending(ctx, memory) {
            break;
        }
        if !sync::pause(ctx, memory, 10) {
            return false;
        }
    }
    true
}

/// The memory of `block` is free once its thread is done with it, the
/// program has let go of the timer or wait, and no thread-pool object is
/// known by it any more. (Whoever is last calls this: each is so once.)
pub(crate) fn forget_block(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u32) {
    let over = memory.read_u32(block + COMPLETION) == Some(EXITED);
    let shared = ctx.shared.borrow_mut();
    let held = shared.waits.contains(&block)
        || shared.waits_stopping.contains(&block)
        || shared.timer_queues.pool.objects.contains_key(&block)
        || shared.timer_queues.tq.holds_block(block);
    if !over || held {
        return;
    }
    shared.heap.free(block);
}
