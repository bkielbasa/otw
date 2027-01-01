//! Slow work of a program's call — files read or written whole on the
//! disk, a name asked of the name servers — done without the process's
//! lock (#89, #90).
//!
//! Every call a program makes runs with its process's lock
//! (`kernel::lock`), so the subsystem stays single-threaded. On the
//! bare-metal kernel the files of drive C: are read and written whole, and
//! opening, closing (writing back), renaming or deleting a big file took
//! up to two seconds; a name lookup waits for the name servers. Every
//! other thread of the process waited for the lock meanwhile, Firefox's
//! main thread among them (its keys and messages piled up: #79).
//!
//! A call that does such work does it in three steps:
//! 1. with the lock, it takes what the work needs out of the process's
//!    state (its token and current directory: [`crate::win32::crt::Paths`]);
//! 2. without it, it does the work ([`io`], [`blocking`]); the work is a
//!    `Send` closure, so it cannot reach the process's state (`Rc`,
//!    `RefCell`): only its own copies and what is shared between
//!    processes anyway (the drive, the share modes, the name cache);
//! 3. with the lock again, it publishes the result (a new handle in the
//!    process's tables).
//!
//! The work runs without the lock only when nothing of the process is in
//! use (no borrow of its state is held across the call: then it keeps the
//! lock, as before), and only in the calls named in [`file_call`] for files
//! (others, such as LoadLibrary, may rely on nothing changing under them
//! while they read a file). What another thread changes meanwhile is
//! looked at again when the lock is back: a handle closed in between is
//! simply not there any more, a file another thread opened in between
//! makes the share check fail as it would have before. The per-call
//! state the process keeps for the thread making the call (its last
//! error, which thread it is) is put back, since another thread's call
//! may have set it meanwhile.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::cell::Cell;

use super::{ApiContext, SharedState};

thread_local! {
    /// How deep this host thread is in calls named in `file_call`.
    static FILE_CALL: Cell<u32> = const { Cell::new(0) };
}

/// The calls whose file work may run without the process's lock: those
/// that open, close, rename, delete, list or ask about files by name,
/// and those that read and write open files.
const FILE_CALLS: &[&str] = &[
    "CreateFileA",
    "CreateFileW",
    "CreateFile2",
    "OpenFile",
    "_lopen",
    "_lcreat",
    "CloseHandle",
    "_lclose",
    "MoveFileA",
    "MoveFileW",
    "MoveFileExA",
    "MoveFileExW",
    "MoveFileWithProgressA",
    "MoveFileWithProgressW",
    "ReplaceFileA",
    "ReplaceFileW",
    "CopyFileA",
    "CopyFileW",
    "CopyFileExA",
    "CopyFileExW",
    "DeleteFileA",
    "DeleteFileW",
    "CreateDirectoryA",
    "CreateDirectoryW",
    "CreateDirectoryExA",
    "CreateDirectoryExW",
    "RemoveDirectoryA",
    "RemoveDirectoryW",
    "GetFileAttributesA",
    "GetFileAttributesW",
    "GetFileAttributesExA",
    "GetFileAttributesExW",
    "SetFileAttributesA",
    "SetFileAttributesW",
    "FindFirstFileA",
    "FindFirstFileW",
    "FindFirstFileExA",
    "FindFirstFileExW",
    "FindFirstStreamW",
    "PathFileExistsA",
    "PathFileExistsW",
    "NtCreateFile",
    "NtOpenFile",
    "NtClose",
    "NtDeleteFile",
    "NtQueryAttributesFile",
    "NtQueryFullAttributesFile",
    "NtSetInformationFile",
    "ZwCreateFile",
    "ZwOpenFile",
    "ZwClose",
    "ZwDeleteFile",
    "ZwQueryAttributesFile",
    "ZwQueryFullAttributesFile",
    "ZwSetInformationFile",
    // Reads and writes of open files (#1825): a read the partition's
    // cache does not have waits for the disk, a write may write held
    // changes back. Each is its handle's own step (`crt::read_file_at`).
    "ReadFile",
    "WriteFile",
    "_lread",
    "_lwrite",
    "_hread",
    "_hwrite",
    "NtReadFile",
    "NtWriteFile",
    "ZwReadFile",
    "ZwWriteFile",
    // A file's held changes written back and its drive's cache flushed
    // (#1833): every other thread of a program that flushes often (SQLite
    // at each commit) waited for the disk.
    "FlushFileBuffers",
    "NtFlushBuffersFile",
    "ZwFlushBuffersFile",
    "_commit",
];

/// While it lives, the thread is in one of [`FILE_CALLS`].
pub struct Scope(());

impl Drop for Scope {
    fn drop(&mut self) {
        FILE_CALL.with(|depth| depth.set(depth.get().saturating_sub(1)));
    }
}

/// Whether `name` is one of [`FILE_CALLS`]: by the name alone (a stage
/// of a call's route, `route::Stage::FileCalls`).
pub fn is_file_call(name: &str) -> bool {
    FILE_CALLS.contains(&name)
}

/// A scope for a call a program made, if it is one of the file calls
/// whose disk work may run without the process's lock.
pub fn file_call(name: &str) -> Option<Scope> {
    is_file_call(name).then(|| {
        FILE_CALL.with(|depth| depth.set(depth.get() + 1));
        Scope(())
    })
}

/// Run `f`, a file call's disk work, without the process's lock when in
/// one of the file calls (`file_call`) and nothing of the process is in
/// use; with it otherwise.
pub fn io<R>(ctx: &ApiContext, f: impl FnOnce() -> R + Send) -> R {
    if FILE_CALL.with(Cell::get) == 0 {
        return f();
    }
    blocking(ctx, f)
}

/// Run `f`, drawing over what a call took out of the process's state
/// (OpenGL's framebuffer and textures, `opengl::context::Pass`), without
/// the process's lock unless something of the process is in use (#161).
/// Unlike [`blocking`]'s, the work need not be `Send` (it holds the
/// shaders' `Rc`s), so the caller vouches that nothing it reaches is
/// reachable from the process's state while it runs: no other thread can
/// use what it took out.
pub fn rendering<R>(ctx: &ApiContext, f: impl FnOnce() -> R) -> R {
    if ctx.shared.try_borrow_mut().is_err() || ctx.modules.try_borrow_mut().is_err() {
        return f();
    }
    crate::kernel::lock::released(|| {
        #[cfg(any(test, feature = "testing"))]
        if crate::unit_tests() {
            RELEASED.with(|r| r.borrow_mut().push(!crate::kernel::lock::holding()));
        }
        f()
    })
}

/// Work of at least this many pixels is shaded off the CPU
/// (`start_off_cpu`); a host thread for less costs more than it gives.
pub const OFF_CPU_PIXELS: u64 = 64 * 1024;

/// Work moved to a host thread of its own, and its result moved back.
/// SAFETY: as for `rendering`, the caller vouches that nothing the work
/// reaches is reachable from the process's state, which the threads that
/// run meanwhile use; the work is handed back only to the thread that
/// started it. (It may hold `Rc`s, read only; their counts change only on
/// the process's own host thread.)
#[cfg(feature = "std")]
struct Unshared<T>(T);
#[cfg(feature = "std")]
unsafe impl<T> Send for Unshared<T> {}

/// A thread's work running off the CPU: (process, thread, the host
/// thread doing it).
#[cfg(feature = "std")]
type OffCpu = (usize, u32, std::thread::JoinHandle<Unshared<Box<dyn std::any::Any>>>);

#[cfg(feature = "std")]
thread_local! {
    /// The work the threads of the processes this host thread runs started
    /// off the CPU (the hosted runner runs a process on one host thread).
    static OFF_CPU: std::cell::RefCell<Vec<OffCpu>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// What [`resume_off_cpu`] found.
pub enum Resumed<T> {
    /// The thread started no work off the CPU.
    Nothing,
    /// Its work is done: here it is.
    Done(T),
    /// Still running: the thread is off the CPU again, and the call is
    /// made again later.
    Away,
}

/// Start `work` (`run` on it) on a host thread of its own, and take the
/// running thread off the CPU meanwhile (#168): the call it is in is made
/// again, and should first ask [`resume_off_cpu`] for the work.
///
/// For the hosted runner, where a 64-bit process's threads take turns on
/// one CPU and change places only when one waits or makes a call after
/// its time slice: there giving the lock up (`rendering`) lets no other
/// thread run. VLC redraws its picture every 80 ms and a 1080p draw took
/// 100 ms inside glDrawElements, so its video output had the CPU 85% of
/// the time, and its decoder and input never reached the clip's end. The
/// thread comes off the CPU as a wait does, so that the threads under it
/// go on too (running the others nested in the call instead left it
/// stuck under one that waited for it).
///
/// Returns the work back, not started, when it is small (`pixels`), when
/// the threads run on CPUs of their own anyway (bare metal,
/// OTW_PARALLEL_THREADS: there `rendering` gives the lock up), when
/// something of the process is borrowed across the call, or when the
/// thread cannot come off the CPU (the first thread, or one inside a
/// callback): then the call does it.
pub fn start_off_cpu<T: 'static>(ctx: &ApiContext, memory: &mut dyn crate::kernel::memory::GuestMemory, pixels: u64, work: T, run: fn(&mut T)) -> Option<T> {
    #[cfg(feature = "std")]
    {
        if pixels < OFF_CPU_PIXELS || memory.others_running() || ctx.shared.try_borrow_mut().is_err() || ctx.modules.try_borrow_mut().is_err() {
            return Some(work);
        }
        let thread = memory.current_thread();
        if !crate::win32::sync::nap_off_cpu(ctx, memory, 1) {
            return Some(work);
        }
        let moved = Unshared(work);
        let started = std::thread::Builder::new().name(format!("off-cpu t{thread}")).spawn(move || {
            let moved = moved;
            let mut work = moved.0;
            run(&mut work);
            Unshared(Box::new(work) as Box<dyn std::any::Any>)
        });
        // (Not started, the work is lost with it: no host thread to be had.)
        if let Ok(handle) = started {
            let process = std::rc::Rc::as_ptr(&ctx.shared) as usize;
            OFF_CPU.with(|o| o.borrow_mut().push((process, thread, handle)));
        }
        None
    }
    #[cfg(not(feature = "std"))]
    {
        let _ = (ctx, memory, pixels, run);
        Some(work)
    }
}

/// The work `thread` started off the CPU ([`start_off_cpu`]), asked for
/// when the call it was started in is made again: if it is still running
/// the thread comes off the CPU again (or, if it cannot, waits for it).
pub fn resume_off_cpu<T: 'static>(ctx: &ApiContext, memory: &mut dyn crate::kernel::memory::GuestMemory, thread: u32) -> Resumed<T> {
    #[cfg(feature = "std")]
    {
        let process = std::rc::Rc::as_ptr(&ctx.shared) as usize;
        let at = OFF_CPU.with(|o| o.borrow().iter().position(|(p, t, _)| *p == process && *t == thread));
        let Some(at) = at else { return Resumed::Nothing };
        let finished = OFF_CPU.with(|o| o.borrow()[at].2.is_finished());
        if !finished && crate::win32::sync::nap_off_cpu(ctx, memory, 1) {
            return Resumed::Away;
        }
        let (_, _, handle) = OFF_CPU.with(|o| o.borrow_mut().remove(at));
        match handle.join() {
            Ok(done) => match done.0.downcast::<T>() {
                Ok(work) => Resumed::Done(*work),
                Err(_) => Resumed::Nothing,
            },
            Err(panic) => std::panic::resume_unwind(panic),
        }
    }
    #[cfg(not(feature = "std"))]
    {
        let _ = (ctx, memory, thread);
        Resumed::Nothing
    }
}

/// Run `f`, slow work that touches nothing of the process's (it is
/// `Send`: it cannot), without the process's lock unless something of the
/// process is in use; whatever the call. For a caller that knows its
/// work cannot change what the call relies on (a name lookup).
pub fn blocking<R>(ctx: &ApiContext, f: impl FnOnce() -> R + Send) -> R {
    // A borrow held across the call: another thread must not get at it.
    if ctx.shared.try_borrow_mut().is_err() || ctx.modules.try_borrow_mut().is_err() {
        return f();
    }
    // The call's own state comes back with the lock (`keep_call_state`).
    crate::kernel::lock::released(|| {
        #[cfg(any(test, feature = "testing"))]
        if crate::unit_tests() {
            RELEASED.with(|r| r.borrow_mut().push(!crate::kernel::lock::holding()));
            if let Some(other) = MEANWHILE.with(|m| m.borrow_mut().take()) {
                other();
            }
        }
        f()
    })
}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    /// What another thread of the process does while the next `blocking`
    /// work runs.
    static MEANWHILE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
}

/// For tests: `other` runs while the next piece of work `blocking` does
/// runs, as another thread of the process that got the lock meanwhile.
#[cfg(any(test, feature = "testing"))]
pub fn meanwhile(other: impl FnOnce() + 'static) {
    MEANWHILE.with(|m| *m.borrow_mut() = Some(Box::new(other)));
}

/// What the process keeps about the call being made, for the thread
/// making it: another thread's call, made while this one's work ran
/// without the lock, sets it to its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallState {
    current_thread: u32,
    last_error: u32,
    in_service: bool,
    /// The ticket of a 64-bit program's whole arguments, kept aside
    /// (`x64::keep`; 0: the call has none), #2874.
    whole: u32,
}

impl CallState {
    pub fn of(shared: &SharedState) -> Self {
        Self { current_thread: shared.current_thread, last_error: shared.last_error, in_service: shared.nt.in_service, whole: crate::win32::x64::keep(shared) }
    }

    pub fn restore(self, shared: &mut SharedState) {
        shared.current_thread = self.current_thread;
        shared.last_error = self.last_error;
        shared.nt.in_service = self.in_service;
        crate::win32::x64::take_back(shared, self.whole);
    }

    fn pack(self) -> crate::kernel::lock::CallState {
        [self.current_thread, self.last_error, self.in_service as u32, self.whole]
    }

    fn unpack([current_thread, last_error, in_service, whole]: crate::kernel::lock::CallState) -> Self {
        Self { current_thread, last_error, in_service: in_service != 0, whole }
    }
}

/// Have `lock`, the lock of the process whose state is `shared`, keep the
/// state of the call a thread is in while the thread gives it up (a wait,
/// a sleep, slow work, program code run in the middle of a call): another
/// thread's call sets the process's to its own meanwhile, and the thread
/// would go on with the other's last error, thread id and service flag
/// (#103). `shared` must outlive the lock's use.
pub fn keep_call_state(lock: &crate::kernel::lock::BigLock, shared: *const std::cell::RefCell<SharedState>) {
    fn save(state: usize) -> Option<crate::kernel::lock::CallState> {
        // SAFETY: the caller of `keep_call_state` keeps the state alive.
        let state = unsafe { &*(state as *const std::cell::RefCell<SharedState>) };
        // In use (borrowed across the release): nobody else gets at it.
        state.try_borrow().ok().map(|shared| CallState::of(&shared).pack())
    }
    fn restore(state: usize, saved: crate::kernel::lock::CallState) {
        // SAFETY: as in `save`.
        let state = unsafe { &*(state as *const std::cell::RefCell<SharedState>) };
        if let Ok(mut shared) = state.try_borrow_mut() {
            CallState::unpack(saved).restore(&mut shared);
        }
    }
    lock.set_call_state(save, restore, shared as usize);
}

/// Tell `lock`, the lock of the process whose state is `shared`, when that
/// state is in use, and have it keep each thread's call state
/// ([`keep_call_state`]): slow work then runs without the lock where that
/// is safe ([`rendering`], [`blocking`]), as in the bare-metal kernel. For
/// the headless runner's processes whose threads run at once: until #2762
/// a thread that drew held the lock for the whole draw there, 40 ms at a
/// time, and the program's window waited for it at every call.
pub fn guard_state(lock: &crate::kernel::lock::BigLock, shared: &std::rc::Rc<std::cell::RefCell<SharedState>>) {
    type State = std::rc::Weak<std::cell::RefCell<SharedState>>;
    fn in_use(state: usize) -> bool {
        // SAFETY: the box made below, never freed. The lock asks only while
        // the asking thread holds it, as whoever counts or uses the state
        // does.
        let state = unsafe { &*(state as *const State) };
        // (The last hold of a process may outlast its state.)
        state.strong_count() != 0 && unsafe { &*state.as_ptr() }.try_borrow_mut().is_err()
    }
    // (A few words a process: the lock is asked until the last thread that
    // has it lets it go, and none of them knows it is the last.)
    let state: &'static State = Box::leak(Box::new(std::rc::Rc::downgrade(shared)));
    lock.set_in_use_check(in_use, state as *const State as usize);
    keep_call_state(lock, std::rc::Rc::as_ptr(shared));
}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    /// For each piece of work `blocking` ran: whether without the lock.
    static RELEASED: std::cell::RefCell<Vec<bool>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// What `blocking` did on this thread since the last time asked: for each
/// piece of work, whether it ran without the lock.
#[cfg(any(test, feature = "testing"))]
pub fn take_released() -> Vec<bool> {
    RELEASED.with(|r| std::mem::take(&mut *r.borrow_mut()))
}

/// For tests of the calls: `ctx`'s process as the bare-metal kernel has
/// it (a lock, held by this thread, that knows when the process's state
/// is in use).
#[cfg(any(test, feature = "testing"))]
pub mod testing {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use crate::kernel::lock::{BigLock, Hold};
    use crate::win32::{ApiContext, SharedState};
    use std::cell::RefCell;

    fn in_use(state: usize) -> bool {
        unsafe { &*(state as *const RefCell<SharedState>) }.try_borrow_mut().is_err()
    }

    /// In the system for `ctx`'s process (until the hold goes), in a call
    /// named `call`.
    pub fn enter(ctx: &ApiContext, call: &str) -> (Hold, Option<super::Scope>) {
        let (_, hold, scope) = enter_with_lock(ctx, call);
        (hold, scope)
    }

    /// As [`enter`], with the lock (for another thread to take).
    pub fn enter_with_lock(ctx: &ApiContext, call: &str) -> (std::sync::Arc<BigLock>, Hold, Option<super::Scope>) {
        let lock = BigLock::new();
        lock.set_in_use_check(in_use, std::rc::Rc::as_ptr(&ctx.shared) as usize);
        super::keep_call_state(&lock, std::rc::Rc::as_ptr(&ctx.shared));
        let hold = Hold::new(&lock);
        super::take_released();
        (lock, hold, super::file_call(call))
    }
}

#[cfg(test)]
#[path = "slow_guard_tests.rs"]
mod guard_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn file_work_runs_without_the_lock_only_in_a_file_call() {
        let ctx = ApiContext::default();
        let (_hold, scope) = testing::enter(&ctx, "CreateFileW");
        assert!(scope.is_some());
        assert_eq!(io(&ctx, || 5), 5);
        assert_eq!(take_released(), [true]);
        drop(scope);
        // Not a file call: LoadLibrary reads files too, but relies on its
        // modules not changing while it does.
        assert!(file_call("LoadLibraryW").is_none());
        io(&ctx, || ());
        assert!(take_released().is_empty());
        assert!(crate::kernel::lock::holding());
    }

    #[test]
    fn file_work_keeps_the_lock_while_the_state_is_borrowed() {
        let ctx = ApiContext::default();
        let (_hold, _scope) = testing::enter(&ctx, "CloseHandle");
        let shared = ctx.shared.borrow();
        assert!(io(&ctx, crate::kernel::lock::holding));
        drop(shared);
        let modules = ctx.modules.borrow();
        assert!(io(&ctx, crate::kernel::lock::holding));
        drop(modules);
        assert!(!io(&ctx, crate::kernel::lock::holding));
    }

    #[test]
    fn the_calls_own_state_comes_back_after_work_without_the_lock() {
        // Thread 7's call (last error 32) gives the lock up; thread 9's
        // call sets its own meanwhile; thread 7 goes on with its own.
        let mut shared = SharedState::default();
        shared.current_thread = 7;
        shared.last_error = 32;
        let saved = CallState::of(&shared);
        shared.current_thread = 9;
        shared.last_error = 0;
        shared.nt.in_service = true;
        saved.restore(&mut shared);
        assert_eq!((shared.current_thread, shared.last_error, shared.nt.in_service), (7, 32, false));
    }

    #[test]
    fn the_calls_own_state_comes_back_with_the_lock() {
        // Whatever gives the lock up in the middle of a call (here
        // `unlocked`, as every wait does) gets the call's state back.
        let ctx = ApiContext::default();
        let (_hold, _scope) = testing::enter(&ctx, "WaitForSingleObject");
        {
            let mut shared = ctx.shared.borrow_mut();
            (shared.current_thread, shared.last_error) = (7, 32);
        }
        crate::kernel::lock::unlocked(|| {
            let mut shared = ctx.shared.borrow_mut();
            (shared.current_thread, shared.last_error, shared.nt.in_service) = (9, 0, true);
        });
        let shared = ctx.shared.borrow();
        assert_eq!((shared.current_thread, shared.last_error, shared.nt.in_service), (7, 32, false));
    }

    #[test]
    fn a_lookup_runs_without_the_lock_in_any_call() {
        let ctx = ApiContext::default();
        let (_hold, _scope) = testing::enter(&ctx, "gethostbyname");
        assert!(!blocking(&ctx, crate::kernel::lock::holding));
        assert!(crate::kernel::lock::holding());
    }

    /// The running thread of a process whose threads take turns on one
    /// CPU, as the hosted runner has them: whether it can come off the CPU
    /// (not the first thread, not in a callback), and how often it did.
    struct OneCpu {
        thread: u32,
        can_suspend: bool,
        others_running: bool,
        suspended: u32,
    }

    impl OneCpu {
        fn new() -> Self {
            Self { thread: 9, can_suspend: true, others_running: false, suspended: 0 }
        }
    }

    impl crate::kernel::memory::GuestMemory for OneCpu {
        fn read_bytes(&mut self, _va: u32, _len: usize) -> Option<Vec<u8>> {
            None
        }
        fn write_bytes(&mut self, _va: u32, _bytes: &[u8]) -> Option<()> {
            None
        }
        fn write_u32(&mut self, _va: u32, _value: u32) -> Option<()> {
            None
        }
        fn current_thread(&self) -> u32 {
            self.thread
        }
        fn others_running(&self) -> bool {
            self.others_running
        }
        fn suspend_thread(&mut self) -> bool {
            self.suspended += u32::from(self.can_suspend);
            self.can_suspend
        }
    }

    /// Work that goes on once its gate opens (or after 10 s), and says on
    /// which host thread it ran.
    struct Shade {
        gate: std::sync::Arc<std::sync::atomic::AtomicBool>,
        ran_on: Option<std::thread::ThreadId>,
    }

    impl Shade {
        fn new(open: bool) -> Self {
            Self { gate: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(open)), ran_on: None }
        }

        fn run(&mut self) {
            let started = std::time::Instant::now();
            while !self.gate.load(std::sync::atomic::Ordering::SeqCst) && started.elapsed() < std::time::Duration::from_secs(10) {
                std::thread::yield_now();
            }
            self.ran_on = Some(std::thread::current().id());
        }
    }

    const FRAME: u64 = 1920 * 1080;

    #[test]
    fn a_big_draw_is_shaded_with_its_thread_off_the_cpu() {
        // VLC redrew its 1080p frame every 80 ms and each draw took
        // 100 ms in the call; on the hosted runner's one CPU its decoder
        // and input threads hardly ran, and the clip never reached its
        // end (#168). The thread now comes off the CPU, as in a wait.
        let ctx = ApiContext::default();
        let mut memory = OneCpu::new();
        let work = Shade::new(false);
        let gate = work.gate.clone();
        assert!(start_off_cpu(&ctx, &mut memory, FRAME, work, Shade::run).is_none(), "started");
        assert_eq!(memory.suspended, 1, "off the CPU");
        // The call made again while the work runs: off the CPU again.
        assert!(matches!(resume_off_cpu::<Shade>(&ctx, &mut memory, 9), Resumed::Away));
        assert_eq!(memory.suspended, 2);
        // Another thread, or another process, has none.
        assert!(matches!(resume_off_cpu::<Shade>(&ctx, &mut memory, 8), Resumed::Nothing));
        assert!(matches!(resume_off_cpu::<Shade>(&ApiContext::default(), &mut memory, 9), Resumed::Nothing));
        gate.store(true, std::sync::atomic::Ordering::SeqCst);
        let started = std::time::Instant::now();
        let done = loop {
            match resume_off_cpu::<Shade>(&ctx, &mut memory, 9) {
                Resumed::Done(work) => break work,
                Resumed::Away => assert!(started.elapsed() < std::time::Duration::from_secs(10)),
                Resumed::Nothing => panic!("the work went missing"),
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        };
        assert!(done.ran_on.is_some_and(|t| t != std::thread::current().id()), "shaded on a host thread of its own");
        assert!(matches!(resume_off_cpu::<Shade>(&ctx, &mut memory, 9), Resumed::Nothing), "handed back once");
    }

    #[test]
    fn a_draw_stays_in_the_call_when_its_thread_should_not_come_off_the_cpu() {
        let ctx = ApiContext::default();
        let check = |memory: &mut OneCpu, pixels: u64, why: &str| {
            let back = start_off_cpu(&ctx, memory, pixels, Shade::new(true), Shade::run);
            assert!(back.is_some_and(|w| w.ran_on.is_none()), "{why}: given back, not started");
            assert_eq!(memory.suspended, 0, "{why}: still on the CPU");
        };
        // Small: a thread of its own would cost more than it gives.
        check(&mut OneCpu::new(), OFF_CPU_PIXELS - 1, "a small draw");
        // Threads on CPUs of their own (bare metal, OTW_PARALLEL_THREADS):
        // `rendering` gives the lock up for them instead.
        let mut parallel = OneCpu::new();
        parallel.others_running = true;
        check(&mut parallel, FRAME, "threads on CPUs of their own");
        // The first thread, or one inside a callback, cannot come off.
        let mut first = OneCpu::new();
        first.can_suspend = false;
        check(&mut first, FRAME, "a thread that cannot come off the CPU");
        // The process's state borrowed across the call: no other thread
        // may get at it.
        let shared = ctx.shared.borrow();
        check(&mut OneCpu::new(), FRAME, "state in use");
        drop(shared);
    }

    #[test]
    fn a_thread_that_cannot_come_off_again_waits_for_its_draw() {
        let ctx = ApiContext::default();
        let mut memory = OneCpu::new();
        let work = Shade::new(false);
        let gate = work.gate.clone();
        assert!(start_off_cpu(&ctx, &mut memory, FRAME, work, Shade::run).is_none());
        memory.can_suspend = false;
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(20));
            gate.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        assert!(matches!(resume_off_cpu::<Shade>(&ctx, &mut memory, 9), Resumed::Done(w) if w.ran_on.is_some()));
    }

    #[test]
    fn a_panic_in_the_work_comes_back_to_the_call() {
        let ctx = ApiContext::default();
        let mut memory = OneCpu::new();
        assert!(start_off_cpu(&ctx, &mut memory, FRAME, (), |_| panic!("shading failed")).is_none());
        memory.can_suspend = false;
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| resume_off_cpu::<()>(&ctx, &mut memory, 9)));
        assert!(caught.is_err());
    }
}

/// The calls, each with its disk work done without the lock: what they
/// find, refuse and make is what they did with it held.
#[cfg(test)]
mod call_tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::kernel::pe::ImportName;
    use crate::win32::nt6::testing::Sparse;
    use crate::win32::GuestMemory;
    use std::path::PathBuf;

    /// A test's own drive C:.
    struct Drive(PathBuf);

    impl Drive {
        fn new(tag: &str) -> Self {
            let root = std::env::temp_dir().join(format!("otw-slow-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("Profile")).unwrap();
            crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(root.clone()));
            Self(root)
        }
    }

    impl Drop for Drive {
        fn drop(&mut self) {
            crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const PATH: u32 = 0x1000;
    const OTHER: u32 = 0x1400;
    const DATA: u32 = 0x2000;

    /// Make the call a program makes, as the bare-metal kernel runs it
    /// (its own thread holding the process's lock); its value, and
    /// whether its work ran without the lock each time it did some.
    fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> (u32, Vec<bool>) {
        let (_hold, _scope) = testing::enter(ctx, name);
        let value = crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value;
        assert!(crate::kernel::lock::holding(), "{name} returned without the lock");
        (value, take_released())
    }

    fn text(memory: &mut Sparse, va: u32, text: &str) {
        memory.write_bytes(va, format!("{text}\0").as_bytes());
    }

    fn last_error(ctx: &ApiContext) -> u32 {
        ctx.shared.borrow().last_error
    }

    #[test]
    fn a_sleep_comes_back_with_the_sleeping_threads_last_error() {
        // Thread 7's call failed (last error 32), then it sleeps; thread
        // 9's call, made meanwhile, sets the process's to its own. Thread
        // 7's GetLastError after the sleep must still say 32 (#103).
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let state = std::rc::Rc::as_ptr(&ctx.shared) as usize;
        for _ in 0..20 {
            let (lock, hold, _scope) = testing::enter_with_lock(&ctx, "Sleep");
            {
                let mut shared = ctx.shared.borrow_mut();
                (shared.current_thread, shared.last_error) = (7, 32);
            }
            let other = lock.clone();
            let thread = std::thread::spawn(move || {
                other.acquire();
                // SAFETY: the process's state, touched only with its lock
                // (as another thread of the process does).
                let shared = unsafe { &*(state as *const std::cell::RefCell<SharedState>) };
                {
                    let mut shared = shared.borrow_mut();
                    (shared.current_thread, shared.last_error) = (9, 0);
                }
                other.release();
            });
            crate::win32::dispatch_with_memory(&ctx, &mut memory, "KERNEL32.dll", &ImportName::ByName("Sleep".into()), &[30], 0).unwrap();
            assert!(crate::kernel::lock::holding());
            // The other call ran during the sleep (the lock was held
            // otherwise); if it did not get to, try again.
            let ran_meanwhile = thread.is_finished();
            let shared = (ctx.shared.borrow().current_thread, ctx.shared.borrow().last_error);
            drop(hold);
            thread.join().unwrap();
            if ran_meanwhile {
                assert_eq!(shared, (7, 32));
                return;
            }
        }
        panic!("the other thread never took the lock during a sleep");
    }

    #[test]
    fn a_file_is_opened_and_written_back_without_the_lock() {
        // Firefox's IndexedDB and SQLite files: opening one read it whole,
        // closing it wrote it whole, with every other thread of Firefox
        // waiting for the lock (#89).
        let drive = Drive::new("open");
        std::fs::write(drive.0.join("Profile/prefs.js"), b"user_pref(1);").unwrap();
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        text(&mut memory, PATH, "C:\\PROFILE\\PREFS.JS");
        // GENERIC_READ | GENERIC_WRITE, no sharing, OPEN_EXISTING.
        let (handle, released) = call(&ctx, &mut memory, "CreateFileA", &[PATH, 0xC000_0000, 0, 0, 3, 0x80, 0]);
        assert_ne!(handle, u32::MAX);
        assert_eq!(released, [true], "found and read without the lock (once)");
        assert_eq!(last_error(&ctx), 0);
        assert_eq!(ctx.shared.borrow().file_paths.get(&handle).map(Vec::as_slice), Some(b"C:\\PROFILE\\PREFS.JS".as_slice()));
        // Its share mode was taken when it was published: another open
        // is refused (ERROR_SHARING_VIOLATION), its work done without the
        // lock too.
        let (refused, released) = call(&ctx, &mut memory, "CreateFileA", &[PATH, 0x8000_0000, 1, 0, 3, 0x80, 0]);
        assert_eq!((refused, last_error(&ctx), released.as_slice()), (u32::MAX, 32, [true].as_slice()));
        // Written (in memory), then written back as the handle closes.
        assert_eq!(crate::win32::crt::seek_file(&ctx, handle, 0, 0), Some(0));
        assert_eq!(crate::win32::crt::write_file(&ctx, &mut crate::win32::heap::NoGuestMemory, handle, b"user_pref(2);"), Some(13));
        let (closed, released) = call(&ctx, &mut memory, "CloseHandle", &[handle]);
        assert_eq!(closed, 1);
        assert!(released.contains(&true), "written back without the lock");
        assert!(!ctx.shared.borrow().files.contains_key(&handle));
        assert_eq!(std::fs::read(drive.0.join("Profile/prefs.js")).unwrap(), b"user_pref(2);");
        // Closed, it no longer holds its share: the file opens again.
        let (again, _) = call(&ctx, &mut memory, "CreateFileA", &[PATH, 0x8000_0000, 1, 0, 3, 0x80, 0]);
        assert_ne!(again, u32::MAX);
    }

    #[test]
    fn a_file_is_read_and_written_without_the_lock_each_at_its_place() {
        // #1825: a ReadFile the partition's cache did not have waited for
        // the disk (a USB stick: milliseconds) holding the process's lock,
        // and Firefox's other threads with it.
        let drive = Drive::new("readwrite");
        std::fs::write(drive.0.join("Profile/places.sqlite"), b"0123456789abcdef").unwrap();
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        text(&mut memory, PATH, "C:\\Profile\\places.sqlite");
        let (handle, _) = call(&ctx, &mut memory, "CreateFileA", &[PATH, 0xC000_0000, 3, 0, 3, 0x80, 0]);
        assert_ne!(handle, u32::MAX);
        const COUNT: u32 = 0x3000;
        const OVERLAPPED: u32 = 0x3100;
        let (read, released) = call(&ctx, &mut memory, "ReadFile", &[handle, DATA, 4, COUNT, 0]);
        assert_eq!(read, 1);
        assert!(released.contains(&true), "read without the lock: {released:?}");
        assert_eq!(memory.read_bytes(DATA, 4).unwrap(), b"0123");
        // From an OVERLAPPED's offset on a synchronous handle (as SQLite
        // reads its pages): there, the position past it after.
        memory.write_u32(OVERLAPPED + 8, 10);
        memory.write_u32(OVERLAPPED + 12, 0);
        memory.write_u32(OVERLAPPED + 16, 0);
        let (read, released) = call(&ctx, &mut memory, "ReadFile", &[handle, DATA, 3, COUNT, OVERLAPPED]);
        assert_eq!(read, 1);
        assert!(released.contains(&true), "{released:?}");
        assert_eq!(memory.read_bytes(DATA, 3).unwrap(), b"abc");
        assert_eq!(memory.read_u32(COUNT), Some(3));
        assert_eq!(crate::win32::crt::seek_file(&ctx, handle, 0, 1), Some(13));
        // Written the same way.
        memory.write_bytes(DATA, b"XY");
        memory.write_u32(OVERLAPPED + 8, 2);
        let (written, released) = call(&ctx, &mut memory, "WriteFile", &[handle, DATA, 2, COUNT, OVERLAPPED]);
        assert_eq!(written, 1);
        assert!(released.contains(&true), "written without the lock: {released:?}");
        assert_eq!(crate::win32::crt::seek_file(&ctx, handle, 0, 1), Some(4));
        call(&ctx, &mut memory, "CloseHandle", &[handle]);
        assert_eq!(std::fs::read(drive.0.join("Profile/places.sqlite")).unwrap(), b"01XY456789abcdef");
    }

    #[test]
    fn set_file_information_by_handle_sets_the_end_of_file_and_asks_about_an_allocation() {
        // FileEndOfFileInfo and FileAllocationInfo did nothing and said
        // yes (#1828).
        let drive = Drive::new("eof");
        std::fs::write(drive.0.join("Profile/cache.bin"), b"0123456789").unwrap();
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        text(&mut memory, PATH, "C:\\Profile\\cache.bin");
        let (handle, _) = call(&ctx, &mut memory, "CreateFileA", &[PATH, 0xC000_0000, 3, 0, 3, 0x80, 0]);
        assert_ne!(handle, u32::MAX);
        let set = |memory: &mut Sparse, handle: u32, class: u64, length: u64| {
            crate::win32::nt::call(&ctx, memory, "SetFileInformationByHandle", &[u64::from(handle), class, u64::from(DATA), length]).unwrap().value
        };
        memory.write_bytes(DATA, &4u64.to_le_bytes());
        assert_eq!(set(&mut memory, handle, 6, 8), 1);
        assert_eq!(crate::win32::crt::file_size(&ctx, handle), Some(4));
        // An allocation leaves the size.
        memory.write_bytes(DATA, &4096u64.to_le_bytes());
        assert_eq!(set(&mut memory, handle, 5, 8), 1);
        assert_eq!(crate::win32::crt::file_size(&ctx, handle), Some(4));
        // Too short for a LARGE_INTEGER: ERROR_BAD_LENGTH.
        assert_eq!(set(&mut memory, handle, 6, 4), 0);
        assert_eq!(last_error(&ctx), 24);
        call(&ctx, &mut memory, "CloseHandle", &[handle]);
        assert_eq!(std::fs::read(drive.0.join("Profile/cache.bin")).unwrap(), b"0123");
        // A handle opened to read only: ERROR_ACCESS_DENIED, the file as it was.
        let (handle, _) = call(&ctx, &mut memory, "CreateFileA", &[PATH, 0x8000_0000, 3, 0, 3, 0x80, 0]);
        memory.write_bytes(DATA, &1u64.to_le_bytes());
        assert_eq!(set(&mut memory, handle, 6, 8), 0);
        assert_eq!(last_error(&ctx), 5);
        call(&ctx, &mut memory, "CloseHandle", &[handle]);
        assert_eq!(std::fs::read(drive.0.join("Profile/cache.bin")).unwrap(), b"0123");
    }

    #[test]
    fn another_thread_has_the_lock_while_a_read_waits_for_the_disk() {
        // The disk read below goes on only once another thread of the
        // process took the lock and gave it back: held across the read,
        // the other thread would wait for it and the read would give up
        // (after 10 s) with nothing seen.
        let ctx = ApiContext::default();
        let (lock, _hold, _scope) = testing::enter_with_lock(&ctx, "ReadFile");
        let took = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (other, flag) = (lock.clone(), took.clone());
        let thread = std::thread::spawn(move || {
            other.acquire();
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
            other.release();
        });
        let seen = io(&ctx, || {
            let started = std::time::Instant::now();
            while !took.load(std::sync::atomic::Ordering::SeqCst) && started.elapsed() < std::time::Duration::from_secs(10) {
                std::thread::yield_now();
            }
            took.load(std::sync::atomic::Ordering::SeqCst)
        });
        thread.join().unwrap();
        assert!(seen, "the other thread never had the lock during the read");
        assert!(crate::kernel::lock::holding());
    }

    #[test]
    fn what_a_file_call_finds_without_the_lock_is_reported_as_before() {
        let drive = Drive::new("errors");
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        // Not there (OPEN_EXISTING): ERROR_FILE_NOT_FOUND.
        text(&mut memory, PATH, "C:\\Profile\\missing.sqlite");
        let (handle, released) = call(&ctx, &mut memory, "CreateFileA", &[PATH, 0x8000_0000, 3, 0, 3, 0x80, 0]);
        assert_eq!((handle, last_error(&ctx), released.as_slice()), (u32::MAX, 2, [true].as_slice()));
        // CREATE_NEW over a file that is there: ERROR_FILE_EXISTS.
        std::fs::write(drive.0.join("Profile/there.txt"), b"x").unwrap();
        text(&mut memory, PATH, "C:\\Profile\\there.txt");
        let (handle, _) = call(&ctx, &mut memory, "CreateFileA", &[PATH, 0x4000_0000, 0, 0, 1, 0x80, 0]);
        assert_eq!((handle, last_error(&ctx)), (u32::MAX, 80));
        // Attributes: a folder, a file, nothing.
        text(&mut memory, PATH, "C:\\Profile");
        assert_eq!(call(&ctx, &mut memory, "GetFileAttributesA", &[PATH]), (0x10, vec![true]));
        text(&mut memory, PATH, "C:\\Profile\\there.txt");
        assert_eq!(call(&ctx, &mut memory, "GetFileAttributesA", &[PATH]).0, 0x20);
        text(&mut memory, PATH, "C:\\Profile\\gone.txt");
        assert_eq!(call(&ctx, &mut memory, "GetFileAttributesA", &[PATH]).0, u32::MAX);
        assert_eq!(last_error(&ctx), 2);
        memory.write_bytes(PATH, &crate::win32::nt6::testing::wide("C:\\Profile\\there.txt"));
        let (found, released) = call(&ctx, &mut memory, "GetFileAttributesExW", &[PATH, 0, DATA]);
        assert_eq!((found, released.as_slice()), (1, [true].as_slice()));
        assert_eq!(memory.read_u32(DATA + 32), Some(1), "its size");
    }

    #[test]
    fn a_files_times_by_path_and_by_handle_agree() {
        // The .NET Framework's loader reads an assembly's write time and
        // size with GetFileAttributesEx and again, from the open file,
        // with GetFileInformationByHandle; when they differ it takes the
        // file as changed under it and stops with "CLR error 80004005".
        // GetFileInformationByHandle wrote no times at all (#57).
        let drive = Drive::new("times");
        std::fs::write(drive.0.join("Profile/mscorlib.dll"), b"MZ...").unwrap();
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        memory.write_bytes(PATH, &crate::win32::nt6::testing::wide("C:\\Profile\\mscorlib.dll"));
        assert_eq!(call(&ctx, &mut memory, "GetFileAttributesExW", &[PATH, 0, DATA]).0, 1);
        let by_path: Vec<u64> = (0..3).map(|i| memory.read_u64(DATA + 4 + i * 8).unwrap()).collect();
        text(&mut memory, 0x1800, "C:\\Profile\\mscorlib.dll");
        let (handle, _) = call(&ctx, &mut memory, "CreateFileA", &[0x1800, 0x8000_0000, 1, 0, 3, 0x80, 0]);
        assert_ne!(handle, u32::MAX);
        let info = crate::win32::nt::call(&ctx, &mut memory, "GetFileInformationByHandle", &[handle as u64, OTHER as u64]);
        assert_eq!(info.map(|outcome| outcome.value), Some(1));
        let by_handle: Vec<u64> = (0..3).map(|i| memory.read_u64(OTHER + 4 + i * 8).unwrap()).collect();
        // Creation and write times must agree exactly (the loader compares
        // the write time). The access time is the host's: opening the file
        // may move it on (macOS's APFS updates it on a read open), so by
        // handle it is only never earlier (#57).
        assert_eq!((by_path[0], by_path[2]), (by_handle[0], by_handle[2]), "creation and write times");
        assert!(by_handle[1] >= by_path[1], "the access time went back: {by_path:?} then {by_handle:?}");
        assert!(by_path[2] > 116_444_736_000_000_000, "the file's own write time: {:#x}", by_path[2]);
        assert_eq!(memory.read_u32(DATA + 32), Some(5));
        assert_eq!(memory.read_u32(OTHER + 36), Some(5), "nFileSizeLow");
    }

    #[test]
    fn folders_are_made_listed_and_files_moved_and_deleted_without_the_lock() {
        let drive = Drive::new("folders");
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        text(&mut memory, PATH, "C:\\Profile\\storage");
        assert_eq!(call(&ctx, &mut memory, "CreateDirectoryA", &[PATH, 0]), (1, vec![true, true]));
        assert!(drive.0.join("Profile/storage").is_dir());
        // There already: ERROR_ALREADY_EXISTS.
        assert_eq!(call(&ctx, &mut memory, "CreateDirectoryA", &[PATH, 0]).0, 0);
        assert_eq!(last_error(&ctx), 183);
        for name in ["1", "2", "3"] {
            std::fs::write(drive.0.join("Profile/storage").join(name), name).unwrap();
        }
        text(&mut memory, PATH, "C:\\Profile\\storage\\*");
        let (search, released) = call(&ctx, &mut memory, "FindFirstFileA", &[PATH, DATA]);
        assert_ne!(search, u32::MAX);
        assert!(!released.is_empty() && released.iter().all(|r| *r), "{released:?}");
        // "." and ".." first, as Windows lists a folder that is not a
        // drive's root (#482), then the three files.
        assert_eq!(ctx.shared.borrow().finds[&search].entries.len(), 5);
        // MoveFileEx (MOVEFILE_REPLACE_EXISTING) over a file there.
        text(&mut memory, PATH, "C:\\Profile\\storage\\1");
        text(&mut memory, OTHER, "C:\\Profile\\storage\\2");
        assert_eq!(call(&ctx, &mut memory, "MoveFileExA", &[PATH, OTHER, 1]), (1, vec![true]));
        assert_eq!(std::fs::read(drive.0.join("Profile/storage/2")).unwrap(), b"1");
        assert!(!drive.0.join("Profile/storage/1").exists());
        // Without MOVEFILE_REPLACE_EXISTING: ERROR_ALREADY_EXISTS, nothing moved.
        text(&mut memory, PATH, "C:\\Profile\\storage\\3");
        assert_eq!(call(&ctx, &mut memory, "MoveFileExA", &[PATH, OTHER, 0]).0, 0);
        assert_eq!(last_error(&ctx), 183);
        assert!(drive.0.join("Profile/storage/3").exists());
        // Deleted; a file open without FILE_SHARE_DELETE is not.
        assert_eq!(call(&ctx, &mut memory, "DeleteFileA", &[PATH]), (1, vec![true]));
        assert!(!drive.0.join("Profile/storage/3").exists());
        let (open, _) = call(&ctx, &mut memory, "CreateFileA", &[OTHER, 0x8000_0000, 1, 0, 3, 0x80, 0]);
        assert_ne!(open, u32::MAX);
        assert_eq!(call(&ctx, &mut memory, "DeleteFileA", &[OTHER]), (0, vec![true]));
        assert_eq!(last_error(&ctx), 32);
        call(&ctx, &mut memory, "CloseHandle", &[open]);
        assert_eq!(call(&ctx, &mut memory, "DeleteFileA", &[OTHER]).0, 1);
    }

    #[test]
    fn a_file_is_flushed_to_its_disk_without_the_lock_and_only_by_a_handle_that_writes() {
        // #1833: FlushFileBuffers said yes and did nothing, so SQLite's
        // commit stayed in memory for up to 4 s. Now the held changes are
        // written back and the drive's cache flushed, the disk work done
        // without the process's lock, as ReadFile's and WriteFile's.
        let drive = Drive::new("flush");
        std::fs::write(drive.0.join("Profile/places.sqlite"), b"SQLite format 3\0").unwrap();
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        text(&mut memory, PATH, "C:\\Profile\\places.sqlite");
        // GENERIC_READ | GENERIC_WRITE, sharing read and write, OPEN_EXISTING.
        let (writer, _) = call(&ctx, &mut memory, "CreateFileA", &[PATH, 0xC000_0000, 3, 0, 3, 0x80, 0]);
        memory.write_bytes(DATA, b"commit");
        assert_eq!(call(&ctx, &mut memory, "WriteFile", &[writer, DATA, 6, 0, 0]).0, 1);
        assert_eq!(call(&ctx, &mut memory, "FlushFileBuffers", &[writer]), (1, vec![true]), "flushed, without the lock");
        assert_eq!(std::fs::read(drive.0.join("Profile/places.sqlite")).unwrap(), b"commit format 3\0");
        // GENERIC_READ only: ERROR_ACCESS_DENIED, nothing done (the right
        // to write is what NtFlushBuffersFile asks for, ntfile1599.c).
        let (reader, _) = call(&ctx, &mut memory, "CreateFileA", &[PATH, 0x8000_0000, 3, 0, 3, 0x80, 0]);
        assert_ne!(reader, u32::MAX);
        assert_eq!(call(&ctx, &mut memory, "FlushFileBuffers", &[reader]), (0, vec![]));
        assert_eq!(last_error(&ctx), 5);
        // No handle at all: ERROR_INVALID_HANDLE, as before.
        assert_eq!(call(&ctx, &mut memory, "FlushFileBuffers", &[0x7654]).0, 0);
        assert_eq!(last_error(&ctx), 6);
        for handle in [writer, reader] {
            call(&ctx, &mut memory, "CloseHandle", &[handle]);
        }
    }
}
