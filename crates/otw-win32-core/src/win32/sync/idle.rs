//! A process with nothing to do costs no CPU (#2251).
//!
//! Where a process's threads take turns on one host thread, the thread on
//! the CPU that waits is the one that runs the others
//! (`run_ready_threads`), and when none can go on it sleeps. It used to
//! sleep 10 ms at most and then look at every thread off the CPU again,
//! a hundred times a second for as long as the program was idle. Now it
//! sleeps until one of them can go on:
//!
//! - what ends a wait wakes it: every wake of a key of its process
//!   (`kobj::KEY_ANY`: an event another process set, a message, a call
//!   queued to a thread, a thread resumed or ended), every change of the
//!   objects processes share (`KEY_SHARED`: pipes, programs that ended,
//!   the console, folder watches) and socket activity (`KEY_SOCKET`);
//! - what time alone ends is its deadline: the earliest of the off-CPU
//!   threads' timeouts, waitable timers, completion routines' timers,
//!   window timers and leaf waits (`others_due`).
//!
//! One slow look stays (`wait::PARK_LIMIT_MS`, a second) in case a wake is
//! missing somewhere. A look that came from it and found a thread ready
//! is counted (`fallback_finds`) and, with `OTW_TRACE_FALLBACK=1`, said
//! in the log with what the thread waited for: that wait lacks a wake.
//! Not every such find does (#2323), and those that do not are counted
//! apart (`HARMLESS_FINDS`; `[fallback] harmless` in the log):
//!
//! - the wake came just as the sleep ran out: its maker still held the
//!   process's lock, or made it before this thread had that lock back
//!   (`kobj::errand::woken_since_sleep`);
//! - the wait ended at a timer it knew the due time of, a little past the
//!   slow look's limit (`timer_harmless`);
//! - a single wake of an address was given to another waiter, and this
//!   one, looking first, took it;
//! - WaitOnAddress's value is another one, and no wake of the address was
//!   made that this waiter would have: Windows' thread sleeps on.
//!
//! The headless runner's counted rounds (`user::counts_rounds`: an input
//! script, `OTW_IDLE_EXIT`) stay 10 ms long.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::kobj;
use std::sync::atomic::{AtomicU64, Ordering};

/// How long a counted round of the headless runner is (ms).
const ROUND_MS: u64 = 10;

/// How often a look that came from the slow fallback, not from a wake or
/// a deadline, found a thread ready; and how many such looks there were.
pub static FALLBACK_FINDS: AtomicU64 = AtomicU64::new(0);
pub static FALLBACK_LOOKS: AtomicU64 = AtomicU64::new(0);
/// How often such a look found a thread ready that lacked no wake.
pub static HARMLESS_FINDS: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// This host thread's own count of those.
    static OWN_HARMLESS: core::cell::Cell<u32> = core::cell::Cell::new(0);
    /// Whether this host thread's last sleep ended at the fallback limit.
    static FELL_BACK: core::cell::Cell<bool> = core::cell::Cell::new(false);
    /// This host thread's own counts: fallback finds, fallback looks
    /// (what a test asserts, whatever other tests do meanwhile).
    static OWN: core::cell::Cell<(u32, u32)> = core::cell::Cell::new((0, 0));
}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    /// A test's thread sleeps with no slow look (ten minutes): a wake
    /// that is missing leaves it asleep, and the test's bounded wait for
    /// it fails, whatever the host's load.
    static NO_SLOW_LOOK: core::cell::Cell<bool> = core::cell::Cell::new(false);
}

/// This host thread's sleeps take no slow look from now on (a test's).
#[cfg(any(test, feature = "testing"))]
pub fn no_slow_look_on_this_thread() {
    NO_SLOW_LOOK.with(|no| no.set(true));
}

/// How long a sleep that every wake reaches lasts at most before the
/// slow look (ms).
pub(super) fn fallback_ms() -> u64 {
    #[cfg(any(test, feature = "testing"))]
    if NO_SLOW_LOOK.with(|no| no.get()) {
        return 600_000;
    }
    wait::PARK_LIMIT_MS
}

/// How often the fallback, not a wake, found a thread ready so far.
pub fn fallback_finds() -> u64 {
    FALLBACK_FINDS.load(Ordering::Relaxed)
}

/// This host thread's fallback finds and fallback looks so far.
#[cfg(any(test, feature = "testing"))]
pub fn fallbacks_of_this_thread() -> (u32, u32) {
    OWN.with(|own| own.get())
}

/// This host thread's fallback finds so far that lacked no wake.
#[cfg(test)]
pub(crate) fn harmless_finds_of_this_thread() -> u32 {
    OWN_HARMLESS.with(|own| own.get())
}

/// This host thread slept: `woken` by a wake, or until its limit, which
/// was the fallback's (`fallback`) or a deadline.
pub(super) fn slept(woken: bool, fallback: bool) {
    let fell_back = !woken && fallback;
    FELL_BACK.with(|f| f.set(fell_back));
    if fell_back {
        FALLBACK_LOOKS.fetch_add(1, Ordering::Relaxed);
        OWN.with(|own| own.set((own.get().0, own.get().1 + 1)));
    }
}

/// With `OTW_TRACE_SLEEPS=1`, the log says every five seconds how the
/// process's threads slept since: for each kind of sleep and limit (ms;
/// `slow`: the slow look's), how many ended by a wake and how many by
/// time. What still looks on a timer shows here as many sleeps of a few
/// milliseconds that ran out.
pub fn trace(kind: &'static str, ms: u64, fallback: bool, woken: bool) {
    use std::collections::BTreeMap;
    use std::sync::{Mutex, OnceLock};
    type Sleeps = (std::time::Instant, BTreeMap<(&'static str, u64, bool), (u64, u64)>);
    static ON: OnceLock<bool> = OnceLock::new();
    static SLEEPS: OnceLock<Mutex<Sleeps>> = OnceLock::new();
    if !*ON.get_or_init(|| std::env::var_os("OTW_TRACE_SLEEPS").is_some()) {
        return;
    }
    let mut sleeps = SLEEPS.get_or_init(|| Mutex::new((std::time::Instant::now(), BTreeMap::new()))).lock().unwrap_or_else(|p| p.into_inner());
    let entry = sleeps.1.entry((kind, ms, fallback)).or_default();
    if woken {
        entry.0 += 1;
    } else {
        entry.1 += 1;
    }
    if sleeps.0.elapsed() >= std::time::Duration::from_secs(5) {
        let mut lines: Vec<_> = core::mem::take(&mut sleeps.1).into_iter().collect();
        lines.sort_by_key(|(_, (woken, ran_out))| core::cmp::Reverse(woken + ran_out));
        for ((kind, ms, fallback), (woken, ran_out)) in lines.into_iter().take(12) {
            eprintln!("[sleeps] {kind} {ms} ms{}: {woken} woken, {ran_out} ran out", if fallback { " slow" } else { "" });
        }
        sleeps.0 = std::time::Instant::now();
    }
}

/// A new wait begins: what an earlier one's last sleep was is forgotten.
pub(super) fn begin() {
    FELL_BACK.with(|f| f.set(false));
}

/// A look found something to go on with (`what` says it): counted, and
/// said in the log, when the look came from the fallback.
pub fn found(what: impl FnOnce() -> String) {
    found_unless(|| None, what);
}

/// [`found`], unless `harmless` says why the wait lacks no wake.
fn found_unless(harmless: impl FnOnce() -> Option<&'static str>, what: impl FnOnce() -> String) {
    if !FELL_BACK.with(|f| f.replace(false)) {
        return;
    }
    let harmless = if kobj::errand::woken_since_sleep() { Some("its wake came as the sleep ran out") } else { harmless() };
    if let Some(why) = harmless {
        HARMLESS_FINDS.fetch_add(1, Ordering::Relaxed);
        OWN_HARMLESS.with(|own| own.set(own.get() + 1));
        if std::env::var_os("OTW_TRACE_FALLBACK").is_some() {
            eprintln!("[fallback] harmless ({why}): {}", what());
        }
        return;
    }
    FALLBACK_FINDS.fetch_add(1, Ordering::Relaxed);
    OWN.with(|own| own.set((own.get().0 + 1, own.get().1)));
    if std::env::var_os("OTW_TRACE_FALLBACK").is_some() {
        eprintln!("[fallback] no wake for: {}", what());
    }
}

/// Why a wait on an address that this look found over lacks no wake, if
/// it does not (looked at before the wait takes its wake-up).
pub(super) fn address_harmless(sync: &SyncState, pid: u32, wait: &Wait) -> Option<&'static str> {
    if wait.wake_key == 0 || !FELL_BACK.with(|f| f.get()) {
        return None;
    }
    let wakes = sync.wakes.get(&wait.wake_key);
    if wakes.map_or(0, |wakes| wakes.all) != wait.wake_count {
        // (Every waiter is sent that wake.)
        return None;
    }
    if wakes.is_some_and(|wakes| wakes.has_one_for(wait.arrival)) {
        return kobj::errand::another_woken(pid, kobj::KEY_WAKE | wait.wake_key).then_some("a single wake another waiter was woken for");
    }
    // (A wake of an address with a waiter counted is noted here, under
    // the process's lock: `lockless::wake_by_address`. There is none.)
    (wait.address != 0).then_some("the value is another, and no wake of the address was left for it")
}

/// Why a wait that this look found over at its `index`th object lacks no
/// wake, if it does not: that is a timer, which comes due with no wake,
/// and the due time known as the sleep began (`known`) has come by `now`.
/// It was a little past the slow look's limit, so it did not shorten the
/// sleep.
pub(super) fn timer_harmless(ctx: &ApiContext, wait: &Wait, index: u32, known: Option<u64>, now: u64) -> Option<&'static str> {
    let handle = *wait.handles.get(index as usize)?;
    if wait.all || known.is_none_or(|due| due > now) || object_kind(ctx, handle) != Some(ObjectKind::Timer) {
        return None;
    }
    Some("its timer came due just after")
}

/// [`found`] for `thread`'s own wait (`how` it ended).
pub(super) fn found_own(ctx: &ApiContext, thread: u32, wait: &Wait, harmless: Option<&'static str>, how: &str) {
    found_unless(|| harmless, || format!("thread {thread}'s own wait, {how}: {}", described(ctx, wait)));
}

/// [`found`] for `thread`, off the CPU, that the running one runs.
pub(super) fn found_off_cpu(ctx: &ApiContext, thread: u32) {
    if !FELL_BACK.with(|f| f.get()) {
        return;
    }
    let wait = ctx.shared.borrow().sync.waits.get(&thread).cloned();
    let harmless = || {
        let shared = ctx.shared.borrow();
        wait.as_ref().and_then(|wait| address_harmless(&shared.sync, shared.pid, wait))
    };
    found_unless(harmless, || match &wait {
        Some(wait) => format!("thread {thread} off the CPU, waiting for {}", described(ctx, wait)),
        None => format!("thread {thread} off the CPU, in no wait"),
    });
}

/// A wait for the log, its objects as they are now with it.
fn described(ctx: &ApiContext, wait: &Wait) -> String {
    let shared = ctx.shared.borrow();
    let objects: Vec<_> = wait.handles.iter().map(|handle| (handle, shared.sync.objects.get(handle), shared.sync.shared.contains_key(handle))).collect();
    format!("{wait:?}, its objects (shared with other processes?) {objects:?}")
}

/// `ctx`'s process began something that socket activity ends (a socket
/// selected, a receive under way), or its thread that watched for it left
/// its wait: another that sleeps watches from now
/// (`kobj::watch`, #2323). A thread asleep since before did not register
/// for socket activity, and while the one that began it ran the program's
/// code nothing told the waiter of its event.
pub fn watch_sockets(ctx: &ApiContext) {
    if crate::win32::dlls::registry::socket_waits(ctx) {
        kobj::watch(ctx.shared.borrow().pid, kobj::KEY_SOCKET);
    }
}

/// A thread in a wait, until this goes: then what it was woken for on
/// its process's behalf and did not do is another's (`kobj::errand`).
/// Made before the wait's interest is registered, to go after it.
pub(super) struct Waiting<'a> {
    ctx: &'a ApiContext,
    /// The threads have CPUs of their own (taking turns, nobody else
    /// sleeps).
    parallel: bool,
    thread: u32,
    errands: Option<kobj::errand::Errands>,
}

pub(super) fn waiting<'a>(ctx: &'a ApiContext, memory: &dyn GuestMemory) -> Waiting<'a> {
    let pid = ctx.shared.borrow().pid;
    Waiting { ctx, parallel: memory.others_running(), thread: memory.current_thread(), errands: Some(kobj::errand::errands(pid)) }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        drop(self.errands.take());
        if self.parallel && self.ctx.shared.try_borrow().is_ok() {
            watch_sockets(self.ctx);
            // (What another process asked, this thread woken for it as
            // its wait ended: another's that sleeps, #1545.)
            crate::win32::remote::hand_on(self.ctx);
            // (The sound's keeper: another waiting thread looks at it
            // from now, #2929.)
            let (left, pid) = match self.ctx.shared.try_borrow_mut() {
                Ok(mut shared) => (super::sound_keeper::leaves(&mut shared.sync, self.thread), shared.pid),
                Err(_) => (false, 0),
            };
            if left && crate::win32::dlls::registry::busy(self.ctx) {
                kobj::errand::wake_watcher(pid);
            }
        }
    }
}

/// A sleep where the thread stands was ended by socket activity it is to
/// look at for its process, or by what another process asked of it (the
/// call it is in may be over, and not look).
pub(super) fn do_errands(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    crate::win32::remote::serve_synced(ctx, memory);
    if kobj::errand::has_errand() {
        kobj::errand::look_begins();
        crate::win32::dlls::registry::poll(ctx, memory);
    } else if super::sound_keeper::kept_by(&ctx.shared.borrow().sync, memory.current_thread()) {
        // (The one thread that looks at the sound playing, #2929.)
        crate::win32::dlls::registry::poll(ctx, memory);
    }
}

/// Whether the running thread is the one that runs its process's threads
/// off the CPU: they take turns on its host thread, and some wait.
pub(super) fn runs_others(memory: &dyn GuestMemory) -> bool {
    !memory.others_running() && !memory.waiting_threads().is_empty()
}

/// Whether a thread the running one runs can go on now: looked at after
/// the interest in what wakes them is registered, by a sleep whose
/// caller ran them before it was (a wake in between is not lost).
pub(super) fn others_ready(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    if !runs_others(&*memory) {
        return false;
    }
    let now = ctx.shared.borrow().ticks();
    ctx.shared.borrow_mut().sync.now = now;
    memory.waiting_threads().into_iter().any(|other| crate::kernel::terminate::code_of(other).is_some() || schedule::can_go(ctx, memory, other, now, false))
}

/// The keys a sleeping thread registers besides its own wait's.
pub struct Extra {
    keys: &'static [u64],
    /// The thread that runs the others sleeps for their messages too:
    /// counted so until this goes (`guistate::MessageWake`, #2319).
    _asleep: Option<crate::win32::guistate::Asleep>,
}

impl Extra {
    pub fn keys(&self) -> &'static [u64] {
        self.keys
    }
}

/// What wakes the running thread's sleep besides its own wait: every wake
/// of its process and every change of the shared objects when it runs
/// the threads off the CPU, and socket activity when the network leaf
/// has waits it ends (one thread of the process looks for all).
/// Registered (`kobj::interest`) before the look that the sleep follows.
pub fn extra(ctx: &ApiContext, memory: &dyn GuestMemory) -> Extra {
    static KEYS: [u64; 3] = [kobj::KEY_ANY, kobj::KEY_SHARED, kobj::KEY_SOCKET];
    let sockets = crate::win32::dlls::registry::socket_waits(ctx);
    let keys = match (runs_others(memory), sockets) {
        (true, true) => &KEYS[..],
        (true, false) => &KEYS[..2],
        (false, true) => &KEYS[2..],
        (false, false) => &[],
    };
    let asleep = runs_others(memory).then(|| {
        let shared = ctx.shared.borrow();
        shared.gui.sleepers.sleeping(shared.pid)
    });
    Extra { keys, _asleep: asleep }
}

/// The tick at which the first of the threads off the CPU goes on by time
/// alone: its wait's deadline, a waitable timer it waits on, a completion
/// routine's timer (an alertable wait), a window timer (a wait for
/// messages), a leaf's wait (`select`'s timeout). None: only a wake ends
/// their waits.
pub(super) fn others_due(ctx: &ApiContext, memory: &dyn GuestMemory, now: u64) -> Option<u64> {
    let mut first: Option<u64> = None;
    let mut note = |due: Option<u64>| {
        if let Some(due) = due {
            first = Some(first.map_or(due, |f| f.min(due)));
        }
    };
    for thread in memory.waiting_threads() {
        // (Suspended: ResumeThread wakes, `KEY_THREAD`.)
        if crate::kernel::suspend::asked(thread) {
            continue;
        }
        let wait = ctx.shared.borrow().sync.waits.get(&thread).cloned();
        let Some(wait) = wait else {
            match crate::win32::dlls::registry::wait_due(&mut ctx.shared.borrow_mut(), thread) {
                Some(left) => note(left.map(|ms| now + ms)),
                // No wait at all: it goes on in its turn. One that did
                // not when it was run just now is looked at as before.
                None => note(Some(now + ROUND_MS)),
            }
            continue;
        };
        note(wait.deadline);
        note(wait::next_timer(ctx, &wait));
        let shared = ctx.shared.borrow();
        if wait.alertable {
            note(shared.sync.apcs.next_due(thread));
        }
        if wait.messages {
            note(super::asked::next_input_due(&shared.gui, &wait, thread, now));
        }
    }
    first
}

/// How long the running thread may sleep: `ms`, which is the fallback's
/// limit (`fallback`) or its own deadline, shortened to the first
/// deadline of the threads it runs, to a counted round of the headless
/// runner, and to the leaves' work under way (sound playing: for the one
/// thread that looks at it, `sound_keeper`). With whether the result is
/// still the fallback's.
pub(super) fn limit(ctx: &ApiContext, memory: &dyn GuestMemory, now: u64, ms: u64, fallback: bool) -> (u64, bool) {
    // (A limit up to `slack` after the sleep's end makes it no slow look:
    // the thread found then had its deadline.)
    let shorten = |(ms, fallback): (u64, bool), to: u64, slack: u64| if to <= ms { (to, false) } else { (ms, fallback && to > ms + slack) };
    let mut limit = (ms, fallback);
    if !memory.others_running() {
        if crate::win32::user::counts_rounds(ctx, memory) {
            limit = shorten(limit, ROUND_MS, 0);
        } else if let Some(due) = others_due(ctx, memory, now) {
            limit = shorten(limit, due.saturating_sub(now), ROUND_MS);
        }
    }
    if crate::win32::dlls::registry::busy(ctx) && super::sound_keeper::keeps(&mut ctx.shared.borrow_mut().sync, memory.current_thread(), now, memory.others_running()) {
        limit = shorten(limit, super::sound_keeper::LOOK_MS, 0);
    }
    limit
}

/// A thread that cannot come off the CPU sleeps where it stands, in a
/// loop of its own that looks again each time this returns: until a wake
/// of one of `keys` (its process's), a change of the shared objects after
/// `changes` (`kobj::generation`, read before the loop's look), socket
/// activity after `sockets` (`kobj::socket_generation`, likewise), a wake
/// for a thread it runs, what another process asks of this one, or
/// `limit` at most (None: the fallback's second). The caller ran the
/// threads that could go on (`run_ready_threads`) and found none.
pub fn wait_in_place(ctx: &ApiContext, memory: &mut dyn GuestMemory, keys: &[u64], changes: Option<u64>, sockets: Option<u64>, limit_ms: Option<u64>) {
    let (pid, thread) = (ctx.shared.borrow().pid, memory.current_thread());
    crate::win32::user::leaves_script_pump(ctx, thread);
    let _waiting = waiting(ctx, &*memory);
    let extra = extra(ctx, memory);
    let mut list = [0u64; 12];
    let mut len = 0;
    let mut push = |key: u64| {
        if len < list.len() {
            list[len] = key;
            len += 1;
        }
    };
    push(kobj::KEY_THREAD | u64::from(thread));
    keys.iter().for_each(|&key| push(key));
    extra.keys().iter().for_each(|&key| push(key));
    if sockets.is_some() {
        push(kobj::KEY_SOCKET_WAIT);
    }
    let _interest = kobj::interest(pid, &list[..len]);
    let _changes = changes.map(|_| kobj::interest(0, &[kobj::KEY_CHANGE]));
    kobj::errand::look_begins();
    // (The leaves' work for the threads off the CPU: a selected socket's
    // event set, a receive under way ended. What came before the interest
    // above is seen here; what comes after wakes.)
    if !extra.keys().is_empty() {
        crate::win32::dlls::registry::poll(ctx, &mut *memory);
    }
    // Another process ended this one: the call gives way (`stopping`: most
    // of these loops ask only that, and went round for good, #2745).
    if end_if_ended_by_another(ctx, memory) || memory.stopping() {
        return;
    }
    // What came between the caller's look and the interest above.
    if changes.is_some_and(|seen| kobj::generation() != seen) || sockets.is_some_and(|seen| kobj::socket_generation() != seen) {
        return;
    }
    if others_ready(ctx, memory) || crate::win32::remote::serve(ctx, memory) {
        return;
    }
    let now = ctx.shared.borrow().ticks();
    let (ms, fallback) = match limit_ms {
        Some(ms) if ms <= fallback_ms() => (ms, false),
        _ => (fallback_ms(), true),
    };
    let (ms, fallback) = limit(ctx, memory, now, ms, fallback);
    let woken = crate::kernel::lock::unlocked(|| {
        memory.sync_memory();
        kobj::park(std::time::Duration::from_millis(ms.max(1)))
    });
    slept(woken, fallback);
    trace(if sockets.is_some() { "a socket call in place" } else { "a call in place" }, ms, fallback, woken);
    do_errands(ctx, memory);
}

#[cfg(test)]
#[path = "idle_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "harmless_tests.rs"]
mod harmless_tests;
