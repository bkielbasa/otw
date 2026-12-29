//! Ending only a nested program on the headless runner (#366).
//!
//! Under `otw-vm --run` a program and the programs it starts run in one
//! host process, each on host threads of its own (`vm::NestedLauncher`).
//! A block a call needed that the host would not give went to std's
//! `handle_alloc_error`, which aborts the whole host process: a child
//! that asked for too much ended its parent and every other program too.
//!
//! Std cannot be made to unwind there on stable Rust (the allocation
//! error hook is unstable; a global allocator must not unwind, and its
//! calls are `nounwind`: a panic in one aborts as well; and a call is
//! served inside a Unicorn hook, a C frame no panic may cross). So the
//! runner does what the bare-metal kernel does (`super`): the global
//! allocator, refused a block that no caller is ready to see refused,
//! gives up the host thread serving the call where it stands, if that is
//! safe ([`super::verdict`]: a nested process's call, no lock of the
//! library held, not already giving one up). It never returns: the
//! thread sleeps for good, everything on its stack (the process's lock,
//! its state, borrowed) given up with it. The process's lock is abandoned
//! (its other threads stop where they next come for it, [`install`]), and
//! the rest of the run lets the process go by its id (the layer above
//! says how, [`on_ended`]: `spawn::ended_pid`): its parent sees it end
//! with `STATUS_NO_MEMORY`.
//!
//! Any other panic in a nested process's call does the same (#365): the
//! panic hook, which std runs on the panicking thread before it unwinds
//! (or aborts at the Unicorn hook's C frame, ending the whole run), asks
//! the same [`super::verdict`] and gives the thread up where it stands;
//! the process ends with `STATUS_INTERNAL_ERROR`. Std runs the hook with
//! its lock of the hook read-held: a thread given up keeps that for good,
//! so once one is, `std::panic::set_hook` and `take_hook` (a write) wait
//! for ever. The runner sets the hook once, at its start ([`install`]),
//! and never again; other panics take the lock as readers and go on.
//! (libtest takes the hook as its run ends: a test that gives a thread up
//! runs in a process of its own, which ends with `process::exit`.)

use std::cell::Cell;

use super::{verdict, Cause, Stopped, Verdict};
use crate::lock::BigLock;
use crate::pe::ImportName;

pub use super::{INTERNAL_ERROR, NO_MEMORY};

/// The call a host thread serves: its process, the process's lock, and
/// the import (each lives while the call is served, and stays when the
/// thread is given up: nothing below it is dropped).
#[derive(Clone, Copy)]
struct Serving {
    pid: u32,
    lock: *const BigLock,
    dll: *const str,
    name: *const ImportName,
}

thread_local! {
    static SERVING: Cell<Option<Serving>> = const { Cell::new(None) };
    /// This thread is giving up a process already.
    static CONTAINING: Cell<bool> = const { Cell::new(false) };
}

/// The processes started by another one in this run (`NestedLauncher`):
/// only those may be ended alone (the first one's end is the run's end).
static NESTED: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());

/// How the run lets a process go by its id, with its exit code: set by
/// the layer that knows processes (`vm`: `spawn::ended_pid`), so the
/// kernel names no layer above it.
static ENDED: std::sync::OnceLock<fn(u32, u32)> = std::sync::OnceLock::new();

/// Say how a process given up is let go ([`ENDED`]); the first call wins.
pub fn on_ended(ended: fn(u32, u32)) {
    let _ = ENDED.set(ended);
}

/// Process `pid` was started by another program of the run.
pub fn nested(pid: u32) {
    // Only a nested process's call may be ended where a block is refused
    // (`decide`): from now on the tests' heap asks here (`otw-platform`'s
    // `sized::TestHeap`, which names nothing above it).
    crate::platform::sized::on_refused(refused);
    NESTED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(pid);
}

fn is_nested(pid: u32) -> bool {
    NESTED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).contains(&pid)
}

/// The calling thread serves process `pid`'s call of `dll!name` (its lock
/// `lock`) until the guard goes; a call made from a callback inside it is
/// named instead, until it returns.
pub fn serving<'a>(pid: u32, lock: &'a BigLock, dll: &'a str, name: &'a ImportName) -> ServingGuard<'a> {
    let call = Serving { pid, lock, dll, name };
    ServingGuard(SERVING.with(|s| s.replace(Some(call))), core::marker::PhantomData)
}

/// The call a host stack serves, kept while another stack runs on this
/// host thread (#489: the headless runner's threads each have a host
/// stack; the one that runs names its own call).
#[derive(Default)]
pub struct KeptServing(Option<Serving>);

/// Name `stack`'s call as the one this host thread serves; the one named
/// until now is returned, to be put back the same way.
pub fn exchange_serving(stack: KeptServing) -> KeptServing {
    KeptServing(SERVING.with(|s| s.replace(stack.0)))
}

pub struct ServingGuard<'a>(Option<Serving>, core::marker::PhantomData<&'a ()>);

impl Drop for ServingGuard<'_> {
    fn drop(&mut self) {
        SERVING.with(|s| s.set(self.0));
    }
}

/// Blocks asked for until the guard goes may be refused: the caller
/// copes (`kernel::sized`: it fails the call). The counter is
/// `otw-platform`'s, which `sized` uses below the kernel.
pub use crate::platform::sized::{fallible, Fallible};

/// What to do with a refused block of `bytes`: the verdict, and the call
/// served (None: nothing to decide, the block is refused as it is).
fn decide(bytes: usize) -> Option<(Verdict, Serving)> {
    if crate::platform::sized::is_fallible() {
        return None;
    }
    decide_for(Some(bytes))
}

/// What to do where the call served (if any) cannot go on: a block of
/// `failed_block` was refused, or (None) the thread panicked.
fn decide_for(failed_block: Option<usize>) -> Option<(Verdict, Serving)> {
    let call = SERVING.try_with(Cell::get).ok()??;
    let locks_held = crate::platform::sync::locks_held();
    let stopped = Stopped {
        failed_block,
        serving_call: is_nested(call.pid),
        loading: false,
        pid: call.pid,
        locks_held,
        // (Asked only with no lock of the library held: each process
        // lock's owner is behind one.)
        others_locks: if locks_held == 0 { crate::lock::others_held(call.lock) } else { 0 },
        interrupts_on: true,
        containing: CONTAINING.try_with(Cell::get).unwrap_or(true),
    };
    Some((verdict(&stopped), call))
}

/// OTW_TEST_NO_MEMORY=name;name: whether a call of `name` asks for a
/// block the host cannot give, in the middle of the call, to try this (as
/// the bare-metal kernel's runner does).
pub fn test_no_memory(name: &ImportName) -> bool {
    static NAMES: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let Some(names) = NAMES.get_or_init(|| std::env::var("OTW_TEST_NO_MEMORY").ok().filter(|v| !v.is_empty())) else { return false };
    matches!(name, ImportName::ByName(name) if names.split(';').any(|n| n == name.as_str()))
}

/// Ask for the block [`test_no_memory`] names: 2^60 bytes, past any
/// address space (a terabyte, the bare-metal kernel's, is granted on a
/// Linux host that overcommits always: `vm.overcommit_memory=1`).
pub fn ask_too_much() {
    let block: Vec<u8> = Vec::with_capacity(1 << 60);
    std::hint::black_box(&block);
}

/// The global allocator could not give `bytes` ([`HostHeap`], the
/// tests' heap): returns (the block is refused: whoever asked copes or
/// std aborts the run, as before), unless the thread serves a nested
/// process's call that may end alone; then the process ends and the
/// thread never returns.
pub fn refused(bytes: usize) {
    let Some((verdict, call)) = decide(bytes) else { return };
    match verdict {
        Verdict::EndProgram(cause) => give_up(call, cause, ""),
        Verdict::StopKernel(why) => {
            if call.pid != 0 && is_nested(call.pid) {
                eprintln!("[process] process {:#x}: a block of {bytes} bytes could not be had; the run stops: {why}", call.pid);
            }
        }
    }
}

/// The thread panicked (`panic`: [`super::panic_text`]): returns (the
/// panic goes on as panics do: std's hook prints it, and the run stops),
/// unless the thread serves a nested process's call that may end alone
/// (#365); then the process ends and the thread never returns.
pub fn panicked(panic: &str) {
    let Some((verdict, call)) = decide_for(None) else { return };
    match verdict {
        Verdict::EndProgram(cause) => give_up(call, cause, panic),
        Verdict::StopKernel(why) => {
            if call.pid != 0 && is_nested(call.pid) {
                eprintln!("[process] process {:#x}: OTW's code serving its call panicked; the run stops: {why}", call.pid);
            }
        }
    }
}

/// End process `call.pid` and give up the calling thread for good.
fn give_up(call: Serving, cause: Cause, panic: &str) -> ! {
    CONTAINING.with(|c| c.set(true));
    // SAFETY: they live while the call is served, and stay: this thread,
    // which serves it, never returns.
    let (lock, dll, name) = unsafe { (&*call.lock, &*call.dll, &*call.name) };
    let name = match name {
        ImportName::ByName(name) => format!("{dll}!{name}"),
        ImportName::Ordinal(ordinal) => format!("{dll}!#{ordinal}"),
    };
    let why = super::reason(cause, &name, panic);
    match cause {
        Cause::Panic => eprintln!("[process] BUG: process {:#x} is ended: {why}", call.pid),
        Cause::NoMemory { .. } => eprintln!("[process] process {:#x} is ended: {why}", call.pid),
    }
    // Its other threads stop where they next come for its lock.
    lock.abandon();
    if let Some(ended) = ENDED.get() {
        ended(call.pid, cause.exit_code());
    }
    stop_for_good()
}

/// The calling thread does nothing more, ever (the run ends without it).
fn stop_for_good() -> ! {
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}

/// OTW_TEST_PANIC=name;name: whether a call of `name` panics in the
/// middle of the call ([`super::panic_on_purpose`]), to try ending only
/// the program on a bug in its call (#365), as the bare-metal kernel's
/// runner does.
pub fn test_panic(name: &ImportName) -> bool {
    static NAMES: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let Some(names) = NAMES.get_or_init(|| std::env::var("OTW_TEST_PANIC").ok().filter(|v| !v.is_empty())) else { return false };
    matches!(name, ImportName::ByName(name) if super::names(names, name.as_str()))
}

/// For the runner (`otw-vm`): a thread that comes for the lock of a
/// process given up stops there for good (the library's tests leave it
/// unset: such a thread panics), and a panic in a nested process's call
/// ends only that process ([`install_panic_hook`]).
pub fn install() {
    crate::lock::set_on_abandoned(|| {
        eprintln!("[process] a thread stops: its process was ended");
        stop_for_good()
    });
    install_panic_hook();
}

/// Put [`panicked`] in front of the panic hook (once): a panic in a
/// nested process's call that may end alone ends the process there; any
/// other goes to the hook set before (std's: printed, then the run stops
/// as before).
pub fn install_panic_hook() {
    // In the library's own tests only a test run in a process of its own
    // may set it (`tests::in_own_process`): a thread given up in it keeps
    // std's lock of the hook for good, and libtest takes the hook as its
    // run ends, so set in the test run's process it would hang the whole
    // run (#453). Checked before the `Once`, which a panic would poison.
    #[cfg(test)]
    assert!(tests::own_process(), "the panic hook is set only in a test's own process (#453)");
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let payload = info.payload();
            let message = payload
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                .unwrap_or("a panic with no message");
            let at = info.location().map(|l| (l.file(), l.line(), l.column()));
            panicked(&super::panic_text(message, at));
            before(info)
        }));
    });
}

/// The runner's global allocator: the system's, but a block refused that
/// a nested process's call needed ends only that process ([`refused`]).
pub struct HostHeap;

unsafe impl core::alloc::GlobalAlloc for HostHeap {
    unsafe fn alloc(&self, layout: core::alloc::Layout) -> *mut u8 {
        let block = unsafe { std::alloc::System.alloc(layout) };
        if block.is_null() {
            refused(layout.size());
        }
        block
    }

    unsafe fn alloc_zeroed(&self, layout: core::alloc::Layout) -> *mut u8 {
        let block = unsafe { std::alloc::System.alloc_zeroed(layout) };
        if block.is_null() {
            refused(layout.size());
        }
        block
    }

    unsafe fn realloc(&self, block: *mut u8, layout: core::alloc::Layout, new_size: usize) -> *mut u8 {
        let moved = unsafe { std::alloc::System.realloc(block, layout, new_size) };
        if moved.is_null() {
            refused(new_size);
        }
        moved
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: core::alloc::Layout) {
        unsafe { std::alloc::System.dealloc(block, layout) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The processes let go, with their exit codes ([`on_ended`]).
    static ENDED_HERE: std::sync::Mutex<Vec<(u32, u32)>> = std::sync::Mutex::new(Vec::new());

    fn exit_code(pid: u32) -> Option<u32> {
        ENDED_HERE.lock().unwrap().iter().find(|(p, _)| *p == pid).map(|(_, code)| *code)
    }

    /// A process id of this test's own, started by another (as
    /// `NestedLauncher` starts one).
    fn nested_process() -> u32 {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3660_0000);
        on_ended(|pid, code| ENDED_HERE.lock().unwrap().push((pid, code)));
        let pid = NEXT.fetch_add(4, std::sync::atomic::Ordering::Relaxed);
        nested(pid);
        pid
    }

    #[test]
    fn a_block_a_nested_process_call_could_not_have_ends_only_that_process() {
        // #366: the call asks for 2 GiB with the process's state borrowed,
        // as Paint's CreateDIBSection once did; the tests' heap refuses
        // it (as the host refuses a terabyte).
        let pid = nested_process();
        let lock = BigLock::new();
        let served = {
            let lock = lock.clone();
            std::thread::spawn(move || {
                let _hold = crate::lock::Hold::new(&lock);
                let name = ImportName::ByName("CreateDIBSection".into());
                let _call = serving(pid, &lock, "GDI32.dll", &name);
                let state = std::cell::RefCell::new(0u8);
                let _borrowed = state.borrow_mut();
                let block: Vec<u8> = Vec::with_capacity(2 << 30);
                std::hint::black_box(&block);
                "returned"
            })
        };
        // The process ends with STATUS_NO_MEMORY for whoever waits for
        // it; its lock is given up; the thread serving the call never
        // comes back (it is not finished: it sleeps for good).
        let started = std::time::Instant::now();
        while exit_code(pid).is_none() {
            assert!(started.elapsed().as_secs() < 20, "the process did not end");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(exit_code(pid), Some(NO_MEMORY));
        assert!(lock.abandoned());
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(!served.is_finished());
        // Another thread of the process that comes for the lock goes no
        // further (the runner stops it for good; unset here: it panics).
        let other = lock.clone();
        assert!(std::thread::spawn(move || other.acquire()).join().is_err());
    }

    /// Wait until process `pid` has ended (its exit code).
    fn wait_for_end(pid: u32) -> u32 {
        let started = std::time::Instant::now();
        loop {
            if let Some(code) = exit_code(pid) {
                return code;
            }
            assert!(started.elapsed().as_secs() < 20, "the process did not end");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn a_panic_in_a_nested_process_call_ends_only_that_process() {
        // #365: the code serving a call indexes past a list's end, with
        // the process's lock held and its state borrowed. Unset, std's
        // hook would print it and the panic would abort the whole run at
        // the Unicorn hook's C frame.
        if !in_own_process("a_panic_in_a_nested_process_call_ends_only_that_process") {
            return;
        }
        install_panic_hook();
        let pid = nested_process();
        let lock = BigLock::new();
        let served = {
            let lock = lock.clone();
            std::thread::spawn(move || {
                let _hold = crate::lock::Hold::new(&lock);
                let name = ImportName::ByName("MessageBoxW".into());
                let _call = serving(pid, &lock, "USER32.dll", &name);
                let state = std::cell::RefCell::new(0u8);
                let _borrowed = state.borrow_mut();
                super::super::panic_on_purpose();
                "returned"
            })
        };
        assert_eq!(wait_for_end(pid), INTERNAL_ERROR);
        assert!(lock.abandoned());
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(!served.is_finished(), "given up where it stood: it neither returned nor unwound");
        // Another thread of the process goes no further at the lock.
        let other = lock.clone();
        assert!(std::thread::spawn(move || other.acquire()).join().is_err());
        // Other panics go on as before, after it too.
        assert!(std::thread::spawn(|| super::super::panic_on_purpose()).join().is_err());
        own_process_passed()
    }

    /// Set in the process [`in_own_process`] starts: the name of the
    /// test it runs.
    const OWN_PROCESS: &str = "OTW_TEST_CONTAIN_OWN_PROCESS";

    /// The module's tests as libtest names them (`contain::host::tests`).
    fn module() -> &'static str {
        module_path!().split_once("::").map_or(module_path!(), |(_, rest)| rest)
    }

    /// Whether this process runs test `name` alone, as [`in_own_process`]
    /// started it: OWN_PROCESS names that test and libtest was asked for
    /// it, exactly. OWN_PROCESS alone is not enough: left set in a test
    /// run's environment it would run the test's body in the test run's
    /// own process, which then would never end (#453).
    fn own_process_for(name: &str, own: Option<&std::ffi::OsStr>, args: &[String]) -> bool {
        let test = format!("{}::{name}", module());
        own.and_then(std::ffi::OsStr::to_str) == Some(name)
            && args.iter().any(|a| a == "--exact")
            && args.iter().filter(|a| !a.starts_with('-')).skip(1).eq([&test])
    }

    /// Whether this process is one [`in_own_process`] started (any test's).
    pub(super) fn own_process() -> bool {
        let own = std::env::var_os(OWN_PROCESS);
        let args: Vec<String> = std::env::args().collect();
        own.as_deref()
            .and_then(std::ffi::OsStr::to_str)
            .is_some_and(|name| own_process_for(name, own.as_deref(), &args))
    }

    /// Whether to run test `name` here: false in the test run, which runs
    /// it instead in a process of its own (this test binary, that test
    /// alone) and checks that it passed and ended; true in that process.
    /// A thread given up in the panic hook keeps std's lock of the hook
    /// read-held for good, and libtest takes the hook (a write) as its run
    /// ends: in the test run's own process the run would never end. The
    /// process gets 60 s; then it is killed and the test fails.
    fn in_own_process(name: &str) -> bool {
        let args: Vec<String> = std::env::args().collect();
        if own_process_for(name, std::env::var_os(OWN_PROCESS).as_deref(), &args) {
            // (It ends even when the test run that waits for it is gone:
            // a check that fails here sleeps for good at the hook, #2755.)
            std::thread::spawn(|| {
                std::thread::sleep(std::time::Duration::from_secs(90));
                std::process::exit(1)
            });
            return true;
        }
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &format!("{}::{name}", module()), "--nocapture", "--test-threads=1"])
            .env(OWN_PROCESS, name)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        // Read on threads of their own, so a process that prints more than
        // a pipe holds goes on instead of waiting for its reader.
        fn read_all(mut from: impl std::io::Read + Send + 'static) -> std::thread::JoinHandle<String> {
            std::thread::spawn(move || {
                let mut text = String::new();
                let _ = from.read_to_string(&mut text);
                text
            })
        }
        let out = read_all(child.stdout.take().unwrap());
        let err = read_all(child.stderr.take().unwrap());
        let started = std::time::Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if started.elapsed().as_secs() >= 60 {
                let _ = child.kill();
                let _ = child.wait();
                panic!("the test's own process did not end in 60 s\n{}\n{}", out.join().unwrap(), err.join().unwrap());
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        let (out, err) = (out.join().unwrap(), err.join().unwrap());
        assert!(status.success() && out.contains(PASSED), "{status:?}\n{out}\n{err}");
        false
    }

    /// What the test's own process prints once its checks passed.
    const PASSED: &str = "[test] passed in a process of its own";

    /// The test's own process passed: it ends here, before libtest would
    /// wait for the hook's lock.
    fn own_process_passed() -> ! {
        // (Not println!, which panics when nobody reads it any more.)
        let _ = std::io::Write::write_all(&mut std::io::stdout(), format!("{PASSED}\n").as_bytes());
        std::process::exit(0)
    }

    #[test]
    fn a_panic_that_may_not_end_the_process_alone_goes_on_as_before() {
        // Its own process too (#453): with the hook set, a verdict that
        // went wrong would give a thread up in the hook, and the test run
        // would never end instead of failing.
        if !in_own_process("a_panic_that_may_not_end_the_process_alone_goes_on_as_before") {
            return;
        }
        install_panic_hook();
        // The runner's own work (no call), the first process of the run, a
        // lock others need, another process's lock: the panic unwinds (on
        // the runner it stops the run, as before) and no process ends.
        let pid = nested_process();
        let outside = std::thread::spawn(super::super::panic_on_purpose);
        assert!(outside.join().is_err());
        let first = std::thread::spawn(move || {
            let lock = BigLock::new();
            let _hold = crate::lock::Hold::new(&lock);
            let name = ImportName::ByName("ReadFile".into());
            let _call = serving(0x7777_0003, &lock, "KERNEL32.dll", &name);
            super::super::panic_on_purpose();
        });
        assert!(first.join().is_err());
        let table = std::thread::spawn(move || {
            let lock = BigLock::new();
            let _hold = crate::lock::Hold::new(&lock);
            let name = ImportName::ByName("ReadFile".into());
            let _call = serving(pid, &lock, "KERNEL32.dll", &name);
            let table = crate::platform::sync::Mutex::new(());
            let _held = table.lock().unwrap();
            super::super::panic_on_purpose();
        });
        assert!(table.join().is_err());
        let other = std::thread::spawn(move || {
            let own = BigLock::new();
            let other = BigLock::new();
            let _looked = crate::lock::Hold::look(&other).unwrap();
            let _hold = crate::lock::Hold::new(&own);
            let name = ImportName::ByName("ReadFile".into());
            let _call = serving(pid, &own, "KERNEL32.dll", &name);
            assert!(matches!(decide_for(None), Some((Verdict::StopKernel("another program's lock is held"), _))));
            super::super::panic_on_purpose();
        });
        assert!(other.join().is_err());
        assert_eq!(exit_code(pid), None, "the process goes on");
        own_process_passed()
    }

    #[test]
    fn only_a_test_started_alone_in_a_process_of_its_own_runs_its_body_there() {
        // #453: a test run whose body ran in the test run's own process
        // gave a thread up in the panic hook, and libtest's `take_hook` as
        // the run ended waited for 25 h. OWN_PROCESS alone, left set in the
        // run's environment, or naming another test, does not say so.
        let name = "a_panic_in_a_nested_process_call_ends_only_that_process";
        let test = format!("{}::{name}", module());
        let child = |test: &str| -> Vec<String> {
            ["/t/otw_kernel-0123", "--exact", test, "--nocapture", "--test-threads=1"].map(String::from).to_vec()
        };
        let own = Some(std::ffi::OsStr::new(name));
        assert!(own_process_for(name, own, &child(&test)));
        // The test run itself (`cargo test -- --test-threads=4`, a filter).
        let run: Vec<String> = ["/t/otw_kernel-0123", "--test-threads=4"].map(String::from).to_vec();
        assert!(!own_process_for(name, own, &run));
        let filtered: Vec<String> = ["/t/otw_kernel-0123", "--test-threads=4", "contain"].map(String::from).to_vec();
        assert!(!own_process_for(name, own, &filtered));
        // Not `--exact`, another test, more than one, the old setting ("1").
        assert!(!own_process_for(name, own, &child(&test).into_iter().filter(|a| a != "--exact").collect::<Vec<_>>()));
        assert!(!own_process_for(name, own, &child(&format!("{}::another", module()))));
        let mut two = child(&test);
        two.push(format!("{}::another", module()));
        assert!(!own_process_for(name, own, &two));
        assert!(!own_process_for(name, Some(std::ffi::OsStr::new("1")), &child(&test)));
        assert!(!own_process_for(name, None, &child(&test)));
        assert!(!own_process_for("another", own, &child(&test)));
        // This process is the test run's.
        assert!(!own_process());
    }

    #[test]
    fn the_panic_hook_is_not_set_in_the_test_runs_own_process() {
        // #453: once set here, any thread given up in it would keep std's
        // lock of the hook, and the run would never end.
        let set = std::panic::catch_unwind(install_panic_hook);
        assert!(set.is_err(), "refused outside a test's own process");
    }

    /// Formatted, it asks for a block no heap gives (a `Display` that
    /// allocates as it goes, as a program's name read in full would).
    struct Huge;

    impl core::fmt::Display for Huge {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            let block: Vec<u8> = Vec::with_capacity(2 << 30);
            std::hint::black_box(&block);
            f.write_str("huge")
        }
    }

    #[test]
    fn a_block_refused_while_a_log_line_is_formatted_leaves_no_lock_of_the_log_held() {
        // #372: the thread serving a nested process's call is given up in
        // the middle of `eprintln!` (its line asks for 2 GiB). Std formats
        // a line while it holds standard error's lock (or the test's
        // capture of it), which the count of locks held does not see: the
        // thread kept it for good and every other thread that printed
        // waited for ever.
        let pid = nested_process();
        let lock = BigLock::new();
        let served = {
            let lock = lock.clone();
            std::thread::spawn(move || {
                let _hold = crate::lock::Hold::new(&lock);
                let name = ImportName::ByName("OutputDebugStringA".into());
                let _call = serving(pid, &lock, "KERNEL32.dll", &name);
                eprintln!("[test] the program says: {}", Huge);
                "returned"
            })
        };
        let started = std::time::Instant::now();
        while exit_code(pid).is_none() {
            assert!(started.elapsed().as_secs() < 20, "the process did not end");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(exit_code(pid), Some(NO_MEMORY));
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(!served.is_finished(), "the thread was given up");
        // Another thread prints, and goes on.
        let printer = std::thread::spawn(|| {
            eprintln!("[test] another thread prints after it");
            println!("[test] and to standard output");
        });
        let started = std::time::Instant::now();
        while !printer.is_finished() {
            assert!(started.elapsed().as_secs() < 10, "a thread waits for the log's lock the given-up thread holds");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn a_refused_block_is_left_to_the_caller_when_it_may_not_end_the_process() {
        let pid = nested_process();
        let lock = BigLock::new();
        let name = ImportName::ByName("ReadFile".into());
        // A caller ready for a refusal (`sized`): nothing to decide.
        {
            let _call = serving(pid, &lock, "KERNEL32.dll", &name);
            let _fallible = fallible();
            assert!(decide(1 << 40).is_none());
            assert!(crate::sized::with_capacity::<u8>(2 << 30).is_none(), "refused, and the call goes on");
        }
        // No call served (the runner's own work).
        assert!(decide(1 << 40).is_none());
        // The first process of the run: its end is the run's.
        {
            let _call = serving(0x7777_0001, &lock, "KERNEL32.dll", &name);
            assert!(matches!(decide(1 << 40), Some((Verdict::StopKernel(_), _))));
        }
        // A lock others need held (the process table, a pipe).
        {
            let _call = serving(pid, &lock, "KERNEL32.dll", &name);
            let table = crate::platform::sync::Mutex::new(());
            let _held = table.lock().unwrap();
            assert!(matches!(decide(1 << 40), Some((Verdict::StopKernel(_), _))));
            drop(_held);
            assert!(matches!(decide(1 << 40), Some((Verdict::EndProgram(Cause::NoMemory { bytes: 1_099_511_627_776 }), _))));
        }
        // A callback's call inside the call is named, then the outer one
        // again.
        {
            let _outer = serving(pid, &lock, "USER32.dll", &name);
            {
                let _inner = serving(0x7777_0002, &lock, "USER32.dll", &name);
                assert_eq!(SERVING.with(Cell::get).map(|s| s.pid), Some(0x7777_0002));
            }
            assert_eq!(SERVING.with(Cell::get).map(|s| s.pid), Some(pid));
        }
        assert!(SERVING.with(Cell::get).is_none());
    }
}
