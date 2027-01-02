//! The wait functions: a wait made, parked, woken and finished.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The longest a waiting thread sleeps before looking at what it waits for
/// again, when everything that ends its wait wakes it.
pub(super) const PARK_LIMIT_MS: u64 = 1000;

/// The longest a thread waiting for messages sleeps before looking again
/// (where it parks rather than pumps: `GuestMemory::parks_for_messages`):
/// the slow look's second, as for any other wait. Everything that ends
/// such a wait wakes it (`KEY_MESSAGES`): the queues of the window
/// system's state wake by themselves when something is put in them, and
/// so do a quit, an activation, a new timer, the screen's new size and a
/// window of a thread asleep in GetMessage that another thread changed
/// (`guistate::arrive`, #2319). It was 10 ms, for the messages that came
/// with no wake.
pub const MESSAGE_PARK_LIMIT_MS: u64 = PARK_LIMIT_MS;

/// [`MESSAGE_PARK_LIMIT_MS`], or none to speak of on a test's thread
/// that sleeps with no slow look (`idle::no_slow_look_on_this_thread`).
fn message_limit() -> u64 {
    idle::fallback_ms()
}

/// The longest a thread waiting on a handle the process does not keep
/// itself sleeps before looking again.
const UNKNOWN_PARK_LIMIT_MS: u64 = 50;

/// How long a thread waiting for messages may sleep from `now` (ticks):
/// until the first of its window timers is due, at most
/// [`MESSAGE_PARK_LIMIT_MS`].
pub(super) fn message_park_ms(gui: &crate::win32::GuiState, wait: &Wait, thread: u32, now: u64) -> u64 {
    super::asked::next_input_due(gui, wait, thread, now).map_or(message_limit(), |due| due.saturating_sub(now).min(message_limit()))
}

/// A thread with no message to take (GetMessage) sleeps, without the
/// process's lock, until a message can have come for it: one is posted or
/// sent to it, the desktop gives the process input (each wakes
/// `KEY_MESSAGES`), a window of its own that another thread changed may
/// need painting (`guistate::key_of`), its next window timer is due, or
/// the slow look's `MESSAGE_PARK_LIMIT_MS` passed. Returns at once if one
/// came meanwhile. For threads that park
/// (`GuestMemory::parks_for_messages`).
/// Only what the GetMessage call's `filter` takes counts: a message it
/// leaves (another window's) neither ends the park nor shortens it, else
/// the call looked again at once, for good, without ever giving the lock
/// up (#440).
pub(crate) fn park_for_messages(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, filter: crate::win32::user::MessageFilter) {
    let pid = ctx.shared.borrow().pid;
    let _waiting = idle::waiting(ctx, &*memory);
    // (Interest first: what comes after this last look wakes the park.
    // Its own messages and end, and what wakes the threads it runs and
    // the sockets its process watches, #2251.)
    let own = [crate::win32::kobj::KEY_MESSAGES, crate::win32::guistate::key_of(thread), crate::win32::kobj::KEY_THREAD | u64::from(thread)];
    let _interest = crate::win32::kobj::interest(pid, &own);
    // (Counted as asleep for messages from here: what is queued after
    // this look wakes, #2319.)
    let sleepers = ctx.shared.borrow().gui.sleepers.clone();
    let _asleep = sleepers.sleeping(pid);
    let extra = idle::extra(ctx, &*memory);
    let _extra = crate::win32::kobj::interest(pid, extra.keys());
    crate::win32::kobj::errand::look_begins();
    if !extra.keys().is_empty() {
        // (What the leaves did meanwhile: a selected socket's message.)
        crate::win32::dlls::registry::poll(ctx, &mut *memory);
    }
    // (Ended by another process since the call looked: its wake came before
    // the interest above, #2745.)
    if messages_waiting_for(ctx, thread, filter) || ending(ctx, memory) || idle::others_ready(ctx, memory) {
        return;
    }
    let (ms, fallback) = {
        let shared = ctx.shared.borrow();
        let now = shared.ticks();
        match crate::win32::user::next_timer_due_for(&shared.gui, thread, filter).map(|due| due.saturating_sub(now)) {
            Some(left) if left <= message_limit() => (left, false),
            _ => (message_limit(), true),
        }
    };
    if ms == 0 {
        return;
    }
    // What another process asked of this one (a share, #1450; its memory,
    // #1528), before it sleeps: served, the call looks for its messages
    // again and goes on waiting.
    if crate::win32::remote::serve(ctx, memory) {
        return;
    }
    let _doing = std::doing("wait: park for messages");
    // (Read meanwhile as Windows has a thread in GetMessage, #1602.)
    let wait = Wait { messages: true, win32u: Some(super::asleep::GET_MESSAGE), ..Wait::default() };
    super::asleep::frame(ctx, memory, thread, &wait);
    super::asleep::sleeps(ctx, thread, &wait);
    let now = ctx.shared.borrow().ticks();
    let (ms, fallback) = idle::limit(ctx, &*memory, now, ms, fallback);
    // A window of its own to paint is what GetMessage alone gives: from
    // here a change to one by another thread wakes it, and one made
    // since the call's look for a window to paint is seen now.
    let getting = sleepers.getting(pid, thread);
    if crate::win32::user::paint_waits(&ctx.shared.borrow().gui, thread, filter) {
        super::asleep::woke(ctx, thread);
        return;
    }
    let woken = crate::kernel::lock::unlocked(|| {
        memory.sync_memory();
        crate::win32::kobj::park(std::time::Duration::from_millis(ms.max(1)))
    });
    drop(getting);
    idle::slept(woken, fallback);
    idle::trace("GetMessage", ms, fallback, woken);
    super::asleep::woke(ctx, thread);
    memory.sync_memory();
    // (A message that came with no wake, found at the fallback's look.)
    if !woken && fallback && messages_waiting_for(ctx, thread, filter) {
        idle::found(|| format!("thread {thread}'s messages (GetMessage)"));
    }
    idle::do_errands(ctx, memory);
}

/// Whether a wait is on a handle whose changes may not wake it: one the
/// process does not keep itself, and that is not an object processes
/// share either (an event, mutex, semaphore, timer, process or thread
/// another process has too: every change of those wakes the waiters,
/// `Kernel::wake_waiters`, so a wait on one sleeps as long as on the
/// process's own, where it was looked at every 50 ms, #2251).
fn waits_on_unknown(ctx: &ApiContext, wait: &Wait) -> bool {
    let shared = ctx.shared.borrow();
    // (A pipe end's event wakes them as it is set, #2490.)
    wait.handles.iter().any(|h| !shared.sync.objects.contains_key(h) && !shared.sync.shared.contains_key(h) && shared.sync.files.pipe_of(*h).is_none())
}

/// The first due time (in ticks) of the waitable timers a wait is on
/// (shared ones too).
pub(super) fn next_timer(ctx: &ApiContext, wait: &Wait) -> Option<u64> {
    let shared = ctx.shared.borrow();
    let sync = &shared.sync;
    let shared_timers: Vec<(u32, u32)> = wait.handles.iter().filter_map(|&h| sync.shared.get(&h).map(|&pid| (pid, h))).collect();
    let shared_due = if shared_timers.is_empty() {
        None
    } else {
        crate::win32::kobj::with(|k| shared_timers.iter().filter_map(|&(pid, h)| k.timer_due(pid, h)).min())
    };
    wait.handles
        .iter()
        .filter_map(|h| match sync.objects.get(h) {
            Some(Object::Timer { due, .. }) => *due,
            _ => None,
        })
        .chain(shared_due)
        .min()
}

/// How many of the handles `wait` is on are started programs still running
/// when last looked at.
fn running_programs(ctx: &ApiContext, wait: &Wait) -> usize {
    let shared = ctx.shared.borrow();
    wait.handles.iter().filter(|h| matches!(shared.sync.objects.get(*h), Some(Object::Process { exit: None, .. }))).count()
}

/// Whether something outside this process's threads that OTW knows of may
/// still set what `wait` is on. Only for the log now: a thread alone in
/// its process waits either way, as on Windows (#1468); one whose wait
/// nothing here could set is noted, as such a wait "succeeded" at once
/// before (#274/#281). What counts: an event shared with another
/// process (which may set it), a completion port (other processes' pipe
/// ends and the jobs it hears from post to it), an overlapped pipe
/// operation under way (another process's end finishes it and sets its
/// event), another process's thread (its end), a waitable timer that is
/// set (its due time), the console's input (the user types), and an
/// event, mutex, semaphore or timer of its own never shared while another
/// live process holds a handle to this one with PROCESS_DUP_HANDLE: that
/// process may duplicate it out of this one (`remote::share_out`, served
/// by this wait before it sleeps) and set it (#1465), as a process that
/// hands another the value of its event and waits for it to be set
/// expects. Started programs' ends are waited for before (`on_programs`);
/// the sound, the completion routines and the messages make a wait not
/// `endless`.
fn set_from_outside(ctx: &ApiContext, wait: &Wait) -> bool {
    if wait.console.is_some() || wait.screen.is_some() || !wait.inputs.is_empty() || crate::win32::ipc::has_pending(ctx) {
        return true;
    }
    let (pid, pullable) = {
        let shared = ctx.shared.borrow();
        let outside = wait.handles.iter().any(|h| {
            shared.sync.shared.contains_key(h)
                || shared.sync.files.pipe_of(*h).is_some()
                || shared.nt.ports.contains_key(h)
                || matches!(shared.sync.objects.get(h), Some(Object::RemoteThread { .. } | Object::Timer { due: Some(_), .. }))
        });
        if outside {
            return true;
        }
        let pullable = wait.handles.iter().any(|h| matches!(shared.sync.objects.get(h), Some(Object::Event { .. } | Object::Mutex { .. } | Object::Semaphore { .. } | Object::Timer { .. })));
        (shared.pid, pullable)
    };
    pullable && crate::win32::kobj::with(|k| k.held_by_another(pid, PROCESS_DUP_HANDLE))
}

/// The right a handle to a process needs for DuplicateHandle out of it.
const PROCESS_DUP_HANDLE: u32 = 0x40;

/// How a wait ended.
#[cfg_attr(test, derive(Debug))]
pub(super) enum Outcome {
    /// The object at this index (or a message, one past the last).
    Signaled(u32),
    /// The mutex at this index, which its owner ended holding: now the
    /// waiter's (WAIT_ABANDONED_0 + index).
    Abandoned(u32),
    Timeout,
    /// The thread came off the CPU; the call is made again later.
    Suspended,
    /// An alertable wait: completion routines are due.
    Alerted,
    /// An alertable NT wait: NtAlertThread alerted the thread
    /// (STATUS_ALERTED, #1412).
    ThreadAlerted,
    /// A handle the program closed (#305): WAIT_FAILED, with
    /// ERROR_INVALID_HANDLE.
    Failed,
    /// Headless, a thread of a program idle long enough that took the
    /// idle WM_QUIT twice and went on (`user::IdleRound::End`): the
    /// process ends (#412).
    IdleEnd,
}

/// Wait as `wait` says (its deadline in milliseconds from now, or none).
/// With OTW_TRACE_LONG_WAITS=ms, waits that took at least that long and
/// ended because what they waited for came are logged.
pub(super) fn wait(ctx: &ApiContext, memory: &mut dyn GuestMemory, wait: Wait, timeout: u32) -> Outcome {
    // Counted as waiting on its wake-up address before it first looks at
    // the address (see `lockless::AddressWaiters`): a thread that changes
    // the value and wakes it without the lock either finds it counted or
    // changed the value before that look.
    let key = wait.wake_key;
    let waiters = (key != 0).then(|| ctx.shared.borrow().sync.address_waiters.clone());
    if let Some(waiters) = &waiters {
        waiters.enter(key);
    }
    // (Whether it is a lock the thread was beaten to, #2762.)
    let event = {
        let mut shared = ctx.shared.borrow_mut();
        let event = super::turn::lone_event(&shared.sync, &wait).filter(|_| timeout != 0);
        shared.sync.turns.begins(memory.current_thread(), event, crate::win32::clock::uptime_us());
        event
    };
    let outcome = wait_logged(ctx, memory, wait, timeout);
    if !matches!(outcome, Outcome::Suspended) {
        let event = event.filter(|_| matches!(outcome, Outcome::Signaled(_)));
        ctx.shared.borrow_mut().sync.turns.ends(memory.current_thread(), event, crate::win32::clock::uptime_us());
    }
    if matches!(outcome, Outcome::Suspended) && crate::kernel::lock::long_wait_threshold().is_some() {
        let stack = crate::win32::seh64::stack_places(ctx, memory, 12);
        OFF_CPU_STACKS.lock().unwrap().insert(memory.current_thread(), stack);
    }
    // (A thread that came off the CPU still waits, and stays counted: the
    // count may only err towards a wake-up taking the lock.)
    let waited = waiters.is_some();
    if let Some(waiters) = waiters.filter(|_| !matches!(outcome, Outcome::Suspended)) {
        waiters.leave(key);
    }
    // (Single wakes it leaves are another waiter's, #2318: also those a
    // thread that came off the CPU was woken for and has yet to take.)
    if waited {
        if !matches!(outcome, Outcome::Suspended) {
            leave(&mut ctx.shared.borrow_mut().sync, key, memory.current_thread());
        }
        pass_on(ctx, key);
    }
    outcome
}

/// A wait in a process that ends returns at once (`Outcome::Timeout`),
/// but gives the process's lock up for a moment first. A call that waits
/// in a loop of its own (`Sleep` until something comes; OTW's own programs
/// run inside one call) went round for good holding the lock while its
/// process ended, and no one else had it again: not the thread ending the
/// process (#472), not the desktop looking at the program, whose screen
/// froze (#563). A thread of a process given up meanwhile stops where it
/// takes the lock back.
fn give_way() -> Outcome {
    crate::kernel::lock::unlocked(std::thread::yield_now);
    Outcome::Timeout
}

/// Wait, with the wait's handles noted as held meanwhile: an object whose
/// handle another thread closes stays until the wait is over (#305).
pub(super) fn wait_for(ctx: &ApiContext, memory: &mut dyn GuestMemory, mut wait: Wait, timeout: u32) -> Outcome {
    let thread = memory.current_thread();
    // A handle's low two bits are the program's (#1383).
    for handle in &mut wait.handles {
        *handle = crate::win32::no_handle::untag(ctx, *handle);
    }
    let on_objects = !wait.handles.is_empty();
    let outer = if on_objects { super::settle::enter(&mut ctx.shared.borrow_mut().sync, thread, &mut wait) } else { None };
    let mut outcome = {
        let _waiting = idle::waiting(ctx, &*memory);
        wait_holding(ctx, memory, wait, timeout)
    };
    if on_objects {
        outcome = super::settle::leaves(ctx, thread, outcome, outer);
    }
    // (Moved by SetThreadContext meanwhile, it goes on there as the call
    // returns, #1570.)
    if !matches!(outcome, Outcome::Suspended) {
        super::asleep::wait_ended(&*memory, thread);
    }
    if !ctx.shared.borrow().sync.zombies.is_empty() {
        sweep(ctx);
    }
    outcome
}

/// A wait's keys (`kobj::interest`): in `inline` while they fit, else all
/// of them in `spilled`.
pub(super) struct KeyList<'a> {
    pub(super) inline: &'a mut [u64; 16],
    pub(super) len: usize,
    pub(super) spilled: &'a mut Vec<u64>,
}

impl<'a> KeyList<'a> {
    pub(super) fn push(&mut self, key: u64) {
        if self.spilled.is_empty() && self.len < self.inline.len() {
            self.inline[self.len] = key;
        } else {
            if self.spilled.is_empty() {
                self.spilled.extend_from_slice(&self.inline[..self.len]);
            }
            self.spilled.push(key);
        }
        self.len += 1;
    }

    pub(super) fn done(self) -> &'a [u64] {
        let KeyList { inline, len, spilled } = self;
        if spilled.is_empty() {
            &inline[..len]
        } else {
            spilled
        }
    }
}

fn wait_holding(ctx: &ApiContext, memory: &mut dyn GuestMemory, mut wait: Wait, timeout: u32) -> Outcome {
    let thread = memory.current_thread();
    for &handle in &wait.handles {
        adopt(ctx, handle);
    }
    // (A socket's handle is its file object's event, #1552.)
    note_waited(ctx, &wait.handles);
    // A wait made again after the thread came off the CPU keeps its deadline.
    // (Only the same wait: a call that came back for another reason, such
    // as a step of a longer wait the subsystem makes, must not pass its
    // deadline on to the next wait.)
    let same = |p: &Wait| {
        p.handles == wait.handles
            && p.messages == wait.messages
            && p.asked == wait.asked
            && p.section == wait.section
            && p.address == wait.address
            && p.srw == wait.srw
            && p.wake_key == wait.wake_key
            && p.until_resumed == wait.until_resumed
            && p.console == wait.console
            && p.screen == wait.screen
            && p.timeout == timeout
    };
    let mut left_console = false;
    let previous = {
        let mut shared = ctx.shared.borrow_mut();
        let waiting = shared.sync.waits.remove(&thread);
        let before = waiting.or_else(|| shared.sync.resumed.remove(&thread));
        // (Another wait than this one: that one is over, and no wake-up
        // is for it any more.)
        if let Some(over) = before.as_ref().filter(|p| !same(p)) {
            leave(&mut shared.sync, over.wake_key, thread);
            left_console = over.console.is_some_and(|w| w.wants != crate::win32::console_base::Wants::Signal);
        }
        let previous = before.filter(same);
        if let Some(previous) = previous.as_ref().filter(|p| !p.handles.is_empty()) {
            super::settle::goes_on(&mut shared.sync, thread, &mut wait, previous);
        }
        previous
    };
    if left_console {
        crate::win32::dlls::registry::console().left(ctx, thread);
    }
    wait.timeout = timeout;
    // One of its objects ended it while it was off the CPU, before
    // whatever came since (#2536, #2632).
    if previous.is_some() && !wait.handles.is_empty() && !crate::kernel::suspend::asked(thread) {
        if let Some(outcome) = ended_before(ctx, thread, &wait) {
            return outcome;
        }
    }
    // The input MsgWaitForMultipleObjects asks for, there already, ends
    // it before anything else is looked at: a set handle, one that is no
    // handle, a call queued to the thread (`asked`, #2497). (Suspended or
    // ending, the thread goes the way of any wait.)
    let both = wait.needs_both();
    if wait.asked.is_some() && !both && !crate::kernel::suspend::asked(thread) && !memory.stopping() && super::asked::input_ends(ctx, &wait, thread) {
        return Outcome::Signaled(wait.handles.len() as u32);
    }
    // A handle the program closed fails the wait; one closed while the
    // wait was under way (it came off the CPU and makes the call again)
    // does not: the wait holds its object, as on Windows.
    // So do a value that is no handle and one a wait refuses (#1373:
    // `refuse`).
    if previous.is_none() {
        if let Some(refusal) = refuse::first_refusal(ctx, &wait.handles, wait.all) {
            ctx.shared.borrow_mut().last_error = refusal.error();
            return Outcome::Failed;
        }
    }
    wait.never = wait.handles.iter().copied().filter(|&h| refuse::never_signalled(ctx, h)).collect();
    // The console input handles among the handles (the others are the
    // synchronisation objects, and not a console's).
    wait.inputs = {
        let (pid, candidates) = {
            let shared = ctx.shared.borrow();
            let candidates: Vec<u32> = wait.handles.iter().copied().filter(|h| !shared.sync.objects.contains_key(h) && !shared.sync.shared.contains_key(h)).collect();
            (shared.pid, candidates)
        };
        candidates.into_iter().filter_map(|h| crate::win32::dlls::registry::console().input_of(pid, h).map(|console| (h, console))).collect()
    };
    // ... and the wake-ups it counts from: a wake-all that came while the
    // thread was off the CPU (the one that put it back) ends the wait made
    // again; counted from now, it was lost.
    if let Some(previous) = &previous {
        (wait.wake_count, wait.arrival) = (previous.wake_count, previous.arrival);
    } else if wait.wake_key != 0 {
        // (Still under the lock the call came with: a wake-up made after
        // the caller gave up its own lock finds this wait counted.)
        wait.arrival = ctx.shared.borrow_mut().sync.wakes.entry(wait.wake_key).or_default().arrive(thread);
    }
    // A new wait with a time limit gives the CPU up once before its time
    // is up (see the deadline below).
    let mut first_look = previous.is_none() && timeout != 0;
    wait.deadline = match previous {
        Some(previous) => previous.deadline,
        None if timeout == INFINITE => None,
        None => Some(deadline_after(timeout)),
    };
    let began = std::time::Instant::now();
    let mut reported = false;
    // Whether it said it waits, alone, on what nothing seems to set.
    let mut traced_lone = false;
    // Whether it said it cannot end (#274), or that the section it waits
    // for is held under it (#475).
    // What wakes this wait (registered before each look at the state).
    // (On the stack for a wait on a few handles: a list on the heap for
    // each wait was a turn at the bare-metal heap's lock, #394.)
    let mut inline = [0u64; 16];
    let mut spilled: Vec<u64> = Vec::new();
    let keys: &[u64] = {
        use crate::win32::kobj::*;
        let mut keys = KeyList { inline: &mut inline, len: 0, spilled: &mut spilled };
        for &h in &wait.handles {
            keys.push(KEY_HANDLE | h as u64);
        }
        if wait.section != 0 {
            keys.push(KEY_SECTION | wait.section);
        }
        if wait.srw != 0 {
            keys.push(KEY_SRW | wait.srw);
        }
        if wait.wake_key != 0 {
            keys.push(KEY_WAKE | wait.wake_key);
        }
        if wait.messages {
            keys.push(KEY_MESSAGES);
        }
        // (A window of its own that another thread changed, #2497.)
        if wait.asks_paint() {
            keys.push(crate::win32::guistate::key_of(thread));
        }
        if wait.alertable {
            keys.push(KEY_APC | u64::from(thread));
        }
        // TerminateThread on it (#582).
        keys.push(KEY_THREAD | u64::from(thread));
        // Data from another process (pipes), or another process's end.
        // (And a console's input: what is typed is such a change.)
        let shared_objects = crate::win32::ipc::has_pending(ctx)
            || !wait.inputs.is_empty()
            || wait.handles.iter().any(|h| {
                let shared = ctx.shared.borrow();
                // (A pipe end's: what ends an operation begun on it
                // meanwhile is such a change, #2490.)
                shared.sync.files.pipe_of(*h).is_some() || matches!(shared.sync.objects.get(h), Some(crate::win32::sync::Object::Process { .. }))
            });
        if shared_objects {
            keys.push(KEY_SHARED);
        }
        keys.done()
    };
    // (The consoles it waits on, for every process' threads: `KEY_SHARED`
    // wakes one thread of a process, which may not be the reader, #2633.)
    // (And the screen's next frame, which the desktop shows, #2754.)
    let consoles: Vec<u64> = wait.console.iter().map(|w| w.console).chain(wait.inputs.iter().map(|&(_, console)| console)).map(crate::win32::console_base::key_of).chain(wait.screen.map(|_| crate::win32::gdi::duplicate::KEY_SCREEN)).collect();
    let pid = ctx.shared.borrow().pid;
    idle::begin();
    // (The interest its last sleep had, held until the next look's is
    // there: a wake in between is known to have come, #2323.)
    let mut slept_with = None;
    // (The due time of its timers as its last sleep began.)
    let mut timer_known = None;
    loop {
        let doing = std::doing("wait: interest");
        let interest = crate::win32::kobj::interest(pid, keys);
        // ... and what wakes it for the threads it runs, and for the
        // sockets the network leaf watches (#2251, #2254).
        let extra = idle::extra(ctx, &*memory);
        let typed = (!consoles.is_empty()).then(|| crate::win32::kobj::interest(0, &consoles));
        let interest = (interest, crate::win32::kobj::interest(pid, extra.keys()), typed);
        drop(slept_with.take());
        // (Asleep for messages from here, if it waits for them: what is
        // queued after its look wakes, #2319.)
        let _asleep = wait.messages.then(|| ctx.shared.borrow().gui.sleepers.sleeping(pid));
        drop(doing);
        // SuspendThread on the waiting thread (#642): its wait takes
        // nothing while it is suspended (what it waits for stays for
        // another, as on Windows, where the suspension runs inside the
        // wait), and it does not return to its code until resumed. It
        // comes off the CPU where it can (not run until resumed: `ready`),
        // else lets the others run, its registers where the call returns
        // kept for GetThreadContext. ResumeThread wakes it (KEY_THREAD).
        if crate::kernel::suspend::asked(thread) {
            // (Its process ended by another, a suspended thread ends too:
            // it slept on, never resumed, #2745.)
            if end_if_ended_by_another(ctx, memory) || memory.stopping() {
                return give_way();
            }
            memory.park_in_call();
            // (Where Windows has it: in NTDLL's stub of the wait, #1570.)
            super::asleep::note_parked(ctx, memory, thread, &wait);
            if memory.suspend_thread() {
                super::settle::comes_off(&mut ctx.shared.borrow_mut().sync, thread, wait);
                return Outcome::Suspended;
            }
            // (Inside a callback: off the CPU where it is, #489.)
            if park_for(ctx, memory, thread, Some(wait.clone())) {
                continue;
            }
            if run_ready_threads(ctx, memory) {
                continue;
            }
            // (Suspended, it looks at nothing for the others: a wake one
            // thread gets for the process is another's, and it sleeps on
            // its own key alone, #2323. Those it runs it looks at.)
            let own = [crate::win32::kobj::KEY_THREAD | u64::from(thread)];
            let _own = crate::win32::kobj::interest(pid, &own);
            let _all = if idle::runs_others(&*memory) {
                Some(interest)
            } else {
                drop(interest);
                crate::win32::kobj::errand::hand_on(pid);
                idle::watch_sockets(ctx);
                None
            };
            if !crate::kernel::suspend::asked(thread) || ending(ctx, memory) {
                continue;
            }
            // (Suspended, its process still shares what another asks of
            // it, as on Windows: `xproc1380.c` round pull1450, #1450; and
            // its memory is read, written and queried, #1528.)
            if crate::win32::remote::serve(ctx, memory) {
                continue;
            }
            // (Until ResumeThread or a request wakes it, `KEY_THREAD`,
            // or a thread it runs can go on: not every 10 ms, #2251.)
            let now = ctx.shared.borrow().ticks();
            let (ms, fallback) = idle::limit(ctx, &*memory, now, idle::fallback_ms(), true);
            let woken = crate::kernel::lock::unlocked(|| {
                memory.sync_memory();
                crate::win32::kobj::park(std::time::Duration::from_millis(ms.max(1)))
            });
            idle::slept(woken, fallback);
            idle::trace("a suspended thread", ms, fallback, woken);
            continue;
        }
        if wait.until_resumed {
            return Outcome::Signaled(0);
        }
        if !reported && began.elapsed().as_secs() >= 20 && std::env::var_os("OTW_TRACE_WAITS").is_some() {
            reported = true;
            let pid = ctx.shared.borrow().pid;
            let owner = if wait.section != 0 { memory.read_bytes_at(wait.section + 12, 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])) } else { 0 };
            eprintln!(
                "[waits] process {pid:#x} thread {thread} has waited 20 s for {:?} (address {:#x} = {:?} waiting while {:?}, wakes {:?} from {}, section {:#x} owned by {owner}, messages {})",
                wait.handles,
                wait.address,
                memory.read_bytes_at(wait.address, wait.compare.len()),
                wait.compare,
                ctx.shared.borrow().sync.wakes.get(&wait.wake_key).cloned(),
                wait.wake_count,
                wait.section,
                wait.messages
            );
            for (other, w) in &ctx.shared.borrow().sync.waits {
                eprintln!(
                    "[waits]   thread {other}: handles {:?} address {:#x} section {:#x} deadline {:?}",
                    w.handles, w.address, w.section, w.deadline
                );
            }
        }
        // (What it was woken for on its process's behalf, it does now.)
        crate::win32::kobj::errand::look_begins();
        let generation = crate::win32::kobj::generation();
        let doing = std::doing("wait: processes");
        refresh_processes(ctx);
        drop(doing);
        let doing = std::doing("wait: pipes");
        crate::win32::ipc::poll(ctx, memory);
        drop(doing);
        // Sound played meanwhile: buffers done, events set.
        crate::win32::dlls::registry::poll(ctx, &mut *memory);
        // Completion routines of I/O that ended meanwhile (#1530).
        crate::win32::io_routines::look(ctx, &mut *memory);
        let _ = crate::win32::dlls::registry::console().poll(ctx, memory);
        if memory.stopping() {
            return give_way();
        }
        let doing = std::doing("wait: objects");
        let me = ctx.shared.borrow().pid;
        if crate::win32::kobj::terminated(me) {
            // Another process ended this one. It ends when the call
            // returns: the bare-metal kernel ends it there; the Linux
            // runner as with ExitProcess (#770: it parked this thread for
            // good, keeping its VM). (Its scripted input goes back to its
            // parent, and its handles close, as its runner ends it.)
            end_if_ended_by_another(ctx, memory);
            return give_way();
        }
        // The call that signalled one of its objects ended it: before all
        // that came since (#2536, #2632).
        if !wait.handles.is_empty() {
            if let Some(outcome) = ended_before(ctx, thread, &wait) {
                return outcome;
            }
        }
        // NtAlertThread's alert before the calls queued (#1412): an NT
        // wait ends with STATUS_ALERTED, its calls left queued; KERNEL32's
        // use it up and go on.
        if wait.alertable && ctx.shared.borrow_mut().sync.apcs.take_alert(thread) && wait.native {
            return Outcome::ThreadAlerted;
        }
        // (A wait that ends at a look the slow fallback brought, not a
        // wake, lacks a wake: counted, #2251.)
        let found = |wait: &Wait, how: &str| idle::found_own(ctx, thread, wait, None, how);
        if wait.alertable && apc_pending(ctx, thread) {
            found(&wait, "a completion routine");
            return Outcome::Alerted;
        }
        if wait.alertable {
            super::settle::called(&ctx.shared.borrow().sync, thread, false);
        }
        // How many of the started programs it waits for were running at
        // this look (see below, before it sleeps).
        let running_at_look = running_programs(ctx, &wait);
        // (With MWMO_WAITALL nothing is taken before the input is there.)
        let had_input = both && super::asked::input_ends(ctx, &wait, thread);
        if !both || had_input {
            let mut shared = ctx.shared.borrow_mut();
            shared.sync.now = shared.ticks();
            if let Some((index, abandoned)) = super::settle::look(&mut shared.sync, &mut wait, thread, pid) {
                let now = shared.sync.now;
                drop(shared);
                idle::found_own(ctx, thread, &wait, idle::timer_harmless(ctx, &wait, index, timer_known, now), "an object");
                return if abandoned { Outcome::Abandoned(index) } else { Outcome::Signaled(index) };
            }
        }
        if wait.section != 0 && section_free(memory, wait.section, thread) {
            found(&wait, "its critical section");
            return Outcome::Signaled(0);
        }
        if wait.srw != 0 && srw_take(memory, wait.srw, wait.srw_exclusive) {
            found(&wait, "its SRW lock");
            return Outcome::Signaled(0);
        }
        if wait.console.is_some_and(|waiting| crate::win32::dlls::registry::console().over(pid, thread, waiting)) {
            found(&wait, "its console's input");
            return Outcome::Signaled(0);
        }
        if wait.screen.is_some_and(|seen| crate::win32::gdi::duplicate::moment() != seen) {
            found(&wait, "the screen's next frame");
            return Outcome::Signaled(0);
        }
        let harmless = idle::address_harmless(&ctx.shared.borrow().sync, pid, &wait);
        if woken(&mut ctx.shared.borrow_mut().sync, &wait) {
            idle::found_own(ctx, thread, &wait, harmless, "a wake-up of its address");
            return Outcome::Signaled(0);
        }
        if address_changed(memory, &wait) {
            idle::found_own(ctx, thread, &wait, harmless, "its address's value");
            return Outcome::Signaled(0);
        }
        if wait.messages && ctx.shared.borrow().x64 && crate::win32::user::may_feed_script(ctx, memory) {
            // Headless, scripted input (OTW_INPUT) stands in for the
            // host's, also while other threads keep running. (Only for
            // 64-bit programs, which wait in MsgWaitForMultipleObjects
            // rather than GetMessage; fed here too, the script would run
            // ahead of the older programs it was timed for.) A thread on a
            // CPU of its own feeds it too (OTW_PARALLEL_THREADS=1): VLC's
            // Qt interface waits for its messages on one while the first
            // thread waits for the interface without them, and the script
            // never went on (#139); `may_feed_script` keeps one thread
            // feeding at a time (#2998).
            let due = ctx.shared.borrow().gui.script_until.is_none_or(|until| std::time::Instant::now() >= until);
            if due {
                crate::win32::user::feed_script(ctx);
            }
        }
        if wait.messages && !both && super::asked::input_ends(ctx, &wait, thread) {
            found(&wait, "a message");
            return Outcome::Signaled(wait.handles.len() as u32);
        }
        let now = ctx.shared.borrow().ticks();
        // Not at the wait's first look: Sleep(10), or a wait of 10 ms,
        // lets the threads that can go on run, as on Windows, however
        // long the look took. A thread inside a callback (it cannot come
        // off the CPU) whose first look took the 10 ms, the host busy,
        // came back with nobody else having run (#878).
        if wait.deadline.is_some_and(|deadline| now >= deadline) && !std::mem::take(&mut first_look) {
            return Outcome::Timeout;
        }
        first_look = false;
        drop(doing);
        if !wait.messages {
            crate::win32::user::leaves_script_pump(ctx, thread);
        }
        // (Its frames as Windows' while it is off the CPU, #1602.)
        super::asleep::frame(ctx, memory, thread, &wait);
        if memory.suspend_thread() {
            super::settle::comes_off(&mut ctx.shared.borrow_mut().sync, thread, wait);
            return Outcome::Suspended;
        }
        // Inside a callback (a window procedure, an APC, a `__finally`)
        // the call cannot be made again, but the thread has a host stack
        // of its own (#489): it waits on it, off the CPU, and looks
        // again when what it waits for has come (`ready`) and it is run.
        // Nothing is run over it, so whatever thread it waits for goes
        // on, the one that gave it the CPU included.
        if park_for(ctx, memory, thread, Some(wait.clone())) {
            continue;
        }
        let doing = std::doing("wait: other threads");
        if run_ready_threads(ctx, memory) {
            if wait.messages {
                // The program did something: not idle (#412).
                ctx.shared.borrow_mut().gui.wait_idle_rounds = 0;
            }
            continue;
        }
        drop(doing);
        // Nothing else can run. What another process asked of this one
        // first: to share (DuplicateHandle out of it, #1450), to read,
        // write, query or map in its memory (#1528): this thread may be
        // the one it waits for, and it may be waiting on that process.
        // Served, the wait looks again at what it waits for, its deadline
        // the same: a request does not end it. (Only here, about to sleep:
        // a wait that ends at its first look never comes this far.)
        // Suspended since its look, it parks first (above): a request for
        // its own registers comes after its suspension (#1570).
        if crate::kernel::suspend::asked(thread) {
            continue;
        }
        if crate::win32::remote::serve(ctx, memory) {
            continue;
        }
        // A started program it waits for that ended after the look above
        // (`run_ready_threads` notes programs' ends): look again, before
        // sleeping. Its end was noted, not missed: the wait does not sleep
        // past it, and did not need #274's "nothing else can run" answer
        // to end (#1468).
        let running = running_programs(ctx, &wait);
        if running < running_at_look {
            continue;
        }
        if running > 0 {
            // Started programs run while the host is pumped.
            memory.pump(true);
            continue;
        }
        if wait.messages {
            match idle_round(ctx, memory, thread, &wait) {
                crate::win32::user::IdleRound::Wait => {}
                crate::win32::user::IdleRound::Quit => return Outcome::Signaled(wait.handles.len() as u32),
                crate::win32::user::IdleRound::End => return Outcome::IdleEnd,
            }
        }
        let apcs_to_come = wait.alertable && (ctx.shared.borrow().sync.apcs.next_due(thread).is_some() || crate::win32::io_routines::busy(ctx));
        let endless = wait.deadline.is_none() && !wait.messages && !apcs_to_come && !crate::win32::dlls::registry::busy(ctx);
        // A thread alone in its process waiting for good on what nothing OTW
        // knows of will set waits, as on Windows: it no longer "succeeds"
        // at once (#274/#281 did, a rule from the single-threaded VM;
        // #1468, #1469: another process may open this one later and set
        // it, a console control handler's new thread may).
        // Noted once in the log, so that a program that hangs here can be
        // told apart: on Windows something sets the object, and that
        // something is what OTW lacks.
        if !traced_lone && endless && alone(memory) && !set_from_outside(ctx, &wait) {
            traced_lone = true;
            let pid = ctx.shared.borrow().pid;
            eprintln!(
                "[wait] process {pid:#x} thread {thread}: alone, waits for good on {:?}; nothing OTW knows of will set it (before #1468 this wait ended at once)",
                wait.handles
            );
        }
        if memory.stopping() {
            return give_way();
        }
        // (The host's window system is pumped for its input, and the
        // headless runner's counted rounds are 10 ms of it; any other
        // wait for messages sleeps until one comes, #2251.)
        if wait.messages && !memory.parks_for_messages() && (memory.has_host() || crate::win32::user::counts_rounds(ctx, &*memory)) {
            memory.pump(true);
        } else {
            // With threads on other CPUs, the changes that end waits wake
            // the thread (by key, or kobj::notify): it looks again only
            // after a long while, in case. A waitable timer ends the wait
            // at its due time; a handle the process does not keep itself
            // (shared with other processes) is looked at often. A wait
            // that includes messages sleeps until its window timer is due,
            // or a message, the desktop's input or a wake-up comes
            // (`KEY_MESSAGES`: everything a message loop takes wakes it,
            // #2319), with the slow look as for any wait: it used to take
            // the lock back every millisecond (#176), then every 10 ms.
            //
            // A thread that runs the others of its process (they take
            // turns on its host thread) sleeps as long: it is woken by
            // what ends their waits too (`idle::extra`) and at the first
            // of their deadlines (`idle::limit`), where it used to look
            // at them every 10 ms (#2251).
            let fallback = if wait.messages {
                message_limit()
            } else if waits_on_unknown(ctx, &wait) {
                UNKNOWN_PARK_LIMIT_MS
            } else {
                idle::fallback_ms()
            };
            // (The limit is the fallback's until a deadline is nearer.)
            let mut cap = (fallback, true);
            let mut shorten = |to: Option<u64>| {
                if let Some(to) = to.filter(|&to| to <= cap.0) {
                    cap = (to, false);
                }
            };
            if wait.messages {
                let left = message_park_ms(&ctx.shared.borrow().gui, &wait, thread, now);
                shorten((left < message_limit()).then_some(left));
            }
            timer_known = next_timer(ctx, &wait);
            shorten(timer_known.map(|due| due.saturating_sub(now)));
            if wait.alertable {
                shorten(ctx.shared.borrow().sync.apcs.next_due(thread).map(|due| due.saturating_sub(now)));
                // Completion routines of I/O under way are looked at
                // often.
                shorten(crate::win32::io_routines::busy(ctx).then_some(3));
            }
            shorten(wait.deadline.map(|d| d.saturating_sub(now)));
            // (Playing sound too: `idle::limit`.)
            let (remaining, by_fallback) = idle::limit(ctx, &*memory, now, cap.0, cap.1);
            // Until another process changes something, or a while.
            let _ = generation;
            let doing = std::doing("wait: park");
            // (Read meanwhile in Windows' shape, #1603, its frames as
            // Windows', #1602.)
            super::asleep::frame(ctx, memory, thread, &wait);
            super::asleep::sleeps(ctx, thread, &wait);
            // A window of its own to paint, if it asks for that: from
            // here another thread's change to one wakes it, and one made
            // since its look is seen now, as in GetMessage's sleep
            // (`park_for_messages`; its own changes must not wake it).
            let painting = wait.asks_paint().then(|| ctx.shared.borrow().gui.sleepers.getting(pid, thread));
            if painting.is_some() && !had_input && super::asked::input_ends(ctx, &wait, thread) {
                super::asleep::woke(ctx, thread);
                continue;
            }
            let woken = crate::kernel::lock::unlocked(|| {
                // Keep up with other threads' memory changes meanwhile,
                // without the lock. Not again once it is taken back: the
                // changes made while this thread waited for it are applied
                // when it next reads or writes the program's memory, or
                // goes back to its code (`keep_up`). Applied at once, they
                // were applied under the lock: with a CPU per thread,
                // ILSpy's dozen waiting threads, each catching up on the
                // views CoreCLR mapped meanwhile, held its UI thread off
                // the lock for minutes (#491).
                memory.sync_memory();
                crate::win32::kobj::park(std::time::Duration::from_millis(remaining.max(1)))
            });
            drop(painting);
            idle::slept(woken, by_fallback);
            idle::trace(if wait.messages { "a wait with messages" } else if wait.handles.is_empty() { "a sleep or lock" } else { "a wait for objects" }, remaining, by_fallback, woken);
            super::asleep::woke(ctx, thread);
            drop(doing);
            slept_with = Some(interest);
        }
    }
}

/// How `thread`'s `wait` ended if a call that signalled one of its objects
/// ended it (`settle`).
fn ended_before(ctx: &ApiContext, thread: u32, wait: &Wait) -> Option<Outcome> {
    let (index, abandoned) = super::settle::ended(ctx, thread, wait)?;
    idle::found_own(ctx, thread, wait, None, "an object signalled meanwhile");
    Some(if abandoned { Outcome::Abandoned(index) } else { Outcome::Signaled(index) })
}

/// A round of `thread`'s wait for its messages with nothing to do: headless,
/// one that counts towards the idle exit (`user::idle_wait_counts`), told
/// WM_QUIT or ended once idle long enough (`user::idle_round`, #412).
/// Other threads of the program running on CPUs of their own (VLC's
/// decoders while it plays, Firefox's loading) are not idle.
fn idle_round(ctx: &ApiContext, memory: &dyn GuestMemory, thread: u32, wait: &Wait) -> crate::win32::user::IdleRound {
    use crate::win32::user::{idle_limit, idle_wait_counts, IdleRound};
    let Some(limit) = idle_limit(&mut ctx.shared.borrow_mut().gui) else {
        return IdleRound::Wait;
    };
    if memory.others_running() {
        ctx.shared.borrow_mut().gui.wait_idle_rounds = 0;
        return IdleRound::Wait;
    }
    if !idle_wait_counts(ctx, memory, thread, wait.deadline.is_none(), wait.handles.len()) {
        return IdleRound::Wait;
    }
    let round = crate::win32::user::idle_round(&mut ctx.shared.borrow_mut().gui, thread, Some(limit));
    if round != IdleRound::Wait {
        eprintln!("[idle] thread {thread} sat idle waiting for its messages: {round:?} (OTW_IDLE_EXIT={limit})");
        crate::win32::user::dump_screenshot(ctx);
    }
    round
}

fn result_of(outcome: Outcome) -> u32 {
    match outcome {
        Outcome::Signaled(index) => WAIT_OBJECT_0 + index,
        Outcome::Abandoned(index) => WAIT_ABANDONED_0 + index,
        Outcome::Timeout => WAIT_TIMEOUT,
        Outcome::Suspended => 0,
        Outcome::Alerted => crate::win32::apc::WAIT_IO_COMPLETION,
        Outcome::ThreadAlerted => super::native::STATUS_ALERTED,
        Outcome::Failed => WAIT_FAILED,
        Outcome::IdleEnd => WAIT_TIMEOUT,
    }
}

/// Forget the completion routines of timers no longer open.
pub fn forget_closed_timers(ctx: &ApiContext) {
    use crate::win32::apc::TimerKey;
    let mut shared = ctx.shared.borrow_mut();
    let sync = &mut shared.sync;
    let objects = &sync.objects;
    let closed = &sync.closed;
    let own = |timer: u32| matches!(objects.get(&timer), Some(Object::Timer { .. })) && !closed.contains(&timer);
    if !sync.apcs.any_shared() {
        sync.apcs.forget_closed(|key, _| matches!(key, TimerKey::Own(timer) if own(timer)));
        return;
    }
    // A shared timer's routine lives while the timer does (a handle to it
    // open in any process) and nobody set or cancelled it since (#330).
    crate::win32::kobj::with(|k| {
        sync.apcs.forget_closed(|key, setting| match key {
            TimerKey::Own(timer) => own(timer),
            TimerKey::Shared(id) => k.timer_setting(id) == Some(setting),
        })
    });
}

/// Whether `thread` has completion routines to call now.
pub(crate) fn apc_pending(ctx: &ApiContext, thread: u32) -> bool {
    forget_closed_timers(ctx);
    let shared = ctx.shared.borrow();
    shared.sync.apcs.pending(thread, shared.ticks())
}

/// A wait's result; an alertable wait that ended for completion routines
/// has them made on its way out (`apc::alerted`).
pub(super) fn finish(ctx: &ApiContext, memory: &mut dyn GuestMemory, outcome: Outcome) -> u32 {
    if matches!(outcome, Outcome::Alerted) {
        let thread = memory.current_thread();
        crate::win32::apc::alerted(ctx, memory, thread);
    }
    result_of(outcome)
}
