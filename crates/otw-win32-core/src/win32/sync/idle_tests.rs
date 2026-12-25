//! An idle process's threads are not looked at on a timer (#2251): looks
//! at threads off the CPU in each kind of wait, while nothing happens,
//! let none run and name no time to look again; the thread that runs
//! them sleeps until what ends one's wait wakes it, and the slow look
//! finds nothing a wake did not. No clock: looks and sleeps are counted;
//! a thread that sleeps is woken by the test's own thread, which exists
//! first, and its answer is taken with a bounded wait (its slow look is
//! off, so a missing wake fails the test whatever the host's load).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::run_tests::Flat;
use super::*;
use crate::kernel::memory::ThreadRun;
use std::sync::Arc;

const NAME: u32 = 0x100;
/// The thread that makes the calls and runs the other, and the other.
const FIRST: u32 = 1;
const OTHER: u32 = 2;

/// A process whose threads take turns on one host thread: `FIRST` on the
/// CPU, `others` off it. Running one notes it and ends the process (the
/// first thread's own wait, which nothing ends, returns).
struct Turns {
    memory: Flat,
    others: Vec<u32>,
    ran: Vec<u32>,
}

impl GuestMemory for Turns {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn current_thread(&self) -> u32 {
        self.memory.1
    }
    fn waiting_threads(&self) -> Vec<u32> {
        self.others.clone()
    }
    fn run_thread(&mut self, id: u32) -> Option<ThreadRun> {
        self.ran.push(id);
        Some(ThreadRun::Waiting)
    }
    fn stopping(&self) -> bool {
        !self.ran.is_empty()
    }
}

/// A 64-bit process `pid` with `name` (UTF-16) in its memory.
fn process(pid: u32, name: &str) -> (ApiContext, Turns) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().pid = pid;
    ctx.shared.borrow_mut().main_thread = FIRST;
    let mut memory = Turns { memory: Flat(vec![0; 0x1000], FIRST, 0), others: vec![OTHER], ran: Vec::new() };
    let wide: Vec<u8> = name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    memory.write_bytes(NAME, &wide).unwrap();
    (ctx, memory)
}

fn call(ctx: &ApiContext, memory: &mut Turns, name: &str, args: &[u32]) -> u32 {
    dispatch(ctx, memory, name, args).unwrap_or_else(|| panic!("{name}")).value
}

fn name(test: &str) -> String {
    format!("otw-2251-{test}-{}", crate::win32::tid::next_id())
}

/// Thread `OTHER` is off the CPU in `wait`.
fn file(ctx: &ApiContext, wait: Wait) {
    ctx.shared.borrow_mut().sync.waits.insert(OTHER, wait);
}

/// How many of `looks` looks of the scheduler at `OTHER` let it run.
fn runs(ctx: &ApiContext, memory: &mut Turns, looks: u32) -> u32 {
    let now = ctx.shared.borrow().ticks();
    (0..looks).filter(|_| schedule::ready(ctx, memory, OTHER, now)).count() as u32
}

/// Until `look` (10 s at most: a test that would hang fails instead).
fn until(what: &str, look: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !look() {
        assert!(std::time::Instant::now() < deadline, "{what}");
        ::std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

fn returns<T>(rx: &::std::sync::mpsc::Receiver<T>) -> T {
    rx.recv_timeout(std::time::Duration::from_secs(10)).expect("the sleep ends")
}

/// Each kind of wait a thread can be off the CPU in, with nothing to end
/// it: (what it is, the wait).
fn idle_waits(ctx: &ApiContext, memory: &mut Turns) -> Vec<(&'static str, Wait)> {
    let event = call(ctx, memory, "CreateEventW", &[0, 1, 0, 0]);
    let auto = call(ctx, memory, "CreateEventW", &[0, 0, 0, 0]);
    let semaphore = call(ctx, memory, "CreateSemaphoreW", &[0, 0, 4, 0]);
    // (The first thread's: another's wait for it does not end.)
    let mutex = call(ctx, memory, "CreateMutexW", &[0, 1, 0]);
    assert!(event != 0 && auto != 0 && semaphore != 0 && mutex != 0);
    memory.write_u32(0x40, 7).unwrap();
    let forever = |wait: Wait| Wait { timeout: INFINITE, ..wait };
    vec![
        ("a manual-reset event", forever(Wait { handles: vec![event], ..Wait::default() })),
        ("an auto-reset event", forever(Wait { handles: vec![auto], ..Wait::default() })),
        ("a semaphore with no count", forever(Wait { handles: vec![semaphore], ..Wait::default() })),
        ("a mutex another thread owns", forever(Wait { handles: vec![mutex], ..Wait::default() })),
        ("all of several objects", forever(Wait { handles: vec![event, semaphore], all: true, ..Wait::default() })),
        ("any of several objects", forever(Wait { handles: vec![event, auto, semaphore, mutex], ..Wait::default() })),
        ("an alertable wait with no call queued", forever(Wait { handles: vec![event], alertable: true, ..Wait::default() })),
        ("an alertable sleep", forever(Wait { alertable: true, ..Wait::default() })),
        ("messages, none there", forever(Wait { messages: true, ..Wait::default() })),
        ("messages or an object", forever(Wait { handles: vec![event], messages: true, ..Wait::default() })),
        ("a value at an address, unchanged (WaitOnAddress)", forever(Wait { address: 0x40, compare: vec![7, 0, 0, 0], ..Wait::default() })),
        ("a condition nobody woke", forever(Wait { wake_key: 0x80, wake_count: 0, ..Wait::default() })),
    ]
}

#[test]
fn looks_at_a_thread_in_each_kind_of_idle_wait_run_nothing_and_name_no_time() {
    let (ctx, mut memory) = process(crate::win32::tid::next_id(), "");
    let before = fallbacks_of_this_thread();
    for (what, wait) in idle_waits(&ctx, &mut memory) {
        file(&ctx, wait);
        // It was looked at a hundred times a second.
        assert_eq!(runs(&ctx, &mut memory, 1000), 0, "{what}");
        assert!(!others_ready(&ctx, &mut memory), "{what}");
        let now = ctx.shared.borrow().ticks();
        assert_eq!(others_due(&ctx, &memory, now), None, "{what}: no time ends it");
        // The sleep is the slow look's, whole.
        assert_eq!(limit(&ctx, &memory, now, wait::PARK_LIMIT_MS, true), (wait::PARK_LIMIT_MS, true), "{what}");
    }
    assert!(memory.ran.is_empty());
    assert_eq!(fallbacks_of_this_thread(), before, "no slow look, and none that found a thread");
}

#[test]
fn the_first_deadline_of_the_threads_off_the_cpu_is_the_sleeps_limit() {
    let (ctx, mut memory) = process(crate::win32::tid::next_id(), "");
    // (A thread of its own number: suspended below, for every test.)
    let timed = crate::win32::tid::next_id();
    memory.others = vec![timed, 3, 4];
    let event = call(&ctx, &mut memory, "CreateEventW", &[0, 1, 0, 0]);
    let now = ctx.shared.borrow().ticks();
    // A wait with a timeout, a sleep, and a wait with none.
    ctx.shared.borrow_mut().sync.waits.insert(timed, Wait { handles: vec![event], deadline: Some(now + 400), timeout: 400, ..Wait::default() });
    ctx.shared.borrow_mut().sync.waits.insert(3, Wait { deadline: Some(now + 70), timeout: 70, ..Wait::default() });
    ctx.shared.borrow_mut().sync.waits.insert(4, Wait { handles: vec![event], timeout: INFINITE, ..Wait::default() });
    assert_eq!(others_due(&ctx, &memory, now), Some(now + 70));
    // The sleep ends then, and that is no slow look.
    assert_eq!(limit(&ctx, &memory, now, wait::PARK_LIMIT_MS, true), (70, false));
    // (A nearer limit of the sleeper's own stays.)
    assert_eq!(limit(&ctx, &memory, now, 20, false), (20, false));
    // A completion routine's timer, for a thread in an alertable wait.
    ctx.shared.borrow_mut().sync.waits.remove(&3);
    memory.others = vec![timed, 4];
    ctx.shared.borrow_mut().sync.waits.insert(4, Wait { alertable: true, timeout: INFINITE, ..Wait::default() });
    assert_eq!(others_due(&ctx, &memory, now), Some(now + 400));
    // A suspended thread's deadline is not one: ResumeThread wakes.
    crate::kernel::suspend::suspend(timed);
    assert!(crate::kernel::suspend::asked(timed));
    assert_eq!(others_due(&ctx, &memory, now), None);
    crate::kernel::suspend::forget(timed);
}

#[test]
fn only_a_find_after_a_slow_look_is_counted() {
    let before = fallbacks_of_this_thread();
    // Woken, or at a deadline: what is found then had its wake.
    for (woken, fallback) in [(true, true), (true, false), (false, false)] {
        slept(woken, fallback);
        found(|| unreachable!());
    }
    assert_eq!(fallbacks_of_this_thread(), before);
    // The slow look, finding nothing; then finding a thread, once.
    slept(false, true);
    begin();
    found(|| unreachable!());
    slept(false, true);
    found(String::new);
    found(|| unreachable!());
    assert_eq!(fallbacks_of_this_thread(), (before.0 + 1, before.1 + 2));
}

/// What the first thread of a process did on its own host thread: the
/// threads it ran, its slow looks' finds and looks, its sleeps a wake
/// ended and those that ran out.
type Report = (Vec<u32>, (u32, u32), (u32, u32));

/// Process `pid`'s first thread, on a host thread of its own, waits for
/// an event of its own that nobody sets, while `OTHER` is off the CPU in
/// the wait `other` makes: it sleeps until `OTHER` can go on, runs it,
/// and returns (the process ends then).
fn first_thread_waits(pid: u32, name: String, other: impl FnOnce(&ApiContext, &mut Turns) -> Wait + Send + 'static) -> ::std::sync::mpsc::Receiver<Report> {
    let (tx, rx) = ::std::sync::mpsc::channel();
    ::std::thread::spawn(move || {
        no_slow_look_on_this_thread();
        let (ctx, mut memory) = process(pid, &name);
        let wait = other(&ctx, &mut memory);
        file(&ctx, wait);
        let own = call(&ctx, &mut memory, "CreateEventW", &[0, 1, 0, 0]);
        let _ = wait_for(&ctx, &mut memory, Wait { handles: vec![own], timeout: INFINITE, ..Wait::default() }, INFINITE);
        let _ = tx.send((memory.ran.clone(), fallbacks_of_this_thread(), crate::win32::kobj::parks_of_this_thread()));
    });
    rx
}

/// The first thread's sleep has begun: it waits for any wake of `pid`.
fn asleep(pid: u32) {
    until("the first thread sleeps", || crate::win32::kobj::waited_for(pid, crate::win32::kobj::KEY_ANY));
}

fn woke_and_ran(report: Report) {
    let (ran, fallbacks, (by_wake, ran_out)) = report;
    assert_eq!(ran, [OTHER], "the thread off the CPU ran once what it waited for came");
    assert_eq!(fallbacks, (0, 0), "found by the wake, not by a slow look");
    // (No sleep at all when the wake came before it.)
    assert_eq!(ran_out, 0, "no sleep of its ended by time ({by_wake} by a wake)");
}

#[test]
fn an_event_another_process_sets_wakes_the_thread_that_runs_its_waiter() {
    let (pid, name) = (crate::win32::tid::next_id(), name("event"));
    let (other, mut m) = process(crate::win32::tid::next_id(), &name);
    let event = call(&other, &mut m, "CreateEventW", &[0, 1, 0, NAME]);
    assert!(event != 0);
    let rx = first_thread_waits(pid, name, |ctx, memory| {
        let event = call(ctx, memory, "OpenEventW", &[0x1F_0003, 0, NAME]);
        assert!(event != 0, "the other process's event");
        Wait { handles: vec![event], timeout: INFINITE, ..Wait::default() }
    });
    asleep(pid);
    assert_eq!(call(&other, &mut m, "SetEvent", &[event]), 1);
    woke_and_ran(returns(&rx));
}

#[test]
fn a_semaphore_another_process_releases_wakes_the_thread_that_runs_its_waiter() {
    let (pid, name) = (crate::win32::tid::next_id(), name("semaphore"));
    let (other, mut m) = process(crate::win32::tid::next_id(), &name);
    let semaphore = call(&other, &mut m, "CreateSemaphoreW", &[0, 0, 4, NAME]);
    assert!(semaphore != 0);
    let rx = first_thread_waits(pid, name, |ctx, memory| {
        let semaphore = call(ctx, memory, "OpenSemaphoreW", &[0x1F_0003, 0, NAME]);
        assert!(semaphore != 0, "the other process's semaphore");
        Wait { handles: vec![semaphore], timeout: INFINITE, ..Wait::default() }
    });
    asleep(pid);
    assert_eq!(call(&other, &mut m, "ReleaseSemaphore", &[semaphore, 1, 0]), 1);
    woke_and_ran(returns(&rx));
}

#[test]
fn a_mutex_another_process_releases_wakes_the_thread_that_runs_its_waiter() {
    let (pid, name) = (crate::win32::tid::next_id(), name("mutex"));
    let (other, mut m) = process(crate::win32::tid::next_id(), &name);
    let mutex = call(&other, &mut m, "CreateMutexW", &[0, 1, NAME]);
    assert!(mutex != 0);
    let rx = first_thread_waits(pid, name, |ctx, memory| {
        let mutex = call(ctx, memory, "OpenMutexW", &[0x1F_0001, 0, NAME]);
        assert!(mutex != 0, "the other process's mutex");
        Wait { handles: vec![mutex], timeout: INFINITE, ..Wait::default() }
    });
    asleep(pid);
    assert_eq!(call(&other, &mut m, "ReleaseMutex", &[mutex]), 1);
    woke_and_ran(returns(&rx));
}

/// A thread that waits where it stands (`wait_in_place`) with `OTHER`
/// off the CPU in an idle wait, on a host thread of its own, as a call's
/// loop does: it looks whether what it waits for came (the flag the test
/// sets), and sleeps if not, on the shared objects' changes (`changes`)
/// and socket activity (`sockets`) as read before the look. Gives how
/// many of its sleeps ended by time. (Other tests' changes and socket
/// activity wake it too, as another program's do: it looks and sleeps
/// again.)
fn sleeps_in_place(pid: u32, keys: Vec<u64>, changes: bool, sockets: bool) -> (::std::sync::mpsc::Receiver<u32>, Arc<std::sync::atomic::AtomicBool>) {
    let (tx, rx) = ::std::sync::mpsc::channel();
    let came = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = came.clone();
    ::std::thread::spawn(move || {
        no_slow_look_on_this_thread();
        let (ctx, mut memory) = process(pid, "");
        let event = call(&ctx, &mut memory, "CreateEventW", &[0, 1, 0, 0]);
        file(&ctx, Wait { handles: vec![event], timeout: INFINITE, ..Wait::default() });
        let before = crate::win32::kobj::parks_of_this_thread();
        loop {
            let (seen, seen_sockets) = (crate::win32::kobj::generation(), crate::win32::kobj::socket_generation());
            if flag.load(Ordering::SeqCst) {
                break;
            }
            wait_in_place(&ctx, &mut memory, &keys, changes.then_some(seen), sockets.then_some(seen_sockets), None);
        }
        let _ = tx.send(crate::win32::kobj::parks_of_this_thread().1 - before.1);
    });
    (rx, came)
}

/// What the sleeper waits for comes, and `wake` tells of it: its loop
/// ends, none of its sleeps having ended by time.
fn comes(what: &str, sleeper: (::std::sync::mpsc::Receiver<u32>, Arc<std::sync::atomic::AtomicBool>), wake: impl FnOnce()) {
    sleeper.1.store(true, Ordering::SeqCst);
    wake();
    assert_eq!(returns(&sleeper.0), 0, "{what}: sleeps ended by time");
}

#[test]
fn a_sleep_in_place_ends_at_each_wake_that_can_end_a_wait_of_its_process() {
    use crate::win32::kobj;
    type Waker = fn(u32);
    let wakers: [(&str, Waker); 6] = [
        ("an object another process signalled", |pid| kobj::wake(pid, kobj::KEY_HANDLE | 0x44)),
        ("a message", |pid| kobj::wake(pid, kobj::KEY_MESSAGES)),
        ("a thread resumed, or a call queued to it", |pid| kobj::wake(pid, kobj::KEY_THREAD | u64::from(OTHER))),
        ("the sleeper's own thread", |pid| kobj::wake(pid, kobj::KEY_THREAD | u64::from(FIRST))),
        ("a change of what processes share (a pipe, a program ended)", |_| kobj::notify()),
        ("all of the process", kobj::wake_process),
    ];
    for (what, wake) in wakers {
        let pid = crate::win32::tid::next_id();
        let sleeper = sleeps_in_place(pid, Vec::new(), false, false);
        asleep(pid);
        comes(what, sleeper, || wake(pid));
    }
}

#[test]
fn a_sleep_in_place_ends_at_socket_activity_a_shared_change_or_its_own_key() {
    use crate::win32::kobj;
    // Socket activity, for a socket call's sleep.
    let pid = crate::win32::tid::next_id();
    let sleeper = sleeps_in_place(pid, Vec::new(), false, true);
    until("the socket call sleeps", || kobj::waited_for(pid, kobj::KEY_SOCKET_WAIT));
    comes("socket activity", sleeper, kobj::socket_activity);
    // A change of the shared objects, for a call that sleeps on them.
    let pid = crate::win32::tid::next_id();
    let sleeper = sleeps_in_place(pid, Vec::new(), true, false);
    asleep(pid);
    comes("a change of the shared objects", sleeper, kobj::notify);
    // The call's own key (an OVERLAPPED's event).
    let pid = crate::win32::tid::next_id();
    let key = kobj::KEY_HANDLE | 0x5c;
    let sleeper = sleeps_in_place(pid, vec![key], false, false);
    until("the call sleeps", || kobj::waited_for(pid, key));
    comes("its own key", sleeper, || kobj::wake(pid, key));
}

#[test]
fn what_came_before_the_sleep_is_not_slept_through() {
    use crate::win32::kobj;
    // Socket activity and a shared change after the caller's look, before
    // its sleep: no sleep at all (nobody would wake it again).
    let (ctx, mut memory) = process(crate::win32::tid::next_id(), "");
    memory.others.clear();
    let (seen, sockets) = (kobj::generation(), kobj::socket_generation());
    let before = kobj::parks_of_this_thread();
    kobj::socket_activity();
    wait_in_place(&ctx, &mut memory, &[], None, Some(sockets), None);
    kobj::notify();
    wait_in_place(&ctx, &mut memory, &[], Some(seen), None, None);
    assert_eq!(kobj::parks_of_this_thread(), before);
}
