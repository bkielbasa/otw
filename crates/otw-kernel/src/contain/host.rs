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

use std::cell::Cell;

use super::{verdict, Stopped, Verdict};
use crate::lock::BigLock;
use crate::pe::ImportName;

/// STATUS_NO_MEMORY: the exit code of a process given up because a block
/// its call needed could not be had.
pub const NO_MEMORY: u32 = 0xC000_0017;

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
    let call = SERVING.with(Cell::get)?;
    let stopped = Stopped {
        failed_block: Some(bytes),
        serving_call: is_nested(call.pid),
        pid: call.pid,
        locks_held: crate::platform::sync::locks_held(),
        interrupts_on: true,
        containing: CONTAINING.with(Cell::get),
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
        Verdict::EndProgram { bytes } => give_up(call, bytes),
        Verdict::StopKernel(why) => {
            if call.pid != 0 && is_nested(call.pid) {
                eprintln!("[process] process {:#x}: a block of {bytes} bytes could not be had; the run stops: {why}", call.pid);
            }
        }
    }
}

/// End process `call.pid` and give up the calling thread for good.
fn give_up(call: Serving, bytes: usize) -> ! {
    CONTAINING.with(|c| c.set(true));
    // SAFETY: they live while the call is served, and stay: this thread,
    // which serves it, never returns.
    let (lock, dll, name) = unsafe { (&*call.lock, &*call.dll, &*call.name) };
    let name = match name {
        ImportName::ByName(name) => format!("{dll}!{name}"),
        ImportName::Ordinal(ordinal) => format!("{dll}!#{ordinal}"),
    };
    let why = super::reason(bytes, &name);
    eprintln!("[process] process {:#x} is ended: {why}", call.pid);
    // Its other threads stop where they next come for its lock.
    lock.abandon();
    if let Some(ended) = ENDED.get() {
        ended(call.pid, NO_MEMORY);
    }
    stop_for_good()
}

/// The calling thread does nothing more, ever (the run ends without it).
fn stop_for_good() -> ! {
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}

/// For the runner (`otw-vm`): a thread that comes for the lock of a
/// process given up stops there for good (the library's tests leave it
/// unset: such a thread panics).
pub fn install() {
    crate::lock::set_on_abandoned(|| {
        eprintln!("[process] a thread stops: its process was ended");
        stop_for_good()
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
            assert!(matches!(decide(1 << 40), Some((Verdict::EndProgram { bytes: 1_099_511_627_776 }, _))));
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
