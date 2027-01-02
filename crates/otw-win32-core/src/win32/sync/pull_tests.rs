//! DuplicateHandle out of another process of an event, mutex, semaphore or
//! waitable timer that process never shared (#1450): its state is its own
//! (#102), so it is asked to share it (`remote::share_out`) and does at its
//! next call or, asleep in a wait, woken to. Replayed against what Windows
//! printed for `xproc1380.c` round pull1450
//! (`testdata/xproc1450-windows.txt`, the same on Server 2025 and 2022,
//! 64-bit and 32-bit): the pull works out of a process asleep and out of
//! one suspended, with the access of a push; out of one that ended it
//! fails with ERROR_ACCESS_DENIED, whatever the handle.
//!
//! Each source process runs on a host thread of its own (`Source`), doing
//! what the test hands it, while the test's thread is the puller.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use ::std::sync::mpsc::{channel, Receiver, Sender};
use ::std::time::{Duration, Instant};

use crate::kernel::memory::GuestMemory;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::gdi::dib_view_tests::Views;
use crate::win32::{kobj, ApiContext};

const WINDOWS: &str = include_str!("../testdata/xproc1450-windows.txt");
const OUT: u32 = 0x2000;
const INFO: u32 = 0x2400;
const SCRATCH: u32 = 0x2600;
const WAIT_TIMEOUT: u64 = 0x102;
/// DuplicateHandle's options.
const SAME_ACCESS: u32 = 2;
const CLOSE_SOURCE: u32 = 1;
const PROCESS_DUP_HANDLE: u64 = 0x40;
/// How long a test waits for a source's answer before it fails.
const PATIENCE: Duration = Duration::from_secs(20);

/// A 64-bit process of the harness: its state and memory, its one thread.
struct Proc {
    ctx: ApiContext,
    m: Views,
}

impl Proc {
    /// A new process, which serves what others ask of it (`remote::open`).
    fn new() -> Proc {
        let ctx = ApiContext::default();
        let pid = kobj::with(|k| k.new_pid(0, false));
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = true;
            shared.pid = pid;
        }
        let mut m = Views::new(8);
        m.thread = crate::win32::tid::new_thread(pid);
        crate::win32::remote::open(pid);
        Proc { ctx, m }
    }

    fn pid(&self) -> u32 {
        self.ctx.shared.borrow().pid
    }

    /// KERNEL32's (or NTDLL's) `name`: its value and the last error.
    fn call_in(&mut self, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
        self.ctx.shared.borrow_mut().last_error = 0;
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &Args::from_wide(args, true), 0).unwrap_or_else(|| panic!("{name}"));
        (outcome.wide.unwrap_or(u64::from(outcome.value)), self.ctx.shared.borrow().last_error)
    }

    fn call(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.call_in("kernel32.dll", name, args)
    }

    fn value(&mut self, name: &str, args: &[u64]) -> u64 {
        self.call(name, args).0
    }

    fn wait(&mut self, handle: u64, ms: u32) -> u64 {
        self.value("WaitForSingleObject", &[handle, u64::from(ms)]) as u32 as u64
    }

    /// A handle to process `pid` with `access`.
    fn open_process(&mut self, access: u64, pid: u32) -> u64 {
        let process = self.value("OpenProcess", &[access, 0, u64::from(pid)]);
        assert_ne!(process, 0);
        process
    }

    /// DuplicateHandle of `handle` out of `process` into this one: the
    /// copy, or the error.
    fn pull(&mut self, process: u64, handle: u64, access: u32, options: u32) -> Result<u64, u32> {
        self.m.write_bytes(OUT, &[0; 8]).unwrap();
        match self.call("DuplicateHandle", &[process, handle, u64::MAX, u64::from(OUT), u64::from(access), 0, u64::from(options)]) {
            (0, error) => Err(error),
            _ => Ok(self.m.read_u64(OUT).unwrap()),
        }
    }

    /// NtQueryObject's GrantedAccess of `handle`.
    fn granted(&mut self, handle: u64) -> u32 {
        self.m.write_bytes(INFO, &[0; 56]).unwrap();
        let (status, _) = self.call_in("ntdll.dll", "NtQueryObject", &[handle, 0, u64::from(INFO), 56, u64::from(SCRATCH + 0x40)]);
        assert_eq!(status as u32, 0);
        self.m.read_u32(INFO + 4).unwrap()
    }

    /// SetWaitableTimer due `ms` from now, once.
    fn set_timer(&mut self, timer: u64, ms: i64) -> u64 {
        self.m.write_bytes(SCRATCH, &(-ms * 10_000).to_le_bytes()).unwrap();
        self.value("SetWaitableTimer", &[timer, u64::from(SCRATCH), 0, 0, 0, 0])
    }
}

type Job = Box<dyn FnOnce(&mut Proc) -> u64 + Send>;

/// A process on a host thread of its own, doing the jobs it is handed in
/// turn. Between jobs it makes no call (a program running its own code);
/// it ends (`remote::close`, its handles closed) when dropped.
struct Source {
    jobs: Option<Sender<Job>>,
    done: Receiver<u64>,
    pid: u32,
    thread: u32,
    host: Option<::std::thread::JoinHandle<()>>,
}

impl Source {
    fn new() -> Source {
        let (jobs, take) = channel::<Job>();
        let (give, done) = channel();
        let (ids, said) = channel();
        let host = ::std::thread::spawn(move || {
            let mut p = Proc::new();
            let pid = p.pid();
            ids.send((pid, p.m.thread)).unwrap();
            while let Ok(job) = take.recv() {
                if give.send(job(&mut p)).is_err() {
                    break;
                }
            }
            crate::win32::remote::close(pid);
            kobj::with(|k| k.close_all(pid));
        });
        let (pid, thread) = said.recv().unwrap();
        Source { jobs: Some(jobs), done, pid, thread, host: Some(host) }
    }

    /// Hand it `job`, not waiting for it.
    fn start(&self, job: impl FnOnce(&mut Proc) -> u64 + Send + 'static) {
        self.jobs.as_ref().unwrap().send(Box::new(job)).unwrap();
    }

    /// What its job handed before gave.
    fn result(&self) -> u64 {
        self.done.recv_timeout(PATIENCE).expect("the source answered")
    }

    fn run(&self, job: impl FnOnce(&mut Proc) -> u64 + Send + 'static) -> u64 {
        self.start(job);
        self.result()
    }

    /// Make `name` there, its value.
    fn value(&self, name: &'static str, args: &[u64]) -> u64 {
        let args = args.to_vec();
        self.run(move |p| p.value(name, &args))
    }

    /// Start a wait of its on its own `handle` (up to 10 s), and let it
    /// fall asleep in it.
    fn start_wait(&self, handle: u64) {
        self.start(move |p| p.wait(handle, 10_000));
        ::std::thread::sleep(Duration::from_millis(100));
    }

    /// Start a wait of its on its own `handle`, INFINITE.
    fn start_endless(&self, handle: u64) {
        self.start(move |p| p.wait(handle, u32::MAX));
    }

    /// Whether the job handed before is still under way a while from now.
    fn still_waiting(&self) -> bool {
        self.done.recv_timeout(Duration::from_millis(300)).is_err()
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        self.jobs.take();
        if let Some(host) = self.host.take() {
            let _ = host.join();
        }
    }
}

/// The puller, with a PROCESS_DUP_HANDLE handle to `source`.
fn puller_of(source: &Source) -> (Proc, u64) {
    let mut puller = Proc::new();
    let process = puller.open_process(PROCESS_DUP_HANDLE, source.pid);
    (puller, process)
}

fn end(p: &Proc) {
    let pid = p.pid();
    crate::win32::remote::close(pid);
    kobj::with(|k| k.close_all(pid));
}

#[test]
fn an_event_never_shared_is_pulled_out_of_a_process_asleep_in_a_wait_on_it_and_is_one_object_both_ways() {
    let source = Source::new();
    let event = source.value("CreateEventW", &[0, 0, 0, 0]);
    source.start_wait(event);
    let (mut puller, process) = puller_of(&source);
    let started = Instant::now();
    let copy = puller.pull(process, event, 0, SAME_ACCESS).expect("pulled");
    assert!(started.elapsed() < Duration::from_secs(5), "the waiting source was not woken to share it");
    assert_eq!(puller.granted(copy), 0x001F_0003);
    // The puller sets it: the source's wait ends, and took it (auto-reset).
    assert_ne!(puller.value("SetEvent", &[copy]), 0);
    assert_eq!(source.result(), 0);
    assert_eq!(puller.wait(copy, 0), WAIT_TIMEOUT);
    // The source sets it: the puller sees it.
    assert_ne!(source.value("SetEvent", &[event]), 0);
    assert_eq!(puller.wait(copy, 0), 0);
    end(&puller);
}

#[test]
fn a_semaphore_never_shared_is_pulled_out_of_a_process_asleep_in_a_wait_on_it_and_is_one_object_both_ways() {
    let source = Source::new();
    let semaphore = source.value("CreateSemaphoreW", &[0, 0, 10, 0]);
    source.start_wait(semaphore);
    let (mut puller, process) = puller_of(&source);
    let copy = puller.pull(process, semaphore, 0, SAME_ACCESS).expect("pulled");
    assert_eq!(puller.granted(copy), 0x001F_0003);
    assert_ne!(puller.value("ReleaseSemaphore", &[copy, 1, 0]), 0);
    assert_eq!(source.result(), 0);
    assert_eq!(puller.wait(copy, 0), WAIT_TIMEOUT, "the source's wait took the count");
    assert_ne!(source.value("ReleaseSemaphore", &[semaphore, 1, 0]), 0);
    assert_eq!(puller.wait(copy, 0), 0);
    end(&puller);
}

#[test]
fn a_mutex_never_shared_is_pulled_out_of_a_process_asleep_in_a_wait_and_is_one_object_both_ways() {
    let source = Source::new();
    // Owned by the source's thread from its creation.
    let mutex = source.value("CreateMutexW", &[0, 1, 0]);
    let event = source.value("CreateEventW", &[0, 0, 0, 0]);
    source.start_wait(event);
    let (mut puller, process) = puller_of(&source);
    let copy = puller.pull(process, mutex, 0, SAME_ACCESS).expect("pulled");
    assert_eq!(puller.granted(copy), 0x001F_0001);
    assert_eq!(puller.wait(copy, 0), WAIT_TIMEOUT, "still the source's");
    let wake = puller.pull(process, event, 0, SAME_ACCESS).expect("pulled");
    assert_ne!(puller.value("SetEvent", &[wake]), 0);
    assert_eq!(source.result(), 0);
    // The source lets it go: the puller takes it; and back.
    assert_ne!(source.value("ReleaseMutex", &[mutex]), 0);
    assert_eq!(puller.wait(copy, 0), 0);
    assert_ne!(puller.value("ReleaseMutex", &[copy]), 0);
    assert_eq!(source.run(move |p| p.wait(mutex, 0)), 0);
    end(&puller);
}

#[test]
fn a_waitable_timer_never_shared_is_pulled_out_of_a_process_asleep_in_a_wait_on_it_and_is_one_timer_both_ways() {
    let source = Source::new();
    // (Manual-reset.)
    let timer = source.value("CreateWaitableTimerW", &[0, 1, 0]);
    source.start_wait(timer);
    let (mut puller, process) = puller_of(&source);
    let copy = puller.pull(process, timer, 0, SAME_ACCESS).expect("pulled");
    assert_eq!(puller.granted(copy), 0x001F_0003);
    assert_ne!(puller.set_timer(copy, 1), 0);
    assert_eq!(source.result(), 0, "the source's wait ends when the puller's setting is due");
    // Set again by the source: not signalled until due, for the puller too.
    assert_ne!(source.run(move |p| p.set_timer(timer, 300)), 0);
    assert_eq!(puller.wait(copy, 0), WAIT_TIMEOUT);
    assert_eq!(puller.wait(copy, 5_000), 0);
    end(&puller);
}

#[test]
fn a_process_asleep_in_a_wait_on_the_puller_shares_what_it_pulls() {
    // The source waits on the puller's process (as a sandboxed child
    // waits on its broker); the puller duplicates the source's event out
    // of it meanwhile. Asked of no one, it waited for good (#1450).
    let source = Source::new();
    let event = source.value("CreateEventW", &[0, 1, 0, 0]);
    let (mut puller, process) = puller_of(&source);
    let puller_pid = puller.pid();
    let theirs = source.run(move |p| p.open_process(0x0010_0000, puller_pid));
    source.start(move |p| p.wait(theirs, 10_000));
    ::std::thread::sleep(Duration::from_millis(100));
    let started = Instant::now();
    let copy = puller.pull(process, event, 0, SAME_ACCESS).expect("pulled");
    assert!(started.elapsed() < Duration::from_secs(5), "the source waiting on the puller did not answer");
    assert_ne!(puller.value("SetEvent", &[copy]), 0);
    // The puller ends: the source's wait on it ends, and its event is set.
    kobj::end(puller_pid, 0);
    assert_eq!(source.result(), 0);
    assert_eq!(source.run(move |p| p.wait(event, 0)), 0);
    end(&puller);
}

/// Until a request to process `pid` waits to be served.
fn until_asked(pid: u32) {
    let started = Instant::now();
    while crate::win32::remote::asked_of(pid) == 0 {
        assert!(started.elapsed() < PATIENCE, "process {pid} was not asked");
        ::std::thread::yield_now();
    }
}

/// What `source`'s job gave, `p` meanwhile going on with its calls (a
/// program after its own DuplicateHandle: waits of 10 ms on `idle`, its
/// own event no one sets), each of which serves what was asked of it.
fn result_while_calling(source: &Source, p: &mut Proc, idle: u64) -> u64 {
    let started = Instant::now();
    loop {
        if let Ok(value) = source.done.try_recv() {
            return value;
        }
        assert!(started.elapsed() < PATIENCE, "the source answered");
        assert_eq!(p.wait(idle, 10), WAIT_TIMEOUT);
    }
}

#[test]
fn two_processes_pulling_out_of_each_other_at_once_both_get_their_copy() {
    // Each asks the other to share. Whichever asks second answers the
    // first's ask at its call's start; the first answers the second's
    // while it waits for its own answer, or, when its answer came before
    // the second asked, at its next call. So each goes on with its calls
    // after its own pull, as a program does: the puller (#1471: its
    // answer came before the source asked) and the source (#1483: the
    // puller's call answered it at its start, it took the answer and
    // returned, and only then was the puller's ask posted, which a source
    // making no more calls left unanswered for remote's patience). No
    // order of the two asks is left to time.
    let source = Source::new();
    let event = source.value("CreateEventW", &[0, 1, 0, 0]);
    let source_idle = source.value("CreateEventW", &[0, 1, 0, 0]);
    let (mut puller, process) = puller_of(&source);
    let mine = puller.value("CreateEventW", &[0, 1, 0, 0]);
    let idle = puller.value("CreateEventW", &[0, 1, 0, 0]);
    let puller_pid = puller.pid();
    let theirs = source.run(move |p| p.open_process(PROCESS_DUP_HANDLE, puller_pid));
    let pulled = ::std::sync::Arc::new(::std::sync::atomic::AtomicBool::new(false));
    let puller_has_its_copy = pulled.clone();
    source.start(move |p| {
        let copy = p.pull(theirs, mine, 0, SAME_ACCESS).unwrap_or(0);
        // Its calls after its own pull (waits of 10 ms on its own event
        // no one sets), until the puller has its copy.
        let started = Instant::now();
        while !puller_has_its_copy.load(::std::sync::atomic::Ordering::SeqCst) && started.elapsed() < PATIENCE {
            assert_eq!(p.wait(source_idle, 10), WAIT_TIMEOUT);
        }
        copy
    });
    let copy = puller.pull(process, event, 0, SAME_ACCESS);
    pulled.store(true, ::std::sync::atomic::Ordering::SeqCst);
    let copy = copy.expect("pulled");
    let their_copy = result_while_calling(&source, &mut puller, idle);
    assert_ne!(their_copy, 0, "the source's pull out of the puller");
    assert_ne!(puller.value("SetEvent", &[copy]), 0);
    assert_eq!(source.run(move |p| p.wait(event, 0)), 0);
    assert_ne!(source.run(move |p| p.value("SetEvent", &[their_copy])), 0);
    assert_eq!(puller.wait(mine, 0), 0);
    end(&puller);
}

#[test]
fn a_puller_waiting_for_its_answer_shares_what_another_pulls_out_of_it_meanwhile() {
    // A pulls out of C, which runs its own code (no call): A waits for
    // its answer. B pulls out of A meanwhile: A, waiting, shares it (two
    // processes pulling out of each other would wait for each other
    // otherwise, #1450).
    let c = Source::new();
    let theirs = c.value("CreateEventW", &[0, 1, 0, 0]);
    let a = Source::new();
    let event = a.value("CreateEventW", &[0, 1, 0, 0]);
    let c_pid = c.pid;
    let a_has_c = a.run(move |p| p.open_process(PROCESS_DUP_HANDLE, c_pid));
    a.start(move |p| p.pull(a_has_c, theirs, 0, SAME_ACCESS).unwrap_or(0));
    until_asked(c_pid);
    let (mut b, b_has_a) = puller_of(&a);
    let started = Instant::now();
    let copy = b.pull(b_has_a, event, 0, SAME_ACCESS).expect("pulled out of a process waiting for its own pull");
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(crate::win32::remote::asked_of(c_pid), 1, "A still waits for C");
    // C makes a call: it answers A.
    c.value("GetCurrentProcessId", &[]);
    let a_copy = a.result();
    assert_ne!(a_copy, 0, "A's pull out of C");
    assert_ne!(b.value("SetEvent", &[copy]), 0);
    assert_eq!(a.run(move |p| p.wait(event, 0)), 0, "B's copy is A's event");
    assert_ne!(a.run(move |p| p.value("SetEvent", &[a_copy])), 0);
    assert_eq!(c.run(move |p| p.wait(theirs, 0)), 0, "A's copy is C's event");
    end(&b);
}

#[test]
fn a_pull_out_of_a_process_running_its_own_code_is_answered_at_its_next_call() {
    // What the puller of #1471's runs did: its own pull answered, it ran
    // its own code (no call) when the source asked it. The ask waits, and
    // its next call answers it.
    let source = Source::new();
    let (mut puller, _) = puller_of(&source);
    let mine = puller.value("CreateEventW", &[0, 1, 0, 0]);
    let puller_pid = puller.pid();
    let theirs = source.run(move |p| p.open_process(PROCESS_DUP_HANDLE, puller_pid));
    source.start(move |p| p.pull(theirs, mine, 0, SAME_ACCESS).unwrap_or(0));
    until_asked(puller_pid);
    assert_eq!(crate::win32::remote::asked_of(puller_pid), 1, "no call, no answer");
    let started = Instant::now();
    puller.value("GetCurrentProcessId", &[]);
    assert_eq!(crate::win32::remote::asked_of(puller_pid), 0, "answered at its next call");
    let their_copy = source.result();
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_ne!(their_copy, 0);
    assert_ne!(source.run(move |p| p.value("SetEvent", &[their_copy])), 0);
    assert_eq!(puller.wait(mine, 0), 0);
    end(&puller);
}

#[test]
fn a_pull_out_of_a_process_that_ends_before_it_answers_fails_with_access_denied() {
    // The source runs its own code (no call) and ends meanwhile.
    let source = Source::new();
    let event = source.value("CreateEventW", &[0, 1, 0, 0]);
    let (mut puller, process) = puller_of(&source);
    let pid = source.pid;
    source.start(move |_| {
        ::std::thread::sleep(Duration::from_millis(200));
        crate::win32::remote::close(pid);
        kobj::end(pid, 0);
        0
    });
    let started = Instant::now();
    assert_eq!(puller.pull(process, event, 0, SAME_ACCESS), Err(5));
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(source.result(), 0);
    end(&puller);
}

#[test]
fn a_pull_never_shared_has_the_access_of_a_push_and_close_source_closes_the_sources_handle() {
    // As `testdata/xproc1380-windows.txt`'s event lines: a reduced mask,
    // nothing for 0 and MAXIMUM_ALLOWED, every right asked for.
    let source = Source::new();
    let (mut puller, process) = puller_of(&source);
    // (What the source sleeps on meanwhile.)
    let stop = source.value("CreateEventW", &[0, 0, 0, 0]);
    for (access, granted) in [(0x0010_0000u32, 0x0010_0000u32), (0, 0), (0x0200_0000, 0), (0x001F_0003, 0x001F_0003)] {
        let event = source.value("CreateEventW", &[0, 1, 1, 0]);
        source.start_wait(stop);
        let copy = puller.pull(process, event, access, 0).expect("pulled");
        assert_eq!(puller.granted(copy), granted, "asked for {access:#x}");
        let set = puller.call("SetEvent", &[copy]);
        assert_eq!(set.0 != 0, granted & 2 != 0, "SetEvent with {granted:#x}: {set:?}");
        let wake = puller.pull(process, stop, 0, SAME_ACCESS).expect("pulled");
        assert_ne!(puller.value("SetEvent", &[wake]), 0);
        assert_eq!(source.result(), 0);
        puller.value("CloseHandle", &[wake]);
        puller.value("CloseHandle", &[copy]);
        source.value("CloseHandle", &[event]);
    }
    let event = source.value("CreateEventW", &[0, 1, 0, 0]);
    source.start_wait(event);
    let copy = puller.pull(process, event, 0, SAME_ACCESS | CLOSE_SOURCE).expect("pulled");
    assert_eq!(puller.granted(copy), 0x001F_0003);
    // The source's wait holds the object; the handle is gone at its next
    // call.
    assert_ne!(puller.value("SetEvent", &[copy]), 0);
    assert_eq!(source.result(), 0);
    let info = source.run(move |p| p.call("GetHandleInformation", &[event, u64::from(SCRATCH)]).1 as u64);
    assert_eq!(info, 6, "the source's handle is closed");
    end(&puller);
}

/// #1465: the source's one thread waits INFINITE on its own `create`d
/// object, never shared, while the puller holds PROCESS_DUP_HANDLE to its
/// process; the puller pulls it and, later, `set`s it. The wait goes on
/// through the pull and ends at the set, not before (#274/#281's "nothing
/// else can run" answer ended it at once; gone since #1468).
/// What the source's wait gave, and the puller with its copy.
fn endless_wait_through_a_pull(create: &'static str, args: &'static [u64], set: impl FnOnce(&mut Proc, u64)) -> (u64, Proc, u64) {
    let source = Source::new();
    let held = source.value(create, args);
    let (mut puller, process) = puller_of(&source);
    source.start_endless(held);
    assert!(source.still_waiting(), "{create}: it ended before anything was pulled or set");
    let copy = puller.pull(process, held, 0, SAME_ACCESS).expect("pulled");
    assert!(source.still_waiting(), "{create}: it ended with the pull, nothing set");
    set(&mut puller, copy);
    let started = Instant::now();
    let result = source.result();
    assert!(started.elapsed() < Duration::from_secs(5), "{create}: not woken by the set");
    (result, puller, copy)
}

#[test]
fn a_lone_threads_endless_wait_on_its_own_event_goes_on_through_a_pull_until_the_puller_sets_it() {
    let (result, mut puller, copy) = endless_wait_through_a_pull("CreateEventW", &[0, 0, 0, 0], |p, copy| {
        assert_ne!(p.value("SetEvent", &[copy]), 0);
    });
    assert_eq!(result, 0);
    assert_eq!(puller.wait(copy, 0), WAIT_TIMEOUT, "auto-reset: the source's wait took it");
    end(&puller);
}

#[test]
fn a_lone_threads_endless_wait_on_its_own_semaphore_goes_on_through_a_pull_until_the_puller_releases_it() {
    let (result, mut puller, copy) = endless_wait_through_a_pull("CreateSemaphoreW", &[0, 0, 10, 0], |p, copy| {
        assert_ne!(p.value("ReleaseSemaphore", &[copy, 1, 0]), 0);
    });
    assert_eq!(result, 0);
    assert_eq!(puller.wait(copy, 0), WAIT_TIMEOUT, "the source's wait took the count");
    end(&puller);
}

#[test]
fn a_lone_threads_endless_wait_on_its_own_unset_timer_goes_on_through_a_pull_until_the_pullers_setting_is_due() {
    // (Manual-reset, never set by the source.)
    let (result, mut puller, copy) = endless_wait_through_a_pull("CreateWaitableTimerW", &[0, 1, 0], |p, copy| {
        assert_ne!(p.set_timer(copy, 50), 0);
    });
    assert_eq!(result, 0);
    assert_eq!(puller.wait(copy, 0), 0, "manual-reset: still signalled");
    end(&puller);
}

#[test]
fn a_lone_threads_endless_wait_goes_on_until_a_process_that_opens_it_only_later_pulls_and_sets_it() {
    // #1468: when the wait begins no other process can pull the event (one
    // holds a handle without PROCESS_DUP_HANDLE: PROCESS_QUERY_LIMITED_
    // INFORMATION and SYNCHRONIZE). It waits anyway, as on Windows (it got
    // WAIT_OBJECT_0 at once, #274/#281's rule); the puller calls
    // OpenProcess only afterwards, pulls the event and sets it: the wait
    // ends at the set.
    let source = Source::new();
    let event = source.value("CreateEventW", &[0, 0, 0, 0]);
    let mut other = Proc::new();
    other.open_process(0x0010_1000, source.pid);
    source.start_endless(event);
    assert!(source.still_waiting(), "it ended with nothing set and no puller");
    let (mut puller, process) = puller_of(&source);
    let copy = puller.pull(process, event, 0, SAME_ACCESS).expect("pulled");
    assert!(source.still_waiting(), "it ended with the pull, nothing set");
    assert_ne!(puller.value("SetEvent", &[copy]), 0);
    let started = Instant::now();
    assert_eq!(source.result(), 0, "WAIT_OBJECT_0");
    assert!(started.elapsed() < Duration::from_secs(5), "not woken by the set");
    assert_eq!(puller.wait(copy, 0), WAIT_TIMEOUT, "auto-reset: the source's wait took it");
    end(&puller);
    end(&other);
}

/// Round pull1450's line of `kind` out of a source in `state` ("sleeping":
/// asleep in a wait; "suspended": that, its thread suspended; "exited").
fn line(kind: &str, state: &str) -> String {
    let source = Source::new();
    let held = match kind {
        "event" => source.value("CreateEventW", &[0, 0, 0, 0]),
        "mutex" => source.value("CreateMutexW", &[0, 1, 0]),
        "semaphore" => source.value("CreateSemaphoreW", &[0, 0, 10, 0]),
        "timer" => source.value("CreateWaitableTimerW", &[0, 1, 0]),
        "process" => source.run(|p| {
            p.m.write_bytes(OUT, &[0; 8]).unwrap();
            p.call("DuplicateHandle", &[u64::MAX, u64::MAX, u64::MAX, u64::from(OUT), 0, 0, u64::from(SAME_ACCESS)]);
            p.m.read_u64(OUT).unwrap()
        }),
        _ => unreachable!(),
    };
    // What ends its wait: an event of its own, never shared either.
    let release = source.value("CreateEventW", &[0, 0, 0, 0]);
    let (mut puller, process) = puller_of(&source);
    let mut out = format!("{kind} | pull from {state}:");
    match state {
        "exited" => {
            let pid = source.pid;
            source.run(move |_| {
                crate::win32::remote::close(pid);
                kobj::end(pid, 0);
                0
            });
            // (The probe's handle from CreateProcess has every right.)
            let every = puller.open_process(0x001F_FFFF, pid);
            out += &format!(" ended 0x{:X};", puller.wait(every, 0));
        }
        _ => {
            source.start_wait(release);
            if state == "suspended" {
                // (SuspendThread on its only thread.)
                out += &format!(" suspended {};", crate::kernel::suspend::suspend(source.thread).unwrap());
            }
        }
    }
    match puller.pull(process, held, 0, SAME_ACCESS) {
        Ok(copy) => out += &format!(" dup ok; granted 0x{:08X}", puller.granted(copy)),
        Err(error) => out += &format!(" dup err {error}"),
    }
    if state != "exited" {
        let wake = puller.pull(process, release, 0, SAME_ACCESS).expect("pulled");
        assert_ne!(puller.value("SetEvent", &[wake]), 0);
        if state == "suspended" {
            crate::kernel::suspend::resume(source.thread);
            kobj::wake(source.pid, kobj::KEY_THREAD | u64::from(source.thread));
        }
        assert_eq!(source.result(), 0);
    }
    end(&puller);
    out
}

#[test]
fn pulls_out_of_a_process_asleep_suspended_or_ended_go_as_on_windows() {
    let mut ours = Vec::new();
    for kind in ["event", "mutex", "semaphore", "timer", "process"] {
        for state in ["sleeping", "suspended", "exited"] {
            ours.push(line(kind, state));
        }
    }
    let windows: Vec<&str> = WINDOWS.lines().collect();
    let differ: Vec<String> = ours.iter().zip(&windows).filter(|(o, w)| o != *w).map(|(o, w)| format!("\n ours: {o}\n Windows: {w}")).collect();
    assert!(differ.is_empty(), "{} lines differ:{}", differ.len(), differ.concat());
    assert_eq!(ours.len(), windows.len());
}
