//! Which thread runs: threads ready, run, parked, exited, preempted and yielding.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Whether a thread that is off the CPU can go on.
pub(super) fn ready(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, now: u64) -> bool {
    can_go(ctx, memory, thread, now, true)
}

/// [`ready`]; `run`: the thread is run if so (a pipe call's note of what
/// it waits for goes), else it is only looked at (`idle::others_ready`).
pub fn can_go(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, now: u64, run: bool) -> bool {
    let wait = {
        // Suspended (SuspendThread, or created suspended): not run (#642).
        if crate::kernel::suspend::asked(thread) {
            return false;
        }
        let shared = ctx.shared.borrow();
        match shared.sync.waits.get(&thread) {
            None => {
                drop(shared);
                // A thread in a leaf's wait (WinSock's `select`) goes on
                // when a socket is ready or its time is up.
                return crate::win32::dlls::registry::wait_ready(&mut ctx.shared.borrow_mut(), thread).unwrap_or(true);
            }
            Some(wait) => wait.clone(),
        }
    };
    if wait.until_resumed || (!wait.handles.is_empty() && super::settle::ended(ctx, thread, &wait).is_some()) {
        return true;
    }
    if wait.deadline.is_some_and(|deadline| now >= deadline) {
        return true;
    }
    // (Before a pipe call's own end: GetOverlappedResultEx's, #2493.)
    if wait.alertable && ctx.shared.borrow().sync.apcs.pending(thread, now) {
        return true;
    }
    if wait.ipc {
        return if run { crate::win32::ipc::wait_over(ctx, thread) } else { crate::win32::ipc::wait_would_end(ctx, thread) };
    }
    if let Some(waiting) = wait.console {
        let pid = ctx.shared.borrow().pid;
        return crate::win32::dlls::registry::console().over(pid, thread, waiting);
    }
    if let Some(seen) = wait.screen {
        return crate::win32::gdi::duplicate::moment() != seen;
    }
    if wait.section != 0 {
        return section_free(memory, wait.section, thread);
    }
    if wait.srw != 0 {
        return srw_free(memory, wait.srw, wait.srw_exclusive);
    }
    if wait.wake_key != 0 && would_wake(&ctx.shared.borrow().sync, &wait) {
        return true;
    }
    if wait.address != 0 {
        return address_changed(memory, &wait);
    }
    if wait.messages && !memory.has_host() && ctx.shared.borrow().x64 {
        // Headless, the script's next step is due for a thread off the CPU
        // until a message comes, as for one waiting on it (wait_for): VLC's
        // Qt thread waits so with no timeout, and a timed step (`t n`)
        // brings no message (#126).
        let due = ctx.shared.borrow().gui.script_until.is_none_or(|until| std::time::Instant::now() >= until);
        if due {
            crate::win32::user::feed_script(ctx);
        }
    }
    if wait.messages {
        // (With MWMO_WAITALL the input and the handles, else either, #2497.)
        match (super::asked::input_ends(ctx, &wait, thread), wait.needs_both()) {
            (true, false) => return true,
            (false, true) => return false,
            _ => {}
        }
    }
    let shared = ctx.shared.borrow();
    if wait.all {
        !wait.handles.is_empty() && wait.handles.iter().all(|&h| signaled_in(&shared.sync, &wait, h, thread))
    } else {
        wait.handles.iter().any(|&h| signaled_in(&shared.sync, &wait, h, thread))
    }
}

/// Whether the running thread is the only one of its process that could
/// still do anything: none is off the CPU waiting to run, none runs on a
/// CPU of its own, and none is under it on the host stack. A thread run
/// nested inside another's call (`run_ready_threads` in its Sleep, say)
/// is not among the waiting ones, yet the one under it goes on once it
/// returns, and may set what it waits for: counted as alone, its wait
/// "succeeded" with nothing set (#274).
pub fn alone(memory: &dyn GuestMemory) -> bool {
    memory.waiting_threads().is_empty() && !memory.others_running() && memory.threads_beneath().is_empty()
}

/// Give the CPU in turn to the threads that can go on. Returns whether any
/// ran.
pub fn run_ready_threads(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    give_turns(ctx, memory) != Turns::Nobody
}

/// What [`give_turns`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turns {
    /// No other thread could go on.
    Nobody,
    /// Others ran, over this one.
    Ran,
    /// This thread gave its own turn away and has it again. It says
    /// nothing about the others: they may all be asleep.
    GaveAway,
}

/// [`run_ready_threads`], saying which way the CPU was given. A loop that
/// does something only once the program is idle must not wait for
/// `Nobody` alone: a thread with a host stack of its own never gets it
/// (#2976).
pub fn give_turns(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Turns {
    // A thread with a host stack of its own to wait on (#489: on the
    // headless runner every thread but the first) does not run the others
    // over itself: it gives the CPU back, where it stands, to the thread
    // that runs them all, for a moment (it is polling: this is the way
    // out of a call that could not come off the CPU), and is run again in
    // its turn. Run over it, the others went on only once it returned,
    // and one it waited for never did.
    let me = memory.current_thread();
    if park_for(ctx, memory, me, Some(Wait { deadline: Some(deadline_after(1)), timeout: 1, ..Wait::default() })) {
        return Turns::GaveAway;
    }
    let mut ran = false;
    // Pipe reads whose data came from another process.
    crate::win32::ipc::poll(ctx, memory);
    // Programs this one started that have ended (a thread off the CPU
    // may wait for one).
    refresh_processes(ctx);
    let now = ctx.shared.borrow().ticks();
    ctx.shared.borrow_mut().sync.now = now;
    for thread in memory.waiting_threads() {
        // Ended by TerminateThread meanwhile (another process's, #582):
        // never run again.
        let terminated = crate::kernel::terminate::code_of(thread);
        if let Some(code) = terminated {
            if memory.terminate_thread(thread) {
                thread_exited(ctx, thread, code);
                crate::win32::dlls::registry::crt().thread_exited(ctx, thread);
                ran = true;
                continue;
            }
        }
        // (A terminated thread still here waits in the middle of a call,
        // on a host stack of its own, #489: it is run, whatever it waits
        // for, and ends as its call returns.)
        if terminated.is_none() && !ready(ctx, memory, thread, now) {
            continue;
        }
        // (Found at a look the slow fallback brought, not a wake or its
        // deadline: its wait lacks a wake, #2251.)
        idle::found_off_cpu(ctx, thread);
        // Each thread keeps its own last error.
        let last_error = {
            let mut shared = ctx.shared.borrow_mut();
            let own = shared.sync.last_errors.get(&thread).copied().unwrap_or(0);
            // It no longer waits (a wait it makes again takes its deadline
            // from `resumed`). Left in `waits`, the wait would decide when
            // the thread is ready after it has gone on to wait for
            // something else (in `select`, or taken off the CPU between
            // calls): a wait whose value had changed made a thread in
            // `select` run again and again.
            if let Some(wait) = shared.sync.waits.remove(&thread) {
                shared.sync.resumed.insert(thread, wait);
                shared.sync.remaking.insert(thread);
            }
            // Its turn is a whole time slice, as it is a whole slice of
            // instructions: the time the thread before it ran is not its
            // own. Left as it was, a turn that began after a slice longer
            // than OTW_SLICE_MS (a thread spinning in its own code, slow
            // under the interpreter, OTW_X86EMU) was taken back at its
            // first call, every time, and the thread never got anywhere.
            shared.sync.slice_start = Some(std::time::Instant::now());
            std::mem::replace(&mut shared.last_error, own)
        };
        let outcome = memory.run_thread(thread);
        {
            let mut shared = ctx.shared.borrow_mut();
            let own = std::mem::replace(&mut shared.last_error, last_error);
            shared.sync.last_errors.insert(thread, own);
            shared.sync.resumed.remove(&thread);
            shared.sync.remaking.remove(&thread);
        }
        if !matches!(outcome, Some(ThreadRun::Exited(_))) && crate::win32::dlls::registry::console().any_off_cpu() && !crate::win32::dlls::registry::console().in_wait(ctx, thread) {
            crate::win32::dlls::registry::console().left(ctx, thread);
        }
        if std::env::var_os("OTW_TRACE_THREADS").is_some() {
            let wait = ctx.shared.borrow().sync.waits.get(&thread).cloned();
            eprintln!("[thread] {thread} ran: {outcome:?}, now waits for {wait:?}");
        }
        match outcome {
            Some(ThreadRun::Exited(code)) => {
                thread_exited(ctx, thread, code);
                ran = true;
            }
            Some(ThreadRun::Waiting) => ran = true,
            None => {}
        }
    }
    if ran {
        Turns::Ran
    } else {
        Turns::Nobody
    }
}

/// The running thread gives the CPU up where it is, in the middle of its
/// call, until `wait` lets it go on (`ready`; None: at once) and it is run again; true
/// once it is, false if it cannot (`GuestMemory::park_thread`: the first
/// thread, a thread on a CPU of its own, bare metal, a process that is
/// ending). For a thread that cannot come off the CPU by making its call
/// again (it is inside a callback): on the headless runner it has a host
/// stack of its own, where its call's frames wait (#489).
///
/// The wait is filed as for a thread off the CPU at its top level, so the
/// thread that runs the others (`run_ready_threads`) sees when this one
/// can go on; what that one notes for a call made again (`resumed`,
/// `remaking`) is dropped here, where the same call goes on.
pub(super) fn park_for(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, wait: Option<Wait>) -> bool {
    // (No wait: it can go on at once, in its turn.)
    let filed = wait.is_some();
    let before = match wait {
        Some(wait) => ctx.shared.borrow_mut().sync.waits.insert(thread, wait),
        None => None,
    };
    let parked = memory.park_thread();
    let mut shared = ctx.shared.borrow_mut();
    if filed {
        shared.sync.waits.remove(&thread);
    }
    if parked {
        shared.sync.resumed.remove(&thread);
        shared.sync.remaking.remove(&thread);
    } else if let Some(before) = before {
        shared.sync.waits.insert(thread, before);
    }
    parked
}

/// Run a newly created internal thread (`OTW_CtrlRoutine`) right away on a
/// single-CPU process; on a multi-CPU process (`OTW_PARALLEL_THREADS=1` or
/// bare metal SMP) it already runs on its own CPU.
pub fn run_new_thread(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32) {
    if !memory.waiting_threads().contains(&thread) {
        return;
    }
    let last_error = {
        let mut shared = ctx.shared.borrow_mut();
        let own = shared.sync.last_errors.get(&thread).copied().unwrap_or(0);
        std::mem::replace(&mut shared.last_error, own)
    };
    let outcome = memory.run_thread(thread);
    {
        let mut shared = ctx.shared.borrow_mut();
        let own = std::mem::replace(&mut shared.last_error, last_error);
        shared.sync.last_errors.insert(thread, own);
    }
    if let Some(ThreadRun::Exited(code)) = outcome {
        thread_exited(ctx, thread, code);
    }
}

/// A thread ended: its handle is signalled, its waits and thread-local
/// storage go, mutexes it held are abandoned.
pub fn thread_exited(ctx: &ApiContext, thread: u32, code: u32) {
    crate::win32::tid::thread_ended(thread);
    // Another process's waits on a handle to it end (#1400).
    crate::win32::kobj::thread_ended(thread);
    // Its low-level hooks go with it (#803).
    crate::win32::llhook::thread_ended(ctx.shared.borrow().pid, thread);
    // And its hot keys (#2438).
    crate::win32::hotkey::thread_ended(ctx.shared.borrow().pid, thread);
    // The console read it was in is the console's (#2633).
    crate::win32::console_base::thread_ended(ctx.shared.borrow().pid, thread);
    // (TerminateThread's word to it, if any, is done with: #582; and its
    // handles name no thread to end, #595.)
    crate::kernel::terminate::forget(thread);
    // (Its suspend count and the registers it stopped with go: #642.)
    crate::kernel::suspend::forget(thread);
    crate::kernel::terminate::forget_thread_handles(thread);
    // Its I/O with completion routines under way is cancelled (#1530).
    crate::win32::io_routines::thread_ended(ctx, thread);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.sync.last_exit = Some(code);
        let waiting = shared.sync.waits.remove(&thread);
        // (Ended off the CPU in a wait for a wake-up: none is for it.)
        if let Some(wait) = shared.sync.resumed.remove(&thread).or(waiting) {
            leave(&mut shared.sync, wait.wake_key, thread);
        }
        shared.sync.remaking.remove(&thread);
        shared.sync.before_wait.remove(&thread);
        shared.sync.limits.remove(&thread);
        shared.sync.unstarted.remove(&thread);
        shared.sync.tls.retain(|(t, _), _| *t != thread);
        shared.sync.last_errors.remove(&thread);
        shared.sync.tebs.remove(&thread);
        shared.sync.own_code.remove(&thread);
        // (Ended inside a callback: the stack it was lent, #2595.)
        shared.callback_stacks.ended(thread);
        // (Kept for the next timer, #3031.)
        shared.timer_queues.thread_ended(thread);
        shared.sync.active.remove(thread);
        shared.sync.apcs.forget_thread(thread);
    }
    crate::win32::dll_notices::thread_ended(ctx, thread);
    seen_ended(ctx, thread, code);
    // Its windows are destroyed, its hooks and timers go (#856).
    crate::win32::user::thread_ended(ctx, thread);
    // What only its wait held goes.
    sweep(ctx);
}

/// Thread `thread` has ended with `code` for those who ask or wait for it:
/// its handles are signalled, the mutexes it held abandoned. (All of its
/// end that a process sees of the threads it stops as it ends itself:
/// `dll_notices`, #2620.)
pub fn seen_ended(ctx: &ApiContext, thread: u32, code: u32) {
    {
        let mut shared = ctx.shared.borrow_mut();
        // (Its own wait, if it was ended in one, takes nothing more.)
        shared.sync.active.remove(thread);
        shared.sync.turns.ended(thread);
        if let Some(exit) = shared.sync.threads.get_mut(&thread) {
            *exit = Some(code);
        }
        for object in shared.sync.objects.values_mut() {
            match object {
                Object::Thread { id, exit } if *id == thread => *exit = Some(code),
                // A mutex its owner left behind is abandoned: free, and
                // the next wait to take it is told (WAIT_ABANDONED).
                Object::Mutex { owner, count, abandoned } if *owner == thread => {
                    *owner = 0;
                    *count = 0;
                    *abandoned = true;
                }
                _ => {}
            }
        }
    }
    let handles: Vec<u32> = ctx
        .shared
        .borrow()
        .sync
        .objects
        .iter()
        .filter(|(_, o)| match o {
            Object::Thread { id, .. } => *id == thread,
            // Mutexes it held are abandoned.
            Object::Mutex { .. } => true,
            _ => false,
        })
        .map(|(&h, _)| h)
        .collect();
    for handle in handles {
        wake_handle(ctx, handle);
    }
    // So are the ones other processes share that it held (their waiters,
    // in every process, are woken).
    crate::win32::kobj::with(|k| {
        k.waits_no_more(thread);
        k.abandon(|owner, _| owner == thread);
    });
}

/// How long the first thread, ended while others remain, waits at a time
/// before it looks again whether any are left (`first_thread_ends`).
const LAST_THREAD_LOOK_MS: u32 = 20;

/// The process's first thread ends as a thread, with `code` (#594):
/// ExitThread on it, its start routine returning (through ExitThread),
/// TerminateThread on it. On Windows a process ends when its *last*
/// thread ends, with that thread's exit code: a program whose first
/// thread calls ExitThread while a worker runs goes on. So here: the
/// thread ends as any other (its handle signalled, the mutexes it held
/// abandoned, `thread_exited`), and while the process has other threads
/// it stays in this call, running them (threads taking turns, nested in
/// its wait) or waiting for them (on CPUs of their own); once none is
/// left, or the process ends otherwise meanwhile (ExitProcess on another
/// thread, ended from outside), it returns the process's exit code: the
/// last thread's. Alone, the process ends with `code` at once.
pub fn first_thread_ends(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: u32) -> u32 {
    if alone(memory) {
        return code;
    }
    let me = memory.current_thread();
    if std::env::var_os("OTW_TRACE_THREADS").is_some() {
        eprintln!("[thread] the first thread {me} ends with {code:#x}: the process goes on with its other threads");
    }
    thread_exited(ctx, me, code);
    crate::win32::dlls::registry::crt().thread_exited(ctx, me);
    while !alone(memory) && !memory.stopping() {
        let _ = wait(ctx, memory, Wait::default(), LAST_THREAD_LOOK_MS);
    }
    let last = ctx.shared.borrow().sync.last_exit.unwrap_or(code);
    if std::env::var_os("OTW_TRACE_THREADS").is_some() {
        eprintln!("[thread] the last thread of the process ended: it ends with {last:#x}");
    }
    last
}

/// Time-slicing for threads that take turns on one CPU, which otherwise
/// change places only when one waits: a thread that has had the CPU for a
/// while gives it up at its next API call. A thread at its top level
/// comes off the CPU (returns true: the call is made again when it next
/// runs); one inside a callback parks where it is, on its own host stack,
/// and goes on with the call (#489); the first thread, which runs the
/// others, lets those that can go on run first, wherever it is.
///
/// A thread the first thread runs so is time-sliced too: it gives the
/// CPU back at its next API call once its slice is up, and the first
/// thread goes on (#225: a Firefox thread that spun on `timeGetTime`,
/// waiting for something the first thread does, kept the CPU for good).
///
/// Until each thread had a host stack of its own (#489) the first thread
/// ran the others over itself here, and one of them that then waited
/// where it could not come off the CPU (in an exception handler, for a
/// lock the first thread held) kept the first thread from ever going on.
/// What was done about that is gone: exceptions raised then were put off
/// (#475), and the first thread ran nobody from inside a callback before
/// it had kept the CPU there for 100 ms. A thread that waits anywhere
/// now gives the CPU back.
pub fn preempt(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    preempt_after(ctx, memory, time_slice())
}

pub(super) fn preempt_after(ctx: &ApiContext, memory: &mut dyn GuestMemory, slice: std::time::Duration) -> bool {
    let preempting = {
        let mut shared = ctx.shared.borrow_mut();
        // The call a thread put back on the CPU makes again goes on from
        // its wait (`resumed`): taken off the CPU before it, the thread
        // would make it afresh, its wake-up lost (#409).
        if shared.sync.remaking.remove(&memory.current_thread()) {
            return false;
        }
        let now = std::time::Instant::now();
        let started = *shared.sync.slice_start.get_or_insert(now);
        if started.checked_add(slice).is_none_or(|end| now < end) {
            return false;
        }
        shared.sync.slice_start = Some(now);
        shared.sync.preempting
    };
    if memory.suspend_thread() {
        ctx.shared.borrow_mut().sync.preempted = true;
        return true;
    }
    // Inside a callback, on a host stack of its own (#489): it gives the
    // CPU up where it is and goes on with this call in its turn.
    let me = memory.current_thread();
    if park_for(ctx, memory, me, None) {
        ctx.shared.borrow_mut().sync.slice_start = Some(std::time::Instant::now());
        return false;
    }
    // (Already letting the others run, further down this thread's stack.)
    if preempting {
        return false;
    }
    if memory.waiting_threads().is_empty() {
        return false;
    }
    ctx.shared.borrow_mut().sync.preempting = true;
    run_ready_threads(ctx, memory);
    let mut shared = ctx.shared.borrow_mut();
    shared.sync.preempting = false;
    shared.sync.slice_start = Some(std::time::Instant::now());
    false
}

/// The running thread has run its own code for a time slice without
/// making a call (#1107; `preempt` is for threads that make calls): the
/// other threads have their turns, and it goes on where it was stopped.
/// A thread that spins on a flag another thread sets, or just computes,
/// kept the CPU for good before, and a thread waiting for it (the first
/// thread, to end the process) never ran again.
///
/// A thread on a host stack of its own gives the CPU back where it is
/// and is run again in its turn; the first thread, which runs the
/// others, runs those that can go on.
pub fn slice_ended(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let thread = memory.current_thread();
    if crate::win32::dlls::registry::console().any_off_cpu() && !crate::win32::dlls::registry::console().in_wait(ctx, thread) {
        crate::win32::dlls::registry::console().left(ctx, thread);
    }
    if !park_for(ctx, memory, thread, None) {
        if ctx.shared.borrow().sync.preempting || memory.waiting_threads().is_empty() {
            return;
        }
        ctx.shared.borrow_mut().sync.preempting = true;
        run_ready_threads(ctx, memory);
        ctx.shared.borrow_mut().sync.preempting = false;
    }
    ctx.shared.borrow_mut().sync.slice_start = Some(std::time::Instant::now());
}

/// Sleep(0) (and SwitchToThread) by a thread other than the first: it
/// gives the CPU back to the thread that runs the others, which runs it
/// again in its turn (true either way: the call is done). At its top
/// level it comes off the CPU, and the call made again when it next runs
/// returns at once; inside a callback it parks where it is (#489).
///
/// It does not run the others itself: every thread that yielded so
/// stayed on the host stack over the one that ran it, and each ran the
/// next. ILSpy's thread-pool threads spun for the GC's allocation lock
/// (SwitchToThread, Sleep(1)) that its first thread held, and the first
/// thread never went on (#475, #478).
pub(super) fn yield_cpu(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    let thread = memory.current_thread();
    if ctx.shared.borrow_mut().sync.yielded.remove(&thread) {
        return true;
    }
    if !memory.suspend_thread() {
        // (Inside a callback: where it is, #489.)
        return park_for(ctx, memory, thread, None);
    }
    ctx.shared.borrow_mut().sync.yielded.insert(thread);
    if crate::win32::dlls::registry::console().any_off_cpu() {
        crate::win32::dlls::registry::console().left(ctx, thread);
    }
    true
}

/// How long a thread of a 64-bit process keeps the CPU before it gives it
/// up at its next API call: 15 ms, or OTW_SLICE_MS (to shake out bugs
/// that depend on where threads change places, #124).
pub(super) fn time_slice() -> std::time::Duration {
    static SLICE: std::sync::OnceLock<std::time::Duration> = std::sync::OnceLock::new();
    *SLICE.get_or_init(|| {
        let ms = std::env::var("OTW_SLICE_MS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(15);
        std::time::Duration::from_millis(ms)
    })
}

/// The running thread's time slice is up: its next API call takes it off
/// the CPU ([`preempt`]), however quick the host is.
#[cfg(test)]
pub(crate) fn use_up_slice(ctx: &ApiContext) {
    ctx.shared.borrow_mut().sync.slice_start = Some(std::time::Instant::now() - time_slice() * 2 - std::time::Duration::from_millis(1));
}

/// `thread`, off the CPU in a wait, is run again: the call it makes again
/// goes on with that wait and its time, as [`give_turns`] has it.
#[cfg(test)]
pub(crate) fn runs_again(ctx: &ApiContext, thread: u32) {
    let mut shared = ctx.shared.borrow_mut();
    if let Some(wait) = shared.sync.waits.remove(&thread) {
        shared.sync.resumed.insert(thread, wait);
        shared.sync.remaking.insert(thread);
    }
}

/// The running thread's time slice does not end during its next API call,
/// however slow the host is: a test whose threads change places only where
/// it says so asks this before each call (#2777).
#[cfg(any(test, feature = "testing"))]
pub fn whole_slice(ctx: &ApiContext) {
    ctx.shared.borrow_mut().sync.slice_start = Some(std::time::Instant::now() + std::time::Duration::from_secs(3600));
}
