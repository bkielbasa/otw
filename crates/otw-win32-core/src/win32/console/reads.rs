//! How a console read waits (#2633).
//!
//! A read looks at the console's input and, when that is not enough,
//! sleeps until more is typed, the read is cancelled, Ctrl+C ends it or
//! its process ends. Everything that puts something into a console's
//! input wakes its readers ([`input_came`]); none looks on a timer.
//!
//! Where the threads of a process take turns, one that waits comes off
//! the CPU and makes its call again when it runs next
//! (`sync::schedule`). So a read has two ways to wait, and [`wait`] says
//! which it was: it slept where it stands and looks again, or it is off
//! the CPU and its call returns at once ([`Stop::OffCpu`]), whatever it
//! answers. By then it has taken nothing its next look does not find: the
//! half-typed line, its echo and its cursor are the console's (`editor`),
//! and what it noted of itself stays until it ends ([`reading`]). A C
//! library call of several reads keeps what each gave (`calls`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::kobj;
use crate::win32::sync::{self, limits, Nap};

pub(super) const INFINITE: u32 = u32::MAX;

/// What a wait on a console's input is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wants {
    /// Wide text (ReadConsoleW): Ctrl+C ends the read too.
    Text,
    /// Narrow text (ReadFile, ReadConsoleA): `read_rest` ends the wait too.
    Bytes,
    /// Records (ReadConsoleInput).
    Record,
    /// A character (`_getch`).
    Char,
    /// The input handle signalled: anything typed, nothing taken.
    Signal,
}

impl Wants {
    pub(super) fn is_text(self) -> bool {
        matches!(self, Self::Text | Self::Bytes)
    }
}

/// A thread's wait on console `console`'s input (`sync::Wait::console`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Waiting {
    pub console: u32,
    pub wants: Wants,
}

/// Why a read has nothing to give.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stop {
    Failed(u32),
    /// A ctrl event nothing took ends the process with this code.
    Ended(u32),
    /// CancelSynchronousIo or CancelIoEx (`cancel`).
    Cancelled,
    /// Its thread came off the CPU: the call is made again, and what this
    /// one answers is not read.
    OffCpu,
}

/// How a read's wait ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Waited {
    /// It looks at the input again.
    Look,
    /// It ends with nothing: cancelled, or its process or thread ends.
    GiveUp,
    OffCpu,
}

/// The key threads that wait on console `console`'s input sleep with, for
/// process 0 (its processes are several; kinds: `kobj::KEY_HANDLE`, ...).
pub fn key_of(console: u32) -> u64 {
    const KEY_CONSOLE: u64 = 12 << 56;
    KEY_CONSOLE | u64::from(console)
}

/// Something came into console `console`'s input, or a ctrl event for
/// its processes: every thread that waits on it looks, in whatever
/// process. (`kobj::notify` alone wakes one thread of each process.)
pub(in crate::win32) fn input_came(console: u32) {
    kobj::wake(0, key_of(console));
    kobj::notify();
}

/// Whether the wait `waiting` of thread `thread` of `pid` is over: a look
/// at the console now finds something to do, and takes it (a wait over
/// that is not is made again at once, for ever).
pub fn over(pid: u32, thread: u32, waiting: Waiting) -> bool {
    if waiting.wants != Wants::Signal && cancel::is_cancelled(pid, thread) {
        return true;
    }
    if waiting.wants.is_text() && cancel::takes_ctrl_c(waiting.console, pid, thread) {
        return true;
    }
    let turn = waiting.wants == Wants::Signal || cancel::may_take(waiting.console, pid, thread);
    with(|s| {
        let Some(c) = s.consoles.get(&waiting.console) else { return true };
        let event = |ends: fn(u32) -> bool| s.processes.get(&pid).is_some_and(|p| p.events.iter().any(|&e| !p.internal || ends(e)));
        match waiting.wants {
            Wants::Text => (turn && (!c.input.is_empty() || !c.ready.is_empty())) || event(ends_process),
            Wants::Bytes => (turn && (!c.input.is_empty() || !c.ready.is_empty() || !c.read_rest.is_empty())) || event(ends_process),
            Wants::Record => (turn && !c.input.is_empty()) || event(|_| false),
            Wants::Char => turn && (!c.input.is_empty() || !c.ready.is_empty()),
            Wants::Signal => !c.input.is_empty() || !c.ready.is_empty(),
        }
    })
}

/// The calling thread's read found too little in console `console`: wait
/// for more. A terminal is shown the line so far.
pub(super) fn wait(ctx: &ApiContext, memory: &mut dyn GuestMemory, console: u32, wants: Wants) -> Waited {
    let (me, thread) = (pid(ctx), memory.current_thread());
    let given_up = |memory: &dyn GuestMemory| sync::ending(ctx, memory) || cancel::is_cancelled(me, thread);
    if given_up(&*memory) {
        return Waited::GiveUp;
    }
    pseudo::show(ctx, memory);
    cancel::park(me, thread);
    match sync::nap_for_console(ctx, memory, Waiting { console, wants }, INFINITE) {
        Nap::OffCpu => Waited::OffCpu,
        // (Cancelled, it takes nothing any more, whatever came since.)
        _ if given_up(&*memory) => Waited::GiveUp,
        _ => Waited::Look,
    }
}

/// Carry out `work`, the calling thread's read of `console` through
/// `handle`: `CancelIoEx` and `CancelSynchronousIo` find it, and Ctrl+C
/// knows of it, until it ends, also while the thread is off the CPU in it
/// (`limits::limited`: `args` tell the call made again from the next one).
pub(super) fn reading<R>(ctx: &ApiContext, memory: &mut dyn GuestMemory, console: u32, handle: u32, wants: Wants, args: &[u64], work: impl FnOnce(&mut dyn GuestMemory) -> Result<R, Stop>) -> Result<R, Stop> {
    let (me, thread) = (pid(ctx), memory.current_thread());
    limits::limited(ctx, memory, "a console read", args, |_| INFINITE, |memory, limit| {
        let continuing = (limit.again() || calls::is_running(ctx, thread)) && cancel::is_under_way(me, thread);
        if !continuing {
            cancel::begin(me, thread, handle, console, wants);
        } else {
            cancel::resume(me, thread);
        }
        struct Active(u32, u32, bool);
        impl Drop for Active {
            fn drop(&mut self) {
                if self.2 {
                    cancel::off_cpu(self.0, self.1);
                    cancel::left(self.0, self.1);
                }
            }
        }
        let mut active = Active(me, thread, true);
        let result = if cancel::is_cancelled(me, thread) { Err(Stop::Cancelled) } else { work(memory) };
        active.2 = false;
        if matches!(result, Err(Stop::OffCpu)) {
            cancel::off_cpu(me, thread);
            return result;
        }
        if calls::is_running(ctx, thread) && !cancel::is_cancelled(me, thread) && crate::kernel::terminate::code_of(thread).is_none() {
            return result;
        }
        if cancel::end(me, thread) {
            return Err(Stop::Cancelled);
        }
        result
    })
}

/// Whether any thread is off the CPU in a console read.
pub fn any_off_cpu() -> bool {
    cancel::any_off_cpu()
}

/// Whether `thread` of `ctx`'s process currently waits off the CPU in a
/// console read.
pub fn in_wait(ctx: &ApiContext, thread: u32) -> bool {
    ctx.shared.borrow().sync.in_console_read(thread, false)
}

/// Thread `thread` of `ctx`'s process is no longer in the console read it
/// came off the CPU in (an exception or `SetThreadContext` took it
/// elsewhere): its read holds up nobody else (#2680).
pub fn left(ctx: &ApiContext, thread: u32) {
    let me = pid(ctx);
    if cancel::left(me, thread) {
        with(|s| s.calls.remove(&(me, thread)));
        sync::asleep::read_over(ctx, thread);
    }
}

/// After a system call (not preempted) by the running thread: if an
/// unwind or `SetThreadContext` took it elsewhere, or it is no longer
/// waiting in or remaking a console read, that read is over (#2680).
pub fn after_call(ctx: &ApiContext, memory: &dyn GuestMemory, name: Option<&str>) {
    if matches!(name, Some("OTW_DispatchException64" | "NtContinue" | "ZwContinue")) {
        return;
    }
    let thread = memory.current_thread();
    let jumped = memory.resume_pending() || matches!(name, Some("RtlUnwind" | "RtlUnwindEx" | "RtlRestoreContext"));
    if jumped {
        ctx.shared.borrow_mut().sync.clear_console_read(thread);
        left(ctx, thread);
        return;
    }
    if !memory.callback_levels().is_empty() {
        return;
    }
    if !ctx.shared.borrow().sync.in_console_read(thread, true) {
        left(ctx, thread);
    }
}

/// Thread `thread` of `pid` ended: a read it was in is the console's now
/// (`cancel`), and what a C library call of it had read is gone.
pub fn thread_ended(pid: u32, thread: u32) {
    cancel::thread_ended(pid, thread);
    with(|s| s.calls.remove(&(pid, thread)));
}
