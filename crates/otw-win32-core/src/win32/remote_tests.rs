//! A process answers what another asks of its memory whatever its
//! threads do (#1528): asleep for good in a wait on an event, in Sleep,
//! in GetMessage with no message, suspended in a wait, created suspended
//! and not yet run. On Windows the kernel does the work, and the target's
//! state does not matter; here the target does it, and each of its waits
//! serves what was asked before it sleeps. Asked, it is woken: the
//! answers come at once, not after `remote::PATIENCE`, and the waits go
//! on as they were (none ends early because a request was served).
//!
//! Each target runs on a host thread of its own (`Target`), doing the
//! jobs the test hands it; the test's thread is the asking process.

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

const OUT: u32 = 0x2000;
const BUFFER: u32 = 0x3000;
const INFINITE: u64 = 0xFFFF_FFFF;
const WAIT_TIMEOUT: u64 = 0x102;
const ERROR_PARTIAL_COPY: u32 = 299;
/// PROCESS_VM_OPERATION, VM_READ, VM_WRITE, DUP_HANDLE, QUERY_INFORMATION.
const ASKER_RIGHTS: u64 = 0x8 | 0x10 | 0x20 | 0x40 | 0x400;
const WM_USER: u64 = 0x400;
/// How long one answer may take: "at once" (the old answer was the 10 s
/// limit), with room for a loaded test host.
const AT_ONCE: Duration = Duration::from_millis(1500);
/// How long a test waits for a target's job before it fails.
const PATIENCE: Duration = Duration::from_secs(20);

/// A 64-bit process of the harness: its state and memory, its one thread.
struct Proc {
    ctx: ApiContext,
    m: Views,
    /// A 64-bit process (else a 32-bit one).
    wide: bool,
}

impl Proc {
    /// A new process (`suspended`: created suspended, not yet run), which
    /// can be asked (`remote::open`) unless it is to start (`starting`).
    fn new(suspended: bool) -> Proc {
        Proc::of(suspended, true)
    }

    /// `new`, 64-bit (`wide`) or 32-bit.
    fn of(suspended: bool, wide: bool) -> Proc {
        let ctx = ApiContext::default();
        let pid = kobj::with(|k| k.new_pid(0, suspended));
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = wide;
            // (A 32-bit NT program: its ReadProcessMemory and kin are
            // NTDLL's, not Windows 95's.)
            shared.needs_nt = !wide;
            shared.pid = pid;
        }
        let mut m = Views::new(if wide { 8 } else { 4 });
        m.thread = crate::win32::tid::new_thread(pid);
        if !suspended {
            crate::win32::remote::open(pid);
        }
        Proc { ctx, m, wide }
    }

    fn pid(&self) -> u32 {
        self.ctx.shared.borrow().pid
    }

    /// `dll`'s `name`: its value and the last error.
    fn call_in(&mut self, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
        self.ctx.shared.borrow_mut().last_error = 0;
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &Args::from_wide(args, self.wide), 0).unwrap_or_else(|| panic!("{name}"));
        (outcome.wide.unwrap_or(u64::from(outcome.value)), self.ctx.shared.borrow().last_error)
    }

    /// KERNEL32's `name`: its value and the last error.
    fn call(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.call_in("kernel32.dll", name, args)
    }

    fn value(&mut self, name: &str, args: &[u64]) -> u64 {
        self.call(name, args).0
    }

    /// Committed read-write memory of its own holding `bytes`.
    fn alloc_with(&mut self, bytes: &[u8]) -> u64 {
        let at = self.value("VirtualAlloc", &[0, 0x1000, 0x3000, 4]);
        assert_ne!(at, 0);
        self.m.write_bytes(at as u32, bytes).unwrap();
        at
    }

    fn read_own(&mut self, at: u64, len: usize) -> Vec<u8> {
        self.m.read_bytes(at as u32, len).unwrap()
    }

    /// ReadProcessMemory of `len` bytes at `at` in `process`.
    fn read(&mut self, process: u64, at: u64, len: u32) -> Result<Vec<u8>, u32> {
        self.m.write_bytes(OUT, &[0; 8]).unwrap();
        match self.call("ReadProcessMemory", &[process, at, u64::from(BUFFER), u64::from(len), u64::from(OUT)]) {
            (0, error) => Err(error),
            _ => {
                assert_eq!(self.m.read_u64(OUT), Some(u64::from(len)), "the count read");
                Ok(self.m.read_bytes(BUFFER, len as usize).unwrap())
            }
        }
    }

    /// WriteProcessMemory of `bytes` at `at` in `process`.
    fn write(&mut self, process: u64, at: u64, bytes: &[u8]) -> Result<(), u32> {
        self.m.write_bytes(BUFFER, bytes).unwrap();
        self.m.write_bytes(OUT, &[0; 8]).unwrap();
        match self.call("WriteProcessMemory", &[process, at, u64::from(BUFFER), bytes.len() as u64, u64::from(OUT)]) {
            (0, error) => Err(error),
            _ => {
                assert_eq!(self.m.read_u64(OUT), Some(bytes.len() as u64), "the count written");
                Ok(())
            }
        }
    }

    /// VirtualQueryEx at `at` in `process`: base, state and protection.
    fn query(&mut self, process: u64, at: u64) -> (u64, u32, u32) {
        self.m.write_bytes(BUFFER, &[0; 48]).unwrap();
        let written = self.value("VirtualQueryEx", &[process, at, u64::from(BUFFER), 48]);
        assert_eq!(written, 48, "VirtualQueryEx's MEMORY_BASIC_INFORMATION");
        let base = self.m.read_u64(BUFFER).unwrap();
        (base, self.m.read_u32(BUFFER + 32).unwrap(), self.m.read_u32(BUFFER + 36).unwrap())
    }

    /// GetMappedFileNameW at `at` in `process`: its value and last error.
    fn mapped_name(&mut self, process: u64, at: u64) -> (u64, u32) {
        self.call("K32GetMappedFileNameW", &[process, at, u64::from(BUFFER), 260])
    }

    /// DuplicateHandle of `handle` out of `process` into this one.
    fn pull(&mut self, process: u64, handle: u64) -> u64 {
        self.m.write_bytes(OUT, &[0; 8]).unwrap();
        let (done, error) = self.call("DuplicateHandle", &[process, handle, u64::MAX, u64::from(OUT), 0, 0, 2]);
        assert_ne!(done, 0, "DuplicateHandle: error {error}");
        self.m.read_u64(OUT).unwrap()
    }
}

type Job = Box<dyn FnOnce(&mut Proc) -> u64 + Send>;

/// A process on a host thread of its own, doing the jobs it is handed in
/// turn; it ends (`remote::close`, its handles closed) when dropped.
struct Target {
    jobs: Option<Sender<Job>>,
    done: Receiver<u64>,
    pid: u32,
    thread: u32,
    host: Option<::std::thread::JoinHandle<()>>,
}

impl Target {
    fn new() -> Target {
        Target::made(false)
    }

    fn made(suspended: bool) -> Target {
        Target::of(suspended, true)
    }

    /// A process created suspended or not, 64-bit (`wide`) or 32-bit.
    fn of(suspended: bool, wide: bool) -> Target {
        let (jobs, take) = channel::<Job>();
        let (give, done) = channel();
        let (ids, said) = channel();
        let host = ::std::thread::spawn(move || {
            let mut p = Proc::of(suspended, wide);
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
        Target { jobs: Some(jobs), done, pid, thread, host: Some(host) }
    }

    fn start(&self, job: impl FnOnce(&mut Proc) -> u64 + Send + 'static) {
        self.jobs.as_ref().unwrap().send(Box::new(job)).unwrap();
    }

    fn result(&self) -> u64 {
        self.done.recv_timeout(PATIENCE).expect("the target's job ended")
    }

    fn run(&self, job: impl FnOnce(&mut Proc) -> u64 + Send + 'static) -> u64 {
        self.start(job);
        self.result()
    }

    /// Whether the job handed before is still under way a while from now.
    fn still_waiting(&self) -> bool {
        self.done.recv_timeout(Duration::from_millis(300)).is_err()
    }

    /// Committed memory there holding `bytes`: its address.
    fn alloc_with(&self, bytes: &'static [u8]) -> u64 {
        self.run(move |p| p.alloc_with(bytes))
    }

    /// Its own 8 bytes at `at`, as a number.
    fn own_word(&self, at: u64) -> u64 {
        self.run(move |p| u64::from_le_bytes(p.read_own(at, 8).try_into().unwrap()))
    }

    /// Start a job, and let it fall asleep in what it does.
    fn start_asleep(&self, job: impl FnOnce(&mut Proc) -> u64 + Send + 'static) {
        self.start(job);
        ::std::thread::sleep(Duration::from_millis(150));
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        self.jobs.take();
        if let Some(host) = self.host.take() {
            let _ = host.join();
        }
    }
}

/// The asking process, with a handle to `target` that reads, writes,
/// queries and duplicates.
fn asker_of(target: &Target) -> (Proc, u64) {
    let mut asker = Proc::new(false);
    let process = asker.value("OpenProcess", &[ASKER_RIGHTS, 0, u64::from(target.pid)]);
    assert_ne!(process, 0);
    (asker, process)
}

fn end(p: &Proc) {
    let pid = p.pid();
    crate::win32::remote::close(pid);
    kobj::with(|k| k.close_all(pid));
}

/// Time `f`, asserting it answered at once.
fn at_once<R>(what: &str, f: impl FnOnce() -> R) -> R {
    let started = Instant::now();
    let result = f();
    assert!(started.elapsed() < AT_ONCE, "{what} took {:?}: the target did not answer while it waited", started.elapsed());
    result
}

/// Read, write, read back, query and name the target's memory at `at`
/// (holding `before`), each answered at once; `name`: what the target
/// says of the address itself.
fn ask_everything(asker: &mut Proc, process: u64, at: u64, before: &[u8], after: &[u8], name: (u64, u32)) {
    assert_eq!(at_once("ReadProcessMemory", || asker.read(process, at, before.len() as u32)), Ok(before.to_vec()));
    assert_eq!(at_once("WriteProcessMemory", || asker.write(process, at, after)), Ok(()));
    assert_eq!(at_once("ReadProcessMemory", || asker.read(process, at, after.len() as u32)), Ok(after.to_vec()));
    // MEM_COMMIT, PAGE_READWRITE, from the allocation's start.
    assert_eq!(at_once("VirtualQueryEx", || asker.query(process, at + 0x10)), (at, 0x1000, 4));
    assert_eq!(at_once("GetMappedFileNameW", || asker.mapped_name(process, at)), name);
}

#[test]
fn a_process_waiting_for_good_on_an_event_answers_reads_writes_queries_and_mapped_names_at_once() {
    let target = Target::new();
    let event = target.run(|p| p.value("CreateEventW", &[0, 0, 0, 0]));
    let at = target.alloc_with(b"before!!");
    // (What it says of its own private memory: the asker must get the same.)
    let name = target.run(move |p| {
        let (value, error) = p.mapped_name(u64::MAX, at);
        value << 32 | u64::from(error)
    });
    let name = (name >> 32, name as u32);
    target.start_asleep(move |p| p.value("WaitForSingleObject", &[event, INFINITE]));
    let (mut asker, process) = asker_of(&target);
    ask_everything(&mut asker, process, at, b"before!!", b"written!", name);
    // The wait goes on: a request served ends no wait.
    assert!(target.still_waiting(), "the wait ended because requests were served");
    // Set: the wait ends as it would have, and the target sees the bytes.
    let set = asker.pull(process, event);
    assert_ne!(asker.value("SetEvent", &[set]), 0);
    assert_eq!(target.result(), 0, "WAIT_OBJECT_0");
    assert_eq!(target.own_word(at), u64::from_le_bytes(*b"written!"));
    end(&asker);
}

#[test]
fn a_process_in_sleep_answers_at_once_and_sleeps_its_whole_time() {
    let target = Target::new();
    let at = target.alloc_with(b"sleeping");
    target.start_asleep(|p| {
        let started = Instant::now();
        p.value("Sleep", &[1500]);
        started.elapsed().as_millis() as u64
    });
    let (mut asker, process) = asker_of(&target);
    let asked = Instant::now();
    assert_eq!(at_once("ReadProcessMemory", || asker.read(process, at, 8)), Ok(b"sleeping".to_vec()));
    assert_eq!(at_once("WriteProcessMemory", || asker.write(process, at, b"was told")), Ok(()));
    assert_eq!(at_once("VirtualQueryEx", || asker.query(process, at)), (at, 0x1000, 4));
    assert!(asked.elapsed() < Duration::from_millis(1000), "the sleeping target answered within its sleep");
    let slept = target.result();
    assert!(slept >= 1500, "Sleep(1500) returned after {slept} ms: a request ended it early");
    assert_eq!(target.own_word(at), u64::from_le_bytes(*b"was told"));
    end(&asker);
}

#[test]
fn a_timed_wait_served_meanwhile_still_times_out_at_its_time() {
    let target = Target::new();
    let event = target.run(|p| p.value("CreateEventW", &[0, 0, 0, 0]));
    let at = target.alloc_with(b"timeout!");
    target.start_asleep(move |p| {
        let started = Instant::now();
        let value = p.value("WaitForSingleObject", &[event, 1000]);
        value << 32 | started.elapsed().as_millis() as u64
    });
    let (mut asker, process) = asker_of(&target);
    for _ in 0..5 {
        assert_eq!(at_once("ReadProcessMemory", || asker.read(process, at, 8)), Ok(b"timeout!".to_vec()));
    }
    let outcome = target.result();
    assert_eq!(outcome >> 32, WAIT_TIMEOUT);
    assert!(outcome as u32 >= 1000, "the wait of 1000 ms ended after {} ms", outcome as u32);
    end(&asker);
}

#[test]
fn a_process_in_get_message_with_no_message_answers_at_once_and_still_gets_its_message() {
    let target = Target::new();
    let at = target.alloc_with(b"no mail!");
    const MSG: u64 = 0x4000;
    target.start_asleep(move |p| {
        let got = p.call_in("user32.dll", "GetMessageW", &[MSG, 0, 0, 0]).0;
        let message = p.m.read_u32(MSG as u32 + 8).unwrap();
        got << 32 | u64::from(message)
    });
    let (mut asker, process) = asker_of(&target);
    assert_eq!(at_once("ReadProcessMemory", || asker.read(process, at, 8)), Ok(b"no mail!".to_vec()));
    assert_eq!(at_once("WriteProcessMemory", || asker.write(process, at, b"has mail")), Ok(()));
    assert_eq!(at_once("VirtualQueryEx", || asker.query(process, at)), (at, 0x1000, 4));
    assert!(target.still_waiting(), "GetMessage returned because requests were served");
    assert_ne!(asker.call_in("user32.dll", "PostThreadMessageW", &[u64::from(target.thread), WM_USER, 0, 0]).0, 0);
    assert_eq!(target.result(), 1 << 32 | WM_USER, "GetMessage took the message posted");
    assert_eq!(target.own_word(at), u64::from_le_bytes(*b"has mail"));
    end(&asker);
}

#[test]
fn a_process_whose_thread_is_suspended_in_its_wait_answers_at_once() {
    let target = Target::new();
    let event = target.run(|p| p.value("CreateEventW", &[0, 0, 0, 0]));
    let at = target.alloc_with(b"suspend!");
    target.start_asleep(move |p| p.value("WaitForSingleObject", &[event, INFINITE]));
    // (SuspendThread on its only thread.)
    assert_eq!(crate::kernel::suspend::suspend(target.thread), Some(0));
    kobj::wake(target.pid, kobj::KEY_THREAD | u64::from(target.thread));
    let (mut asker, process) = asker_of(&target);
    assert_eq!(at_once("ReadProcessMemory", || asker.read(process, at, 8)), Ok(b"suspend!".to_vec()));
    assert_eq!(at_once("WriteProcessMemory", || asker.write(process, at, b"resumed!")), Ok(()));
    assert_eq!(at_once("VirtualQueryEx", || asker.query(process, at)), (at, 0x1000, 4));
    // Set while it is suspended: it takes it only once resumed.
    let set = asker.pull(process, event);
    assert_ne!(asker.value("SetEvent", &[set]), 0);
    assert!(target.still_waiting(), "a suspended thread's wait ended");
    crate::kernel::suspend::resume(target.thread);
    kobj::wake(target.pid, kobj::KEY_THREAD | u64::from(target.thread));
    assert_eq!(target.result(), 0, "WAIT_OBJECT_0 once resumed");
    assert_eq!(target.own_word(at), u64::from_le_bytes(*b"resumed!"));
    end(&asker);
}

#[test]
fn a_process_created_suspended_answers_before_it_runs_and_runs_with_what_was_written() {
    let target = Target::made(true);
    // Its memory, as loaded; then it waits to be resumed, not yet run.
    let at = target.alloc_with(b"unborn!!");
    target.start(|p| u64::from(SystemCalls::starting(&p.ctx, &mut p.m).is_some()));
    let (mut asker, process) = asker_of(&target);
    let started = Instant::now();
    while !crate::win32::remote::serving(target.pid) {
        assert!(started.elapsed() < PATIENCE, "the suspended process came to be asked");
        ::std::thread::yield_now();
    }
    assert_eq!(at_once("ReadProcessMemory", || asker.read(process, at, 8)), Ok(b"unborn!!".to_vec()));
    assert_eq!(at_once("WriteProcessMemory", || asker.write(process, at, b"patched!")), Ok(()));
    assert_eq!(at_once("VirtualQueryEx", || asker.query(process, at)), (at, 0x1000, 4));
    assert!(target.still_waiting(), "it ran before it was resumed");
    // Resumed: it runs, and its memory holds what the asker wrote.
    kobj::with(|k| k.processes.get_mut(&target.pid).unwrap().suspended = false);
    kobj::notify();
    assert_eq!(target.result(), 0, "it was not ended meanwhile");
    assert_eq!(target.own_word(at), u64::from_le_bytes(*b"patched!"));
    end(&asker);
}

#[test]
fn many_requests_in_a_row_to_a_waiting_process_are_each_answered_at_once() {
    let target = Target::new();
    let event = target.run(|p| p.value("CreateEventW", &[0, 0, 0, 0]));
    let at = target.alloc_with(&[0; 8]);
    target.start_asleep(move |p| p.value("WaitForSingleObject", &[event, INFINITE]));
    let (mut asker, process) = asker_of(&target);
    let started = Instant::now();
    for round in 0..200u64 {
        let bytes = round.to_le_bytes();
        assert_eq!(asker.write(process, at, &bytes), Ok(()), "round {round}");
        assert_eq!(asker.read(process, at, 8), Ok(bytes.to_vec()), "round {round}");
    }
    assert!(started.elapsed() < Duration::from_secs(5), "400 requests took {:?}", started.elapsed());
    assert!(target.still_waiting());
    let set = asker.pull(process, event);
    assert_ne!(asker.value("SetEvent", &[set]), 0);
    assert_eq!(target.result(), 0);
    assert_eq!(target.own_word(at), 199);
    end(&asker);
}

#[test]
fn a_request_racing_the_targets_wake_up_is_answered_and_the_wait_ends_once() {
    let target = Target::new();
    let event = target.run(|p| p.value("CreateEventW", &[0, 0, 0, 0]));
    let at = target.alloc_with(&[0; 8]);
    let (mut asker, process) = asker_of(&target);
    // A third process sets the event while the asker asks: the target
    // wakes as the requests come.
    // (Duplicated out of the target as it waits: a share it serves there.)
    let setter = Target::new();
    let target_pid = target.pid;
    target.start_asleep(move |p| p.value("WaitForSingleObject", &[event, INFINITE]));
    let set = setter.run(move |p| {
        let process = p.value("OpenProcess", &[ASKER_RIGHTS, 0, u64::from(target_pid)]);
        p.pull(process, event)
    });
    assert_ne!(setter.run(move |p| p.value("SetEvent", &[set])), 0);
    assert_eq!(target.result(), 0);
    for round in 1..=20u64 {
        // Woken, it goes on with its calls (a Sleep, as a program's next
        // call): a request that came as it woke is served there, if not
        // by the wait.
        target.start(move |p| {
            let woke = p.value("WaitForSingleObject", &[event, INFINITE]);
            p.value("Sleep", &[100]);
            woke
        });
        setter.start(move |p| {
            ::std::thread::sleep(Duration::from_millis(round % 4));
            p.value("SetEvent", &[set])
        });
        let bytes = round.to_le_bytes();
        assert_eq!(at_once("WriteProcessMemory", || asker.write(process, at, &bytes)), Ok(()), "round {round}");
        assert_eq!(at_once("ReadProcessMemory", || asker.read(process, at, 8)), Ok(bytes.to_vec()), "round {round}");
        assert_ne!(setter.result(), 0, "round {round}: SetEvent");
        assert_eq!(target.result(), 0, "round {round}: WAIT_OBJECT_0");
        assert_eq!(target.own_word(at), round, "round {round}: what was written");
        // Auto-reset: the one wait took the one set.
        assert_eq!(target.run(move |p| p.value("WaitForSingleObject", &[event, 0])), WAIT_TIMEOUT, "round {round}");
    }
    end(&asker);
}

#[test]
fn a_thread_its_runner_holds_suspended_serves_through_serve_requests_and_keeps_its_last_error() {
    // As the runners' holds do (a thread suspended in its own code on a
    // CPU of its own, or created suspended): `serve_requests` with the
    // lock, and a short sleep, until let go.
    let target = Target::new();
    let at = target.alloc_with(b"held....");
    let go = ::std::sync::Arc::new(::std::sync::atomic::AtomicBool::new(false));
    let let_go = go.clone();
    target.start(move |p| {
        p.ctx.shared.borrow_mut().last_error = 1234;
        while !let_go.load(::std::sync::atomic::Ordering::SeqCst) {
            SystemCalls::serve_requests(&p.ctx, &mut p.m);
            ::std::thread::sleep(Duration::from_millis(1));
        }
        u64::from(p.ctx.shared.borrow().last_error)
    });
    let (mut asker, process) = asker_of(&target);
    assert_eq!(at_once("ReadProcessMemory", || asker.read(process, at, 8)), Ok(b"held....".to_vec()));
    assert_eq!(at_once("WriteProcessMemory", || asker.write(process, at, b"let go!!")), Ok(()));
    // A VirtualAllocEx that fails there (no such type of allocation):
    // its error is the asker's, not the held thread's.
    let (allocated, error) = at_once("VirtualAllocEx", || asker.call("VirtualAllocEx", &[process, 0, 0x1000, 0x1234_0000, 4]));
    assert_eq!(allocated, 0);
    assert_ne!(error, 0);
    go.store(true, ::std::sync::atomic::Ordering::SeqCst);
    assert_eq!(target.result(), 1234, "the held thread's last error");
    assert_eq!(target.own_word(at), u64::from_le_bytes(*b"let go!!"));
    end(&asker);
}

#[test]
fn a_process_that_ended_is_given_up_on_at_once_with_error_partial_copy() {
    let target = Target::new();
    let at = target.alloc_with(b"gone....");
    let (mut asker, process) = asker_of(&target);
    let pid = target.pid;
    drop(target);
    kobj::end(pid, 0);
    assert_eq!(at_once("ReadProcessMemory", || asker.read(process, at, 8)), Err(ERROR_PARTIAL_COPY));
    assert_eq!(at_once("WriteProcessMemory", || asker.write(process, at, b"too late")), Err(ERROR_PARTIAL_COPY));
    end(&asker);
}

// ── #1533: a thread waiting for an answer, the C runtime's reads, a
// process not yet started ──

/// What `target` says itself of its own address `at`
/// (GetMappedFileNameW): the asker must be told the same.
fn own_mapped_name(target: &Target, at: u64) -> (u64, u32) {
    let name = target.run(move |p| {
        let (value, error) = p.mapped_name(u64::MAX, at);
        value << 32 | u64::from(error)
    });
    (name >> 32, name as u32)
}

/// A process whose one thread waits in its own ReadProcessMemory of a
/// third that does not answer yet (`waiting_on`, between its calls) is
/// read, written and asked of by another meanwhile, at once: the wait for
/// an answer serves every request, not only shares (#1533). Then the
/// third answers, and its read ends with what it read.
fn a_process_waiting_for_an_answer_serves_every_request(wide: bool) {
    let target = Target::of(false, wide);
    let waiting_on = Target::of(false, wide);
    let at = target.alloc_with(b"asking..");
    let theirs = waiting_on.alloc_with(b"answer!!");
    let name = own_mapped_name(&target, at);
    let event = target.run(|p| p.value("CreateEventW", &[0, 0, 0, 0]));
    let third = waiting_on.pid;
    target.start(move |p| {
        let process = p.value("OpenProcess", &[ASKER_RIGHTS, 0, u64::from(third)]);
        u64::from_le_bytes(p.read(process, theirs, 8).expect("the third's answer").try_into().unwrap())
    });
    // (Its request is posted: it waits in its ReadProcessMemory now, and
    // the third, between its calls, does not answer it yet.)
    let started = Instant::now();
    while crate::win32::remote::asked_of(third) == 0 {
        assert!(started.elapsed() < PATIENCE, "the target asked the third");
        ::std::thread::yield_now();
    }
    let mut asker = Proc::of(false, wide);
    let process = asker.value("OpenProcess", &[ASKER_RIGHTS, 0, u64::from(target.pid)]);
    assert_ne!(process, 0);
    assert_eq!(at_once("ReadProcessMemory", || asker.read(process, at, 8)), Ok(b"asking..".to_vec()));
    assert_eq!(at_once("WriteProcessMemory", || asker.write(process, at, b"written!")), Ok(()));
    assert_eq!(at_once("ReadProcessMemory", || asker.read(process, at, 8)), Ok(b"written!".to_vec()));
    assert_eq!(at_once("GetMappedFileNameW", || asker.mapped_name(process, at)), name);
    let allocated = at_once("VirtualAllocEx", || asker.value("VirtualAllocEx", &[process, 0, 0x1000, 0x3000, 4]));
    assert_ne!(allocated, 0, "VirtualAllocEx there");
    if wide {
        assert_eq!(at_once("VirtualQueryEx", || asker.query(process, at + 0x10)), (at, 0x1000, 4));
        let set = at_once("DuplicateHandle", || asker.pull(process, event));
        assert_ne!(asker.value("SetEvent", &[set]), 0);
    }
    assert!(target.still_waiting(), "its ReadProcessMemory ended before the third answered");
    // The third's next call answers; the target's read ends with it.
    waiting_on.run(|p| p.value("GetCurrentProcessId", &[]));
    assert_eq!(target.result(), u64::from_le_bytes(*b"answer!!"));
    assert_eq!(target.own_word(at), u64::from_le_bytes(*b"written!"));
    if wide {
        assert_eq!(target.run(move |p| p.value("WaitForSingleObject", &[event, 0])), 0, "the event the asker set");
    }
    end(&asker);
}

#[test]
fn a_64_bit_process_waiting_for_another_s_answer_serves_every_request_meanwhile() {
    a_process_waiting_for_an_answer_serves_every_request(true);
}

#[test]
fn a_32_bit_process_waiting_for_another_s_answer_serves_every_request_meanwhile() {
    a_process_waiting_for_an_answer_serves_every_request(false);
}

/// Two processes, one thread each, read each other's memory at the same
/// moment, again and again (a broker and its target, a crash handler and
/// the process it watches): each answers the other while it waits, so
/// neither waits out the 10 s limit, whichever comes first (#1533).
fn two_processes_reading_each_other_at_once(wide: bool) {
    let one = Target::of(false, wide);
    let other = Target::of(false, wide);
    let one_at = one.alloc_with(b"one.....");
    let other_at = other.alloc_with(b"other...");
    let (one_pid, other_pid) = (one.pid, other.pid);
    let of_other = one.run(move |p| p.value("OpenProcess", &[ASKER_RIGHTS, 0, u64::from(other_pid)]));
    let of_one = other.run(move |p| p.value("OpenProcess", &[ASKER_RIGHTS, 0, u64::from(one_pid)]));
    assert!(of_other != 0 && of_one != 0);
    for round in 0..20 {
        use ::std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let go = ::std::sync::Arc::new(::std::sync::Barrier::new(2));
        let (go_one, go_other) = (go.clone(), go);
        let done = ::std::sync::Arc::new(AtomicUsize::new(0));
        let (done_one, done_other) = (done.clone(), done);
        // Each reads the other, then goes on with its calls (as a program
        // does, here naps until the other read too): a request that came
        // as its read ended is served there. (A thread of the harness
        // idle between jobs makes no call, and would answer nothing.)
        one.start(move |p| {
            go_one.wait();
            let read = p.read(of_other, other_at, 8);
            done_one.fetch_add(1, SeqCst);
            while done_one.load(SeqCst) < 2 {
                p.value("Sleep", &[1]);
            }
            u64::from(read == Ok(b"other...".to_vec()))
        });
        other.start(move |p| {
            go_other.wait();
            let read = p.read(of_one, one_at, 8);
            done_other.fetch_add(1, SeqCst);
            while done_other.load(SeqCst) < 2 {
                p.value("Sleep", &[1]);
            }
            u64::from(read == Ok(b"one.....".to_vec()))
        });
        let (first, second) = at_once("both reads", || (one.result(), other.result()));
        assert_eq!((first, second), (1, 1), "round {round}: what each read");
    }
}

#[test]
fn two_64_bit_processes_reading_each_other_at_once_answer_each_other() {
    two_processes_reading_each_other_at_once(true);
}

#[test]
fn two_32_bit_processes_reading_each_other_at_once_answer_each_other() {
    two_processes_reading_each_other_at_once(false);
}

/// A pipe of `pid`'s: its read end, and the write end in `writer`.
fn pipe_between(pid: u32, writer: u32) -> (u32, u32) {
    kobj::with(|k| {
        let pipe = k.new_pipe("");
        k.pipes.get_mut(&pipe).unwrap().connected = true;
        let read = k.create(pid, kobj::Object::PipeEnd { pipe, side: 0 }).unwrap();
        let write = k.create(writer, kobj::Object::PipeEnd { pipe, side: 1 }).unwrap();
        (read, write)
    })
}

/// A helper blocked reading its standard input, a pipe, in the C
/// runtime's read (`ipc::pipe_read`: `_read`, `fread`, `fgets`), the
/// usual state of a child its parent talks to, is read, written and
/// queried by its parent at once; the read goes on and ends with what the
/// parent writes to the pipe (#1533).
fn a_child_blocked_reading_its_pipe_answers(wide: bool) {
    let child = Target::of(false, wide);
    let at = child.alloc_with(b"reading.");
    let mut parent = Proc::of(false, wide);
    let (read, write) = pipe_between(child.pid, parent.pid());
    child.start_asleep(move |p| {
        let bytes = crate::win32::ipc::pipe_read(&p.ctx, &mut p.m, read, 64).expect("a pipe").expect("bytes");
        u64::from_le_bytes(bytes.try_into().expect("8 bytes"))
    });
    let process = parent.value("OpenProcess", &[ASKER_RIGHTS, 0, u64::from(child.pid)]);
    assert_eq!(at_once("ReadProcessMemory", || parent.read(process, at, 8)), Ok(b"reading.".to_vec()));
    assert_eq!(at_once("WriteProcessMemory", || parent.write(process, at, b"was read")), Ok(()));
    if wide {
        assert_eq!(at_once("VirtualQueryEx", || parent.query(process, at)), (at, 0x1000, 4));
    }
    assert!(child.still_waiting(), "the pipe read ended with nothing written");
    assert_eq!(crate::win32::ipc::pipe_write(&parent.ctx, write, b"the line"), Some(Ok(8)));
    assert_eq!(child.result(), u64::from_le_bytes(*b"the line"));
    assert_eq!(child.own_word(at), u64::from_le_bytes(*b"was read"));
    end(&parent);
}

#[test]
fn a_64_bit_child_blocked_reading_its_pipe_answers_its_parent_at_once() {
    a_child_blocked_reading_its_pipe_answers(true);
}

#[test]
fn a_32_bit_child_blocked_reading_its_pipe_answers_its_parent_at_once() {
    a_child_blocked_reading_its_pipe_answers(false);
}

#[test]
fn a_process_blocked_reading_its_console_answers_at_once_and_reads_its_line() {
    // The C runtime's read of a console's standard input
    // (`console::read_std`: `_read(0)`, `fgets(stdin)`), nothing typed.
    let target = Target::new();
    let at = target.alloc_with(b"console.");
    let pid = target.pid;
    let console = crate::win32::console::with(|s| {
        let id = s.create("remote");
        s.attach(pid, id);
        id
    });
    target.start_asleep(|p| {
        let line = crate::win32::console::read_std(&p.ctx, &mut p.m, 64).expect("a console");
        u64::from(line.as_deref() == Some(b"typed\r\n"))
    });
    let (mut asker, process) = asker_of(&target);
    assert_eq!(at_once("ReadProcessMemory", || asker.read(process, at, 8)), Ok(b"console.".to_vec()));
    assert_eq!(at_once("WriteProcessMemory", || asker.write(process, at, b"answered")), Ok(()));
    assert_eq!(at_once("VirtualQueryEx", || asker.query(process, at)), (at, 0x1000, 4));
    assert!(target.still_waiting(), "the console read ended with nothing typed");
    let units: Vec<u16> = "typed\r".encode_utf16().collect();
    crate::win32::console::with(|s| s.consoles.get_mut(&console).unwrap().type_text(&units));
    crate::win32::console::reads::input_came(console);
    assert_eq!(target.result(), 1, "the line typed");
    assert_eq!(target.own_word(at), u64::from_le_bytes(*b"answered"));
    end(&asker);
}

/// A process created suspended that has not yet come to wait for its
/// resume (CreateProcess returned; a launcher or a sandbox's broker reads
/// and patches it at once) is asked GetMappedFileName and DuplicateHandle
/// as ReadProcessMemory asks it: answered once it is there, not refused
/// at once (#1533).
#[test]
fn a_process_created_suspended_is_asked_its_mapped_names_and_shares_before_it_first_serves() {
    let target = Target::made(true);
    let at = target.alloc_with(b"unborn..");
    let name = own_mapped_name(&target, at);
    let event = target.run(|p| p.value("CreateEventW", &[0, 0, 0, 0]));
    let pid = target.pid;
    assert!(!crate::win32::remote::serving(pid), "not yet asked of");
    let asker = Target::new();
    asker.start(move |p| {
        let process = p.value("OpenProcess", &[ASKER_RIGHTS, 0, u64::from(pid)]);
        let (value, error) = p.mapped_name(process, at);
        let pulled = p.pull(process, event);
        assert_ne!(pulled, 0);
        value << 32 | u64::from(error)
    });
    let started = Instant::now();
    while crate::win32::remote::asked_of(pid) == 0 {
        assert!(started.elapsed() < PATIENCE, "the asker asked");
        ::std::thread::yield_now();
    }
    // It comes to wait for its resume, and answers there.
    target.start(|p| u64::from(SystemCalls::starting(&p.ctx, &mut p.m).is_some()));
    let told = at_once("GetMappedFileNameW and DuplicateHandle", || asker.result());
    assert_eq!((told >> 32, told as u32), name);
    kobj::with(|k| k.processes.get_mut(&pid).unwrap().suspended = false);
    kobj::notify();
    assert_eq!(target.result(), 0, "it was not ended meanwhile");
}
