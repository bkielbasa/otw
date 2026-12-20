//! Threads and synchronisation: `CreateThread`, events, mutexes,
//! semaphores, critical sections, thread-local storage and the wait
//! functions.
//!
//! The kernel runs a process's threads one at a time and switches only when
//! the running one waits. A thread that waits on something not yet
//! signalled comes off the CPU (its wait is made again when it next runs);
//! the first thread instead gives the CPU to the threads that can go on,
//! in turn, until its wait is over. A new thread first sends
//! `DLL_THREAD_ATTACH` to the loaded DLLs, as Windows does.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::win32::{ApiContext, ApiOutcome, GuestMemory, ThreadRun};

const WAIT_OBJECT_0: u32 = 0;
const WAIT_TIMEOUT: u32 = 0x102;
const WAIT_ABANDONED_0: u32 = 0x80;
const ERROR_ALREADY_EXISTS: u32 = 183;
const ERROR_INVALID_HANDLE: u32 = 6;
const WAIT_FAILED: u32 = u32::MAX;
const INFINITE: u32 = u32::MAX;
const STILL_ACTIVE: u32 = 0x103;
const CREATE_SUSPENDED: u32 = 0x4;
/// CreateThread's flag that makes its stack size the reserve.
const STACK_SIZE_PARAM_IS_A_RESERVATION: u32 = 0x1_0000;
/// A thread's stack reserve: a program's default (its SizeOfStackReserve,
/// which linkers make 1 MB), and the step a larger one is rounded to.
const STACK_RESERVE: u32 = 0x10_0000;

/// The stack (reserved) a new thread gets for CreateThread's size and
/// flags. Without STACK_SIZE_PARAM_IS_A_RESERVATION the size is what is
/// committed at first, and the thread still has the default reserve to
/// grow into (more, rounded up to 1 MB, for a larger size). LibreOffice
/// starts threads with 64 KB through _beginthreadex: given only that,
/// one of them wrote past its stack on bare metal (#482).
fn thread_stack(size: u32, flags: u32) -> u32 {
    if size != 0 && flags & STACK_SIZE_PARAM_IS_A_RESERVATION != 0 {
        return size;
    }
    size.max(1).div_ceil(STACK_RESERVE).saturating_mul(STACK_RESERVE)
}

/// A waitable object.
#[derive(Clone, Debug)]
pub enum Object {
    Event { manual: bool, signaled: bool },
    /// `abandoned`: its owner ended holding it, and no wait has taken it
    /// since (that one gets WAIT_ABANDONED).
    Mutex { owner: u32, count: u32, abandoned: bool },
    Semaphore { count: u32, max: u32 },
    Thread { id: u32, exit: Option<u32> },
    /// A thread of another process (OpenThread): signalled once it ended.
    RemoteThread { id: u32, pid: u32 },
    /// A program started with CreateProcess (its process or main thread).
    Process { pid: u32, exit: Option<u32> },
    /// A waitable timer: signalled from its due time (in VM ticks); an
    /// auto-reset one is taken by a wait and, if periodic, set again.
    Timer { manual: bool, due: Option<u64>, period: u64 },
}

/// What a thread that came off the CPU waits for.
#[derive(Clone, Debug, Default)]
pub struct Wait {
    handles: Vec<u32>,
    all: bool,
    /// A critical section to own.
    section: u32,
    /// Ticks when it gives up waiting.
    deadline: Option<u64>,
    /// Messages also end the wait.
    messages: bool,
    /// WaitOnAddress: the address and the value it had; a different value
    /// ends the wait.
    address: u32,
    compare: Vec<u8>,
    /// The timeout the wait was made with (to tell the same call made
    /// again from another).
    timeout: u32,
    /// A slim reader/writer lock to take (shared or exclusive).
    srw: u32,
    srw_exclusive: bool,
    /// A wake-up on this address (condition variable, WakeByAddress*)
    /// ends the wait: the address's wake count when it began.
    wake_key: u32,
    wake_count: u64,
    /// An alertable wait: the calls of timers' completion routines due to
    /// the thread end it (`apc`).
    alertable: bool,
    /// The handles that are a console's input (handle, console): signalled
    /// while input waits in the console.
    inputs: Vec<(u32, u32)>,
    /// SuspendThread on the waiting thread itself (#642): the wait ends
    /// once the thread is resumed, and only then.
    until_resumed: bool,
}

/// Wake-ups of a condition variable or address: all waiters (a count),
/// or single ones not yet taken.
#[derive(Clone, Copy, Debug, Default)]
struct Wakes {
    all: u64,
    single: u32,
}

fn address_changed(memory: &mut dyn GuestMemory, wait: &Wait) -> bool {
    wait.address != 0 && memory.read_bytes(wait.address, wait.compare.len()).is_some_and(|now| now != wait.compare)
}

/// WaitOnAddress: wait until the value at `address` differs from
/// `compare` or the timeout passes. Returns whether it changed (or the
/// thread came off the CPU, to make the call again).
pub fn wait_on_address(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u32, compare: Vec<u8>, timeout: u32) -> bool {
    let wake_count = ctx.shared.borrow().sync.wakes.get(&address).map(|w| w.all).unwrap_or(0);
    let spec = Wait { address, compare, wake_key: address, wake_count, ..Wait::default() };
    !matches!(wait(ctx, memory, spec, timeout), Outcome::Timeout)
}

/// Threads and synchronisation objects of a process.
#[derive(Debug, Default)]
pub struct SyncState {
    pub objects: HashMap<u32, Object>,
    /// The handles of `objects` made as processes not known to have ended
    /// (what `refresh_processes` looks at: going through every object made
    /// each wait took a large part of Firefox's main-process lock, with
    /// thousands of events open: #102).
    processes: Vec<u32>,
    /// The threads waiting for a wake-up on an address, by bucket: what
    /// a wake-up made without the lock looks at (`lockless`).
    pub address_waiters: std::sync::Arc<crate::win32::lockless::AddressWaiters>,
    /// The time waits are checked at (VM ticks), for timers.
    now: u64,
    /// Waits of threads that are off the CPU.
    pub(crate) waits: HashMap<u32, Wait>,
    /// The waits of threads put back on the CPU, while they run: the call
    /// they make again keeps its deadline. (Only then: a thread that goes on
    /// does not wait any more, whatever it does next.)
    resumed: HashMap<u32, Wait>,
    /// Threads put back on the CPU out of a wait that have not made their
    /// call again yet: that call is not preempted (#409). Preempted there,
    /// the thread lost the wait it went on from (`resumed`), and the call
    /// made later counted wake-ups afresh: the wake-all that had put it
    /// back was lost, and VLC's threads slept for good.
    remaking: HashSet<u32>,
    /// Calls that do something before they wait, by the thread off the CPU
    /// in their wait: the call, its arguments and the step it waits at
    /// (`made_again`).
    before_wait: HashMap<u32, (&'static str, Vec<u32>, u32)>,
    /// Wake-ups by address.
    wakes: HashMap<u32, Wakes>,
    /// Thread-local storage of threads other than the first, by (thread, slot).
    tls: HashMap<(u32, u32), u32>,
    /// Start routines of new threads and their parameters (pointer-sized:
    /// a 64-bit program's whole, #283), by start token.
    pub(crate) starts: HashMap<u32, (u32, u64)>,
    next_start: u32,
    /// Modules that asked for no thread notifications.
    pub quiet_modules: HashSet<u32>,
    /// When the running thread got the CPU (64-bit processes are
    /// time-sliced at API calls).
    slice_start: Option<std::time::Instant>,
    /// The main thread is letting others run.
    preempting: bool,
    /// The critical sections the program made (InitializeCriticalSection)
    /// or waited for, by address: where `held_beneath` looks for one a
    /// thread under the running one on the host stack holds (#475).
    sections: BTreeSet<u32>,
    /// Threads whose exception is put off for a section held under them
    /// (`put_off_dispatch`), and since when.
    put_off_since: HashMap<u32, std::time::Instant>,
    /// Threads that came off the CPU in Sleep(0) (`yield_cpu`): the call
    /// made again when they next run returns at once.
    yielded: HashSet<u32>,
    /// A thread that kept the CPU inside a callback the subsystem made
    /// (it cannot come off the CPU there): the thread, the callback's
    /// outermost level, and since when.
    in_callback: Option<(u32, u32, std::time::Instant)>,
    /// The last error of each thread off the CPU, and of each 32-bit
    /// thread on a CPU of its own (#395).
    last_errors: HashMap<u32, u32>,
    /// The TEB of each thread of a 64-bit process that made a call (which
    /// hold their TLS slots).
    pub tebs: HashMap<u32, u32>,
    /// The number of threads waiting in the subsystem for each slim
    /// reader/writer lock (while any do, the lock's waiters bit is set).
    srw_waiters: HashMap<u32, u32>,
    /// Events, mutexes and semaphores shared with other processes (their
    /// state in `kobj`): named ones, ones given to another process
    /// (DuplicateHandle) and ones another gave this one. Each handle with
    /// this process's id. The others stay here: a wait on them takes no
    /// lock but the process's.
    shared: HashMap<u32, u32>,
    /// Waitable timers' completion routines.
    pub apcs: crate::win32::apc::Apcs,
    /// Built-in threads running the program's code as their own, by
    /// thread (`own_code`).
    pub own_code: HashMap<u32, crate::win32::own_code::Running>,
    /// This process's threads a handle was made for (CreateThread,
    /// OpenThread, DuplicateHandle), each with its exit code once it
    /// ended: kept when every handle to it is closed (#305), for
    /// `thread_exists`, `thread_ended` and a handle made to it later.
    threads: HashMap<u32, Option<u32>>,
    /// The exit code of the thread that ended last (#594: a process whose
    /// first thread ended goes on while it has others, and ends with the
    /// last one's code).
    last_exit: Option<u32>,
    /// `kobj::TERMINATIONS` as [`ended_by_another`] last looked, and the
    /// exit code another process ended this one with once it saw it did
    /// (#770).
    seen_terminations: u64,
    ended_by: Option<u32>,
    /// Handles the program closed (#305): a later use fails with
    /// ERROR_INVALID_HANDLE, as on Windows. (Numbers are never given out
    /// twice, so none of these names another object.)
    closed: HashSet<u32>,
    /// Closed handles whose object a wait under way still holds (on
    /// Windows a wait keeps a reference to its objects): gone once no
    /// wait has them (`sweep`).
    zombies: HashSet<u32>,
    /// The handles of the wait each thread is in now, while it is in it
    /// (a thread off the CPU has its wait in `waits` instead).
    active: HashMap<u32, Vec<u32>>,
}

impl SyncState {
    /// Process `pid` inherited a handle to a shared event, mutex or
    /// semaphore (`spawn::prepare`), by its parent's number for it: its
    /// state is in `kobj`. (`adopt` takes in only `kobj`'s own numbers,
    /// and the parent's are its own, #296.)
    pub fn inherited(&mut self, pid: u32, handle: u32) {
        self.shared.insert(handle, pid);
    }

    /// A process or thread handle the process inherited (`spawn::prepare`),
    /// at its parent's number for it, as `handed_down` made it (#299).
    pub fn inherit_object(&mut self, handle: u32, object: Object) {
        if matches!(object, Object::Process { exit: None, .. }) {
            self.processes.push(handle);
        }
        self.objects.insert(handle, object);
    }

    /// A thread's last error.
    pub fn last_error_of(&self, thread: u32) -> u32 {
        self.last_errors.get(&thread).copied().unwrap_or(0)
    }

    pub fn set_last_error_of(&mut self, thread: u32, error: u32) {
        self.last_errors.insert(thread, error);
    }

    /// Whether `thread` is off the CPU, waiting.
    pub fn waits_for_thread(&self, thread: u32) -> bool {
        self.waits.contains_key(&thread)
    }

    /// The timeout of the wait `thread` is off the CPU in.
    pub fn wait_timeout_of(&self, thread: u32) -> Option<u32> {
        self.waits.get(&thread).map(|w| w.timeout)
    }
}

/// If the running thread's `call(args)` is the call it came off the CPU
/// in, made again: the step it came off the CPU at (what the call did
/// before that wait, a signal or a lock given up, is done, and the call
/// only goes on from there: #127). Forgotten either way (the call
/// remembers it again if it comes off the CPU again).
pub fn made_again(ctx: &ApiContext, thread: u32, call: &'static str, args: &[u32]) -> Option<u32> {
    let (c, a, step) = ctx.shared.borrow_mut().sync.before_wait.remove(&thread)?;
    (c == call && a == args).then_some(step)
}

/// The running thread comes off the CPU in `call(args)`'s wait at `step`:
/// the call made again goes on from there.
pub fn came_off_in(ctx: &ApiContext, thread: u32, call: &'static str, args: &[u32], step: u32) {
    ctx.shared.borrow_mut().sync.before_wait.insert(thread, (call, args.to_vec(), step));
}

/// Wait up to `ms` in a call the subsystem carries out for the program
/// (the service dispatcher's), letting the process's other threads run
/// meanwhile, as Sleep does. False when the thread came off the CPU: the
/// call is made again when it next runs, and must go on from where it was.
///
/// A thread alone in its process waits the whole time too: it is the same
/// wait (it used to sleep at most 50 ms, #448).
pub fn pause(ctx: &ApiContext, memory: &mut dyn GuestMemory, ms: u32) -> bool {
    !matches!(wait(ctx, memory, Wait::default(), ms), Outcome::Suspended)
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetCurrentThreadId" => 0,
        "SetEvent" | "ResetEvent" | "PulseEvent" | "ReleaseMutex" | "Sleep" | "ExitThread"
        | "ResumeThread" | "SuspendThread" | "EnterCriticalSection" | "LeaveCriticalSection"
        | "TryEnterCriticalSection" | "InitializeCriticalSection" | "DeleteCriticalSection"
        | "ReinitializeCriticalSection" | "OTW_ThreadStart" | "TlsGetValue"
        | "DisableThreadLibraryCalls" => 1,
        "OTW_RunDll32" | "OTW_RegSvr32" => 0,
        "WaitForSingleObject" | "SleepEx" | "GetExitCodeThread" | "TlsSetValue" | "TerminateThread"
        | "GetExitCodeProcess"
        | "InitializeCriticalSectionAndSpinCount" => 2,
        "InitializeCriticalSectionEx" => 3,
        "CreateMutexA" | "CreateMutexW" | "OpenMutexA" | "OpenMutexW" | "OpenEventA" | "OpenEventW"
        | "OpenSemaphoreA" | "OpenSemaphoreW" | "ReleaseSemaphore" | "WaitForSingleObjectEx" | "OpenThread" => 3,
        "CreateEventA" | "CreateEventW" | "CreateSemaphoreA" | "CreateSemaphoreW"
        | "WaitForMultipleObjects" => 4,
        "WaitForMultipleObjectsEx" | "MsgWaitForMultipleObjects" | "MsgWaitForMultipleObjectsEx" => 5,
        "CreateThread" => 6,
        "CreateProcessA" | "CreateProcessW" => 10,
        _ => return None,
    })
}

fn name_arg(memory: &mut dyn GuestMemory, va: u32, wide: bool) -> Option<String> {
    if va == 0 {
        return None;
    }
    let name = if wide {
        String::from_utf16_lossy(&crate::win32::unicode::read_wstr(memory, va))
    } else {
        String::from_utf8_lossy(&crate::win32::read_cstr(memory, va)).into_owned()
    };
    // (An empty name is no name.)
    (!name.is_empty()).then_some(name)
}

/// Take the running thread off the CPU until a message comes for it, if
/// it can come off (another thread is under it): GetMessage is then made
/// again when it next runs. A thread that cannot (the first, or one that
/// is inside a callback) waits where it is.
pub fn suspend_for_messages(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    let thread = memory.current_thread();
    if !memory.suspend_thread() {
        return false;
    }
    let wait = Wait { messages: true, timeout: INFINITE, ..Wait::default() };
    ctx.shared.borrow_mut().sync.waits.insert(thread, wait);
    true
}

/// Whether the calling thread's process is ending: it exits (or faulted)
/// or another process ended it. Every wait then returns at once, without
/// giving the process's lock up (`wait`: `Outcome::Timeout`), so a call
/// that waits in a loop of its own (`Sleep` until something comes) must
/// leave its loop when this says so: it went round for good holding the
/// lock, and the thread ending the process waited for it for ever (#472:
/// ILSpy's single-instance pipe server in a blocking ConnectNamedPipe on
/// the bare-metal kernel, where a thread cannot come off the CPU).
pub fn ending(ctx: &ApiContext, memory: &dyn GuestMemory) -> bool {
    memory.stopping() || crate::win32::kobj::terminated(ctx.shared.borrow().pid)
}

/// The exit code another process ended this one with (TerminateProcess,
/// a job, the end of a run), once it did. Looked up in `kobj` only when a
/// process was ended since the last look (`kobj::TERMINATIONS`): every
/// call the program makes asks.
pub fn ended_by_another(ctx: &ApiContext) -> Option<u32> {
    let now = crate::win32::kobj::TERMINATIONS.load(std::sync::atomic::Ordering::SeqCst);
    let pid = {
        let mut shared = ctx.shared.borrow_mut();
        if shared.sync.ended_by.is_some() || shared.sync.seen_terminations == now {
            return shared.sync.ended_by;
        }
        shared.sync.seen_terminations = now;
        shared.pid
    };
    let code = crate::win32::kobj::exit_code(pid).filter(|_| crate::win32::kobj::terminated(pid));
    ctx.shared.borrow_mut().sync.ended_by = code;
    code
}

/// If another process ended this one, end it here as ExitProcess would
/// (#770): what its thread is in gives way (`stopping`), no program code
/// of it runs again (no callback, no APC), and its runner unwinds out of
/// the program's code, so that its threads, CPU and memory go. (It used to
/// park the thread that saw it for good on the Linux runner.) Whether it
/// was ended.
pub fn end_if_ended_by_another(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    let Some(code) = ended_by_another(ctx) else { return false };
    memory.end_process(code);
    true
}

/// Take the running thread off the CPU for `ms` milliseconds, if it can
/// come off (another thread is under it): the call it is in is made again
/// when it next runs. A blocking read of a pipe waits this way, so the
/// thread under it (which may be the one to be written to) goes on.
pub fn nap_off_cpu(ctx: &ApiContext, memory: &mut dyn GuestMemory, ms: u32) -> bool {
    let thread = memory.current_thread();
    if !memory.suspend_thread() {
        return false;
    }
    let wait = Wait { deadline: Some(deadline_after(ms)), timeout: ms, ..Wait::default() };
    ctx.shared.borrow_mut().sync.waits.insert(thread, wait);
    true
}

/// The tick (`ApiContext::ticks`, whole milliseconds) by which `ms`
/// milliseconds from now have passed in full: a wait that times out when
/// the tick count reaches it lasted at least `ms`, as on Windows. The tick
/// count drops the part of a millisecond already gone; counted from it
/// (`ticks() + ms`), a wait made late in a millisecond ended up to 1 ms
/// early (#221). So the count starts from the next whole millisecond.
///
/// A wait of no time at all only looks: its deadline is the tick count
/// now, already reached. Counted from the next millisecond, it went
/// round again, ran other threads and slept until the next window timer;
/// Qt's event loop polls with `MsgWaitForMultipleObjectsEx(.., 0, ..)`
/// right after taking a 10 ms timer's message, found that timer due again
/// every time, and never left its loop to wait for good (#412).
fn deadline_after(ms: u32) -> u64 {
    let us = crate::win32::clock::uptime_us();
    if ms == 0 {
        return us / 1000;
    }
    us.div_ceil(1000) + ms as u64
}

/// A handle to the process `pid` started (to wait for it).
pub fn process_handle(ctx: &ApiContext, pid: u32) -> u32 {
    create(ctx, None, Object::Process { pid, exit: None })
}

/// Whether `id` is a thread of this process that has not ended.
pub fn thread_exists(ctx: &ApiContext, id: u32) -> bool {
    let shared = ctx.shared.borrow();
    id == shared.main_thread || shared.sync.threads.get(&id) == Some(&None)
}

/// This process's threads a handle was made for that have not ended
/// (whether or not a handle to them is still open).
pub fn live_threads(sync: &SyncState) -> impl Iterator<Item = u32> + '_ {
    sync.threads.iter().filter(|(_, exit)| exit.is_none()).map(|(&id, _)| id)
}

/// CloseHandle of this process's own event, mutex, semaphore, waitable
/// timer, thread or process handle, or of its handle to one shared with
/// other processes (#305). Whether it was one. The handle is invalid from
/// now on; the object goes at once, or once the waits under way on it
/// end (a wait holds its objects, as on Windows). A thread or process
/// goes on as before: only the handle closes. A shared object lives on
/// while any process has a handle to it (`kobj`); a named one's name goes
/// with its last handle.
pub fn close(ctx: &ApiContext, handle: u32) -> bool {
    // (A shared one this process has not used yet.)
    adopt(ctx, handle);
    if closed_elsewhere(ctx, handle) {
        // Another process closed it (#330): closing it again fails.
        return false;
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        let sync = &mut shared.sync;
        if !sync.objects.contains_key(&handle) && !sync.shared.contains_key(&handle) {
            return false;
        }
        if !sync.closed.insert(handle) {
            // A zombie closed again.
            return false;
        }
        // A closed timer of the process's own (its one handle) makes no
        // more calls. A shared one's routine lives while the timer does,
        // through any handle (#330: `forget_closed_timers`).
        sync.apcs.cancel(crate::win32::apc::TimerKey::Own(handle));
        sync.zombies.insert(handle);
        crate::kernel::terminate::forget_handle(shared.pid, handle);
    }
    sweep(ctx);
    true
}

/// Whether the program closed `handle` (CloseHandle), which is no longer
/// valid (#305).
pub fn was_closed(ctx: &ApiContext, handle: u32) -> bool {
    ctx.shared.borrow().sync.closed.contains(&handle) || closed_elsewhere(ctx, handle)
}

/// Whether this process's handle to a shared event, mutex, semaphore or
/// timer was closed by another process: `DuplicateHandle(this process,
/// handle, ..., DUPLICATE_CLOSE_SOURCE)` there revokes it in `kobj`
/// (`Kernel::revoke`), which this process's state does not see (#330).
/// It is then closed here as if the program had closed it: a later use
/// fails with ERROR_INVALID_HANDLE, and a wait under way on it holds the
/// object until it ends (#335). That goes for a handle this process had
/// not used yet, too.
fn closed_elsewhere(ctx: &ApiContext, handle: u32) -> bool {
    let (me, known, closed) = {
        let shared = ctx.shared.borrow();
        (shared.pid, shared.sync.shared.get(&handle).copied(), shared.sync.closed.contains(&handle))
    };
    if closed {
        return false;
    }
    let pid = match known {
        Some(pid) => pid,
        // (Not taken in yet: only a revoked handle is looked for, and only
        // while there are any.)
        None if handle >= crate::win32::kobj::FIRST_HANDLE && crate::win32::kobj::any_revoked() => me,
        None => return false,
    };
    let gone = crate::win32::kobj::with(|k| k.revoked(pid, handle) || (known.is_some() && k.get(pid, handle).is_none()));
    if !gone {
        return false;
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        let sync = &mut shared.sync;
        sync.shared.insert(handle, pid);
        sync.closed.insert(handle);
        sync.zombies.insert(handle);
    }
    sweep(ctx);
    true
}

/// Whether `handle` is one the program closed (`sync` borrowed already).
pub fn closed_in(sync: &SyncState, handle: u32) -> bool {
    sync.closed.contains(&handle)
}

/// A call given a closed handle (#305): ERROR_INVALID_HANDLE, and true.
fn refuse_closed(ctx: &ApiContext, handle: u32) -> bool {
    if !was_closed(ctx, handle) {
        return false;
    }
    ctx.shared.borrow_mut().last_error = ERROR_INVALID_HANDLE;
    true
}

/// Let go the objects of closed handles that no wait holds any more.
fn sweep(ctx: &ApiContext) {
    let gone_shared: Vec<(u32, u32)> = {
        let mut shared = ctx.shared.borrow_mut();
        let sync = &mut shared.sync;
        if sync.zombies.is_empty() {
            return;
        }
        let held: HashSet<u32> = sync
            .waits
            .values()
            .chain(sync.resumed.values())
            .flat_map(|wait| wait.handles.iter().copied())
            .chain(sync.active.values().flatten().copied())
            .collect();
        let zombies: Vec<u32> = sync.zombies.iter().copied().filter(|h| !held.contains(h)).collect();
        let mut gone_shared = Vec::new();
        for handle in zombies {
            sync.zombies.remove(&handle);
            if sync.objects.remove(&handle).is_some() {
                sync.processes.retain(|&h| h != handle);
            }
            if let Some(pid) = sync.shared.remove(&handle) {
                gone_shared.push((pid, handle));
            }
        }
        gone_shared
    };
    if !gone_shared.is_empty() {
        crate::win32::kobj::with(|k| {
            for (pid, handle) in gone_shared {
                k.close(pid, handle);
            }
        });
    }
}

/// Whether `id` is this process's first thread.
pub fn is_main_thread(ctx: &ApiContext, id: u32) -> bool {
    ctx.shared.borrow().main_thread == id
}

/// What a handle of this process's synchronization objects is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectKind {
    Event,
    Mutex,
    Semaphore,
    /// A waitable timer.
    Timer,
    Other,
}

fn object_kind_shared(pid: u32, handle: u32) -> Option<ObjectKind> {
    crate::win32::kobj::with(|k| k.sync_kind(pid, handle))
}

pub fn object_kind(ctx: &ApiContext, handle: u32) -> Option<ObjectKind> {
    let shared_with = ctx.shared.borrow().sync.shared.get(&handle).copied();
    if let Some(pid) = shared_with {
        return crate::win32::kobj::with(|k| k.sync_kind(pid, handle));
    }
    Some(match ctx.shared.borrow().sync.objects.get(&handle)? {
        Object::Event { .. } => ObjectKind::Event,
        Object::Mutex { .. } => ObjectKind::Mutex,
        Object::Semaphore { .. } => ObjectKind::Semaphore,
        Object::Timer { .. } => ObjectKind::Timer,
        _ => ObjectKind::Other,
    })
}

/// The thread id behind a thread handle (or the current thread's pseudo
/// handle).
pub fn thread_id_of(ctx: &ApiContext, memory: &dyn GuestMemory, handle: u32) -> Option<u32> {
    if handle == 0xFFFF_FFFE {
        return Some(memory.current_thread());
    }
    match ctx.shared.borrow().sync.objects.get(&handle) {
        Some(Object::Thread { id, .. }) | Some(Object::RemoteThread { id, .. }) => Some(*id),
        _ => None,
    }
}

/// Whether the thread a handle names has ended (a handle that names no
/// thread: ended).
pub fn thread_handle_ended(ctx: &ApiContext, handle: u32) -> bool {
    match ctx.shared.borrow().sync.objects.get(&handle) {
        Some(Object::Thread { exit, .. }) => exit.is_some(),
        Some(Object::RemoteThread { id, .. }) => !crate::win32::tid::alive(*id),
        _ => true,
    }
}

/// The process of another process's thread a handle names (OpenThread).
pub fn remote_thread_process(ctx: &ApiContext, handle: u32) -> Option<u32> {
    match ctx.shared.borrow().sync.objects.get(&handle) {
        Some(Object::RemoteThread { pid, .. }) => Some(*pid),
        _ => None,
    }
}

/// A new object. One with a name is the session's, in the kernel objects
/// every process sees (`kobj`): the one of that name if there is one
/// (ERROR_ALREADY_EXISTS), which may be another process's (#290).
fn create(ctx: &ApiContext, name: Option<String>, object: Object) -> u32 {
    if let Some(name) = name {
        if let Some(handle) = create_named(ctx, &name, &object) {
            return handle;
        }
    }
    let mut shared = ctx.shared.borrow_mut();
    let handle = shared.alloc_kernel_handle();
    if matches!(object, Object::Process { exit: None, .. }) {
        shared.sync.processes.push(handle);
    }
    if let Object::Thread { id, exit } = object {
        let known = shared.sync.threads.entry(id).or_insert(None);
        if exit.is_some() {
            *known = exit;
        }
        // (Readable without the process's lock, for TerminateThread: #595.)
        if known.is_none() {
            crate::kernel::terminate::note_handle(shared.pid, handle, id);
        }
    }
    shared.sync.objects.insert(handle, object);
    shared.last_error = 0;
    handle
}

/// The kernel object (`kobj`) process `pid`'s event, mutex, semaphore or
/// waitable timer becomes when other processes share it (or another
/// handle of its own names it too: DuplicateHandle, #306).
fn kernel_object(pid: u32, object: &Object) -> Option<crate::win32::kobj::Object> {
    use crate::win32::kobj::Object as Kernel;
    Some(match *object {
        Object::Event { manual, signaled } => Kernel::Event { manual, signaled },
        Object::Mutex { owner, count, abandoned } => Kernel::Mutex { owner, owner_pid: if owner != 0 { pid } else { 0 }, count, abandoned },
        Object::Semaphore { count, max } => Kernel::Semaphore { count, max },
        Object::Timer { manual, due, period } => Kernel::Timer { manual, due, period },
        _ => return None,
    })
}

/// CreateEvent, CreateMutex or CreateSemaphore with a name: a handle to
/// the session's object of that name (0 when another kind of object has
/// it, ERROR_INVALID_HANDLE). None for objects that have no names here.
fn create_named(ctx: &ApiContext, name: &str, object: &Object) -> Option<u32> {
    let pid = ctx.shared.borrow().pid;
    let kernel = kernel_object(pid, object)?;
    let key = crate::win32::kobj::object_name_for(ctx, name);
    let all = kernel.all_access();
    let made = crate::win32::kobj::with(|k| k.create_sync(pid, &key, kernel));
    // One that was there is opened with all access, if the caller's
    // AppContainer (if any) is let; one made here grants an AppContainer
    // that made it its package (#421).
    let made = match made {
        Ok((handle, true)) if !crate::win32::kobj::may_open(ctx, &key, handle, all) => {
            crate::win32::kobj::with(|k| k.close(pid, handle));
            Err(5) // ERROR_ACCESS_DENIED
        }
        // A new one, where the namespace's directory lets the caller's
        // token make it (a sandbox's lockdown token may not, #441).
        Ok((handle, false)) if !crate::win32::kobj::may_create_named(ctx, &key) => {
            crate::win32::kobj::with(|k| k.close(pid, handle));
            Err(5) // ERROR_ACCESS_DENIED
        }
        Ok((handle, false)) => {
            crate::win32::kobj::secure_default(ctx, &key, handle);
            Ok((handle, false))
        }
        other => other,
    };
    let mut shared = ctx.shared.borrow_mut();
    Some(match made {
        Ok((handle, existed)) => {
            shared.sync.shared.insert(handle, pid);
            shared.last_error = if existed { ERROR_ALREADY_EXISTS } else { 0 };
            handle
        }
        Err(code) => {
            shared.last_error = code;
            0
        }
    })
}

/// A named object just made as `handle` with SECURITY_ATTRIBUTES at
/// `attributes`: its descriptor's DACL is the object's (#421). Nothing
/// for one that was there already or has no name.
fn secure_created(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, attributes: u32) {
    let (named, existed, pid) = {
        let shared = ctx.shared.borrow();
        (shared.sync.shared.contains_key(&handle), shared.last_error == ERROR_ALREADY_EXISTS, shared.pid)
    };
    if handle == 0 || attributes == 0 || !named || existed {
        return;
    }
    if let Some(id) = crate::win32::kobj::with(|k| k.object_id(pid, handle)) {
        crate::win32::security::api::secure_new_object(ctx, memory, crate::win32::security::object_acl::Object::Kernel(id), attributes);
    }
}

/// OpenEvent, OpenMutex, OpenSemaphore: a handle to the session's object
/// of that name, if it is of `kind` (else 0: ERROR_FILE_NOT_FOUND, or
/// ERROR_INVALID_HANDLE for another kind's name).
fn open(ctx: &ApiContext, name: Option<String>, kind: ObjectKind, desired: u32) -> u32 {
    let pid = ctx.shared.borrow().pid;
    let opened = match name.map(|name| crate::win32::kobj::object_key_to_open(ctx, &name)) {
        Some(key) => crate::win32::kobj::with(|k| k.open_sync(pid, &key, kind)).and_then(|handle| {
            // What the object's DACL and label give the caller (#421, #438).
            if crate::win32::kobj::may_open(ctx, &key, handle, desired) {
                Ok(handle)
            } else {
                crate::win32::kobj::with(|k| k.close(pid, handle));
                Err(5) // ERROR_ACCESS_DENIED
            }
        }),
        None => Err(87), // ERROR_INVALID_PARAMETER
    };
    let mut shared = ctx.shared.borrow_mut();
    match opened {
        Ok(handle) => {
            shared.sync.shared.insert(handle, pid);
            handle
        }
        Err(code) => {
            shared.last_error = code;
            0
        }
    }
}

/// Share this process's event, mutex or semaphore `handle` with other
/// processes (before `DuplicateHandle` gives one of them a handle to it):
/// its state moves to `kobj`, where every process's waits, sets and
/// releases see it (#291). Whether it is one of these.
pub fn share(ctx: &ApiContext, handle: u32) -> bool {
    let mut shared = ctx.shared.borrow_mut();
    let pid = shared.pid;
    if shared.sync.shared.contains_key(&handle) {
        return true;
    }
    let Some(kernel) = shared.sync.objects.get(&handle).and_then(|object| kernel_object(pid, object)) else {
        return false;
    };
    let timer = matches!(kernel, crate::win32::kobj::Object::Timer { .. });
    let id = crate::win32::kobj::with(|k| {
        k.share(pid, handle, kernel);
        k.object_id(pid, handle)
    });
    shared.sync.objects.remove(&handle);
    shared.sync.shared.insert(handle, pid);
    if let (true, Some(id)) = (timer, id) {
        // Its completion routine is the timer's, whichever handle it is
        // reached by from now on (#330).
        use crate::win32::apc::TimerKey;
        shared.sync.apcs.rekey(TimerKey::Own(handle), TimerKey::Shared(id), 0);
    }
    true
}

/// The timer `handle` names, for its completion routine (#330), with a
/// shared timer's setting now (`kobj::Kernel::timer_setting`).
pub fn timer_key(ctx: &ApiContext, handle: u32) -> Option<(crate::win32::apc::TimerKey, u64)> {
    use crate::win32::apc::TimerKey;
    adopt(ctx, handle);
    let shared = ctx.shared.borrow();
    if shared.sync.closed.contains(&handle) {
        return None;
    }
    if let Some(&pid) = shared.sync.shared.get(&handle) {
        return crate::win32::kobj::with(|k| {
            let id = k.object_id(pid, handle)?;
            Some((TimerKey::Shared(id), k.timer_setting(id)?))
        });
    }
    matches!(shared.sync.objects.get(&handle), Some(Object::Timer { .. })).then_some((TimerKey::Own(handle), 0))
}

/// SetWaitableTimer's completion routine (0: none) through `handle`, by
/// `thread`, due in `delay` ms, then every `period`: the timer's, after
/// `set_timer` set it (#330).
pub fn set_timer_routine(ctx: &ApiContext, handle: u32, thread: u32, routine: u64, argument: u64, delay: u64, period: u64) {
    let Some((key, setting)) = timer_key(ctx, handle) else {
        return;
    };
    let mut shared = ctx.shared.borrow_mut();
    let now = shared.ticks();
    shared.sync.apcs.set(key, setting, thread, routine, argument, now, delay, period);
}

/// CancelWaitableTimer through `handle`: the timer's routine makes no
/// more calls, whichever handle set it (#330).
pub fn cancel_timer_routine(ctx: &ApiContext, handle: u32) {
    if let Some((key, _)) = timer_key(ctx, handle) {
        ctx.shared.borrow_mut().sync.apcs.cancel(key);
    }
}

/// SECURITY_ATTRIBUTES.bInheritHandle of `attributes` (none: FALSE).
pub fn inherits(memory: &mut dyn GuestMemory, attributes: u32) -> bool {
    let at = if memory.ptr_size() == 8 { 16 } else { 8 };
    attributes != 0 && memory.read_u32(attributes + at).unwrap_or(0) != 0
}

/// A handle CreateEvent/Mutex/Semaphore or OpenEvent/Mutex/Semaphore
/// gave, inheritable when `inherit` says (SECURITY_ATTRIBUTES'
/// bInheritHandle, the Open calls' bInheritHandle): the object is shared
/// (`share`) and the handle marked in `kobj`, as SetHandleInformation's
/// HANDLE_FLAG_INHERIT does, so a child started with bInheritHandles has
/// it at the same number (#296).
fn inheritable(ctx: &ApiContext, handle: u32, inherit: bool) -> u32 {
    if handle != 0 && inherit && share(ctx, handle) {
        let pid = ctx.shared.borrow().pid;
        crate::win32::kobj::with(|k| k.set_inheritable(pid, handle, true));
    }
    handle
}

/// Take in a handle to an event, mutex or semaphore another process
/// shared with this one (when it is first used).
fn adopt(ctx: &ApiContext, handle: u32) {
    let pid = {
        let shared = ctx.shared.borrow();
        if shared.sync.objects.contains_key(&handle) || shared.sync.shared.contains_key(&handle) || handle < crate::win32::kobj::FIRST_HANDLE {
            return;
        }
        shared.pid
    };
    if crate::win32::kobj::with(|k| k.sync_kind(pid, handle).is_some()) {
        ctx.shared.borrow_mut().sync.shared.insert(handle, pid);
    }
}

/// Whether `handle` is signalled for thread `thread`. Handles that are not
/// synchronisation objects (files, processes) count as signalled.
fn signaled(sync: &SyncState, handle: u32, thread: u32) -> bool {
    if let Some(&pid) = sync.shared.get(&handle) {
        return crate::win32::kobj::with(|k| k.sync_signaled(pid, handle, thread)).unwrap_or(true);
    }
    local_signaled(sync, handle, thread)
}

/// Whether this process's own object `handle` is signalled for `thread`.
fn local_signaled(sync: &SyncState, handle: u32, thread: u32) -> bool {
    match sync.objects.get(&handle) {
        Some(Object::Event { signaled, .. }) => *signaled,
        Some(Object::Mutex { owner, .. }) => *owner == 0 || *owner == thread,
        Some(Object::Semaphore { count, .. }) => *count > 0,
        Some(Object::Thread { exit, .. }) | Some(Object::Process { exit, .. }) => exit.is_some(),
        Some(Object::RemoteThread { id, .. }) => !crate::win32::tid::alive(*id),
        Some(Object::Timer { due, .. }) => due.is_some_and(|due| due <= sync.now),
        None => true,
    }
}

/// Whether `handle` is signalled for a wait: a console's input while input
/// waits in it (`Wait::inputs`), any other handle as `signaled` says.
fn signaled_in(sync: &SyncState, wait: &Wait, handle: u32, thread: u32) -> bool {
    match wait.inputs.iter().find(|(h, _)| *h == handle) {
        Some(&(_, console)) => crate::win32::console::input_waiting(console),
        None => signaled(sync, handle, thread),
    }
}

/// Take what a satisfied wait takes (an auto-reset event, a mutex, a
/// semaphore count); a shared object in `kernel`, which the caller holds
/// locked. Whether it was a mutex its owner had abandoned.
fn acquire(sync: &mut SyncState, kernel: Option<&mut crate::win32::kobj::Kernel>, handle: u32, thread: u32) -> bool {
    if let (Some(&pid), Some(kernel)) = (sync.shared.get(&handle), kernel) {
        return kernel.sync_take(pid, handle, thread);
    }
    match sync.objects.get_mut(&handle) {
        Some(Object::Event { manual: false, signaled }) => *signaled = false,
        Some(Object::Mutex { owner, count, abandoned }) => {
            *owner = thread;
            *count += 1;
            return std::mem::replace(abandoned, false);
        }
        Some(Object::Semaphore { count, .. }) => *count -= 1,
        Some(Object::Timer { manual: false, due, period }) => {
            *due = (*period > 0).then(|| due.unwrap_or(0).max(0) + *period);
        }
        _ => {}
    }
    false
}
/// CreateWaitableTimer(Ex): a timer not yet set. One with a name is the
/// session's (`kobj`), as a named event is; inheritable as
/// SECURITY_ATTRIBUTES' bInheritHandle says (shared, so that the child's
/// handle names the same timer, #306).
pub fn create_timer(ctx: &ApiContext, manual: bool, name: Option<String>, inherit: bool) -> u32 {
    let handle = create(ctx, name, Object::Timer { manual, due: None, period: 0 });
    inheritable(ctx, handle, inherit)
}

/// The name a CreateWaitableTimer or OpenWaitableTimer call gives at `va`.
pub fn timer_name(memory: &mut dyn GuestMemory, va: u32, wide: bool) -> Option<String> {
    name_arg(memory, va, wide)
}

/// OpenWaitableTimer: a handle to the session's timer of that name.
pub fn open_timer(ctx: &ApiContext, name: Option<String>, inherit: bool) -> u32 {
    let handle = open(ctx, name, ObjectKind::Timer, 0x1F_0003);
    inheritable(ctx, handle, inherit)
}

/// SetWaitableTimer: due in `delay` milliseconds, then every `period`.
pub fn set_timer(ctx: &ApiContext, handle: u32, delay: u64, period: u64) -> bool {
    adopt(ctx, handle);
    let mut shared = ctx.shared.borrow_mut();
    let now = shared.ticks();
    if let Some(&pid) = shared.sync.shared.get(&handle) {
        return crate::win32::kobj::with(|k| k.set_timer(pid, handle, Some(now + delay), period));
    }
    match shared.sync.objects.get_mut(&handle) {
        Some(Object::Timer { due, period: every, .. }) => {
            *due = Some(now + delay);
            *every = period;
            true
        }
        _ => false,
    }
}

/// CancelWaitableTimer.
pub fn cancel_timer(ctx: &ApiContext, handle: u32) -> bool {
    adopt(ctx, handle);
    let mut shared = ctx.shared.borrow_mut();
    if let Some(&pid) = shared.sync.shared.get(&handle) {
        return crate::win32::kobj::with(|k| k.set_timer(pid, handle, None, 0));
    }
    match shared.sync.objects.get_mut(&handle) {
        Some(Object::Timer { due, .. }) => {
            *due = None;
            true
        }
        _ => false,
    }
}

/// The index of the handle that ends the wait (any; or 0 when all are
/// signalled for a wait on all), taking it; with whether a mutex it took
/// had been abandoned (WAIT_ABANDONED).
fn try_wait(sync: &mut SyncState, wait: &Wait, thread: u32) -> Option<(u32, bool)> {
    if wait.handles.is_empty() {
        return None;
    }
    // Consoles' input is looked at first (not under the kernel objects'
    // lock).
    let inputs: Vec<(u32, bool)> = wait.inputs.iter().map(|&(h, console)| (h, crate::win32::console::input_waiting(console))).collect();
    if wait.handles.iter().any(|h| sync.shared.contains_key(h)) {
        // Objects shared with other processes are looked at and taken
        // under one lock: another process cannot take one in between.
        crate::win32::kobj::with(|k| take_if_set(sync, Some(k), wait, &inputs, thread))
    } else {
        // This process's own: no lock but its own (VLC's threads wait
        // here thousands of times a second).
        take_if_set(sync, None, wait, &inputs, thread)
    }
}

fn take_if_set(sync: &mut SyncState, mut kernel: Option<&mut crate::win32::kobj::Kernel>, wait: &Wait, inputs: &[(u32, bool)], thread: u32) -> Option<(u32, bool)> {
    let set = |sync: &SyncState, kernel: Option<&crate::win32::kobj::Kernel>, handle: u32| {
        if let Some(&(_, waiting)) = inputs.iter().find(|(h, _)| *h == handle) {
            return waiting;
        }
        match (sync.shared.get(&handle), kernel) {
            (Some(&pid), Some(kernel)) => kernel.sync_signaled(pid, handle, thread).unwrap_or(true),
            _ => local_signaled(sync, handle, thread),
        }
    };
    if wait.all {
        if !wait.handles.iter().all(|&h| set(sync, kernel.as_deref(), h)) {
            return None;
        }
        let mut abandoned = None;
        for (index, &handle) in wait.handles.iter().enumerate() {
            if acquire(sync, kernel.as_deref_mut(), handle, thread) && abandoned.is_none() {
                abandoned = Some(index as u32);
            }
        }
        return Some(abandoned.map_or((0, false), |index| (index, true)));
    }
    let index = wait.handles.iter().position(|&h| set(sync, kernel.as_deref(), h))?;
    let abandoned = acquire(sync, kernel, wait.handles[index], thread);
    Some((index as u32, abandoned))
}
/// Take a slim reader/writer lock if it is free. The lock's word is
/// shared with the program's own code for it (native.rs): bit 0 an
/// exclusive owner, bit 1 waiters here, readers from bit 2.
fn srw_take(memory: &mut dyn GuestMemory, lock: u32, exclusive: bool) -> bool {
    use crate::win32::native::{SRW_EXCLUSIVE, SRW_READER};
    let mut current = memory.read_u32(lock).unwrap_or(0);
    loop {
        if !srw_word_free(current, exclusive) {
            return false;
        }
        let new = if exclusive { current | SRW_EXCLUSIVE } else { current.wrapping_add(SRW_READER) };
        match memory.compare_exchange_u32(lock, current, new) {
            Some(Ok(_)) => return true,
            Some(Err(found)) => current = found,
            None => return false,
        }
    }
}

fn srw_word_free(word: u32, exclusive: bool) -> bool {
    use crate::win32::native::{SRW_EXCLUSIVE, SRW_READER};
    word & SRW_EXCLUSIVE == 0 && (!exclusive || word / SRW_READER == 0)
}

fn srw_free(memory: &mut dyn GuestMemory, lock: u32, exclusive: bool) -> bool {
    srw_word_free(memory.read_u32(lock).unwrap_or(0), exclusive)
}

/// One more (`true`) or one fewer thread waits here for a lock: the
/// lock's waiters bit is set while any do.
fn srw_waiting(ctx: &ApiContext, memory: &mut dyn GuestMemory, lock: u32, more: bool) {
    use crate::win32::native::SRW_WAITERS;
    let any = {
        let mut shared = ctx.shared.borrow_mut();
        let count = shared.sync.srw_waiters.entry(lock).or_default();
        if more {
            *count += 1;
        } else {
            *count = count.saturating_sub(1);
        }
        let any = *count > 0;
        if !any {
            shared.sync.srw_waiters.remove(&lock);
        }
        any
    };
    let _ = memory.update_u32(lock, &mut |word| if any { word | SRW_WAITERS } else { word & !SRW_WAITERS });
}

/// Whether a wake-up came for a wait (taking a single one).
fn woken(sync: &mut SyncState, wait: &Wait) -> bool {
    if wait.wake_key == 0 {
        return false;
    }
    let Some(wakes) = sync.wakes.get_mut(&wait.wake_key) else {
        return false;
    };
    if wakes.all != wait.wake_count {
        return true;
    }
    if wakes.single > 0 {
        wakes.single -= 1;
        return true;
    }
    false
}

/// AcquireSRWLock*: take the lock, waiting while another holds it.
pub fn srw_acquire(ctx: &ApiContext, memory: &mut dyn GuestMemory, lock: u32, exclusive: bool) -> bool {
    if srw_take(memory, lock, exclusive) {
        return true;
    }
    // Set the waiters bit first, so that the holder's release (in the
    // program) comes here to wake this thread; the wait looks at the lock
    // again before it sleeps.
    srw_waiting(ctx, memory, lock, true);
    let spec = Wait { srw: lock, srw_exclusive: exclusive, ..Wait::default() };
    let taken = matches!(wait(ctx, memory, spec, INFINITE), Outcome::Signaled(_));
    srw_waiting(ctx, memory, lock, false);
    taken
}

/// TryAcquireSRWLock*.
pub fn srw_try(memory: &mut dyn GuestMemory, lock: u32, exclusive: bool) -> bool {
    srw_take(memory, lock, exclusive)
}

/// ReleaseSRWLock*.
pub fn srw_release(ctx: &ApiContext, memory: &mut dyn GuestMemory, lock: u32, exclusive: bool) {
    use crate::win32::native::{SRW_EXCLUSIVE, SRW_READER};
    let _ = memory.update_u32(lock, &mut |word| {
        if exclusive {
            word & !SRW_EXCLUSIVE
        } else if word / SRW_READER > 0 {
            word - SRW_READER
        } else {
            word
        }
    });
    if ctx.shared.borrow().sync.srw_waiters.contains_key(&lock) {
        wake_key(ctx, crate::win32::kobj::KEY_SRW | lock as u64);
    }
}

/// WakeConditionVariable / WakeByAddressSingle (`all` false) and the
/// wake-all forms.
pub fn wake(ctx: &ApiContext, key: u32, all: bool) {
    {
        let mut shared = ctx.shared.borrow_mut();
        let wakes = shared.sync.wakes.entry(key).or_default();
        if all {
            wakes.all += 1;
            wakes.single = 0;
        } else {
            wakes.single = wakes.single.saturating_add(1).min(64);
        }
        let now = *wakes;
        note(key, || format!("wake (all {all}): {now:?}"));
    }
    wake_key(ctx, crate::win32::kobj::KEY_WAKE | key as u64);
}

/// Sleep on a condition variable (or address) until woken or the timeout
/// passes. Returns whether it was woken.
pub fn sleep_on(ctx: &ApiContext, memory: &mut dyn GuestMemory, key: u32, timeout: u32) -> bool {
    let wake_count = ctx.shared.borrow().sync.wakes.get(&key).map(|w| w.all).unwrap_or(0);
    let spec = Wait { wake_key: key, wake_count, ..Wait::default() };
    !matches!(wait(ctx, memory, spec, timeout), Outcome::Timeout)
}

/// How [`nap`] ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nap {
    Woken,
    Timeout,
    /// The thread came off the CPU: the API call is made again later.
    OffCpu,
}

/// [`sleep_on`], telling a wake-up from the thread coming off the CPU.
pub fn nap(ctx: &ApiContext, memory: &mut dyn GuestMemory, key: u32, timeout: u32) -> Nap {
    let wake_count = ctx.shared.borrow().sync.wakes.get(&key).map(|w| w.all).unwrap_or(0);
    let spec = Wait { wake_key: key, wake_count, ..Wait::default() };
    match wait(ctx, memory, spec, timeout) {
        Outcome::Signaled(_) | Outcome::Abandoned(_) | Outcome::Alerted => Nap::Woken,
        // (No handles: never fails.)
        Outcome::Timeout | Outcome::Failed | Outcome::IdleEnd => Nap::Timeout,
        Outcome::Suspended => Nap::OffCpu,
    }
}

/// SleepConditionVariable*, `args` (condition variable, lock, timeout,
/// mode): give the lock up (`release`), sleep on the condition variable
/// until woken or the timeout passes, take the lock again (`acquire`:
/// whether it has it; not, the thread came off the CPU waiting for it).
/// Whether it was woken, or `None`: the thread came off the CPU, and the
/// call is made again when it next runs. That call goes on from where the
/// first one stopped: it does not give up a second time a lock it no
/// longer holds (perhaps another thread's by then), it does not sleep
/// again once woken, and the thread does not hold the lock while it is
/// off the CPU sleeping (#130).
pub fn sleep_condition(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    call: &'static str,
    args: &[u32; 4],
    release: impl FnOnce(&ApiContext, &mut dyn GuestMemory),
    acquire: impl FnOnce(&ApiContext, &mut dyn GuestMemory) -> bool,
) -> Option<bool> {
    // The steps it comes off the CPU at: sleeping, or taking the lock
    // back after a wake-up or after its time was up.
    const SLEEPING: u32 = 0;
    const WOKEN: u32 = 1;
    const TIMED_OUT: u32 = 2;
    let thread = memory.current_thread();
    let step = made_again(ctx, thread, call, args);
    note(args[0], || format!("thread {thread} {call} step {step:?}, lock {:#x} owner {:?}", args[1], memory.read_u32(args[1] + crate::win32::native::CS_OWNER)));
    if step.is_none() {
        release(ctx, memory);
    }
    let woken = match step {
        Some(WOKEN) => true,
        Some(TIMED_OUT) => false,
        _ => match nap(ctx, memory, args[0], args[2]) {
            Nap::Woken => true,
            Nap::Timeout => false,
            Nap::OffCpu => {
                note(args[0], || format!("thread {thread} off the CPU sleeping"));
                came_off_in(ctx, thread, call, args, SLEEPING);
                return None;
            }
        },
    };
    if !acquire(ctx, memory) {
        note(args[0], || format!("thread {thread} woken {woken}, off the CPU for the lock"));
        came_off_in(ctx, thread, call, args, if woken { WOKEN } else { TIMED_OUT });
        return None;
    }
    note(args[0], || format!("thread {thread} returns woken {woken}"));
    Some(woken)
}

/// Whether thread `id` has ended.
/// A new handle to thread `id` of this process (DuplicateHandle of a
/// thread's handle, or of GetCurrentThread's pseudo handle): signalled
/// when the thread ends, as each of its handles is.
pub fn new_thread_handle(ctx: &ApiContext, id: u32) -> u32 {
    let exit = ctx.shared.borrow().sync.threads.get(&id).copied().flatten();
    create(ctx, None, Object::Thread { id, exit })
}

/// The thread a handle of this process names, if it is a thread's (not
/// the pseudo handle).
pub fn thread_of_handle(ctx: &ApiContext, handle: u32) -> Option<u32> {
    match ctx.shared.borrow().sync.objects.get(&handle) {
        Some(Object::Thread { id, .. }) => Some(*id),
        _ => None,
    }
}

/// The thread a TerminateThread call names (#582).
#[derive(Debug, PartialEq, Eq)]
enum Terminate {
    /// The calling thread itself.
    Running,
    /// Another thread of this process.
    Other(u32),
    /// A thread of another process (OpenThread): (thread, process).
    Remote(u32, u32),
    /// The first thread of a program this process started.
    FirstOf(u32),
    /// A thread that has ended already (nothing to do: success).
    Ended,
    /// No thread's handle.
    NoThread,
}

fn terminate_target(ctx: &ApiContext, running: u32, handle: u32) -> Terminate {
    if handle == 0xFFFF_FFFE {
        return Terminate::Running;
    }
    match ctx.shared.borrow().sync.objects.get(&handle) {
        Some(Object::Thread { exit: Some(_), .. }) | Some(Object::Process { exit: Some(_), .. }) => Terminate::Ended,
        Some(&Object::Thread { id, .. }) if id == running => Terminate::Running,
        Some(&Object::Thread { id, .. }) => Terminate::Other(id),
        Some(&Object::RemoteThread { id, .. }) if !crate::win32::tid::alive(id) => Terminate::Ended,
        Some(&Object::RemoteThread { id, pid }) => Terminate::Remote(id, pid),
        Some(&Object::Process { pid, .. }) if pid == ctx.shared.borrow().pid => Terminate::NoThread,
        Some(&Object::Process { pid, .. }) if crate::win32::kobj::exit_code(pid).is_some() => Terminate::Ended,
        Some(&Object::Process { pid, .. }) => Terminate::FirstOf(pid),
        _ => Terminate::NoThread,
    }
}

/// Whether `id`, a thread of this process a handle was made for, ended
/// (whether or not a handle to it is still open).
pub fn thread_ended(ctx: &ApiContext, id: u32) -> bool {
    matches!(ctx.shared.borrow().sync.threads.get(&id), Some(Some(_)))
}

fn section_free(memory: &mut dyn GuestMemory, section: u32, thread: u32) -> bool {
    let owner = memory.read_u32(section + crate::win32::native::CS_OWNER).unwrap_or(0);
    owner == 0 || owner == thread
}

fn messages_waiting(ctx: &ApiContext, thread: u32) -> bool {
    // A low-level hook of its own that input waits for (#803).
    if crate::win32::llhook::waits_for(ctx.shared.borrow().pid, thread) {
        return true;
    }
    // What other processes sent or posted this one's windows.
    crate::win32::xmsg::take(ctx);
    let shared = ctx.shared.borrow();
    let now = shared.ticks();
    crate::win32::user::messages_for(&shared.gui, now, thread)
}

/// [`messages_waiting`], for a GetMessage call with this filter.
fn messages_waiting_for(ctx: &ApiContext, thread: u32, filter: crate::win32::user::MessageFilter) -> bool {
    // A low-level hook of its own that input waits for (#803).
    if crate::win32::llhook::waits_for(ctx.shared.borrow().pid, thread) {
        return true;
    }
    crate::win32::xmsg::take(ctx);
    let shared = ctx.shared.borrow();
    let now = shared.ticks();
    crate::win32::user::messages_for_filter(&shared.gui, now, thread, filter)
}

/// Where a 32-bit thread's TEB holds its first 64 TLS slots (`TlsSlots`,
/// fs:[0xE10]).
pub const TEB32_TLS_SLOTS: u32 = crate::kernel::layout::TIB32_TLS_SLOTS as u32;

/// A 32-bit thread's TLS value set, copied into its TEB as well: Windows
/// keeps it there, and code reads it there without calling TlsGetValue.
/// The .NET Framework's 32-bit runtime (clr.dll) rewrites its own
/// `GetThread` into `mov eax, fs:[0xE10 + 4 * index]; ret` once it has
/// its TLS index (#444); with the slot left empty there, it found no
/// thread and crashed. The value of record stays the subsystem's.
pub fn tls32_mirror(ctx: &ApiContext, memory: &mut dyn GuestMemory, index: u32, value: u32) {
    use crate::win32::native::TLS_SLOTS;
    let teb = memory.current_tib();
    if memory.ptr_size() != 4 || index >= TLS_SLOTS || teb == 0 {
        return;
    }
    let _ = memory.write_u32(teb + TEB32_TLS_SLOTS + index * 4, value);
    let thread = memory.current_thread();
    ctx.shared.borrow_mut().sync.tebs.insert(thread, teb);
}

/// A 32-bit TLS slot given out or given back: empty in every thread's TEB
/// that holds values ([`tls32_mirror`]).
pub fn tls32_clear(ctx: &ApiContext, memory: &mut dyn GuestMemory, index: u32) {
    use crate::win32::native::TLS_SLOTS;
    if memory.ptr_size() != 4 || index >= TLS_SLOTS {
        return;
    }
    let tebs: Vec<u32> = ctx.shared.borrow().sync.tebs.values().copied().chain([memory.current_tib()]).filter(|&teb| teb != 0).collect();
    for teb in tebs {
        let _ = memory.write_u32(teb + TEB32_TLS_SLOTS + index * 4, 0);
    }
}

/// Thread-local storage of a 64-bit process: in each thread's TEB, where
/// the program's own TlsGetValue and TlsSetValue keep it (native.rs).
/// `teb` is the calling thread's.
pub fn tls64(ctx: &ApiContext, memory: &mut dyn GuestMemory, teb: u32, name: &str, args: &crate::kernel::syscall::Args) -> Option<ApiOutcome> {
    use crate::win32::native::{TEB_TLS_SLOTS, TLS_SLOTS};
    let count = args.len();
    let index = args.wide(0) as u32;
    let slot = |teb: u32| (index < TLS_SLOTS).then(|| teb + TEB_TLS_SLOTS + index * 8);
    let invalid = || {
        ctx.shared.borrow_mut().last_error = 87; // ERROR_INVALID_PARAMETER
        Some(ApiOutcome::new(0, count))
    };
    match name {
        "TlsGetValue" | "FlsGetValue" => {
            let Some(at) = slot(teb) else { return invalid() };
            let value = memory.read_u64(at).unwrap_or(0);
            ctx.shared.borrow_mut().last_error = 0;
            Some(ApiOutcome::wide(value, count))
        }
        // FlsGetValue2: the same without touching the last error.
        "FlsGetValue2" => Some(ApiOutcome::wide(slot(teb).map_or(0, |at| memory.read_u64(at).unwrap_or(0)), count)),
        "TlsSetValue" | "FlsSetValue" => {
            let Some(at) = slot(teb) else { return invalid() };
            let _ = memory.write_u64(at, args.wide(1));
            Some(ApiOutcome::new(1, count))
        }
        "TlsAlloc" | "FlsAlloc" => {
            let (index, tebs) = {
                let mut shared = ctx.shared.borrow_mut();
                let Some(index) = shared.tls_slots.iter().position(Option::is_none) else {
                    shared.last_error = 8; // ERROR_NOT_ENOUGH_MEMORY
                    return Some(ApiOutcome::new(u32::MAX, count));
                };
                shared.tls_slots[index] = Some(0);
                shared.last_error = 0;
                (index as u32, shared.sync.tebs.values().copied().chain([teb]).collect::<Vec<_>>())
            };
            // A new slot starts empty in every thread.
            for teb in tebs {
                let _ = memory.write_u64(teb + TEB_TLS_SLOTS + index * 8, 0);
            }
            Some(ApiOutcome::new(index, count))
        }
        "TlsFree" | "FlsFree" => {
            let mut shared = ctx.shared.borrow_mut();
            match shared.tls_slots.get_mut(index as usize) {
                Some(slot @ Some(_)) => {
                    *slot = None;
                    Some(ApiOutcome::new(1, count))
                }
                _ => {
                    drop(shared);
                    invalid()
                }
            }
        }
        _ => None,
    }
}

/// Whether a thread that is off the CPU can go on.
fn ready(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, now: u64) -> bool {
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
    if wait.until_resumed {
        return true;
    }
    if wait.deadline.is_some_and(|deadline| now >= deadline) {
        return true;
    }
    if wait.alertable && ctx.shared.borrow().sync.apcs.pending(thread, now) {
        return true;
    }
    if wait.section != 0 {
        return section_free(memory, wait.section, thread);
    }
    if wait.srw != 0 {
        return srw_free(memory, wait.srw, wait.srw_exclusive);
    }
    if wait.wake_key != 0 {
        let wakes = ctx.shared.borrow().sync.wakes.get(&wait.wake_key).copied().unwrap_or_default();
        if wakes.all != wait.wake_count || wakes.single > 0 {
            return true;
        }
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
    if wait.messages && messages_waiting(ctx, thread) {
        return true;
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
    // A thread with a host stack of its own to wait on (#489: on the
    // headless runner every thread but the first) does not run the others
    // over itself: it gives the CPU back, where it stands, to the thread
    // that runs them all, for a moment (it is polling: this is the way
    // out of a call that could not come off the CPU), and is run again in
    // its turn. Run over it, the others went on only once it returned,
    // and one it waited for never did.
    let me = memory.current_thread();
    if park_for(ctx, memory, me, Some(Wait { deadline: Some(deadline_after(1)), timeout: 1, ..Wait::default() })) {
        return true;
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
                crate::win32::ucrt::thread_exited(ctx, thread);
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
    ran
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
fn park_for(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, wait: Option<Wait>) -> bool {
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
    // Its low-level hooks go with it (#803).
    crate::win32::llhook::thread_ended(ctx.shared.borrow().pid, thread);
    // (TerminateThread's word to it, if any, is done with: #582; and its
    // handles name no thread to end, #595.)
    crate::kernel::terminate::forget(thread);
    // (Its suspend count and the registers it stopped with go: #642.)
    crate::kernel::suspend::forget(thread);
    crate::kernel::terminate::forget_thread_handles(thread);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.sync.last_exit = Some(code);
        shared.sync.waits.remove(&thread);
        shared.sync.resumed.remove(&thread);
        shared.sync.remaking.remove(&thread);
        shared.sync.before_wait.remove(&thread);
        shared.sync.tls.retain(|(t, _), _| *t != thread);
        shared.sync.last_errors.remove(&thread);
        shared.sync.tebs.remove(&thread);
        shared.sync.own_code.remove(&thread);
        shared.sync.active.remove(&thread);
        if let Some(exit) = shared.sync.threads.get_mut(&thread) {
            *exit = Some(code);
        }
        shared.sync.apcs.forget_thread(thread);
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
    crate::win32::kobj::with(|k| k.abandon(|owner, _| owner == thread));
    // Its windows are destroyed, its hooks and timers go (#856).
    crate::win32::user::thread_ended(ctx, thread);
    // What only its wait held goes.
    sweep(ctx);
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
    crate::win32::ucrt::thread_exited(ctx, me);
    while !alone(memory) && !memory.stopping() {
        let _ = wait(ctx, memory, Wait::default(), LAST_THREAD_LOOK_MS);
    }
    let last = ctx.shared.borrow().sync.last_exit.unwrap_or(code);
    if std::env::var_os("OTW_TRACE_THREADS").is_some() {
        eprintln!("[thread] the last thread of the process ended: it ends with {last:#x}");
    }
    last
}

/// Whether a thread is suspended (created suspended and not yet resumed,
/// or SuspendThread on it: #642).
pub fn thread_suspended(_ctx: &ApiContext, thread: u32) -> bool {
    crate::kernel::suspend::asked(thread)
}

/// ERROR_SIGNAL_REFUSED: SuspendThread on a thread whose count is at
/// MAXIMUM_SUSPEND_COUNT already (as Windows answers).
const ERROR_SIGNAL_REFUSED: u32 = 156;
/// ERROR_ACCESS_DENIED: what Windows answers for a thread that has ended.
const ERROR_ACCESS_DENIED: u32 = 5;

fn suspend_refused(ctx: &ApiContext, count: usize) -> Option<ApiOutcome> {
    ctx.shared.borrow_mut().last_error = ERROR_SIGNAL_REFUSED;
    Some(ApiOutcome::new(u32::MAX, count))
}

/// SuspendThread or ResumeThread on a thread that has ended, as Windows
/// answers (scripts/windows-oracle/susp642.c): SuspendThread fails with
/// ERROR_ACCESS_DENIED, ResumeThread says 0 (not suspended) and leaves
/// the last error.
fn thread_gone(ctx: &ApiContext, suspend: bool, count: usize) -> Option<ApiOutcome> {
    if !suspend {
        return Some(ApiOutcome::new(0, count));
    }
    ctx.shared.borrow_mut().last_error = ERROR_ACCESS_DENIED;
    Some(ApiOutcome::new(u32::MAX, count))
}

/// A wait thread `id` (of any process) is in looks again: it was
/// suspended or resumed (#642).
fn wake_thread(ctx: &ApiContext, id: u32) {
    let pid = crate::win32::tid::process_of(id).unwrap_or_else(|| ctx.shared.borrow().pid);
    crate::win32::kobj::wake(pid, crate::win32::kobj::KEY_THREAD | u64::from(id));
    crate::win32::kobj::notify();
}

/// Thread `id`, whose suspend count was raised, is asked to stop (#642):
/// brought back to the kernel from its own code on a CPU of its own (the
/// runner's kick), and woken from a wait it is in (which then holds it).
pub fn ask_to_stop(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32) {
    memory.kick_thread(id);
    wake_thread(ctx, id);
}

/// Thread `id` goes on unless it is still suspended (#642): one of the
/// stops [`ask_to_stop`] asked for is over.
pub fn let_go(ctx: &ApiContext, id: u32) {
    if crate::kernel::suspend::resume(id) == 1 {
        wake_thread(ctx, id);
    }
}

/// How long GetThreadContext waits for a thread asked to stop to have
/// stopped (#642): a thread in its own code stops within a tick; one in a
/// call that does not wait, as the call returns.
const STOP_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// The registers of thread `id`, asked to stop, once it has (#642), or of
/// a thread off the CPU or in a call (#508); None when it has not stopped
/// within [`STOP_WAIT`]. Waits without the process's lock.
fn wait_stopped(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32) -> Option<crate::kernel::memory::FullRegisters> {
    let began = std::time::Instant::now();
    let mut asked = began;
    loop {
        if let Some(full) = memory.thread_registers(id) {
            return Some(full);
        }
        // (Only a thread on a CPU of its own can still be on its way to
        // stopping: taking turns, the others are off the CPU or under
        // the running one, read above.)
        if !crate::kernel::suspend::asked(id) || !memory.others_running() || began.elapsed() >= STOP_WAIT {
            return None;
        }
        if asked.elapsed() >= std::time::Duration::from_millis(50) {
            asked = std::time::Instant::now();
            ask_to_stop(ctx, memory, id);
        }
        crate::kernel::lock::unlocked(|| crate::win32::kobj::park(std::time::Duration::from_millis(1)));
    }
}

/// Thread `id`'s registers as GetThreadContext gives them (#508, #642):
/// off the CPU or in a call, as [`GuestMemory::thread_registers`] reads
/// them; suspended on a CPU of its own, those it stopped with, once it
/// has stopped (waited for, as Windows' GetThreadContext waits). A thread
/// running its own code on a CPU of its own is stopped for the read and
/// goes on, as on Windows (where the read is a kernel APC to it). Not
/// the running thread's.
pub fn stopped_registers(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32) -> Option<crate::kernel::memory::FullRegisters> {
    if let Some(full) = memory.thread_registers(id) {
        return Some(full);
    }
    if crate::kernel::suspend::asked(id) {
        return wait_stopped(ctx, memory, id);
    }
    if !memory.others_running() {
        return None;
    }
    crate::kernel::suspend::suspend(id)?;
    ask_to_stop(ctx, memory, id);
    let full = wait_stopped(ctx, memory, id);
    let_go(ctx, id);
    full
}

/// SetThreadContext on thread `id` (#642): `change` makes its registers
/// from those it stopped with, and it goes on from them once resumed. A
/// thread running its own code on a CPU of its own is stopped for it
/// and goes on at once, from them (Windows does the same through an APC;
/// where it was is unknown to the caller, as Windows documents). False
/// when the thread is not stopped in its own code: in a call (a wait, or
/// off the CPU taking turns, to make a call again), where the registers
/// it would go on from are the call's to give. Not the running thread.
pub fn set_stopped_registers(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32, change: impl FnOnce(&mut crate::kernel::memory::FullRegisters)) -> bool {
    let temporary = !crate::kernel::suspend::asked(id) && memory.others_running();
    if temporary {
        if crate::kernel::suspend::suspend(id).is_none() {
            return false;
        }
        ask_to_stop(ctx, memory, id);
    }
    let _ = wait_stopped(ctx, memory, id);
    let set = match crate::kernel::suspend::parked(id) {
        Some(parked) if !parked.in_call => {
            let mut registers = parked.registers;
            change(&mut registers);
            crate::kernel::suspend::set_parked(id, registers)
        }
        _ => false,
    };
    if temporary {
        let_go(ctx, id);
    }
    set
}

/// Note the exit codes of started programs that have ended.
fn refresh_processes(ctx: &ApiContext) {
    let Some(launcher) = ctx.shared.try_borrow().ok().map(|s| s.launcher.0.clone()) else { return };
    // (A caller further up may be looking at the state: the next look
    // catches up.)
    let Ok(mut shared) = ctx.shared.try_borrow_mut() else { return };
    let mut ended = Vec::new();
    let sync = &mut shared.sync;
    let objects = &mut sync.objects;
    sync.processes.retain(|&handle| {
        // (Closed, or the handle made again as something else: forgotten.)
        let Some(Object::Process { pid, exit: exit @ None }) = objects.get_mut(&handle) else { return false };
        *exit = launcher.as_ref().and_then(|l| l.exit_code(*pid)).or_else(|| crate::win32::kobj::exit_code(*pid));
        if exit.is_some() {
            ended.push(handle);
        }
        exit.is_none()
    });
    drop(shared);
    // The threads waiting for them (the thread that looked may be another).
    for handle in ended {
        wake_handle(ctx, handle);
    }
}

/// Time-slicing for the threads of a 64-bit process, which otherwise only
/// change places when one waits: a thread that has had the CPU for a
/// while gives it up at its next API call. A worker comes off the CPU
/// (returns true: the call is made again when it next runs); the main
/// thread lets the threads that can go on run first.
///
/// A thread the main thread runs so, nested in its preemption, is
/// time-sliced too: it comes off the CPU at its next API call once its
/// slice is up, and the main thread goes on. Only the nested run is not
/// made again from inside itself. Before, no thread was time-sliced while
/// the main thread let others run: a Firefox thread that spun on
/// `timeGetTime`, waiting for something the main thread does, kept the
/// CPU for good, and the main thread under it never went on (#225).
pub fn preempt(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    let slice = time_slice();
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
        if now.duration_since(started) < slice {
            return false;
        }
        shared.sync.slice_start = Some(now);
        shared.sync.preempting
    };
    if memory.suspend_thread() {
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
    let outermost = memory.callback_levels().first().copied();
    if !kept_cpu_in_callback(ctx, memory.current_thread(), outermost, std::time::Instant::now())
        || memory.waiting_threads().is_empty()
    {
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

/// Whether the running thread, about to dispatch an exception, comes off
/// the CPU instead, to raise it when it next runs. It does, where it can
/// come off, while a thread under it on the host stack may hold a lock it
/// will want: one that was preempted (`preempt`: stopped anywhere, holding
/// any lock), one that holds a critical section, or one other than the
/// first thread (at the bottom): that one is inside a callback (a thread
/// that can come off the CPU does not run others over itself), in the
/// middle of handling an exception of its own, say.
///
/// The dispatch calls the program's handlers from the subsystem: inside
/// them the thread cannot come off the CPU, and what it waits for there
/// it waits for with every thread under it stopped until it returns.
/// ILSpy's first thread, its slice up at a HeapAlloc, VirtualAlloc or
/// MultiByteToWideChar inside one of CoreCLR's locks (a critical section,
/// the GC's allocation spin lock), let thread-pool threads run nested in
/// that call; each loaded an assembly, caught the BadImageFormatException
/// a native DLL gave and, in its handler, waited for that lock. Or the
/// first of them, run from the first thread's wait, took a section in its
/// handler and waited there for another, and the others it ran meanwhile
/// waited in their handlers for the one it held. All waited for good, and
/// the window stayed empty (#475). On a slower host (the Mac) a thread
/// run from the first thread's wait waited, in its handler, for the end of
/// a background GC; the GC ended, but a thread run over it meanwhile had
/// raised its own exception and spun in its handler for the GC's
/// allocation lock, so the one under it never went on.
///
/// Put off for any of the last two, it is for `PUT_OFF_LIMIT` at most: a
/// thread may wait for the one raising, which then runs only over it; that
/// wait would never end. (A preempted thread goes on by itself: the one
/// raising runs elsewhere afterwards.)
pub fn put_off_dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    let thread = memory.current_thread();
    let preempted = ctx.shared.borrow().sync.preempting;
    if !preempted {
        if memory.threads_beneath().len() < 2 && !held_beneath(ctx, memory) {
            ctx.shared.borrow_mut().sync.put_off_since.remove(&thread);
            return false;
        }
        let now = std::time::Instant::now();
        let since = *ctx.shared.borrow_mut().sync.put_off_since.entry(thread).or_insert(now);
        if now.duration_since(since) >= PUT_OFF_LIMIT {
            ctx.shared.borrow_mut().sync.put_off_since.remove(&thread);
            if std::env::var_os("OTW_TRACE_THREADS").is_some() {
                eprintln!("[thread] {} raises its exception after all: the thread under it has not gone on (#475)", thread_label(thread));
            }
            return false;
        }
    }
    let put_off = memory.suspend_thread();
    if !put_off {
        ctx.shared.borrow_mut().sync.put_off_since.remove(&thread);
    } else if std::env::var_os("OTW_TRACE_THREADS").is_some() {
        let why = if preempted { "a thread under it was preempted" } else { "a thread under it may hold a lock" };
        eprintln!("[thread] {} puts its exception off: {why} (#475)", thread_label(thread));
    }
    put_off
}

/// Sleep(0) (and SwitchToThread) by a thread run nested over another
/// (in its preemption or from its wait): it comes off the CPU, where it
/// can, rather than run the others over itself; the call made again when
/// it next runs returns at once (true either way: the call is done). The
/// thread beneath, whose wait or preemption runs the ready threads one
/// after another, runs it again later.
///
/// Run over itself, every thread that yields stays on the host stack over
/// the one beneath, and each runs the next: ILSpy's thread-pool threads
/// spun for the GC's allocation lock (SwitchToThread, Sleep(1)) that its
/// first thread held, preempted in a HeapAlloc under them; the slice ran
/// out at each one's turn on top, never at the yields under it, so the
/// first thread never went on (#475). The same with the first thread in
/// an ordinary wait: during a search, waiting for a GC to end, it had
/// five pool threads spinning in Sleep(0) stacked over it, the GC's end
/// long signalled, and only the one on top ever came off (#478).
fn yield_cpu(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    let thread = memory.current_thread();
    if ctx.shared.borrow_mut().sync.yielded.remove(&thread) {
        return true;
    }
    if !memory.suspend_thread() {
        // (Inside a callback: where it is, #489.)
        return park_for(ctx, memory, thread, None);
    }
    ctx.shared.borrow_mut().sync.yielded.insert(thread);
    true
}

/// How long an exception is put off for a critical section held under
/// the thread raising it (`put_off_dispatch`).
const PUT_OFF_LIMIT: std::time::Duration = std::time::Duration::from_secs(1);

/// Whether a thread under the running one on the host stack holds one of
/// the critical sections the process knows of (`SyncState::sections`):
/// its owner field names the thread. A section whose memory is gone is
/// forgotten.
pub fn held_beneath(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    use crate::win32::native::{CS_OWNER, CS_RECURSION};
    let beneath = memory.threads_beneath();
    if beneath.is_empty() {
        return false;
    }
    let sections: Vec<u32> = ctx.shared.borrow().sync.sections.iter().copied().collect();
    let mut gone = Vec::new();
    let mut held = false;
    for section in sections {
        match memory.read_u32(section + CS_OWNER) {
            Some(owner) if owner != 0 && beneath.contains(&owner) => {
                if memory.read_u32(section + CS_RECURSION).unwrap_or(0) > 0 {
                    held = true;
                    break;
                }
            }
            Some(_) => {}
            None => gone.push(section),
        }
    }
    if !gone.is_empty() {
        let mut shared = ctx.shared.borrow_mut();
        for section in gone {
            shared.sync.sections.remove(&section);
        }
    }
    held
}

/// How long a thread of a 64-bit process keeps the CPU before it gives it
/// up at its next API call: 15 ms, or OTW_SLICE_MS (to shake out bugs
/// that depend on where threads change places, #124).
fn time_slice() -> std::time::Duration {
    static SLICE: std::sync::OnceLock<std::time::Duration> = std::sync::OnceLock::new();
    *SLICE.get_or_init(|| {
        let ms = std::env::var("OTW_SLICE_MS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(15);
        std::time::Duration::from_millis(ms)
    })
}

/// How long a thread may keep the CPU inside one callback before the
/// other threads run nested in it.
const CALLBACK_GRACE: std::time::Duration = std::time::Duration::from_millis(100);

/// Whether the running thread, due to give up the CPU at `now`, may let
/// the others run nested in it. From its own code (`outermost` None) it
/// may. Inside a callback the subsystem made (a window procedure it is
/// running; `outermost` is where the outermost one began) it cannot come
/// off the CPU: a short callback just goes on, but one that keeps the CPU
/// for `CALLBACK_GRACE` (spins there waiting for another thread, as a
/// .NET 8 thread does in the window procedure of the hidden window it
/// creates, calling only FlushInstructionCache) lets the others run.
fn kept_cpu_in_callback(ctx: &ApiContext, thread: u32, outermost: Option<u32>, now: std::time::Instant) -> bool {
    let mut shared = ctx.shared.borrow_mut();
    let Some(outermost) = outermost else {
        shared.sync.in_callback = None;
        return true;
    };
    match shared.sync.in_callback {
        Some((t, level, since)) if t == thread && level == outermost => now.duration_since(since) >= CALLBACK_GRACE,
        _ => {
            shared.sync.in_callback = Some((thread, outermost, now));
            false
        }
    }
}

/// Wake the threads of this process waiting for `key` (kobj::KEY_*).
pub fn wake_key(ctx: &ApiContext, key: u64) {
    let pid = ctx.shared.borrow().pid;
    crate::win32::kobj::wake(pid, key);
}

/// Wake the threads waiting on a handle.
pub fn wake_handle(ctx: &ApiContext, handle: u32) {
    wake_key(ctx, crate::win32::kobj::KEY_HANDLE | handle as u64);
}

/// Signal an event and wake its waiters.
pub fn signal(ctx: &ApiContext, handle: u32) {
    set_event(&mut ctx.shared.borrow_mut().sync, handle);
    wake_handle(ctx, handle);
}

/// Signal an event (another part of the subsystem finished something a
/// thread may wait for).
pub fn set_event(sync: &mut SyncState, handle: u32) {
    if let Some(&pid) = sync.shared.get(&handle) {
        // (Its waiters in every process are woken.)
        crate::win32::kobj::with(|k| k.set_event(pid, handle, Some(true)));
        return;
    }
    if let Some(Object::Event { signaled, .. }) = sync.objects.get_mut(&handle) {
        *signaled = true;
    }
}

/// Unset an event (an overlapped operation starting: Windows resets its
/// OVERLAPPED's event first, so a wait on it is for this operation).
pub fn reset_event(sync: &mut SyncState, handle: u32) {
    if let Some(&pid) = sync.shared.get(&handle) {
        crate::win32::kobj::with(|k| k.set_event(pid, handle, Some(false)));
        return;
    }
    if let Some(Object::Event { signaled, .. }) = sync.objects.get_mut(&handle) {
        *signaled = false;
    }
}

/// The process a process handle of this process names.
pub fn process_id(ctx: &ApiContext, handle: u32) -> Option<u32> {
    if let Some(Object::Process { pid, .. }) = ctx.shared.borrow().sync.objects.get(&handle) {
        return Some(*pid);
    }
    let me = ctx.shared.borrow().pid;
    crate::win32::kobj::with(|k| match k.get(me, handle) {
        Some(crate::win32::kobj::Object::Process { pid }) => Some(*pid),
        _ => None,
    })
}

/// How a child sees this process's own process or thread handle
/// `handle` when it inherits it (#299): the same process, the same thread
/// (of this process, to the child another's). None for what is no
/// process or thread handle (events, mutexes and semaphores are inherited
/// through `kobj`, #296).
pub fn handed_down(ctx: &ApiContext, handle: u32) -> Option<Object> {
    let shared = ctx.shared.borrow();
    Some(match *shared.sync.objects.get(&handle)? {
        Object::Process { pid, exit } => Object::Process { pid, exit },
        Object::Thread { id, .. } => Object::RemoteThread { id, pid: shared.pid },
        Object::RemoteThread { id, pid } => Object::RemoteThread { id, pid },
        _ => return None,
    })
}

/// DuplicateHandle of this process's own process or thread handle within
/// the process: a new handle to the same process or thread, whose close
/// leaves the source as it was (#300). None for other objects.
pub fn duplicate_own(ctx: &ApiContext, handle: u32) -> Option<u32> {
    let object = match ctx.shared.borrow().sync.objects.get(&handle)? {
        object @ (Object::Process { .. } | Object::Thread { .. } | Object::RemoteThread { .. }) => object.clone(),
        _ => return None,
    };
    Some(create(ctx, None, object))
}

/// A handle to another process (OpenProcess).
pub fn open_process(ctx: &ApiContext, pid: u32) -> u32 {
    create(ctx, None, Object::Process { pid, exit: None })
}

/// What `CreateProcess` asks for besides the program: the environment,
/// the handles to inherit (`PROC_THREAD_ATTRIBUTE_HANDLE_LIST` in an
/// extended STARTUPINFO), whether to start suspended.
pub(crate) fn launch_options(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], wide: bool) -> crate::win32::LaunchOptions {
    let flags = args[5];
    let environment = (args[6] != 0).then(|| {
        let unicode = flags & 0x400 != 0;
        let mut strings = Vec::new();
        let mut at = args[6];
        loop {
            let text = if unicode {
                let units = crate::win32::unicode::read_wstr(memory, at);
                at += 2 * (units.len() as u32 + 1);
                String::from_utf16_lossy(&units)
            } else {
                let bytes = crate::win32::read_cstr(memory, at);
                at += bytes.len() as u32 + 1;
                // (In the code page for the program's call, #726.)
                String::from_utf8_lossy(&crate::win32::crt::path_in(ctx, memory, bytes)).into_owned()
            };
            if text.is_empty() || strings.len() > 4096 {
                break;
            }
            strings.push(text);
        }
        strings
    });
    let mut handles = None;
    let mut sandbox = crate::win32::sandbox::Launch::default();
    if flags & 0x8_0000 != 0 && args[8] != 0 {
        // STARTUPINFOEX: the attribute list follows STARTUPINFO.
        let x64 = memory.ptr_size() == 8;
        let list = memory.read_ptr(args[8] + if x64 { 104 } else { 68 }).unwrap_or(0) as u32;
        if list != 0 && memory.read_u32(list) == Some(0x4C57_544F) {
            let entries = memory.read_u32(list + 4).unwrap_or(0).min(16);
            for index in 0..entries {
                let entry = list + 8 + index * 24;
                let attribute = memory.read_u64(entry).unwrap_or(0);
                let value = memory.read_u64(entry + 8).unwrap_or(0) as u32;
                let size = memory.read_u64(entry + 16).unwrap_or(0) as u32;
                if attribute == 0x2_0002 {
                    let width = memory.ptr_size();
                    let list: Vec<u32> = (0..size / width).filter_map(|i| memory.read_ptr(value + i * width).map(|h| h as u32)).collect();
                    handles = Some(list);
                }
                // Jobs, mitigations, child process policy.
                crate::win32::sandbox::attribute(memory, attribute, value, size, &mut sandbox);
            }
        }
    }
    // STARTUPINFO's lpDesktop: the desktop it is to be on.
    if args[8] != 0 {
        let at = memory.read_ptr(args[8] + memory.ptr_size() * 2).unwrap_or(0) as u32;
        if at != 0 {
            let name = if wide {
                String::from_utf16_lossy(&crate::win32::unicode::read_wstr(memory, at))
            } else {
                String::from_utf8_lossy(&crate::win32::read_cstr(memory, at)).into_owned()
            };
            sandbox.desktop = (!name.is_empty()).then_some(name);
        }
    }
    // Without one of its own, a child gets the parent's environment as it
    // now is.
    let environment = environment.or_else(|| Some(crate::win32::env::block(ctx)));
    let std_handles = (args[8] != 0).then(|| startup_std_handles(memory, args[8])).flatten();
    crate::win32::LaunchOptions {
        environment,
        handles,
        inherit: args[4] != 0,
        suspended: flags & 4 != 0,
        detached: false,
        standalone: false,
        std_handles,
        creation_flags: flags,
        hidden: startup_hidden(memory, args[8]),
        title: if args[8] != 0 { startup_title(memory, args[8], wide) } else { None },
        sandbox,
        image64: None,
        service: false,
    }
}

/// Whether a STARTUPINFO at `info` hides the program's window
/// (`STARTF_USESHOWWINDOW` with `SW_HIDE`).
/// STARTUPINFO's lpTitle: the title of the console window a program in a
/// console of its own gets (`start "title" program`).
fn startup_title(memory: &mut dyn GuestMemory, info: u32, wide: bool) -> Option<String> {
    let at = memory.read_ptr(info + memory.ptr_size() * 3).unwrap_or(0) as u32;
    if at == 0 {
        return None;
    }
    let text = if wide {
        String::from_utf16_lossy(&crate::win32::unicode::read_wstr(memory, at))
    } else {
        String::from_utf8_lossy(&crate::win32::read_cstr(memory, at)).into_owned()
    };
    (!text.is_empty()).then_some(text)
}

fn startup_hidden(memory: &mut dyn GuestMemory, info: u32) -> bool {
    if info == 0 {
        return false;
    }
    let x64 = memory.ptr_size() == 8;
    let flags = memory.read_u32(info + if x64 { 60 } else { 44 }).unwrap_or(0);
    let show = memory.read_bytes(info + if x64 { 64 } else { 48 }, 2).map_or(1, |b| u16::from_le_bytes([b[0], b[1]]));
    flags & 1 != 0 && show == 0
}

/// The standard handles a STARTUPINFO at `info` gives the program
/// (`STARTF_USESTDHANDLES`): input, output, error.
fn startup_std_handles(memory: &mut dyn GuestMemory, info: u32) -> Option<[u32; 3]> {
    const STARTF_USESTDHANDLES: u32 = 0x100;
    let x64 = memory.ptr_size() == 8;
    let flags = memory.read_u32(info + if x64 { 60 } else { 44 })?;
    if flags & STARTF_USESTDHANDLES == 0 {
        return None;
    }
    let (first, width) = if x64 { (80, 8) } else { (56, 4) };
    let mut handles = [0; 3];
    for (index, handle) in handles.iter_mut().enumerate() {
        *handle = memory.read_ptr(info + first + width * index as u32)? as u32;
    }
    Some(handles)
}

/// Whether ShellExecute starts `file` as a program (rather than opening
/// it with one).
/// `explorer.exe "C:\...\program.exe"`: installers start what they
/// installed through Explorer (so that it does not inherit their rights).
/// Explorer opens the program: its command line, quoted.
fn through_explorer(application: &[u8], command_line: &[u8]) -> Option<Vec<u8>> {
    let text = String::from_utf8_lossy(command_line);
    let text = text.trim_start();
    let (first, rest) = match text.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"').unwrap_or((quoted, "")),
        None => text.split_once(' ').unwrap_or((text, "")),
    };
    let first = if application.is_empty() { first.to_string() } else { String::from_utf8_lossy(application).into_owned() };
    let base = first.rsplit(['\\', '/']).next().unwrap_or(&first).to_ascii_lowercase();
    if base != "explorer.exe" && base != "explorer" {
        return None;
    }
    let target = rest.trim().trim_matches('"');
    (is_program(target.as_bytes()) && !target.contains('"')).then(|| format!("\"{target}\"").into_bytes())
}

pub(crate) fn is_program(file: &[u8]) -> bool {
    let text = String::from_utf8_lossy(file).trim().trim_matches('"').to_ascii_lowercase();
    text.ends_with(".exe") || text.ends_with(".com") || text.ends_with(".msi")
}

/// The program at guest path `path`, as User Account Control sees it.
fn elevation_program(path: &[u8]) -> Option<crate::win32::security::elevation::Program> {
    let host = crate::win32::crt::host_path(path)?;
    crate::win32::security::elevation::Program::read(&String::from_utf8_lossy(path), &host)
}

/// Start the program `file` with `parameters` as ShellExecute does with
/// `verb`: asking the user first when the program needs elevation or the
/// verb is "runas". The new process's handle, or the error (file not
/// found, `ERROR_CANCELLED` when the user said no).
pub(crate) fn shell_start(ctx: &ApiContext, memory: &mut dyn GuestMemory, verb: &[u8], file: &[u8], parameters: &[u8], directory: &[u8]) -> Result<u32, u32> {
    use crate::win32::security::elevation;
    let launcher = ctx.shared.borrow().launcher.0.clone().ok_or(2u32)?;
    let file = String::from_utf8_lossy(file).trim().trim_matches('"').as_bytes().to_vec();
    // A Windows Installer package opens with msiexec.
    if file.to_ascii_lowercase().ends_with(b".msi") {
        let package = crate::win32::crt::absolute(ctx, &file);
        let mut arguments = [b"/i \"".as_slice(), &package, b"\""].concat();
        if !parameters.is_empty() {
            arguments.push(b' ');
            arguments.extend_from_slice(parameters);
        }
        return shell_start(ctx, memory, b"open", b"C:\\WINDOWS\\SYSTEM\\msiexec.exe", &arguments, directory);
    }
    let path = program_path(ctx, &file, b"").ok_or(2u32)?;
    let token = ctx.shared.borrow().token.clone();
    let runas = elevation::verb_elevates(&String::from_utf8_lossy(verb));
    let program = elevation_program(&path);
    let needed = program.as_ref().is_some_and(|program| elevation::needs_elevation(program, &token));
    let elevated = if (runas || needed) && !token.elevated && !token.is_legacy() {
        let program = program.unwrap_or_default();
        let pid = ctx.shared.borrow().pid;
        let text = String::from_utf8_lossy(&path).into_owned();
        let answer = elevation::ask(&token, &text, &program, || {
            memory.pump(true);
            !memory.stopping() && !crate::win32::kobj::with(|k| k.processes.get(&pid).is_some_and(|p| p.terminated))
        });
        match answer {
            Ok(token) => {
                eprintln!("[uac] {text} runs elevated as {}", token.user.name);
                Some(token)
            }
            Err(code) => {
                eprintln!("[uac] {text}: elevation declined");
                return Err(code);
            }
        }
    } else {
        None
    };
    let mut command_line = [b"\"".as_slice(), &path, b"\""].concat();
    if !parameters.is_empty() {
        command_line.push(b' ');
        command_line.extend_from_slice(parameters);
    }
    let directory = if directory.is_empty() {
        ctx.shared.borrow().current_dir.clone()
    } else {
        crate::win32::crt::absolute(ctx, directory)
    };
    let options = crate::win32::LaunchOptions {
        // With the folders its App Paths key names first on PATH (#581).
        environment: Some(crate::win32::env::block_for_program(ctx, &String::from_utf8_lossy(&path))),
        handles: None,
        inherit: false,
        suspended: false,
        detached: false,
        // A program in its own right: an elevated copy talks to the one
        // that asked for it (installers' UAC plug-ins), an installer's
        // Finish starts the installed program.
        standalone: true,
        std_handles: None,
        ..Default::default()
    };
    // The child gets the elevated token instead of this process's.
    ctx.shared.borrow_mut().pending_token = elevated;
    if let Err(code) = crate::win32::sandbox::launching(ctx, &options.sandbox, 0) {
        ctx.shared.borrow_mut().pending_token = None;
        return Err(code);
    }
    let started = launcher.start(ctx, &path, &command_line, &directory, options);
    crate::win32::sandbox::launched(ctx);
    ctx.shared.borrow_mut().pending_token = None;
    match started {
        Ok(pid) => {
            let process = create(ctx, None, Object::Process { pid, exit: None });
            refresh_processes(ctx);
            Ok(process)
        }
        Err(error) => {
            let code = start_error_code(&error);
            eprintln!("[shell] {} did not start (error {code}): {error}", String::from_utf8_lossy(&path));
            Err(code)
        }
    }
}

/// The Win32 error for a launcher's failure to start a program (from its
/// message): a file that is not there is ERROR_FILE_NOT_FOUND, one that
/// cannot be read ERROR_ACCESS_DENIED, memory ERROR_NOT_ENOUGH_MEMORY,
/// anything else a file it cannot load as a program, ERROR_BAD_EXE_FORMAT.
/// ShellExecute used to answer "file not found" for all of them (#94).
pub(crate) fn start_error_code(message: &str) -> u32 {
    let text = message.to_ascii_lowercase();
    if ["not found", "no such file", "not on a drive", "cannot find"].iter().any(|t| text.contains(t)) {
        2 // ERROR_FILE_NOT_FOUND
    } else if text.contains("denied") || text.contains("permission") {
        5 // ERROR_ACCESS_DENIED
    } else if text.contains("memory") || text.contains("allocat") {
        8 // ERROR_NOT_ENOUGH_MEMORY
    } else {
        193 // ERROR_BAD_EXE_FORMAT
    }
}

/// The program a `CreateProcess` call names: its application name, or the
/// start of its command line (quoted, or the shortest run of words that
/// names a file), found as Windows searches: the current directory, the
/// program's directory, `C:\WINDOWS\SYSTEM`, `C:\WINDOWS`.
fn program_path(ctx: &ApiContext, application: &[u8], command_line: &[u8]) -> Option<Vec<u8>> {
    first_program(program_candidates(ctx, application, command_line))
}

/// The first of `candidates` (from [`program_candidates`]) that is a file
/// on the drive. Touches nothing of the process's: it may run without its
/// lock.
fn first_program(candidates: Vec<Vec<u8>>) -> Option<Vec<u8>> {
    candidates.into_iter().find(|candidate| crate::win32::crt::host_path(candidate).is_some_and(|host| host.is_file()))
}

/// The places, in the order Windows looks, where the program a
/// `CreateProcess` call names may be (see [`program_path`]).
fn program_candidates(ctx: &ApiContext, application: &[u8], command_line: &[u8]) -> Vec<Vec<u8>> {
    let mut names: Vec<Vec<u8>> = Vec::new();
    if !application.is_empty() {
        names.push(application.to_vec());
    } else if command_line.first() == Some(&b'"') {
        let end = command_line[1..].iter().position(|&b| b == b'"').map(|i| i + 1).unwrap_or(command_line.len());
        names.push(command_line[1..end].to_vec());
    } else {
        for (index, &byte) in command_line.iter().enumerate() {
            if byte == b' ' {
                names.push(command_line[..index].to_vec());
            }
        }
        names.push(command_line.to_vec());
    }
    let (program_dir, current_dir) = {
        let shared = ctx.shared.borrow();
        let program = &shared.program_path;
        let dir = program.iter().rposition(|&b| b == b'\\').map(|end| program[..end].to_vec()).unwrap_or_default();
        (dir, shared.current_dir.clone())
    };
    let mut all = Vec::new();
    for name in names {
        let name: Vec<u8> = name.iter().copied().filter(|&b| b != b'"').collect();
        let file = name.rsplit(|&b| b == b'\\').next().unwrap_or(&name);
        let mut name = name.clone();
        if !file.contains(&b'.') {
            name.extend_from_slice(b".exe");
        }
        let qualified = name.contains(&b':') || name.first() == Some(&b'\\');
        let mut candidates = vec![crate::win32::crt::absolute(ctx, &name)];
        if !qualified {
            // The caller's system folder (System32, its SysWOW64, for a
            // 32-bit program under WOW64), then SYSTEM.
            let mut dirs = vec![current_dir.clone(), program_dir.clone()];
            let system = crate::win32::system_directory(ctx);
            if system != "C:\\WINDOWS\\SYSTEM" {
                dirs.push(system.as_bytes().to_vec());
            }
            dirs.extend([b"C:\\WINDOWS\\SYSTEM".to_vec(), b"C:\\WINDOWS".to_vec()]);
            for dir in dirs.iter().filter(|dir| !dir.is_empty()) {
                candidates.push([dir.as_slice(), b"\\", &name].concat());
            }
        }
        all.extend(candidates);
    }
    // As the caller's file system redirector shows them (a 32-bit
    // program's System32 is SysWOW64, #37); then the same program in the
    // other system folder: OTW's built-in programs' files are in SYSTEM,
    // where a 32-bit program looking in SysWOW64 finds them, and a
    // program in the 64-bit System32 may be in SYSTEM, OTW's 64-bit
    // system folder (Firefox's 32-bit installer turns its redirector off
    // to run `$SYSDIR\\regsvr32.exe`).
    let paths = crate::win32::crt::Paths::of(ctx);
    let x86 = !ctx.shared.borrow().x64;
    all.into_iter()
        .flat_map(|candidate| {
            let candidate = paths.absolute(&candidate);
            let other = if x86 { crate::win32::crt::other_system_folder(&candidate) } else { None };
            let system = crate::win32::crt::system32_in_system(&candidate);
            std::iter::once(candidate).chain(other).chain(system)
        })
        .collect()
}

/// `rundll32 dll,entry arguments`: load the DLL and call
/// `entry(window, instance, arguments, show)`. Returns `None` when the
/// command is another program.
fn rundll32(ctx: &ApiContext, memory: &mut dyn GuestMemory, application: &[u8], command_line: &[u8]) -> Option<u32> {
    let line = String::from_utf8_lossy(command_line).into_owned();
    let line = line.trim();
    let (program, rest) = if let Some(quoted) = line.strip_prefix('"') {
        let end = quoted.find('"')?;
        (&quoted[..end], quoted[end + 1..].trim_start())
    } else {
        line.split_once(' ').unwrap_or((line, ""))
    };
    let program = if application.is_empty() { program.to_owned() } else { String::from_utf8_lossy(application).into_owned() };
    let file = program.rsplit(['\\', '/']).next().unwrap_or(&program).to_ascii_lowercase();
    if file != "rundll32" && file != "rundll32.exe" {
        return None;
    }
    let (dll, call) = rest.split_once(',')?;
    let (entry, arguments) = call.trim().split_once(' ').unwrap_or((call.trim(), ""));
    if std::env::var_os("OTW_TRACE_SETUP").is_some() || std::env::var_os("OTW_TRACE_THREADS").is_some() {
        eprintln!("[process] rundll32 {dll} {entry} {arguments:?}");
    }
    let Ok(module) = crate::win32::module::load_library(ctx, memory, dll.trim(), 0) else {
        return Some(1);
    };
    let find = |memory: &mut dyn GuestMemory, name: &str| {
        crate::win32::module::proc_address(ctx, memory, module, &crate::kernel::pe::ImportName::ByName(name.into()), 0)
    };
    let function = find(memory, entry).or_else(|| find(memory, &format!("{entry}A")));
    let Some(function) = function else {
        return Some(1);
    };
    // (The command line is whole, UTF-8; the A entry takes its arguments
    // in the code page, #726.)
    let arguments = crate::win32::unicode::string_to_cp(arguments);
    let text = ctx.shared.borrow_mut().heap.alloc(arguments.len() as u32 + 1).unwrap_or(0);
    let _ = memory.write_bytes(text, &[arguments.as_slice(), &[0]].concat());
    memory.call_guest(function, &[0, module, text, 1]);
    ctx.shared.borrow_mut().heap.free(text);
    Some(0)
}

/// The longest a waiting thread sleeps before looking at what it waits for
/// again, when everything that ends its wait wakes it.
const PARK_LIMIT_MS: u64 = 1000;

/// The longest a thread waiting for messages sleeps before looking again
/// (where it parks rather than pumps: `GuestMemory::parks_for_messages`).
/// What ends such a wait mostly wakes it (posted and sent messages, the
/// desktop's input, other processes' messages: `KEY_MESSAGES`); what does
/// not (a message another thread put in the queue by itself, a window
/// the desktop changed) is seen within this.
pub const MESSAGE_PARK_LIMIT_MS: u64 = 10;

/// How long a thread waiting for messages may sleep from `now` (ticks):
/// until the first of its window timers is due, at most
/// [`MESSAGE_PARK_LIMIT_MS`].
fn message_park_ms(gui: &crate::win32::GuiState, thread: u32, now: u64) -> u64 {
    crate::win32::user::next_timer_due(gui, thread).map_or(MESSAGE_PARK_LIMIT_MS, |due| due.saturating_sub(now).min(MESSAGE_PARK_LIMIT_MS))
}

/// A thread with no message to take (GetMessage) sleeps, without the
/// process's lock, until a message can have come for it: one is posted or
/// sent to it, the desktop gives the process input (each wakes
/// `KEY_MESSAGES`), its next window timer is due, or
/// `MESSAGE_PARK_LIMIT_MS` passed (for what comes without a wake-up:
/// a window another thread invalidated). Returns at once if one came
/// meanwhile. For threads that park (`GuestMemory::parks_for_messages`).
/// Only what the GetMessage call's `filter` takes counts: a message it
/// leaves (another window's) neither ends the park nor shortens it, else
/// the call looked again at once, for good, without ever giving the lock
/// up (#440).
pub(crate) fn park_for_messages(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, filter: crate::win32::user::MessageFilter) {
    let pid = ctx.shared.borrow().pid;
    // (Interest first: what comes after this last look wakes the park.)
    let _interest = crate::win32::kobj::interest(pid, &[crate::win32::kobj::KEY_MESSAGES]);
    if messages_waiting_for(ctx, thread, filter) || memory.stopping() {
        return;
    }
    let ms = {
        let shared = ctx.shared.borrow();
        let now = shared.ticks();
        crate::win32::user::next_timer_due_for(&shared.gui, thread, filter).map_or(MESSAGE_PARK_LIMIT_MS, |due| due.saturating_sub(now).min(MESSAGE_PARK_LIMIT_MS))
    };
    if ms == 0 {
        return;
    }
    let _doing = std::doing("wait: park for messages");
    crate::kernel::lock::unlocked(|| {
        memory.sync_memory();
        crate::win32::kobj::park(std::time::Duration::from_millis(ms))
    });
    memory.sync_memory();
}

/// Whether a wait is on a handle this process does not keep itself.
fn waits_on_unknown(ctx: &ApiContext, wait: &Wait) -> bool {
    let shared = ctx.shared.borrow();
    wait.handles.iter().any(|h| !shared.sync.objects.contains_key(h))
}

/// The first due time (in ticks) of the waitable timers a wait is on
/// (shared ones too).
fn next_timer(ctx: &ApiContext, wait: &Wait) -> Option<u64> {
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

/// Whether something outside this process's threads may still set what
/// `wait` is on, so that a thread alone in its process must wait for it
/// rather than "succeed" at once (#281): an event shared with another
/// process (which may set it), a completion port (other processes' pipe
/// ends and the jobs it hears from post to it), an overlapped pipe
/// operation under way (another process's end finishes it and sets its
/// event), another process's thread (its end), a waitable timer that is
/// set (its due time), the console's input (the user types). Started
/// programs' ends are waited for before (`on_programs`); the sound, the
/// completion routines and the messages make a wait not `endless`.
fn set_from_outside(ctx: &ApiContext, wait: &Wait) -> bool {
    if !wait.inputs.is_empty() || crate::win32::ipc::has_pending(ctx) {
        return true;
    }
    let shared = ctx.shared.borrow();
    wait.handles.iter().any(|h| {
        shared.sync.shared.contains_key(h)
            || shared.nt.ports.contains_key(h)
            || matches!(shared.sync.objects.get(h), Some(Object::RemoteThread { .. } | Object::Timer { due: Some(_), .. }))
    })
}

/// How a wait ended.
#[cfg_attr(test, derive(Debug))]
enum Outcome {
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
fn wait(ctx: &ApiContext, memory: &mut dyn GuestMemory, wait: Wait, timeout: u32) -> Outcome {
    // Counted as waiting on its wake-up address before it first looks at
    // the address (see `lockless::AddressWaiters`): a thread that changes
    // the value and wakes it without the lock either finds it counted or
    // changed the value before that look.
    let key = wait.wake_key;
    let waiters = (key != 0).then(|| ctx.shared.borrow().sync.address_waiters.clone());
    if let Some(waiters) = &waiters {
        waiters.enter(key as u64);
    }
    let outcome = wait_logged(ctx, memory, wait, timeout);
    if matches!(outcome, Outcome::Suspended) && crate::kernel::lock::long_wait_threshold().is_some() {
        let stack = crate::win32::seh64::stack_places(ctx, memory, 12);
        OFF_CPU_STACKS.lock().unwrap().insert(memory.current_thread(), stack);
    }
    // (A thread that came off the CPU still waits, and stays counted: the
    // count may only err towards a wake-up taking the lock.)
    if let Some(waiters) = waiters.filter(|_| !matches!(outcome, Outcome::Suspended)) {
        waiters.leave(key as u64);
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

/// OTW_TRACE_LONG_WAITS: the waits under way (process, thread, what,
/// since), so a process ended from outside can say what its threads were
/// waiting for (`log_waits_of`).
static WAITING: std::sync::Mutex<Vec<(u32, u32, String, std::time::Instant)>> = std::sync::Mutex::new(Vec::new());

/// Threads' names (SetThreadDescription), by thread id: for the logs.
static THREAD_NAMES: std::sync::Mutex<std::collections::BTreeMap<u32, String>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// OTW_TRACE_SEMAPHORES: log semaphores made, released and waited for
/// alone, with the callers on the stack.
fn trace_semaphores() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("OTW_TRACE_SEMAPHORES").is_some())
}

/// Remember `thread`'s name (SetThreadDescription).
pub fn set_thread_name(thread: u32, name: String) {
    THREAD_NAMES.lock().unwrap().insert(thread, name);
}

/// `thread`, with its name if it has one, for the logs: `4236 "Main"`.
pub fn thread_label(thread: u32) -> String {
    match THREAD_NAMES.lock().unwrap().get(&thread) {
        Some(name) => format!("{thread} {name:?}"),
        None => format!("{thread}"),
    }
}

/// OTW_TRACE_LONG_WAITS: log what `pid`'s threads are waiting for now.
pub fn log_waits_of(pid: u32) {
    if crate::kernel::lock::long_wait_threshold().is_none() {
        return;
    }
    for (p, thread, what, since) in WAITING.lock().unwrap().iter() {
        if *p == pid {
            eprintln!("[wait] process {pid:#x} thread {} has waited {} ms for {what} when it is ended", thread_label(*thread), since.elapsed().as_millis());
        }
    }
}

/// OTW_TRACE_LONG_WAITS: the last steps on each condition variable
/// (sleeps, wake-ups), for `log_all_waits`: a lost wake-up shows (#409).
static SYNC_NOTES: std::sync::Mutex<std::collections::BTreeMap<u32, std::collections::VecDeque<String>>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Note a step on `key` (OTW_TRACE_LONG_WAITS).
pub fn note(key: u32, step: impl FnOnce() -> String) {
    if crate::kernel::lock::long_wait_threshold().is_none() {
        return;
    }
    let mut notes = SYNC_NOTES.lock().unwrap();
    let list = notes.entry(key).or_default();
    if list.len() == 24 {
        list.pop_front();
    }
    list.push_back(format!("{:?} {}", std::time::Instant::now(), step()));
}

/// OTW_TRACE_LONG_WAITS: where each thread was when it last came off the
/// CPU in a wait (`log_all_waits`).
static OFF_CPU_STACKS: std::sync::Mutex<std::collections::BTreeMap<u32, String>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// OTW_TRACE_LONG_WAITS: log what every thread of this process waits for
/// now (on the CPU or taken off it), as a scripted run ends (`q`): a run
/// that ends stuck says on what (#409).
pub fn log_all_waits(ctx: &ApiContext) {
    if crate::kernel::lock::long_wait_threshold().is_none() {
        return;
    }
    let pid = ctx.shared.borrow().pid;
    log_waits_of(pid);
    let waits: Vec<(u32, Wait)> = ctx.shared.borrow().sync.waits.iter().map(|(t, w)| (*t, w.clone())).collect();
    let alive: Vec<u32> = ctx.shared.borrow().sync.threads.iter().filter(|(_, exit)| exit.is_none()).map(|(t, _)| *t).collect();
    let on_cpu: Vec<u32> = WAITING.lock().unwrap().iter().filter(|w| w.0 == pid).map(|w| w.1).collect();
    for thread in alive {
        if !waits.iter().any(|(t, _)| *t == thread) && !on_cpu.contains(&thread) {
            let stack = OFF_CPU_STACKS.lock().unwrap().get(&thread).cloned().unwrap_or_default();
            eprintln!("[wait] process {pid:#x} thread {} is in no wait (running, or off the CPU between calls); last off the CPU at: {stack}", thread_label(thread));
        }
    }
    for (thread, wait) in waits {
        let wakes = ctx.shared.borrow().sync.wakes.get(&wait.wake_key).copied();
        let stack = OFF_CPU_STACKS.lock().unwrap().get(&thread).cloned().unwrap_or_default();
        eprintln!(
            "[wait] process {pid:#x} thread {} is off the CPU waiting for {} (wakes {wakes:?} counted from {}): {stack}",
            thread_label(thread),
            describe_wait(ctx, &wait),
            wait.wake_count
        );
        if wait.wake_key != 0 {
            let notes = SYNC_NOTES.lock().unwrap();
            for step in notes.get(&wait.wake_key).into_iter().flatten() {
                eprintln!("[wait]     {:#x}: {step}", wait.wake_key);
            }
        }
    }
}

fn wait_logged(ctx: &ApiContext, memory: &mut dyn GuestMemory, wait: Wait, timeout: u32) -> Outcome {
    let Some(threshold) = crate::kernel::lock::long_wait_threshold() else {
        return wait_for(ctx, memory, wait, timeout);
    };
    let began = std::time::Instant::now();
    let thread = memory.current_thread();
    let what = format!("{} at {}", describe_wait(ctx, &wait), crate::win32::seh64::stack_places(ctx, memory, 12));
    let pid = ctx.shared.borrow().pid;
    WAITING.lock().unwrap().push((pid, thread, what.clone(), began));
    let outcome = wait_for(ctx, memory, wait, timeout);
    WAITING.lock().unwrap().retain(|w| !(w.0 == pid && w.1 == thread));
    let ms = began.elapsed().as_millis() as u64;
    if ms >= threshold && matches!(outcome, Outcome::Signaled(_)) {
        let pid = ctx.shared.borrow().pid;
        eprintln!("[wait] {:?} process {pid:#x} thread {} waited {ms} ms for {what} (timeout {timeout})", std::time::Instant::now(), thread_label(thread));
    }
    outcome
}

/// What a wait is for, for the log.
fn describe_wait(ctx: &ApiContext, wait: &Wait) -> String {
    let shared = ctx.shared.borrow();
    let mut parts: Vec<String> = wait
        .handles
        .iter()
        .map(|h| match shared.sync.objects.get(h) {
            None if shared.sync.shared.contains_key(h) => format!("{:?} {h:#x} shared with other processes", object_kind_shared(shared.pid, *h)),
            Some(Object::Event { manual, .. }) => format!("event {h:#x}{}", if *manual { " (manual)" } else { "" }),
            Some(Object::Mutex { .. }) => format!("mutex {h:#x}"),
            Some(Object::Semaphore { .. }) => format!("semaphore {h:#x}"),
            Some(Object::Thread { id, .. }) => format!("thread {id}'s end"),
            Some(Object::RemoteThread { id, pid }) => format!("thread {id}'s end (process {pid:#x})"),
            Some(Object::Process { pid, .. }) => format!("process {pid:#x}'s end"),
            Some(Object::Timer { .. }) => format!("timer {h:#x}"),
            None => format!("handle {h:#x}"),
        })
        .collect();
    if wait.section != 0 {
        parts.push(format!("critical section {:#x}", wait.section));
    }
    if wait.srw != 0 {
        parts.push(format!("SRW lock {:#x}", wait.srw));
    }
    if wait.address != 0 {
        parts.push(format!("address {:#x}", wait.address));
    }
    if wait.wake_key != 0 {
        parts.push(format!("wake-up on {:#x}", wait.wake_key));
    }
    if wait.messages {
        parts.push("messages".into());
    }
    if parts.is_empty() {
        parts.push("time".into());
    }
    parts.join(", ")
}

/// Wait, with the wait's handles noted as held meanwhile: an object whose
/// handle another thread closes stays until the wait is over (#305).
fn wait_for(ctx: &ApiContext, memory: &mut dyn GuestMemory, wait: Wait, timeout: u32) -> Outcome {
    let thread = memory.current_thread();
    if !wait.handles.is_empty() {
        ctx.shared.borrow_mut().sync.active.insert(thread, wait.handles.clone());
    }
    let outcome = wait_holding(ctx, memory, wait, timeout);
    let zombies = {
        let mut shared = ctx.shared.borrow_mut();
        shared.sync.active.remove(&thread);
        !shared.sync.zombies.is_empty()
    };
    if zombies {
        sweep(ctx);
    }
    outcome
}

/// A wait's keys (`kobj::interest`): in `inline` while they fit, else all
/// of them in `spilled`.
struct KeyList<'a> {
    inline: &'a mut [u64; 16],
    len: usize,
    spilled: &'a mut Vec<u64>,
}

impl<'a> KeyList<'a> {
    fn push(&mut self, key: u64) {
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

    fn done(self) -> &'a [u64] {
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
    // A wait made again after the thread came off the CPU keeps its deadline.
    // (Only the same wait: a call that came back for another reason, such
    // as a step of a longer wait the subsystem makes, must not pass its
    // deadline on to the next wait.)
    let previous = {
        let mut shared = ctx.shared.borrow_mut();
        let waiting = shared.sync.waits.remove(&thread);
        waiting.or_else(|| shared.sync.resumed.remove(&thread))
    }
    .filter(|p| {
        p.handles == wait.handles
            && p.messages == wait.messages
            && p.section == wait.section
            && p.address == wait.address
            && p.srw == wait.srw
            && p.wake_key == wait.wake_key
            && p.until_resumed == wait.until_resumed
            && p.timeout == timeout
    });
    wait.timeout = timeout;
    // A handle the program closed fails the wait; one closed while the
    // wait was under way (it came off the CPU and makes the call again)
    // does not: the wait holds its object, as on Windows.
    if previous.is_none() && wait.handles.iter().any(|&h| was_closed(ctx, h)) {
        ctx.shared.borrow_mut().last_error = ERROR_INVALID_HANDLE;
        return Outcome::Failed;
    }
    // The console input handles among the handles (the others are the
    // synchronisation objects, and not a console's).
    wait.inputs = {
        let (pid, candidates) = {
            let shared = ctx.shared.borrow();
            let candidates: Vec<u32> = wait.handles.iter().copied().filter(|h| !shared.sync.objects.contains_key(h) && !shared.sync.shared.contains_key(h)).collect();
            (shared.pid, candidates)
        };
        candidates.into_iter().filter_map(|h| crate::win32::console::input_of(pid, h).map(|console| (h, console))).collect()
    };
    // ... and the wake-ups it counts from: a wake-all that came while the
    // thread was off the CPU (the one that put it back) ends the wait made
    // again; counted from now, it was lost.
    if let Some(previous) = &previous {
        wait.wake_count = previous.wake_count;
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
    // Whether it said it cannot end (#274), or that the section it waits
    // for is held under it (#475).
    let mut stuck_told = false;
    let mut owner_told = false;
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
            keys.push(KEY_SECTION | wait.section as u64);
        }
        if wait.srw != 0 {
            keys.push(KEY_SRW | wait.srw as u64);
        }
        if wait.wake_key != 0 {
            keys.push(KEY_WAKE | wait.wake_key as u64);
        }
        if wait.messages {
            keys.push(KEY_MESSAGES);
        }
        if wait.alertable {
            keys.push(KEY_APC | u64::from(thread));
        }
        // TerminateThread on it (#582).
        keys.push(KEY_THREAD | u64::from(thread));
        // Data from another process (pipes), or another process's end.
        let shared_objects = crate::win32::ipc::has_pending(ctx)
            || wait.handles.iter().any(|h| matches!(ctx.shared.borrow().sync.objects.get(h), Some(crate::win32::sync::Object::Process { .. })));
        if shared_objects {
            keys.push(KEY_SHARED);
        }
        keys.done()
    };
    let pid = ctx.shared.borrow().pid;
    loop {
        let doing = std::doing("wait: interest");
        let _interest = crate::win32::kobj::interest(pid, keys);
        drop(doing);
        // SuspendThread on the waiting thread (#642): its wait takes
        // nothing while it is suspended (what it waits for stays for
        // another, as on Windows, where the suspension runs inside the
        // wait), and it does not return to its code until resumed. It
        // comes off the CPU where it can (not run until resumed: `ready`),
        // else lets the others run, its registers where the call returns
        // kept for GetThreadContext. ResumeThread wakes it (KEY_THREAD).
        if crate::kernel::suspend::asked(thread) {
            if memory.stopping() {
                return give_way();
            }
            memory.park_in_call();
            if memory.suspend_thread() {
                ctx.shared.borrow_mut().sync.waits.insert(thread, wait);
                return Outcome::Suspended;
            }
            // (Inside a callback: off the CPU where it is, #489.)
            if park_for(ctx, memory, thread, Some(wait.clone())) {
                continue;
            }
            if run_ready_threads(ctx, memory) {
                continue;
            }
            crate::kernel::lock::unlocked(|| {
                memory.sync_memory();
                crate::win32::kobj::park(std::time::Duration::from_millis(10))
            });
            continue;
        }
        if wait.until_resumed {
            return Outcome::Signaled(0);
        }
        if !reported && began.elapsed().as_secs() >= 20 && std::env::var_os("OTW_TRACE_WAITS").is_some() {
            reported = true;
            let pid = ctx.shared.borrow().pid;
            let owner = if wait.section != 0 { memory.read_u32(wait.section + 12).unwrap_or(0) } else { 0 };
            eprintln!(
                "[waits] process {pid:#x} thread {thread} has waited 20 s for {:?} (address {:#x} = {:?} waiting while {:?}, wakes {:?} from {}, section {:#x} owned by {owner}, messages {})",
                wait.handles,
                wait.address,
                memory.read_bytes(wait.address, wait.compare.len()),
                wait.compare,
                ctx.shared.borrow().sync.wakes.get(&wait.wake_key).copied(),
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
        let generation = crate::win32::kobj::generation();
        let doing = std::doing("wait: processes");
        refresh_processes(ctx);
        drop(doing);
        let doing = std::doing("wait: pipes");
        crate::win32::ipc::poll(ctx, memory);
        drop(doing);
        // Sound played meanwhile: buffers done, events set.
        crate::win32::dlls::registry::poll(ctx, &mut *memory);
        let _ = crate::win32::console::poll(ctx, memory);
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
        if wait.alertable && apc_pending(ctx, thread) {
            return Outcome::Alerted;
        }
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.sync.now = shared.ticks();
            if let Some((index, abandoned)) = try_wait(&mut shared.sync, &wait, thread) {
                return if abandoned { Outcome::Abandoned(index) } else { Outcome::Signaled(index) };
            }
        }
        if wait.section != 0 && section_free(memory, wait.section, thread) {
            return Outcome::Signaled(0);
        }
        if wait.srw != 0 && srw_take(memory, wait.srw, wait.srw_exclusive) {
            return Outcome::Signaled(0);
        }
        if woken(&mut ctx.shared.borrow_mut().sync, &wait) {
            return Outcome::Signaled(0);
        }
        if address_changed(memory, &wait) {
            return Outcome::Signaled(0);
        }
        if wait.messages && !memory.has_host() && ctx.shared.borrow().x64 {
            // Headless, scripted input (OTW_INPUT) stands in for the
            // host's, also while other threads keep running. (Only for
            // 64-bit programs, which wait in MsgWaitForMultipleObjects
            // rather than GetMessage; fed here too, the script would run
            // ahead of the older programs it was timed for.) A thread on a
            // CPU of its own feeds it too (OTW_PARALLEL_THREADS=1): VLC's
            // Qt interface waits for its messages on one while the first
            // thread waits for the interface without them, and the script
            // never went on (#139).
            let due = ctx.shared.borrow().gui.script_until.is_none_or(|until| std::time::Instant::now() >= until);
            if due {
                crate::win32::user::feed_script(ctx);
            }
        }
        if wait.messages && messages_waiting(ctx, thread) {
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
        if memory.suspend_thread() {
            ctx.shared.borrow_mut().sync.waits.insert(thread, wait);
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
        if !owner_told && wait.section != 0 {
            // A section held by a thread under this one on the host stack
            // (which goes on only once this one returns), waited for where
            // this one cannot come off the CPU: it never comes (#475).
            let owner = memory.read_u32(wait.section + crate::win32::native::CS_OWNER).unwrap_or(0);
            if owner != 0 && memory.threads_beneath().contains(&owner) {
                owner_told = true;
                eprintln!(
                    "[thread] {} waits for section {:#x} for good: its owner, thread {owner}, is under it on the host stack {:?} and goes on only once it returns, and it cannot come off the CPU (levels {:?}) (#475)",
                    thread_label(thread),
                    wait.section,
                    memory.threads_beneath(),
                    memory.callback_levels()
                );
            }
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
        // Nothing else can run.
        let on_programs = {
            let shared = ctx.shared.borrow();
            wait.handles.iter().any(|h| matches!(shared.sync.objects.get(h), Some(Object::Process { exit: None, .. })))
        };
        if on_programs {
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
        let apcs_to_come = wait.alertable && ctx.shared.borrow().sync.apcs.next_due(thread).is_some();
        let endless = wait.deadline.is_none() && !wait.messages && !apcs_to_come && !crate::win32::dlls::registry::busy(ctx);
        if endless && alone(memory) && !set_from_outside(ctx, &wait) {
            if std::env::var_os("OTW_TRACE_THREADS").is_some() {
                eprintln!("[thread] {thread} wait on {:?}: nothing else can run; it succeeds", wait.handles);
            }
            // With no other thread, and nothing outside the process that
            // could set it, nothing could ever signal it: do as the
            // single-threaded VM always did and let the wait succeed.
            return Outcome::Signaled(0);
        }
        if endless && !stuck_told && !memory.threads_beneath().is_empty() && memory.waiting_threads().is_empty() && !memory.others_running() {
            // Threads under this one on the host stack could set it, but
            // go on only once this one returns, and it cannot come off the
            // CPU here (inside a callback). Nothing to let run, and success
            // would be a lie (#274): it waits on, as the stall dump shows,
            // in case another process or the sound sets it after all.
            stuck_told = true;
            eprintln!(
                "[thread] {} waits on {:?} for good: threads {:?} under it on the host stack may set it, but go on only once it returns, and it cannot come off the CPU (levels {:?}) (#274)",
                thread_label(thread),
                wait.handles,
                memory.threads_beneath(),
                memory.callback_levels()
            );
        }
        if memory.stopping() {
            return give_way();
        }
        if wait.messages && !memory.parks_for_messages() {
            memory.pump(true);
        } else {
            // With threads on other CPUs, the changes that end waits wake
            // the thread (by key, or kobj::notify): it looks again only
            // after a long while, in case. A waitable timer ends the wait
            // at its due time; a handle the process does not keep itself
            // (shared with other processes) is looked at often. A wait
            // that includes messages sleeps until its window timer is due,
            // or a message, the desktop's input or a wake-up comes
            // (`KEY_MESSAGES`), and looks again every
            // `MESSAGE_PARK_LIMIT_MS` for what comes without one: it used
            // to take the lock back every millisecond (#176).
            let cap = if wait.messages {
                message_park_ms(&ctx.shared.borrow().gui, thread, now)
            } else if !memory.others_running() {
                10
            } else if waits_on_unknown(ctx, &wait) {
                50
            } else {
                PARK_LIMIT_MS
            };
            let cap = next_timer(ctx, &wait).map_or(cap, |due| due.saturating_sub(now).min(cap));
            let next_apc = if wait.alertable { ctx.shared.borrow().sync.apcs.next_due(thread) } else { None };
            let cap = next_apc.map_or(cap, |due| due.saturating_sub(now).min(cap));
            // Playing sound is looked at often (its events are due every
            // few milliseconds).
            let cap = if crate::win32::dlls::registry::busy(ctx) { cap.min(3) } else { cap };
            let remaining = wait.deadline.map(|d| d.saturating_sub(now)).unwrap_or(cap).min(cap);
            // Until another process changes something, or a while.
            let _ = generation;
            let doing = std::doing("wait: park");
            crate::kernel::lock::unlocked(|| {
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
            drop(doing);
        }
    }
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
fn apc_pending(ctx: &ApiContext, thread: u32) -> bool {
    forget_closed_timers(ctx);
    let shared = ctx.shared.borrow();
    shared.sync.apcs.pending(thread, shared.ticks())
}

/// A wait's result; an alertable wait that ended for completion routines
/// has them made on its way out (`apc::alerted`).
fn finish(ctx: &ApiContext, memory: &mut dyn GuestMemory, outcome: Outcome) -> u32 {
    if matches!(outcome, Outcome::Alerted) {
        let thread = memory.current_thread();
        crate::win32::apc::alerted(ctx, memory, thread);
    }
    result_of(outcome)
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    let wide = name.ends_with('W');
    let thread = memory.current_thread();
    match name {
        "GetCurrentThreadId" => ok(thread),
        "CreateEventA" | "CreateEventW" => {
            // (security, manual reset, initially signalled, name)
            let name = name_arg(memory, args[3], wide);
            let handle = create(ctx, name, Object::Event { manual: args[1] != 0, signaled: args[2] != 0 });
            secure_created(ctx, memory, handle, args[0]);
            ok(inheritable(ctx, handle, inherits(memory, args[0])))
        }
        "CreateMutexA" | "CreateMutexW" => {
            // (security, initially owned, name)
            let name = name_arg(memory, args[2], wide);
            let owned = args[1] != 0;
            let handle = create(
                ctx,
                name,
                Object::Mutex { owner: if owned { thread } else { 0 }, count: u32::from(owned), abandoned: false },
            );
            secure_created(ctx, memory, handle, args[0]);
            ok(inheritable(ctx, handle, inherits(memory, args[0])))
        }
        "CreateSemaphoreA" | "CreateSemaphoreW" => {
            // (security, initial count, maximum, name)
            let name = name_arg(memory, args[3], wide);
            let label = format!("{name:?}");
            let handle = create(ctx, name, Object::Semaphore { count: args[1], max: args[2].max(1) });
            secure_created(ctx, memory, handle, args[0]);
            let handle = inheritable(ctx, handle, inherits(memory, args[0]));
            if trace_semaphores() {
                let stack = crate::win32::seh64::stack_places(ctx, memory, 8);
                eprintln!("[sem] thread {} creates {handle:#x} {label} count {} max {}: {stack}", thread_label(thread), args[1], args[2]);
            }
            ok(handle)
        }
        "OpenEventA" | "OpenEventW" | "OpenMutexA" | "OpenMutexW" | "OpenSemaphoreA" | "OpenSemaphoreW" => {
            // (access, inherit, name)
            let object = name_arg(memory, args[2], wide);
            let kind = match name {
                "OpenEventA" | "OpenEventW" => ObjectKind::Event,
                "OpenMutexA" | "OpenMutexW" => ObjectKind::Mutex,
                _ => ObjectKind::Semaphore,
            };
            let handle = open(ctx, object, kind, args[0]);
            ok(inheritable(ctx, handle, args[1] != 0))
        }
        "SetEvent" | "ResetEvent" | "PulseEvent" => {
            if refuse_closed(ctx, args[0]) {
                return ok(0);
            }
            adopt(ctx, args[0]);
            let shared_with = ctx.shared.borrow().sync.shared.get(&args[0]).copied();
            if let Some(pid) = shared_with {
                // Shared with another process: its waiters there wake too.
                let state = match name {
                    "SetEvent" => Some(true),
                    "ResetEvent" => Some(false),
                    _ => None,
                };
                crate::win32::kobj::with(|k| k.set_event(pid, args[0], state));
                if name == "PulseEvent" {
                    run_ready_threads(ctx, memory);
                    crate::win32::kobj::with(|k| k.set_event(pid, args[0], Some(false)));
                }
                return ok(1);
            }
            let mut shared = ctx.shared.borrow_mut();
            match shared.sync.objects.get_mut(&args[0]) {
                Some(Object::Event { signaled, .. }) => {
                    *signaled = name == "SetEvent";
                    drop(shared);
                    if name != "ResetEvent" {
                        wake_handle(ctx, args[0]);
                    }
                    if name == "PulseEvent" {
                        // Releases the threads already waiting: let them run.
                        if let Some(Object::Event { signaled, .. }) = ctx.shared.borrow_mut().sync.objects.get_mut(&args[0]) {
                            *signaled = true;
                        }
                        run_ready_threads(ctx, memory);
                        if let Some(Object::Event { signaled, .. }) = ctx.shared.borrow_mut().sync.objects.get_mut(&args[0]) {
                            *signaled = false;
                        }
                    }
                    ok(1)
                }
                _ => ok(1),
            }
        }
        "ReleaseMutex" => {
            if refuse_closed(ctx, args[0]) {
                return ok(0);
            }
            adopt(ctx, args[0]);
            let shared_with = ctx.shared.borrow().sync.shared.get(&args[0]).copied();
            if let Some(pid) = shared_with {
                // Shared with another process: freed, it wakes the
                // waiters there too.
                return match crate::win32::kobj::with(|k| k.release_mutex(pid, args[0], thread)) {
                    Some(false) => {
                        ctx.shared.borrow_mut().last_error = 288; // ERROR_NOT_OWNER
                        ok(0)
                    }
                    _ => ok(1),
                };
            }
            let mut shared = ctx.shared.borrow_mut();
            match shared.sync.objects.get_mut(&args[0]) {
                Some(Object::Mutex { owner, count, .. }) if *owner == thread => {
                    *count = count.saturating_sub(1);
                    if *count == 0 {
                        *owner = 0;
                        drop(shared);
                        wake_handle(ctx, args[0]);
                    }
                    ok(1)
                }
                Some(Object::Mutex { .. }) => {
                    shared.last_error = 288; // ERROR_NOT_OWNER
                    ok(0)
                }
                _ => ok(1),
            }
        }
        "ReleaseSemaphore" => {
            // (semaphore, release count, &previous)
            if refuse_closed(ctx, args[0]) {
                return ok(0);
            }
            adopt(ctx, args[0]);
            let shared_with = ctx.shared.borrow().sync.shared.get(&args[0]).copied();
            let released = shared_with.and_then(|pid| crate::win32::kobj::with(|k| k.release_semaphore(pid, args[0], args[1])));
            let previous = if let Some(released) = released {
                // Shared with another process (its waiters there are woken).
                let Ok(previous) = released else {
                    ctx.shared.borrow_mut().last_error = 298; // ERROR_TOO_MANY_POSTS
                    return ok(0);
                };
                previous
            } else {
                let mut shared = ctx.shared.borrow_mut();
                match shared.sync.objects.get_mut(&args[0]) {
                    Some(Object::Semaphore { count, max }) => {
                        let previous = *count;
                        if previous + args[1] > *max {
                            shared.last_error = 298; // ERROR_TOO_MANY_POSTS
                            return ok(0);
                        }
                        *count += args[1];
                        previous
                    }
                    _ => 0,
                }
            };
            wake_handle(ctx, args[0]);
            if trace_semaphores() {
                let stack = crate::win32::seh64::stack_places(ctx, memory, 8);
                eprintln!("[sem] thread {} releases {:#x} by {} (was {previous}): {stack}", thread_label(thread), args[0], args[1]);
            }
            if args[2] != 0 {
                let _ = memory.write_u32(args[2], previous);
            }
            ok(1)
        }
        "WaitForSingleObject" | "WaitForSingleObjectEx" => {
            // (handle, timeout[, alertable])
            let alertable = name == "WaitForSingleObjectEx" && args[2] != 0;
            if trace_semaphores() && matches!(ctx.shared.borrow().sync.objects.get(&args[0]), Some(Object::Semaphore { .. })) {
                let stack = crate::win32::seh64::stack_places(ctx, memory, 8);
                eprintln!("[sem] thread {} waits for {:#x} ({} ms): {stack}", thread_label(thread), args[0], args[1] as i32);
            }
            let spec = Wait { handles: vec![args[0]], alertable, ..Wait::default() };
            let outcome = wait(ctx, memory, spec, args[1]);
            ok(finish(ctx, memory, outcome))
        }
        "WaitForMultipleObjects" | "WaitForMultipleObjectsEx" | "MsgWaitForMultipleObjects" | "MsgWaitForMultipleObjectsEx" => {
            // (count, handles, wait all, timeout[, wake mask or alertable]);
            // MsgWaitForMultipleObjectsEx: (count, handles, timeout, wake
            // mask, flags: MWMO_WAITALL 1, MWMO_ALERTABLE 2).
            // HANDLEs: pointer-sized.
            let (all, timeout, alertable) = match name {
                "MsgWaitForMultipleObjectsEx" => (args[4] & 1 != 0, args[2], args[4] & 2 != 0),
                "WaitForMultipleObjectsEx" => (args[2] != 0, args[3], args[4] != 0),
                _ => (args[2] != 0, args[3], false),
            };
            let size = memory.ptr_size();
            let handles: Vec<u32> = (0..args[0].min(64)).map(|i| memory.read_ptr(args[1] + i * size).unwrap_or(0) as u32).collect();
            let messages = name.starts_with("MsgWait");
            let spec = Wait { handles, all, messages, alertable, ..Wait::default() };
            if !messages {
                let outcome = wait(ctx, memory, spec, timeout);
                return ok(finish(ctx, memory, outcome));
            }
            // A thread waiting here for its messages answers (as one
            // blocked in GetMessage): its windows are not "not responding"
            // however long it waits. Firefox's threads wait here when idle.
            crate::win32::procs::waits(ctx, thread);
            let outcome = wait(ctx, memory, spec, timeout);
            if matches!(outcome, Outcome::IdleEnd) {
                // Idle on after WM_QUIT: the process ends (#412).
                return Some(ApiOutcome { value: 0, wide: None, arg_count: count, exit_code: Some(0) });
            }
            if !matches!(outcome, Outcome::Suspended) {
                crate::win32::procs::pumped(ctx, memory, thread);
            }
            ok(finish(ctx, memory, outcome))
        }
        // (milliseconds, alertable)
        "SleepEx" if args[1] != 0 => {
            let spec = Wait { alertable: true, ..Wait::default() };
            let outcome = wait(ctx, memory, spec, args[0]);
            // Its time up: 0.
            ok(if matches!(outcome, Outcome::Timeout) { 0 } else { finish(ctx, memory, outcome) })
        }
        "Sleep" | "SleepEx" => {
            if args[0] == 0 {
                if yield_cpu(ctx, memory) {
                    return ok(0);
                }
                run_ready_threads(ctx, memory);
                crate::kernel::lock::unlocked(std::thread::yield_now);
                return ok(0);
            }
            // The time asked, also for the main thread alone in its
            // process: it used to sleep at most 50 ms there (a shortcut
            // from before threads), so cmd's `timeout /t 45` was over in
            // about 2 s and a program polling with Sleep(1000) got a
            // twentieth of Windows' time (#448). The wait sleeps with the
            // lock given up, and still sees the process ended from outside.
            let _ = wait(ctx, memory, Wait::default(), args[0]);
            ok(0)
        }
        "CreateThread" => {
            // (security, stack size, start, parameter, flags, &thread id)
            let parameter = crate::win32::x64::whole(ctx, args[3]);
            let token = {
                let mut shared = ctx.shared.borrow_mut();
                shared.sync.next_start += 1;
                let token = shared.sync.next_start;
                shared.sync.starts.insert(token, (args[2], parameter));
                token
            };
            let start = ctx.builtin_proc("OTW_ThreadStart");
            let stack = thread_stack(args[1], args[4]);
            let Some(id) = memory.create_thread(start, token, stack) else {
                ctx.shared.borrow_mut().last_error = 8;
                return ok(0);
            };
            let handle = create(ctx, None, Object::Thread { id, exit: None });
            if args[4] & CREATE_SUSPENDED != 0 {
                // Its suspend count is 1 (#642).
                crate::kernel::suspend::suspend(id);
            }
            if args[5] != 0 {
                let _ = memory.write_u32(args[5], id);
            }
            if std::env::var_os("OTW_TRACE_THREADS").is_some() {
                eprintln!("[thread] {id} created: start {:#x}({parameter:#x})", args[2]);
            }
            ok(handle)
        }
        "OTW_ThreadStart" => {
            // The new thread's first code: DLL_THREAD_ATTACH to the loaded
            // DLLs, then on to the start routine with the return address the
            // kernel put on the stack.
            let (start, parameter) = ctx.shared.borrow_mut().sync.starts.remove(&args[0]).unwrap_or((0, 0));
            let modules: Vec<(u32, u32)> = ctx
                .modules
                .borrow()
                .iter()
                .filter(|m| !m.path.is_empty())
                .map(|m| (m.image_base, m.entry))
                .collect();
            for (base, entry) in modules {
                if entry != 0 && !ctx.shared.borrow().sync.quiet_modules.contains(&base) {
                    memory.call_guest(entry, &[base, 2, 0]);
                }
            }
            let registers = memory.registers()?;
            // As on Windows, through kernel32!BaseThreadInitThunk(FALSE,
            // start, parameter) (#115, #133), which a program may have
            // hooked (Firefox's DLL blocklist refuses threads started at
            // LoadLibrary): it calls the routine and ends the thread.
            if let Some(thunk) = crate::win32::native::thread_start(ctx, memory) {
                if std::env::var_os("OTW_TRACE_THREADS").is_some() {
                    // Whether a program detoured it (its first bytes now
                    // a jump somewhere else).
                    let first = memory.read_bytes(thunk, 5).unwrap_or_default();
                    let hooked = if memory.is_arm64() {
                        // Not OTW's `stp x29, x30, [sp, #-16]!`.
                        first.get(..4).is_some_and(|b| b != [0xFD, 0x7B, 0xBF, 0xA9])
                    } else {
                        first.first().is_some_and(|&b| b == 0xE9 || b == 0xFF || b == 0x49 || (b == 0x48 && first.get(1) == Some(&0xB8)))
                    };
                    eprintln!("[thread] starts {start:#x}({parameter:#x}) through BaseThreadInitThunk at {thunk:#x}{}: {first:02x?}", if hooked { " (hooked)" } else { "" });
                }
                if memory.is_arm64() {
                    // X0, X1, X2; the stack and LR (the thread-end thunk)
                    // as the kernel set them up.
                    let mut full = memory.full_registers()?;
                    full.arm64_pc = thunk as u64;
                    full.arm64_x[0] = 0; // not the initial thread
                    full.arm64_x[1] = start as u64;
                    full.arm64_x[2] = parameter;
                    full.arm64_x[29] = 0;
                    memory.request_resume_full(full);
                } else if memory.ptr_size() == 8 {
                    let mut full = memory.full_registers()?;
                    full.rip = thunk as u64;
                    full.gpr[4] = registers.esp as u64; // rsp: the return address
                    full.gpr[5] = 0; // rbp
                    full.gpr[1] = 0; // rcx: not the initial thread
                    full.gpr[2] = start as u64; // rdx
                    full.gpr[8] = parameter; // r8
                    memory.request_resume_full(full);
                } else {
                    // __fastcall: ECX, EDX, the parameter on the stack.
                    let _ = memory.write_u32(registers.esp + 4, parameter as u32);
                    memory.request_resume(crate::win32::Resume {
                        esp: registers.esp,
                        ebp: 0,
                        eip: thunk,
                        regs: Some([0, 0, 0, start, 0, 0]),
                    });
                }
                return ok(0);
            }
            // The parameter: on the stack (stdcall), in X0 (ARM64), or in RCX (x64).
            if parameter > u64::from(u32::MAX) {
                // A 64-bit program's parameter that does not fit the
                // 32-bit registers of a resume: all registers.
                let mut full = memory.full_registers()?;
                if memory.is_arm64() {
                    full.arm64_pc = u64::from(start);
                    full.arm64_x[0] = parameter;
                    full.arm64_x[29] = 0;
                } else {
                    full.rip = u64::from(start);
                    full.gpr[4] = u64::from(registers.esp);
                    full.gpr[5] = 0;
                    full.gpr[1] = parameter;
                }
                memory.request_resume_full(full);
                return ok(0);
            }
            let parameter = parameter as u32;
            let regs = if memory.is_arm64() {
                Some([parameter, 0, 0, 0, 0, 0])
            } else if memory.ptr_size() == 8 {
                Some([0, 0, parameter, 0, 0, 0])
            } else {
                let _ = memory.write_u32(registers.esp + 4, parameter);
                None
            };
            memory.request_resume(crate::win32::Resume {
                esp: registers.esp,
                ebp: 0,
                eip: start,
                regs,
            });
            ok(0)
        }
        // REGSVR32.EXE's program.
        "OTW_RegSvr32" => {
            let line = crate::win32::command_line_text(ctx, memory);
            let code = crate::win32::regsvr32::run(ctx, memory, &line);
            Some(ApiOutcome { value: 0, wide: None, arg_count: count, exit_code: Some(code) })
        }
        "OTW_RunDll32" => {
            // RUNDLL32.EXE's program: its command line names the DLL call.
            let line = crate::win32::command_line_text(ctx, memory);
            let code = rundll32(ctx, memory, b"", line.as_bytes()).unwrap_or(1);
            Some(ApiOutcome { value: 0, wide: None, arg_count: count, exit_code: Some(code) })
        }
        "ExitThread" => {
            if memory.end_thread(args[0]) {
                return ok(0);
            }
            // The first thread: the process goes on while it has others
            // (#594), and ends with the last one's code.
            let code = if is_main_thread(ctx, thread) { first_thread_ends(ctx, memory, args[0]) } else { args[0] };
            // The last thread's ExitThread ends the process as ExitProcess
            // does: the C run-time's buffers are written (Windows: the
            // stream's and stdout's text after the worker that ended last,
            // probe999.c `end1019`, #1019). Not when it was ended from
            // outside meanwhile.
            if !memory.stopping() {
                crate::win32::ucrt::flush_streams(ctx);
                crate::win32::ucrt::flush_stderr();
            }
            Some(ApiOutcome { value: 0, wide: None, arg_count: count, exit_code: Some(code) })
        }
        "TerminateThread" => {
            // (thread, exit code) (#582): the thread ends with the code
            // wherever it is, its handle signalled, the mutexes it held
            // abandoned; the critical sections it held stay held, no DLL
            // hears of it (no DLL_THREAD_DETACH), as on Windows.
            if refuse_closed(ctx, args[0]) {
                return ok(0);
            }
            let code = args[1];
            match terminate_target(ctx, thread, args[0]) {
                Terminate::Ended => ok(1),
                Terminate::NoThread => {
                    ctx.shared.borrow_mut().last_error = ERROR_INVALID_HANDLE;
                    ok(0)
                }
                Terminate::Running => {
                    // As ExitThread, without the DLLs hearing of it: as the
                    // call returns; the first thread as ExitThread does
                    // there (the process goes on while it has others,
                    // #594); inside a callback, once it is out of it.
                    if memory.end_thread(code) {
                        return ok(1);
                    }
                    if memory.callback_levels().is_empty() {
                        let code = if is_main_thread(ctx, thread) { first_thread_ends(ctx, memory, code) } else { code };
                        return Some(ApiOutcome { value: 1, wide: None, arg_count: count, exit_code: Some(code) });
                    }
                    crate::kernel::terminate::mark(thread, code);
                    ok(1)
                }
                Terminate::Other(id) => {
                    crate::kernel::terminate::mark(id, code);
                    if memory.terminate_thread(id) {
                        // Off the CPU: gone now.
                        thread_exited(ctx, id, code);
                        crate::win32::ucrt::thread_exited(ctx, id);
                    } else {
                        // It ends where it next comes back to the kernel; a
                        // wait it is in ends for it.
                        let pid = ctx.shared.borrow().pid;
                        crate::win32::kobj::wake(pid, crate::win32::kobj::KEY_THREAD | u64::from(id));
                    }
                    ok(1)
                }
                Terminate::Remote(id, pid) => {
                    crate::kernel::terminate::mark(id, code);
                    crate::win32::kobj::wake(pid, crate::win32::kobj::KEY_THREAD | u64::from(id));
                    crate::win32::kobj::notify();
                    ok(1)
                }
                Terminate::FirstOf(pid) => {
                    // The first thread of a program this one started (its
                    // PROCESS_INFORMATION's hThread). With other threads
                    // the program goes on (#594): its first thread is
                    // marked as another process's thread is. Alone, the
                    // program ends with it (also one not started yet).
                    let first = crate::win32::tid::first_thread(pid);
                    if crate::win32::tid::threads_of(pid).iter().any(|&t| t != first) {
                        crate::kernel::terminate::mark(first, code);
                        crate::win32::kobj::wake(pid, crate::win32::kobj::KEY_THREAD | u64::from(first));
                        crate::win32::kobj::notify();
                        return ok(1);
                    }
                    match crate::win32::ipc::end_other_process(ctx, pid, code) {
                        Ok(()) => ok(1),
                        Err(error) => {
                            ctx.shared.borrow_mut().last_error = error;
                            ok(0)
                        }
                    }
                }
            }
        }
        "CreateProcessA" | "CreateProcessW" => {
            // (application, command line, process and thread security,
            //  inherit, flags, environment, directory, STARTUPINFO,
            //  PROCESS_INFORMATION*)
            // The program, its command line and folder as OTW keeps them
            // (UTF-8): a W call's whole, an A call's from the code page
            // (#706, #726). The child gets its command line whole.
            let read = |memory: &mut dyn GuestMemory, va: u32| {
                if va == 0 {
                    Vec::new()
                } else if wide {
                    crate::win32::crt::wide_path(&crate::win32::unicode::read_wstr(memory, va))
                } else {
                    crate::win32::crt::read_path(ctx, memory, va)
                }
            };
            let mut application = read(memory, args[0]);
            let mut command_line = read(memory, args[1]);
            let directory = read(memory, args[7]);
            let explorer = through_explorer(&application, &command_line);
            if let Some(program) = &explorer {
                application.clear();
                command_line = program.clone();
            }
            let launcher = ctx.shared.borrow().launcher.0.clone();
            if std::env::var_os("OTW_TRACE_THREADS").is_some() {
                eprintln!(
                    "[process] CreateProcess {:?} {:?}",
                    String::from_utf8_lossy(&application),
                    String::from_utf8_lossy(&command_line)
                );
            }
            // Windows' own rundll32 runs as a program of its own when
            // programs can be started; otherwise here, in this process.
            let in_place = launcher.is_none();
            if let Some(code) = in_place.then(|| rundll32(ctx, memory, &application, &command_line)).flatten() {
                // Windows' own rundll32 runs here, in this process.
                let pid = 0x7000 + ctx.shared.borrow_mut().alloc_handle();
                let process = create(ctx, None, Object::Process { pid, exit: Some(code) });
                let main_thread = create(ctx, None, Object::Process { pid, exit: Some(code) });
                if args[9] != 0 {
                    crate::win32::x64::write_struct(memory, &crate::win32::x64::PROCESS_INFORMATION, args[9], &[process, main_thread, pid, pid]);
                }
                return ok(1);
            }
            let Some(launcher) = launcher else {
                eprintln!("[process] cannot start {:?}: no launcher", String::from_utf8_lossy(&command_line));
                ctx.shared.borrow_mut().last_error = 8;
                return ok(0);
            };
            // Finding the program and reading its file is the disk work
            // of starting it, done without the lock (#106: Firefox's
            // threads waited ~300 ms behind each content process it
            // started). Taken first: where to look and whether to ask
            // about elevation; a token CreateProcessAsUser left for this
            // call is kept aside meanwhile, so that another thread's call
            // neither takes it nor leaves this one its own.
            let candidates = program_candidates(ctx, &application, &command_line);
            let elevation = explorer.is_none() && {
                let token = &ctx.shared.borrow().token;
                !(token.elevated || token.is_legacy())
            };
            let pending = ctx.shared.borrow_mut().pending_token.take();
            // (A built-in program's width may depend on what it is given.)
            let probe_line = command_line.clone();
            let probe_directory = if directory.is_empty() {
                ctx.shared.borrow().current_dir.clone()
            } else {
                crate::win32::crt::absolute(ctx, &directory)
            };
            // (A program for Windows NT gets System32's 64-bit kind, #535.)
            let by_nt = { let shared = ctx.shared.borrow(); shared.x64 || shared.needs_nt };
            let found = crate::win32::slow::blocking(ctx, move || {
                let path = first_program(candidates)?;
                let probe = crate::win32::spawn::probe(&path, elevation, &probe_line, &probe_directory, by_nt);
                Some((path, probe))
            });
            ctx.shared.borrow_mut().pending_token = pending;
            let Some((path, probe)) = found else {
                ctx.shared.borrow_mut().last_error = 2; // ERROR_FILE_NOT_FOUND
                return ok(0);
            };
            let command_line = if command_line.is_empty() {
                [b"\"".as_slice(), &path, b"\""].concat()
            } else {
                command_line
            };
            let directory = if directory.is_empty() {
                ctx.shared.borrow().current_dir.clone()
            } else {
                crate::win32::crt::absolute(ctx, &directory)
            };
            // A program that needs an administrator's rights is not
            // started from an unelevated process (ShellExecute asks for
            // them; CreateProcess does not), as on Windows. Explorer
            // starting one for an installer runs it as the user.
            let token = ctx.shared.borrow().token.clone();
            if probe.elevation.as_ref().is_some_and(|program| crate::win32::security::elevation::needs_elevation(program, &token)) {
                eprintln!("[uac] CreateProcess {}: elevation required", String::from_utf8_lossy(&path));
                ctx.shared.borrow_mut().last_error = crate::win32::security::elevation::ERROR_ELEVATION_REQUIRED;
                return ok(0);
            }
            let mut options = launch_options(ctx, memory, args, wide);
            options.detached = explorer.is_some();
            // (A file that is no program: the launcher says so, as before.)
            options.image64 = probe.is64.ok();
            // What confines the process and the child (`sandbox`).
            if let Err(code) = crate::win32::sandbox::launching(ctx, &options.sandbox, options.creation_flags) {
                ctx.shared.borrow_mut().last_error = code;
                return ok(0);
            }
            let started = launcher.start(ctx, &path, &command_line, &directory, options);
            crate::win32::sandbox::launched(ctx);
            match started {
                Ok(pid) => {
                    // Explorer hands the program on and ends at once: an
                    // installer that waits for it goes on.
                    let exit = explorer.is_some().then_some(0);
                    let process = create(ctx, None, Object::Process { pid, exit });
                    let main_thread = create(ctx, None, Object::Process { pid, exit });
                    // Inheritable as lpProcessAttributes and
                    // lpThreadAttributes say (#299).
                    crate::win32::spawn::set_own_inheritable(ctx, process, inherits(memory, args[2]));
                    crate::win32::spawn::set_own_inheritable(ctx, main_thread, inherits(memory, args[3]));
                    refresh_processes(ctx);
                    if args[9] != 0 {
                        crate::win32::x64::write_struct(memory, &crate::win32::x64::PROCESS_INFORMATION, args[9], &[process, main_thread, pid, pid]);
                    }
                    ok(1)
                }
                Err(error) => {
                    eprintln!("[process] {} did not start: {error}", String::from_utf8_lossy(&path));
                    ctx.shared.borrow_mut().last_error = 193; // ERROR_BAD_EXE_FORMAT
                    ok(0)
                }
            }
        }
        "GetExitCodeProcess" => {
            if refuse_closed(ctx, args[0]) {
                return ok(0);
            }
            refresh_processes(ctx);
            let code = match ctx.shared.borrow().sync.objects.get(&args[0]) {
                Some(Object::Process { exit, .. }) => exit.unwrap_or(STILL_ACTIVE),
                _ => STILL_ACTIVE,
            };
            let _ = memory.write_u32(args[1], code);
            ok(1)
        }
        "GetExitCodeThread" => {
            if refuse_closed(ctx, args[0]) {
                return ok(0);
            }
            refresh_processes(ctx);
            let code = match ctx.shared.borrow().sync.objects.get(&args[0]) {
                // The main thread of a program this one started ends with it.
                Some(Object::Thread { exit, .. }) | Some(Object::Process { exit, .. }) => exit.unwrap_or(STILL_ACTIVE),
                _ => STILL_ACTIVE,
            };
            let _ = memory.write_u32(args[1], code);
            ok(1)
        }
        "OpenThread" => {
            // (access, inherit, id): thread ids are system-wide (`tid`), so
            // the id names one thread anywhere. One of this process's that
            // has not ended: a handle to it. Another process's: a handle to
            // that thread, when its security lets this process have the
            // access asked for (`procs::may_open_thread`; else NULL and
            // ERROR_ACCESS_DENIED). An id no thread has (one that ended):
            // NULL and ERROR_INVALID_PARAMETER, as Windows says.
            let (access, id) = (args[0], args[2]);
            let me = ctx.shared.borrow().pid;
            let owner = crate::win32::tid::process_of(id);
            // (Inheritable as bInheritHandle says, #299.)
            let inheritable = |handle: u32| {
                crate::win32::spawn::set_own_inheritable(ctx, handle, args[1] != 0);
                ok(handle)
            };
            if thread_exists(ctx, id) || owner == Some(me) {
                return inheritable(new_thread_handle(ctx, id));
            }
            let Some(owner) = owner else {
                ctx.shared.borrow_mut().last_error = 87;
                return ok(0);
            };
            let actor = crate::win32::security::handles::effective(ctx);
            let target = crate::win32::security::handles::process_token(ctx, owner);
            if !crate::win32::procs::may_open_thread(&actor, &target, access) {
                ctx.shared.borrow_mut().last_error = 5; // ERROR_ACCESS_DENIED
                return ok(0);
            }
            inheritable(create(ctx, None, Object::RemoteThread { id, pid: owner }))
        }
        "ResumeThread" | "SuspendThread" => {
            // (thread) (#642): the thread's suspend count before. Up to
            // MAXIMUM_SUSPEND_COUNT, as on Windows; one more fails with
            // ERROR_SIGNAL_REFUSED. ResumeThread of a thread not suspended:
            // 0. A thread suspended stops where it is (`kernel::suspend`):
            // brought back to the kernel from its own code on a CPU of its
            // own, at once (SuspendThread does not wait for it, as on
            // Windows: GetThreadContext does), or as the call it is in
            // returns; a wait it is in takes nothing meanwhile.
            if refuse_closed(ctx, args[0]) {
                return ok(u32::MAX);
            }
            let suspend = name == "SuspendThread";
            let handle = args[0];
            let id = if handle == 0xFFFF_FFFE {
                thread
            } else {
                let object = ctx.shared.borrow().sync.objects.get(&handle).cloned();
                match object.as_ref() {
                    Some(Object::Thread { exit: Some(_), .. }) => return thread_gone(ctx, suspend, count),
                    Some(Object::Thread { id, .. }) => *id,
                    Some(Object::RemoteThread { id, .. }) if !crate::win32::tid::alive(*id) => return thread_gone(ctx, suspend, count),
                    Some(Object::RemoteThread { id, .. }) => *id,
                    Some(Object::Process { pid, .. }) => {
                        // The main thread of a process started alongside this one.
                        let pid = *pid;
                        let was = crate::win32::kobj::with(|k| {
                            let process = k.processes.get_mut(&pid)?;
                            let was = process.suspended;
                            process.suspended = suspend;
                            Some(was)
                        });
                        crate::win32::kobj::notify();
                        return ok(u32::from(was.unwrap_or(false)));
                    }
                    _ => {
                        ctx.shared.borrow_mut().last_error = ERROR_INVALID_HANDLE;
                        return ok(u32::MAX);
                    }
                }
            };
            if !suspend {
                let before = crate::kernel::suspend::resume(id);
                if before == 1 {
                    // It goes on: a wait it is in looks again.
                    wake_thread(ctx, id);
                }
                return ok(before);
            }
            if id == thread {
                // Itself: it stops in this call until another thread
                // resumes it, and is then told its count before.
                let made = made_again(ctx, thread, "SuspendThread", &[handle]);
                let before = match made {
                    Some(before) => before,
                    None => match crate::kernel::suspend::suspend(thread) {
                        Some(before) => before,
                        None => return suspend_refused(ctx, count),
                    },
                };
                let spec = Wait { until_resumed: true, ..Wait::default() };
                if let Outcome::Suspended = wait(ctx, memory, spec, INFINITE) {
                    came_off_in(ctx, thread, "SuspendThread", &[handle], before);
                }
                return ok(before);
            }
            let Some(before) = crate::kernel::suspend::suspend(id) else { return suspend_refused(ctx, count) };
            ask_to_stop(ctx, memory, id);
            ok(before)
        }
        "DisableThreadLibraryCalls" => {
            ctx.shared.borrow_mut().sync.quiet_modules.insert(args[0]);
            ok(1)
        }
        // CRITICAL_SECTION: debug info, lock count, recursion count, owning
        // thread, lock semaphore, spin count.
        "InitializeCriticalSection" | "InitializeCriticalSectionAndSpinCount" | "InitializeCriticalSectionEx" | "ReinitializeCriticalSection" => {
            let mut section = vec![0u8; if memory.ptr_size() == 8 { 40 } else { 24 }];
            section[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
            let _ = memory.write_bytes(args[0], &section);
            ctx.shared.borrow_mut().sync.sections.insert(args[0]);
            ok(1)
        }
        "DeleteCriticalSection" => {
            ctx.shared.borrow_mut().sync.sections.remove(&args[0]);
            ok(0)
        }
        // The owner is taken and given back at once (compare-exchange):
        // 64-bit programs do both in their own code (native.rs), coming
        // here only to wait, or to wake the threads waiting here (counted
        // at +16).
        "EnterCriticalSection" | "TryEnterCriticalSection" => {
            use crate::win32::native::{cs_waiters, CS_OWNER, CS_RECURSION};
            let section = args[0];
            let waiters = section + cs_waiters(memory.ptr_size());
            // (One the program set up itself, without the call: known now.)
            ctx.shared.borrow_mut().sync.sections.insert(section);
            loop {
                match memory.compare_exchange_u32(section + CS_OWNER, 0, thread) {
                    Some(Ok(_)) => {
                        let _ = memory.write_u32(section + CS_RECURSION, 1);
                        return ok(1);
                    }
                    Some(Err(owner)) if owner == thread => {
                        let recursion = memory.read_u32(section + CS_RECURSION).unwrap_or(0);
                        let _ = memory.write_u32(section + CS_RECURSION, recursion + 1);
                        return ok(1);
                    }
                    Some(Err(_)) if name == "EnterCriticalSection" => {}
                    _ => return ok(0),
                }
                // Counted as waiting before looking again, so that the
                // owner giving it back (in the program) has this wake us.
                let _ = memory.update_u32(waiters, &mut |n| n + 1);
                let spec = Wait { section, ..Wait::default() };
                let outcome = wait(ctx, memory, spec, INFINITE);
                let _ = memory.update_u32(waiters, &mut |n| n.saturating_sub(1));
                if let Outcome::Suspended = outcome {
                    return ok(0);
                }
            }
        }
        "LeaveCriticalSection" => {
            use crate::win32::native::{cs_waiters, CS_OWNER, CS_RECURSION};
            let section = args[0];
            let mut released = false;
            if memory.read_u32(section + CS_OWNER).unwrap_or(0) == thread {
                let recursion = memory.read_u32(section + CS_RECURSION).unwrap_or(1).saturating_sub(1);
                let _ = memory.write_u32(section + CS_RECURSION, recursion);
                if recursion == 0 {
                    let _ = memory.compare_exchange_u32(section + CS_OWNER, thread, 0);
                    released = true;
                }
            } else {
                // The program gave it back itself and asks for the wake-up.
                released = true;
            }
            let waiting = memory.read_u32(section + cs_waiters(memory.ptr_size())).unwrap_or(0) > 0;
            if released && waiting {
                wake_key(ctx, crate::win32::kobj::KEY_SECTION | section as u64);
            }
            ok(0)
        }
        "TlsGetValue" => {
            let mut shared = ctx.shared.borrow_mut();
            let value = if thread == shared.main_thread {
                shared.tls_slots.get(args[0] as usize).and_then(|slot| *slot).unwrap_or(0)
            } else {
                shared.sync.tls.get(&(thread, args[0])).copied().unwrap_or(0)
            };
            shared.last_error = 0;
            ok(value)
        }
        "TlsSetValue" => {
            let mut shared = ctx.shared.borrow_mut();
            let allocated = shared.tls_slots.get(args[0] as usize).is_some_and(Option::is_some);
            if !allocated {
                shared.last_error = 87;
                return ok(0);
            }
            if thread == shared.main_thread {
                shared.tls_slots[args[0] as usize] = Some(args[1]);
            } else {
                shared.sync.tls.insert((thread, args[0]), args[1]);
            }
            drop(shared);
            tls32_mirror(ctx, memory, args[0], args[1]);
            ok(1)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::native::{SRW_EXCLUSIVE, SRW_READER, SRW_WAITERS};

    /// #255: Firefox names its threads (SetThreadDescription); the wait
    /// logs say "Compositor" and "Renderer" rather than bare numbers.
    #[test]
    fn a_wait_s_keys_stay_on_the_stack_until_they_do_not_fit() {
        // #394: the keys a wait registers were a list on the heap per wait.
        let (mut inline, mut spilled) = ([0u64; 16], Vec::new());
        let (keys, made) = crate::kernel::sized::TestHeap::counted(|| {
            let mut keys = KeyList { inline: &mut inline, len: 0, spilled: &mut spilled };
            (1..=16).for_each(|k| keys.push(k));
            keys.done().to_owned()
        });
        assert_eq!(keys, (1..=16).collect::<Vec<u64>>());
        assert_eq!(made, 1, "only the copy the test made");
        let (mut inline, mut spilled) = ([0u64; 16], Vec::new());
        let mut keys = KeyList { inline: &mut inline, len: 0, spilled: &mut spilled };
        (1..=20).for_each(|k| keys.push(k));
        assert_eq!(keys.done(), (1..=20).collect::<Vec<u64>>().as_slice(), "a 17th key moves them all to the heap, in order");
    }

    #[test]
    fn named_threads_are_logged_with_their_names() {
        assert_eq!(thread_label(0x7_0255), "459349");
        set_thread_name(0x7_0255, "Compositor".into());
        assert_eq!(thread_label(0x7_0255), "459349 \"Compositor\"");
    }

    #[test]
    fn a_program_that_does_not_start_says_why() {
        assert_eq!(start_error_code("not on a drive"), 2);
        assert_eq!(start_error_code("The system cannot find the file specified. (os error 2)"), 2);
        assert_eq!(start_error_code("Access is denied."), 5);
        assert_eq!(start_error_code("memory allocation of 180000000 bytes failed"), 8);
        assert_eq!(start_error_code("invalid PE image: no PE signature"), 193);
    }

    /// Firefox's 32-bit installer turns its file system redirector off and
    /// runs `$SYSDIR\regsvr32.exe` to reach the 64-bit regsvr32 (#37):
    /// a 32-bit program under WOW64 finds the program by its System32
    /// path with the redirector on or off, and by its SysWOW64 path; OTW's
    /// built-in programs' files are in SYSTEM.
    #[test]
    fn a_wow64_program_finds_system_programs_by_its_system_folders() {
        let root = crate::win32::crt::TestDir::drive("wow64-programs").kept();
        for dir in ["WINDOWS/SYSTEM", "WINDOWS/SysWOW64", "WINDOWS/SYSTEM32"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        std::fs::write(root.join("WINDOWS/SYSTEM/regsvr32.exe"), b"MZ OTW").unwrap();
        std::fs::write(root.join("WINDOWS/SysWOW64/tool32.exe"), b"MZ").unwrap();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().needs_nt = true;
        let found = |ctx: &ApiContext, line: &str| program_path(ctx, b"", line.as_bytes()).map(|p| String::from_utf8(p).unwrap());
        assert_eq!(crate::win32::system_directory(&ctx), "C:\\WINDOWS\\SYSTEM32");
        let regsvr32 = Some("C:\\WINDOWS\\SYSTEM\\regsvr32.exe");
        assert_eq!(found(&ctx, r#""C:\WINDOWS\SYSTEM32\regsvr32.exe" /s "C:\Firefox\x.dll""#).as_deref(), regsvr32);
        assert_eq!(found(&ctx, r#""C:\WINDOWS\SysWOW64\regsvr32.exe" /s x.dll"#).as_deref(), regsvr32);
        assert_eq!(found(&ctx, "tool32.exe /x").as_deref(), Some("C:\\WINDOWS\\SysWOW64\\tool32.exe"));
        assert_eq!(found(&ctx, r"C:\WINDOWS\System32\tool32.exe").as_deref(), Some("C:\\WINDOWS\\SysWOW64\\tool32.exe"));
        // The redirector off: the 64-bit System32, which is SYSTEM for
        // OTW's own programs.
        let thread = ctx.shared.borrow().current_thread;
        ctx.shared.borrow_mut().fs_redirection_off.insert(thread);
        assert_eq!(found(&ctx, r#""C:\WINDOWS\SYSTEM32\regsvr32.exe" /s x.dll"#).as_deref(), regsvr32);
        assert_eq!(found(&ctx, r"C:\WINDOWS\System32\tool32.exe"), None);
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn programs_started_through_explorer_start_themselves() {
        let npp = br#""C:\WINDOWS\explorer.exe" "C:\Program Files\Notepad++\notepad++.exe""#;
        assert_eq!(through_explorer(b"", npp).as_deref(), Some(br#""C:\Program Files\Notepad++\notepad++.exe""#.as_slice()));
        assert_eq!(through_explorer(b"", br"explorer.exe C:\Tools\tool.exe").as_deref(), Some(br#""C:\Tools\tool.exe""#.as_slice()));
        assert_eq!(through_explorer(br"C:\WINDOWS\EXPLORER.EXE", br#"explorer "C:\a b\x.exe""#).as_deref(), Some(br#""C:\a b\x.exe""#.as_slice()));
        // Explorer alone, on a folder, or another program: as asked.
        assert_eq!(through_explorer(b"", br"C:\WINDOWS\explorer.exe"), None);
        assert_eq!(through_explorer(b"", br#"explorer.exe "C:\Program Files""#), None);
        assert_eq!(through_explorer(b"", br#""C:\x\setup.exe" "C:\y\z.exe""#), None);
    }

    #[test]
    fn shell_execute_starts_programs_only() {
        assert!(is_program(b"C:\\My Documents\\Downloads\\iview476_x64_setup.exe"));
        assert!(is_program(b"\"C:\\Setup.EXE\""));
        assert!(is_program(b"command.com"));
        assert!(!is_program(b"C:\\My Documents\\readme.txt"));
        assert!(!is_program(b"https://example.com/"));
    }

    /// A 64-bit process's memory, as thread `.1` sees it (TEB at `.2`).
    struct Flat(Vec<u8>, u32, u32);
    impl GuestMemory for Flat {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.0.get(va as usize..va as usize + len).map(<[u8]>::to_vec)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.0.get_mut(va as usize..va as usize + bytes.len())?.copy_from_slice(bytes);
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn current_thread(&self) -> u32 {
            self.1
        }
        fn current_tib(&self) -> u32 {
            self.2
        }
    }

    /// Threads taking turns on one CPU: thread `current` makes calls,
    /// `waiting` are off the CPU, and running one of them does `run`.
    struct Threads<'a> {
        memory: Flat,
        ctx: &'a ApiContext,
        waiting: Vec<u32>,
        run: fn(&ApiContext, &mut Threads<'_>) -> ThreadRun,
    }
    impl GuestMemory for Threads<'_> {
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
            self.waiting.clone()
        }
        fn suspend_thread(&mut self) -> bool {
            self.memory.1 != 1
        }
        fn run_thread(&mut self, id: u32) -> Option<ThreadRun> {
            let caller = std::mem::replace(&mut self.memory.1, id);
            let run = self.run;
            let outcome = run(self.ctx, self);
            self.memory.1 = caller;
            Some(outcome)
        }
    }

    /// Thread 2 waits (WaitOnAddress) until the word at 0x40 is no longer
    /// 2, coming off the CPU.
    fn waiting_on_address(ctx: &ApiContext, run: fn(&ApiContext, &mut Threads<'_>) -> ThreadRun) -> Threads<'_> {
        let mut threads = Threads { memory: Flat(vec![0; 0x100], 2, 0), ctx, waiting: vec![2], run };
        threads.write_u32(0x40, 2).unwrap();
        assert!(wait_on_address(ctx, &mut threads, 0x40, vec![2, 0, 0, 0], 60_000));
        assert!(ctx.shared.borrow().sync.waits.contains_key(&2));
        threads.memory.1 = 1;
        threads
    }

    #[test]
    fn threads_that_go_on_no_longer_wait() {
        let ctx = ApiContext::default();
        // The word changes: thread 2 goes on (its WaitOnAddress, made again,
        // sees the new value in the program's own code) and then comes off
        // the CPU without a wait of the subsystem's (in `select`, say).
        let mut threads = waiting_on_address(&ctx, |_, _| ThreadRun::Waiting);
        threads.write_u32(0x40, 3).unwrap();
        assert!(run_ready_threads(&ctx, &mut threads));
        // Its old wait does not decide when it goes on next.
        let shared = ctx.shared.borrow();
        assert!(!shared.sync.waits.contains_key(&2));
        assert!(!shared.sync.resumed.contains_key(&2));
    }

    #[test]
    fn wait_message_on_a_second_thread_takes_it_off_the_cpu() {
        // NSIS's Banner plug-in: its thread waits for messages
        // (WaitMessage) while the installer's thread, under it, goes on.
        // It comes off the CPU, waiting for messages, rather than holding
        // the CPU the first thread needs.
        let ctx = ApiContext::default();
        let mut threads = Threads { memory: Flat(vec![0; 0x100], 2, 0), ctx: &ctx, waiting: vec![], run: |_, _| ThreadRun::Waiting };
        let name = crate::kernel::pe::ImportName::ByName("WaitMessage".into());
        let outcome = crate::win32::user::dispatch(&ctx, &mut threads, &name, &[], 0).unwrap();
        assert_eq!(outcome.value, 1);
        let wait = ctx.shared.borrow().sync.waits.get(&2).cloned().expect("thread 2 waits");
        assert!(wait.messages && wait.timeout == INFINITE, "{wait:?}");
    }

    #[test]
    fn a_wait_of_no_time_has_its_deadline_reached_already() {
        // #412: counted from the next whole millisecond, a zero timeout's
        // deadline was ahead of the tick count nearly always, and the wait
        // went round once more (Qt's poll found its 10 ms timer due again
        // every time). A wait of a millisecond or more still lasts it.
        for _ in 0..1000 {
            assert!(deadline_after(0) <= crate::win32::clock::uptime_ms());
            assert!(deadline_after(1) > crate::win32::clock::uptime_ms());
        }
    }

    #[test]
    fn a_wait_of_no_time_for_messages_runs_no_other_thread() {
        // MsgWaitForMultipleObjectsEx(0, NULL, 0, ..): one look, nothing
        // there, WAIT_TIMEOUT. Another thread ready to run does not run
        // first (it used to, and the poll took as long as that thread).
        let ctx = ApiContext::default();
        let mut threads = Threads { memory: Flat(vec![0; 0x100], 1, 0), ctx: &ctx, waiting: vec![2], run: |ctx, _| {
            ctx.shared.borrow_mut().gui.idle_exits = 99;
            ThreadRun::Waiting
        } };
        for _ in 0..100 {
            assert!(matches!(wait(&ctx, &mut threads, Wait { messages: true, ..Wait::default() }, 0), Outcome::Timeout));
        }
        assert_eq!(ctx.shared.borrow().gui.idle_exits, 0, "thread 2 did not run");
    }

    /// A 64-bit program's thread 1 with a window shown, its script played
    /// to the end, run with `OTW_IDLE_EXIT=limit`.
    fn idle_qt_program(limit: u32) -> ApiContext {
        let ctx = ApiContext::default();
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = true;
        shared.gui.idle_limit = Some(Some(limit));
        shared.gui.script = Some(Default::default());
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x100c, thread: 1, visible: true, ..Default::default() });
        drop(shared);
        ctx
    }

    /// Qt's wait once it has nothing to do:
    /// MsgWaitForMultipleObjectsEx(0, NULL, INFINITE, QS_ALLINPUT,
    /// MWMO_ALERTABLE | MWMO_INPUTAVAILABLE).
    fn qt_wait(ctx: &ApiContext, memory: &mut Flat) -> ApiOutcome {
        dispatch(ctx, memory, "MsgWaitForMultipleObjectsEx", &[0, 0, INFINITE, 0x1CFF, 6]).unwrap()
    }

    #[test]
    fn an_idle_qt_program_is_told_to_quit_and_then_ended() {
        // #412: NotepadNext left open after its script ran on for good
        // under OTW_IDLE_EXIT, waiting in MsgWaitForMultipleObjectsEx.
        let ctx = idle_qt_program(3);
        let mut memory = Flat(vec![0; 0x100], 1, 0);
        // Idle the rounds asked for: the wait ends with a message there,
        // WM_QUIT for this thread (Qt quits: closes its windows).
        let outcome = qt_wait(&ctx, &mut memory);
        assert_eq!((outcome.value, outcome.exit_code), (WAIT_OBJECT_0, None));
        {
            let mut shared = ctx.shared.borrow_mut();
            assert!(shared.gui.quit && shared.gui.quit_thread == 1 && shared.gui.quit_code == 0);
            assert_eq!((shared.gui.idle_exits, shared.gui.wait_idle_rounds), (1, 0));
            // Taken (a window with unsaved changes refused to close).
            shared.gui.quit = false;
        }
        assert_eq!(qt_wait(&ctx, &mut memory).exit_code, None);
        ctx.shared.borrow_mut().gui.quit = false;
        // Idle on once more: the process ends, as GetMessage's idle exit
        // ends a loop that ignores WM_QUIT.
        assert_eq!(qt_wait(&ctx, &mut memory).exit_code, Some(0));
        assert_eq!(ctx.shared.borrow().gui.idle_exits, 3);
    }

    #[test]
    fn an_idle_wait_with_the_program_busy_elsewhere_is_not_idle() {
        // Another thread of the program that runs meanwhile (VLC's
        // decoders, Firefox loading) makes the program not idle: the
        // rounds counted so far are forgotten.
        let ctx = idle_qt_program(1000);
        ctx.shared.borrow_mut().gui.wait_idle_rounds = 999;
        let mut threads = Threads { memory: Flat(vec![0; 0x100], 1, 0), ctx: &ctx, waiting: vec![2], run: |ctx, _| {
            // It posts the waiting thread a message, and waits.
            ctx.shared.borrow_mut().gui.thread_posted.push_back((1, crate::win32::GuestMessage { hwnd: 0, message: 0x8001, wparam: 0, lparam: 0 }));
            ThreadRun::Waiting
        } };
        ctx.shared.borrow_mut().sync.waits.insert(2, Wait { deadline: Some(0), ..Wait::default() });
        assert!(matches!(wait(&ctx, &mut threads, Wait { messages: true, ..Wait::default() }, INFINITE), Outcome::Signaled(0)));
        let shared = ctx.shared.borrow();
        assert_eq!((shared.gui.wait_idle_rounds, shared.gui.idle_exits), (0, 0));
        assert!(!shared.gui.quit);
    }

    #[test]
    fn a_due_script_step_wakes_a_thread_off_the_cpu_for_its_messages() {
        // #126: VLC's Qt thread is off the CPU in MsgWaitForMultipleObjectsEx
        // (INFINITE) while the first thread waits for it. A timed step of
        // the headless script (`t n`) brings no message, so the steps after
        // it come when the thread is looked at, as a waiting thread would
        // feed them.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut threads = Threads { memory: Flat(vec![0; 0x100], 1, 0), ctx: &ctx, waiting: vec![2], run: |_, _| ThreadRun::Waiting };
        ctx.shared.borrow_mut().sync.waits.insert(2, Wait { messages: true, timeout: INFINITE, ..Wait::default() });
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.script = Some(["m 10 20", "d"].into_iter().map(String::from).collect());
            shared.gui.script_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(3600));
        }
        let now = ctx.shared.borrow().ticks();
        // Not yet due: nothing for it.
        assert!(!ready(&ctx, &mut threads, 2, now));
        assert_eq!(ctx.shared.borrow().gui.script.as_ref().map(|s| s.len()), Some(2));
        // Due: the steps come, the mouse moves, and it goes on.
        ctx.shared.borrow_mut().gui.script_until = None;
        assert!(ready(&ctx, &mut threads, 2, now));
        assert!(!ctx.shared.borrow().gui.input.is_empty());
    }

    /// Threads for TerminateThread (#582): thread `memory.1` makes the
    /// calls, `waiting` are off the CPU; `ended`: the code its own end was
    /// asked with (none for the first thread, which cannot end alone);
    /// `levels`: the callbacks it is in.
    struct Terminating {
        memory: Flat,
        waiting: Vec<u32>,
        ended: Option<u32>,
        levels: Vec<u32>,
    }
    impl GuestMemory for Terminating {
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
            self.waiting.clone()
        }
        fn end_thread(&mut self, code: u32) -> bool {
            if self.memory.1 == 1 || !self.levels.is_empty() {
                return false;
            }
            self.ended = Some(code);
            true
        }
        fn terminate_thread(&mut self, id: u32) -> bool {
            let Some(index) = self.waiting.iter().position(|&t| t == id) else { return false };
            self.waiting.remove(index);
            true
        }
        fn callback_levels(&self) -> Vec<u32> {
            self.levels.clone()
        }
    }

    fn terminating(thread: u32, waiting: Vec<u32>) -> Terminating {
        Terminating { memory: Flat(vec![0; 0x100], thread, 0), waiting, ended: None, levels: Vec::new() }
    }

    #[test]
    fn terminate_thread_ends_a_thread_off_the_cpu_at_once() {
        // #582: a thread off the CPU (waiting to run again) ends at once:
        // its handle is signalled, GetExitCodeThread gives the code, the
        // mutex it owned is abandoned, and TerminateThread's word to it
        // goes with it.
        let ctx = ApiContext::default();
        let worker = 0x5821_0002;
        let mut memory = terminating(worker, Vec::new());
        let mutex = dispatch(&ctx, &mut memory, "CreateMutexW", &[0, 1, 0]).unwrap().value;
        let handle = new_thread_handle(&ctx, worker);
        let mut memory = terminating(1, vec![worker]);
        assert_eq!(dispatch(&ctx, &mut memory, "TerminateThread", &[handle, 3]).unwrap().value, 1);
        assert!(memory.waiting.is_empty(), "never run again");
        assert_eq!(dispatch(&ctx, &mut memory, "WaitForSingleObject", &[handle, 0]).unwrap().value, 0, "signalled");
        assert_eq!(dispatch(&ctx, &mut memory, "GetExitCodeThread", &[handle, 0x80]).unwrap().value, 1);
        assert_eq!(memory.read_u32(0x80), Some(3));
        assert_eq!(dispatch(&ctx, &mut memory, "WaitForSingleObject", &[mutex, 0]).unwrap().value, WAIT_ABANDONED_0);
        assert_eq!(crate::kernel::terminate::code_of(worker), None);
        // Once more, on the thread that ended: nothing to do.
        assert_eq!(dispatch(&ctx, &mut memory, "TerminateThread", &[handle, 9]).unwrap().value, 1);
        assert_eq!(memory.read_u32(0x80), Some(3));
    }

    #[test]
    fn terminate_thread_marks_a_thread_running_elsewhere_to_end_where_it_next_looks() {
        // #582: a thread on a CPU of its own (or under this one on the host
        // stack) is marked: it ends where its runner next looks (its call
        // returning, its next one, its own code taken back), and only then
        // is its handle signalled, with the code first given.
        let ctx = ApiContext::default();
        let worker = 0x5821_0003;
        let handle = new_thread_handle(&ctx, worker);
        let mut memory = terminating(1, Vec::new());
        assert_eq!(dispatch(&ctx, &mut memory, "TerminateThread", &[handle, 4]).unwrap().value, 1);
        assert_eq!(crate::kernel::terminate::code_of(worker), Some(4));
        assert_eq!(dispatch(&ctx, &mut memory, "WaitForSingleObject", &[handle, 0]).unwrap().value, WAIT_TIMEOUT, "not ended yet");
        assert_eq!(dispatch(&ctx, &mut memory, "TerminateThread", &[handle, 5]).unwrap().value, 1);
        assert_eq!(crate::kernel::terminate::code_of(worker), Some(4), "the first code stays");
        // Its runner ends it with the code it was given.
        thread_exited(&ctx, worker, 4);
        assert_eq!(crate::kernel::terminate::code_of(worker), None);
        assert_eq!(dispatch(&ctx, &mut memory, "WaitForSingleObject", &[handle, 0]).unwrap().value, 0);
    }

    #[test]
    fn terminate_thread_on_itself_ends_the_thread_as_the_call_returns() {
        // #582: TerminateThread(GetCurrentThread(), code) ends the caller as
        // ExitThread would; the first thread alone ends its process with
        // the code (as with ExitThread there); inside a callback the thread
        // is marked, to end once out of it.
        let ctx = ApiContext::default();
        let mut memory = terminating(0x5821_0005, Vec::new());
        let outcome = dispatch(&ctx, &mut memory, "TerminateThread", &[0xFFFF_FFFE, 7]).unwrap();
        assert_eq!((outcome.value, outcome.exit_code, memory.ended), (1, None, Some(7)));
        let mut memory = terminating(1, Vec::new());
        let outcome = dispatch(&ctx, &mut memory, "TerminateThread", &[0xFFFF_FFFE, 0x345]).unwrap();
        assert_eq!(outcome.exit_code, Some(0x345));
        let mut memory = terminating(0x5821_0006, Vec::new());
        memory.levels = vec![0x1000];
        let outcome = dispatch(&ctx, &mut memory, "TerminateThread", &[0xFFFF_FFFE, 8]).unwrap();
        assert_eq!((outcome.value, outcome.exit_code, memory.ended), (1, None, None));
        assert_eq!(crate::kernel::terminate::code_of(0x5821_0006), Some(8));
        crate::kernel::terminate::forget(0x5821_0006);
    }

    #[test]
    fn terminate_thread_refuses_what_is_no_thread() {
        let ctx = ApiContext::default();
        let mut memory = terminating(1, Vec::new());
        let event = dispatch(&ctx, &mut memory, "CreateEventW", &[0, 1, 0, 0]).unwrap().value;
        for handle in [event, 0x1234] {
            assert_eq!(dispatch(&ctx, &mut memory, "TerminateThread", &[handle, 1]).unwrap().value, 0);
            assert_eq!(ctx.shared.borrow().last_error, ERROR_INVALID_HANDLE);
        }
    }

    #[test]
    fn a_thread_off_the_cpu_another_process_ended_is_never_run_again() {
        // #582: TerminateThread from another process (OpenThread) only
        // marks the thread; off the CPU here, the next look for threads to
        // run ends it instead.
        let ctx = ApiContext::default();
        let worker = 0x5821_0007;
        let handle = new_thread_handle(&ctx, worker);
        crate::kernel::terminate::mark(worker, 9);
        let mut memory = terminating(1, vec![worker]);
        assert!(run_ready_threads(&ctx, &mut memory));
        assert!(memory.waiting.is_empty());
        assert_eq!(dispatch(&ctx, &mut memory, "GetExitCodeThread", &[handle, 0x80]).unwrap().value, 1);
        assert_eq!(memory.read_u32(0x80), Some(9));
        assert_eq!(crate::kernel::terminate::code_of(worker), None);
    }

    #[test]
    fn terminate_thread_on_a_started_programs_first_thread_ends_the_program() {
        // #582: the hThread of CreateProcess's PROCESS_INFORMATION, the
        // program's only thread: the program ends with the code, as
        // TerminateProcess ends it.
        let ctx = ApiContext::default();
        let child = crate::win32::kobj::with(|k| k.new_pid(0, false));
        let handle = create(&ctx, None, Object::Process { pid: child, exit: None });
        let mut memory = terminating(1, Vec::new());
        assert_eq!(dispatch(&ctx, &mut memory, "TerminateThread", &[handle, 44]).unwrap().value, 1);
        assert_eq!(crate::win32::kobj::exit_code(child), Some(44));
        assert!(crate::win32::kobj::terminated(child));
    }

    #[test]
    fn terminate_thread_on_a_started_programs_first_thread_leaves_its_other_threads_running() {
        // #594: a started program with other threads goes on when its first
        // thread is ended (PROCESS_INFORMATION.hThread): its first thread is
        // marked, as another process's thread is, and the program is not
        // ended.
        let ctx = ApiContext::default();
        let child = crate::win32::kobj::with(|k| k.new_pid(0, false));
        let first = crate::win32::tid::first_thread(child);
        let other = crate::win32::tid::new_thread(child);
        let handle = create(&ctx, None, Object::Process { pid: child, exit: None });
        let mut memory = terminating(1, Vec::new());
        assert_eq!(dispatch(&ctx, &mut memory, "TerminateThread", &[handle, 45]).unwrap().value, 1);
        assert_eq!(crate::kernel::terminate::code_of(first), Some(45));
        assert_eq!(crate::kernel::terminate::code_of(other), None);
        assert_eq!(crate::win32::kobj::exit_code(child), None);
        assert!(!crate::win32::kobj::terminated(child));
        crate::kernel::terminate::forget(first);
        crate::win32::tid::process_ended(child);
    }

    /// The first thread (1) of a process ending as a thread (#594), with
    /// `waiting` threads off the CPU, each with the runs it takes before
    /// it ends and its exit code; `workers_until`: threads on CPUs of
    /// their own run until then; `stop_at`: the process ends otherwise
    /// then (ExitProcess elsewhere).
    struct Lingering {
        memory: Flat,
        waiting: Vec<(u32, u32, u32)>,
        ran: Vec<u32>,
        workers_until: Option<std::time::Instant>,
        stop_at: Option<std::time::Instant>,
    }
    impl GuestMemory for Lingering {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn current_thread(&self) -> u32 {
            1
        }
        fn waiting_threads(&self) -> Vec<u32> {
            self.waiting.iter().map(|t| t.0).collect()
        }
        fn run_thread(&mut self, id: u32) -> Option<ThreadRun> {
            let index = self.waiting.iter().position(|t| t.0 == id)?;
            self.ran.push(id);
            self.waiting[index].1 -= 1;
            if self.waiting[index].1 > 0 {
                return Some(ThreadRun::Waiting);
            }
            let (_, _, code) = self.waiting.remove(index);
            Some(ThreadRun::Exited(code))
        }
        fn end_thread(&mut self, _code: u32) -> bool {
            false
        }
        fn others_running(&self) -> bool {
            self.workers_until.is_some_and(|until| std::time::Instant::now() < until)
        }
        fn stopping(&self) -> bool {
            self.stop_at.is_some_and(|at| std::time::Instant::now() >= at)
        }
    }

    fn lingering(waiting: Vec<(u32, u32, u32)>) -> (ApiContext, Lingering) {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().main_thread = 1;
        (ctx, Lingering { memory: Flat(vec![0; 0x100], 1, 0), waiting, ran: Vec::new(), workers_until: None, stop_at: None })
    }

    #[test]
    fn the_first_threads_exit_thread_leaves_the_process_to_its_other_threads() {
        // #594: on Windows a process ends when its last thread ends. The
        // first thread's ExitThread(1) ends it as a thread (its handle
        // signalled with 1) and runs the others until none is left: the
        // process ends with the last one's code.
        let (ctx, mut memory) = lingering(vec![(0x5940_0002, 3, 0x58), (0x5940_0003, 5, 0x59)]);
        let first = new_thread_handle(&ctx, 1);
        let outcome = dispatch(&ctx, &mut memory, "ExitThread", &[1]).unwrap();
        assert_eq!(outcome.exit_code, Some(0x59), "the last thread's code");
        assert!(memory.waiting.is_empty(), "every other thread ran to its end");
        assert_eq!(memory.ran.iter().filter(|&&t| t == 0x5940_0003).count(), 5);
        assert_eq!(dispatch(&ctx, &mut memory, "WaitForSingleObject", &[first, 0]).unwrap().value, 0, "the first thread's handle is signalled");
        assert_eq!(dispatch(&ctx, &mut memory, "GetExitCodeThread", &[first, 0x80]).unwrap().value, 1);
        assert_eq!(memory.read_u32(0x80), Some(1));
    }

    #[test]
    fn the_first_thread_alone_ends_its_process_with_its_own_code() {
        let (ctx, mut memory) = lingering(Vec::new());
        assert_eq!(dispatch(&ctx, &mut memory, "ExitThread", &[7]).unwrap().exit_code, Some(7));
        // TerminateThread(GetCurrentThread()) the same (#582).
        let (ctx, mut memory) = lingering(Vec::new());
        assert_eq!(dispatch(&ctx, &mut memory, "TerminateThread", &[0xFFFF_FFFE, 8]).unwrap().exit_code, Some(8));
    }

    #[test]
    fn the_first_threads_terminate_thread_on_itself_leaves_the_process_to_its_others() {
        let (ctx, mut memory) = lingering(vec![(0x5940_0004, 2, 0x5A)]);
        let outcome = dispatch(&ctx, &mut memory, "TerminateThread", &[0xFFFF_FFFE, 2]).unwrap();
        assert_eq!((outcome.value, outcome.exit_code), (1, Some(0x5A)));
        assert!(memory.waiting.is_empty());
    }

    #[test]
    fn the_first_thread_waits_for_threads_on_cpus_of_their_own() {
        // #594: with threads on CPUs of their own the first thread waits
        // (without the lock) until none runs any more.
        let (ctx, mut memory) = lingering(Vec::new());
        let after = std::time::Duration::from_millis(150);
        memory.workers_until = Some(std::time::Instant::now() + after);
        let started = std::time::Instant::now();
        assert_eq!(first_thread_ends(&ctx, &mut memory, 3), 3);
        assert!(started.elapsed() >= after, "it returned before the other threads ended");
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn the_first_thread_stops_waiting_for_the_others_when_the_process_ends_otherwise() {
        // #594: another thread's ExitProcess (or the process ended from
        // outside) while the first waits for the last thread: it returns,
        // and the runner ends the process as that asked.
        let (ctx, mut memory) = lingering(vec![(0x5940_0005, u32::MAX, 0)]);
        memory.stop_at = Some(std::time::Instant::now() + std::time::Duration::from_millis(100));
        let started = std::time::Instant::now();
        first_thread_ends(&ctx, &mut memory, 4);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        assert_eq!(memory.waiting.len(), 1, "the other thread did not end");
    }

    #[test]
    fn a_threads_handles_are_known_without_the_lock_while_it_runs() {
        // #595: TerminateThread finds a thread by its handle before its call
        // waits for the process's lock: each handle to a thread of the
        // process is listed while open and the thread runs.
        let ctx = ApiContext::default();
        let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        ctx.shared.borrow_mut().pid = pid;
        let (worker, other) = (0x5950_0101, 0x5950_0102);
        let handle = new_thread_handle(&ctx, worker);
        let second = new_thread_handle(&ctx, worker);
        let others = new_thread_handle(&ctx, other);
        assert_eq!(crate::kernel::terminate::thread_of_handle(pid, handle), Some(worker));
        assert_eq!(crate::kernel::terminate::thread_of_handle(pid, others), Some(other));
        assert!(close(&ctx, handle));
        assert_eq!(crate::kernel::terminate::thread_of_handle(pid, handle), None, "closed");
        assert_eq!(crate::kernel::terminate::thread_of_handle(pid, second), Some(worker));
        thread_exited(&ctx, worker, 0);
        assert_eq!(crate::kernel::terminate::thread_of_handle(pid, second), None, "its thread ended");
        // A handle made to a thread that ended names none.
        let late = new_thread_handle(&ctx, worker);
        assert_eq!(crate::kernel::terminate::thread_of_handle(pid, late), None);
        crate::kernel::terminate::forget_process(pid);
        assert_eq!(crate::kernel::terminate::thread_of_handle(pid, others), None);
    }

    /// A thread on a CPU of its own (`OTW_PARALLEL_THREADS=1`).
    struct Worker(Flat);
    impl GuestMemory for Worker {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.0.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.0.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.0.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn current_thread(&self) -> u32 {
            self.0.1
        }
        fn is_worker(&self) -> bool {
            true
        }
        fn others_running(&self) -> bool {
            true
        }
    }

    /// A 32-bit KERNEL32 call made by `memory`'s thread.
    fn call32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
        use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
        let args = Args::new(args.iter().map(|&a| u64::from(a)).collect(), false);
        SystemCalls::call(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value
    }

    #[test]
    fn a_32_bit_thread_on_a_cpu_of_its_own_keeps_its_own_last_error() {
        // #395: 32-bit Firefox's IPC thread had ReadFile leave
        // ERROR_IO_PENDING; another thread's call, on another CPU, set the
        // one last error the process had before the IPC thread asked for
        // it: it read 0 and closed its pipe ("pipe error: 0").
        let ctx = ApiContext::default();
        let mut ipc = Worker(Flat(vec![0; 0x100], 5, 0));
        let mut other = Worker(Flat(vec![0; 0x100], 6, 0));
        call32(&ctx, &mut ipc, "SetLastError", &[997]);
        call32(&ctx, &mut other, "SetLastError", &[0]);
        assert_eq!(call32(&ctx, &mut ipc, "GetLastError", &[]), 997, "ERROR_IO_PENDING, the IPC thread's own");
        assert_eq!(call32(&ctx, &mut other, "GetLastError", &[]), 0);
        // Threads taking turns keep it as before: one for the thread on
        // the CPU, swapped as threads come off it.
        let ctx = ApiContext::default();
        let mut alone = Flat(vec![0; 0x100], 1, 0);
        call32(&ctx, &mut alone, "SetLastError", &[5]);
        assert_eq!(ctx.shared.borrow().last_error, 5);
        assert_eq!(ctx.shared.borrow().sync.last_error_of(1), 0, "not kept aside while it runs");
    }

    #[test]
    fn a_thread_on_a_cpu_of_its_own_waiting_for_messages_plays_the_script() {
        // #139: with OTW_PARALLEL_THREADS=1, VLC's Qt thread waits for its
        // messages (MsgWaitForMultipleObjectsEx) on a CPU of its own while
        // the first thread waits for it without messages: the script
        // (`t 60; s shot.ppm; q`) must go on from the Qt thread's wait.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().gui.script = Some(["m 10 20", "d"].into_iter().map(String::from).collect());
        let mut worker = Worker(Flat(vec![0; 0x100], 5, 0));
        let _ = wait_for(&ctx, &mut worker, Wait { messages: true, ..Wait::default() }, 0);
        assert!(!ctx.shared.borrow().gui.input.is_empty(), "the script's step came from the worker's wait");
        // A timed step not yet due waits.
        ctx.shared.borrow_mut().gui.script_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(3600));
        let left = ctx.shared.borrow().gui.script.as_ref().map(|s| s.len());
        let _ = wait_for(&ctx, &mut worker, Wait { messages: true, ..Wait::default() }, 0);
        assert_eq!(ctx.shared.borrow().gui.script.as_ref().map(|s| s.len()), left);
    }

    /// The running thread inside a callback the subsystem made (a window
    /// procedure, whose caller continues at `levels`): it cannot come off
    /// the CPU.
    struct InCallback<'a> {
        threads: Threads<'a>,
        levels: Vec<u32>,
    }
    impl GuestMemory for InCallback<'_> {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.threads.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.threads.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.threads.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn current_thread(&self) -> u32 {
            self.threads.current_thread()
        }
        fn waiting_threads(&self) -> Vec<u32> {
            self.threads.waiting_threads()
        }
        fn suspend_thread(&mut self) -> bool {
            false
        }
        fn run_thread(&mut self, id: u32) -> Option<ThreadRun> {
            self.threads.run_thread(id)
        }
        fn callback_levels(&self) -> Vec<u32> {
            self.levels.clone()
        }
    }

    #[test]
    fn a_thread_spinning_inside_a_callback_lets_the_thread_it_waits_for_run() {
        // A .NET 8 thread making a hidden window (GHelper): nested on the first
        // thread, inside the window procedure CreateWindowExW calls, it
        // spins making API calls (FlushInstructionCache) until another
        // thread has done something. It cannot come off the CPU there;
        // the thread it waits for (3, off the CPU) must run nested in it.
        let ctx = ApiContext::default();
        let threads = Threads {
            memory: Flat(vec![0; 0x100], 2, 0),
            ctx: &ctx,
            waiting: vec![3],
            run: |_, threads| {
                threads.write_u32(0x40, 1).unwrap();
                ThreadRun::Exited(0)
            },
        };
        let mut spinning = InCallback { threads, levels: vec![0x5440_f9d8] };
        let start = std::time::Instant::now();
        while spinning.read_bytes(0x40, 4) != Some(vec![1, 0, 0, 0]) {
            assert!(start.elapsed() < std::time::Duration::from_secs(5), "thread 3 never ran");
            // An API call: time-slicing may let others run.
            assert!(!preempt(&ctx, &mut spinning), "it cannot come off the CPU");
        }
        assert!(start.elapsed() >= CALLBACK_GRACE, "not before the callback kept the CPU a while");
    }

    /// A thread waiting on its own CPU (others run meanwhile): another
    /// thread unlocks between the waiter's last look at the word and its
    /// park, at the moment the waiter syncs memory before it parks.
    struct UnlockBeforePark<'a> {
        memory: Flat,
        ctx: &'a ApiContext,
        /// Wake the address too (WakeByAddressSingle), or only store.
        wake: bool,
        unlocked: bool,
    }
    impl GuestMemory for UnlockBeforePark<'_> {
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
        fn others_running(&self) -> bool {
            true
        }
        fn sync_memory(&mut self) {
            if !self.unlocked {
                self.unlocked = true;
                // Rust's Mutex::unlock: the word to 0, then wake one.
                self.memory.write_u32(0x48, 0).unwrap();
                if self.wake {
                    wake(self.ctx, 0x48, false);
                }
            }
        }
    }

    #[test]
    fn a_wake_between_the_last_look_and_the_park_is_not_lost() {
        // #225's suspect: the waiter has compared the word (2, locked with
        // waiters) and is about to sleep when the holder stores 0 and
        // wakes it. The wake comes after the waiter registered its
        // interest, so its park returns at once; it does not sleep out its
        // second-long park.
        let ctx = ApiContext::default();
        let mut memory = UnlockBeforePark { memory: Flat(vec![0; 0x100], 2, 0), ctx: &ctx, wake: true, unlocked: false };
        memory.write_u32(0x48, 2).unwrap();
        let start = std::time::Instant::now();
        assert!(wait_on_address(&ctx, &mut memory, 0x48, vec![2, 0, 0, 0], INFINITE));
        assert!(memory.unlocked, "the unlock came between the look and the park");
        assert!(start.elapsed() < std::time::Duration::from_millis(PARK_LIMIT_MS / 2), "woken at once, not after a park: {:?}", start.elapsed());
    }

    #[test]
    fn a_store_between_the_last_look_and_the_park_ends_the_wait_without_a_wake() {
        // A program that changes the word and never wakes (or a wake made
        // where OTW does not see it): the waiter reads the word again
        // after each park, so the wait still ends, after one park at most.
        let ctx = ApiContext::default();
        let mut memory = UnlockBeforePark { memory: Flat(vec![0; 0x100], 2, 0), ctx: &ctx, wake: false, unlocked: false };
        memory.write_u32(0x48, 2).unwrap();
        let start = std::time::Instant::now();
        assert!(wait_on_address(&ctx, &mut memory, 0x48, vec![2, 0, 0, 0], INFINITE));
        assert!(start.elapsed() < std::time::Duration::from_millis(PARK_LIMIT_MS * 3 / 2), "{:?}", start.elapsed());
    }

    #[test]
    fn a_thread_run_while_the_first_thread_is_preempted_is_time_sliced_too() {
        // #225: Firefox's first thread, its slice up at an API call, lets
        // thread 2 run nested in that call. Thread 2 spins on
        // `timeGetTime` until the first thread has done something. Its
        // calls must take it off the CPU once its own slice is up, so that
        // the first thread, under it, goes on; else both wait for good.
        let ctx = ApiContext::default();
        let mut threads = Threads {
            memory: Flat(vec![0; 0x100], 1, 0),
            ctx: &ctx,
            waiting: vec![2],
            run: |ctx, threads| {
                let start = std::time::Instant::now();
                // It spins (each pass an API call) until it comes off the
                // CPU, or for a second: no slice is that long.
                while start.elapsed() < std::time::Duration::from_secs(1) {
                    if preempt(ctx, threads) {
                        threads.write_u32(0x40, 1).unwrap();
                        return ThreadRun::Waiting;
                    }
                }
                threads.write_u32(0x40, 2).unwrap();
                ThreadRun::Waiting
            },
        };
        // The first thread's slice is up.
        ctx.shared.borrow_mut().sync.slice_start = Some(std::time::Instant::now() - time_slice() * 2);
        assert!(!preempt(&ctx, &mut threads), "the first thread stays on the CPU");
        assert_eq!(threads.read_bytes(0x40, 4), Some(vec![1, 0, 0, 0]), "thread 2 ran and came off the CPU, not kept it");
        assert!(!ctx.shared.borrow().sync.preempting);
    }

    #[test]
    fn a_thread_run_while_the_first_thread_is_preempted_does_not_preempt_again() {
        // Thread 2, run nested in the first thread's preemption, cannot come
        // off the CPU (inside a callback): it goes on, and does not run the
        // others nested in itself again from inside that preemption.
        let ctx = ApiContext::default();
        let threads = Threads { memory: Flat(vec![0; 0x100], 2, 0), ctx: &ctx, waiting: vec![3], run: |_, _| panic!("thread 3 must not run here") };
        let mut spinning = InCallback { threads, levels: vec![] };
        ctx.shared.borrow_mut().sync.preempting = true;
        ctx.shared.borrow_mut().sync.slice_start = Some(std::time::Instant::now() - time_slice() * 2);
        assert!(!preempt(&ctx, &mut spinning));
    }

    #[test]
    fn an_exception_raised_in_another_threads_preemption_is_put_off() {
        // #475: ILSpy's first thread, its slice up at a call it made inside
        // one of CoreCLR's locks, let thread-pool threads run nested in
        // that call. Each raised a BadImageFormatException, and in the
        // handlers the dispatch called (where it cannot come off the CPU)
        // waited for that lock for good. Raised there, the exception is
        // put off: the thread comes off the CPU before anything is
        // dispatched, and raises it again when it next runs.
        let ctx = ApiContext::default();
        let mut threads = Threads {
            memory: Flat(vec![0; 0x100], 1, 0),
            ctx: &ctx,
            waiting: vec![2],
            run: |ctx, threads| {
                assert!(ctx.shared.borrow().sync.preempting);
                for name in ["RaiseException", "RtlRaiseException", "OTW_DispatchException64"] {
                    let before = threads.memory.0.clone();
                    let outcome = crate::win32::seh64::call(ctx, threads, name, &[0xE043_4352, 0, 0, 0]).unwrap();
                    assert_eq!(outcome.exit_code, None, "{name}");
                    assert_eq!(threads.memory.0, before, "{name}: nothing was dispatched");
                }
                threads.write_u32(0x40, 1).unwrap();
                ThreadRun::Waiting
            },
        };
        ctx.shared.borrow_mut().sync.slice_start = Some(std::time::Instant::now() - time_slice() * 2);
        assert!(!preempt(&ctx, &mut threads), "the first thread stays on the CPU");
        assert_eq!(threads.read_bytes(0x40, 4), Some(vec![1, 0, 0, 0]), "thread 2 ran, and its exceptions were put off");
        assert!(!ctx.shared.borrow().sync.preempting);
    }

    /// A thread other than the first, inside a callback (it cannot come
    /// off the CPU by making its call again), on a runner that gives it a
    /// host stack of its own (#489): `park_thread` gives the CPU up where
    /// it is. `meanwhile` stands for what the other threads do before it
    /// is run again.
    struct Parks<'a> {
        memory: Flat,
        ctx: &'a ApiContext,
        waiting: Vec<u32>,
        parks: u32,
        meanwhile: fn(&ApiContext, &mut Parks<'_>),
    }
    impl GuestMemory for Parks<'_> {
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
            self.waiting.clone()
        }
        fn suspend_thread(&mut self) -> bool {
            false
        }
        fn callback_levels(&self) -> Vec<u32> {
            vec![0x5440_f9d8]
        }
        fn run_thread(&mut self, id: u32) -> Option<ThreadRun> {
            panic!("thread {id} run over thread {}, which waits inside a callback", self.memory.1);
        }
        fn park_thread(&mut self) -> bool {
            self.parks += 1;
            let meanwhile = self.meanwhile;
            meanwhile(self.ctx, self);
            true
        }
    }

    #[test]
    fn a_wait_inside_a_callback_parks_where_it_is_and_goes_on_when_its_event_is_set() {
        // #489: thread 2, in a window procedure, waits for an event that
        // only a thread it would have been run over can set. It runs
        // nobody over itself: it parks, with its wait filed where the
        // thread that runs the others looks, and goes on in the same call
        // once the event is set and it is run again.
        let ctx = ApiContext::default();
        let mut parks = Parks {
            memory: Flat(vec![0; 0x100], 2, 0),
            ctx: &ctx,
            waiting: vec![3],
            parks: 0,
            meanwhile: |ctx, parks| {
                let event = parks.read_u32(0x40).unwrap();
                let shared = ctx.shared.borrow();
                let wait = shared.sync.waits.get(&2).expect("its wait is filed while it is parked");
                assert_eq!(wait.handles, [event]);
                drop(shared);
                assert!(!ready(ctx, parks, 2, 0), "not run again before the event is set");
                signal(ctx, event);
                assert!(ready(ctx, parks, 2, 0));
            },
        };
        let event = dispatch(&ctx, &mut parks, "CreateEventA", &[0, 1, 0, 0]).unwrap().value;
        parks.write_u32(0x40, event).unwrap();
        assert_eq!(dispatch(&ctx, &mut parks, "WaitForSingleObject", &[event, u32::MAX]).unwrap().value, 0);
        assert_eq!(parks.parks, 1);
        let shared = ctx.shared.borrow();
        assert!(!shared.sync.waits.contains_key(&2), "the wait is over");
        assert!(!shared.sync.resumed.contains_key(&2) && !shared.sync.remaking.contains(&2), "the same call went on: none is made again");
    }

    #[test]
    fn a_thread_parked_inside_a_callback_parks_again_until_what_it_waits_for_comes() {
        // Run again for another reason (a deadline of another wait, a
        // wake-up that was not for it), it looks, finds nothing and parks
        // again.
        let ctx = ApiContext::default();
        let mut parks = Parks {
            memory: Flat(vec![0; 0x100], 2, 0),
            ctx: &ctx,
            waiting: Vec::new(),
            parks: 0,
            meanwhile: |ctx, parks| {
                if parks.parks == 3 {
                    signal(ctx, parks.read_u32(0x40).unwrap());
                }
            },
        };
        let event = dispatch(&ctx, &mut parks, "CreateEventA", &[0, 1, 0, 0]).unwrap().value;
        parks.write_u32(0x40, event).unwrap();
        assert_eq!(dispatch(&ctx, &mut parks, "WaitForSingleObject", &[event, u32::MAX]).unwrap().value, 0);
        assert_eq!(parks.parks, 3);
    }

    #[test]
    fn a_thread_inside_a_callback_gives_the_cpu_up_where_it_is_when_its_slice_is_over_or_it_yields() {
        // #489: its time slice up at an API call, or Sleep(0): it parks
        // (it can go on at once: no wait is filed) and then goes on with
        // the call, which is not made again. The others are run by the
        // thread that gave it the CPU, not over it.
        let ctx = ApiContext::default();
        let mut parks = Parks {
            memory: Flat(vec![0; 0x100], 2, 0),
            ctx: &ctx,
            waiting: vec![3],
            parks: 0,
            meanwhile: |ctx, parks| {
                if parks.parks < 3 {
                    assert!(!ctx.shared.borrow().sync.waits.contains_key(&2));
                    assert!(ready(ctx, parks, 2, 0), "it goes on in its turn");
                } else {
                    // (Looking for threads to run: for a moment.)
                    assert!(ctx.shared.borrow().sync.waits[&2].deadline.is_some());
                }
            },
        };
        ctx.shared.borrow_mut().sync.slice_start = Some(std::time::Instant::now() - time_slice() * 2);
        assert!(!preempt(&ctx, &mut parks), "the call it is making goes on");
        assert_eq!(parks.parks, 1);
        assert!(!preempt(&ctx, &mut parks), "a new slice began");
        assert_eq!(parks.parks, 1);
        assert_eq!(dispatch(&ctx, &mut parks, "Sleep", &[0]).unwrap().value, 0);
        assert_eq!(parks.parks, 2);
        assert!(ctx.shared.borrow().sync.yielded.is_empty(), "nothing to make again");
        // And where a wait has it look for threads to run meanwhile.
        assert!(run_ready_threads(&ctx, &mut parks));
        assert_eq!(parks.parks, 3);
    }

    #[test]
    fn a_thread_that_ran_its_own_code_for_a_slice_lets_the_others_have_their_turns() {
        use crate::kernel::syscall::SystemCalls;
        // #1107: stopped in its own code after a slice of instructions.
        // The first thread runs the threads that can go on (one whose own
        // slice ends meanwhile does not run threads in its turn).
        let ctx = ApiContext::default();
        let mut threads = Threads {
            memory: Flat(vec![0; 0x100], 1, 0),
            ctx: &ctx,
            waiting: vec![2],
            run: |ctx, threads| {
                assert!(ctx.shared.borrow().sync.preempting);
                SystemCalls::slice_ended(ctx, threads);
                let ran = threads.read_u32(0x40).unwrap();
                threads.write_u32(0x40, ran + 1).unwrap();
                ThreadRun::Waiting
            },
        };
        SystemCalls::slice_ended(&ctx, &mut threads);
        assert_eq!(threads.read_u32(0x40), Some(1), "thread 2 had its turn, once");
        assert!(!ctx.shared.borrow().sync.preempting);
        // A thread on a host stack of its own gives the CPU back where it
        // is; it can go on at once, in its turn.
        let mut parks = Parks {
            memory: Flat(vec![0; 0x100], 2, 0),
            ctx: &ctx,
            waiting: vec![3],
            parks: 0,
            meanwhile: |ctx, parks| {
                assert!(!ctx.shared.borrow().sync.waits.contains_key(&2));
                assert!(ready(ctx, parks, 2, 0));
            },
        };
        SystemCalls::slice_ended(&ctx, &mut parks);
        assert_eq!(parks.parks, 1);
        // Stopped in a callback made while the process's state is in
        // use: nobody else may get at it, so the thread just goes on.
        let in_use = ctx.shared.borrow_mut();
        SystemCalls::slice_ended(&ctx, &mut parks);
        drop(in_use);
        assert_eq!(parks.parks, 1);
    }

    #[test]
    fn a_terminated_thread_parked_inside_a_callback_is_run_to_end_there() {
        // #489: TerminateThread on a thread parked in the middle of a
        // call: its frames are on its host stack, so the runner does not
        // just drop it (`terminate_thread` false). It is run, whatever it
        // waits for, and ends as its call returns.
        struct Parked<'a>(Threads<'a>);
        impl GuestMemory for Parked<'_> {
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                self.0.read_bytes(va, len)
            }
            fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
                self.0.write_bytes(va, bytes)
            }
            fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
                self.0.write_u32(va, value)
            }
            fn ptr_size(&self) -> u32 {
                8
            }
            fn current_thread(&self) -> u32 {
                self.0.current_thread()
            }
            fn waiting_threads(&self) -> Vec<u32> {
                self.0.waiting_threads()
            }
            fn run_thread(&mut self, id: u32) -> Option<ThreadRun> {
                self.0.run_thread(id)
            }
            fn terminate_thread(&mut self, _id: u32) -> bool {
                false
            }
        }
        const THREAD: u32 = 0x4890_0002;
        let ctx = ApiContext::default();
        let mut memory = Parked(Threads {
            memory: Flat(vec![0; 0x100], 1, 0),
            ctx: &ctx,
            waiting: vec![THREAD],
            run: |_, threads| {
                threads.write_u32(0x40, 1).unwrap();
                ThreadRun::Exited(7)
            },
        });
        // It waits for an event nobody sets.
        let event = dispatch(&ctx, &mut memory, "CreateEventA", &[0, 1, 0, 0]).unwrap().value;
        ctx.shared.borrow_mut().sync.waits.insert(THREAD, Wait { handles: vec![event], ..Wait::default() });
        assert!(!run_ready_threads(&ctx, &mut memory), "it waits");
        crate::kernel::terminate::mark(THREAD, 7);
        assert!(run_ready_threads(&ctx, &mut memory));
        crate::kernel::terminate::forget(THREAD);
        assert_eq!(memory.read_bytes(0x40, 1), Some(vec![1]), "it was run");
    }

    #[test]
    fn a_thread_yielding_in_another_threads_preemption_comes_off_the_cpu() {
        // #475: thread-pool threads run in ILSpy's first thread's
        // preemption spun for a lock it held (SwitchToThread, Sleep(0)).
        // Each yield ran the others over itself, so none of them left the
        // host stack and the first thread never went on. Yielding there,
        // the thread comes off the CPU, and the others are not run over it.
        let ctx = ApiContext::default();
        let mut threads = Threads {
            memory: Flat(vec![0; 0x100], 1, 0),
            ctx: &ctx,
            waiting: vec![2, 3],
            run: |ctx, threads| {
                if threads.memory.1 == 2 {
                    assert_eq!(dispatch(ctx, threads, "Sleep", &[0]).unwrap().value, 0);
                    assert_eq!(threads.read_bytes(0x44, 1), Some(vec![0]), "thread 3 was not run over thread 2");
                    // Made again when it next runs: returns.
                    assert_eq!(dispatch(ctx, threads, "Sleep", &[0]).unwrap().value, 0);
                    assert!(ctx.shared.borrow().sync.yielded.is_empty());
                    threads.write_u32(0x40, 1).unwrap();
                } else {
                    threads.write_bytes(0x44, &[1]).unwrap();
                }
                ThreadRun::Waiting
            },
        };
        ctx.shared.borrow_mut().sync.slice_start = Some(std::time::Instant::now() - time_slice() * 2);
        assert!(!preempt(&ctx, &mut threads));
        assert_eq!(threads.read_bytes(0x40, 1), Some(vec![1]));
        // #478: run from the first thread's wait (no preemption), the
        // same: it comes off the CPU, the others not run over it.
        let ctx = ApiContext::default();
        let mut threads = Threads { memory: Flat(vec![0; 0x100], 2, 0), ctx: &ctx, waiting: vec![3], run: |_, threads| {
            threads.write_bytes(0x44, &[1]).unwrap();
            ThreadRun::Waiting
        } };
        assert_eq!(dispatch(&ctx, &mut threads, "Sleep", &[0]).unwrap().value, 0);
        assert_eq!(threads.read_bytes(0x44, 1), Some(vec![0]), "thread 3 was not run over thread 2");
        assert_eq!(ctx.shared.borrow().sync.yielded.iter().copied().collect::<Vec<_>>(), [2]);
        assert_eq!(dispatch(&ctx, &mut threads, "Sleep", &[0]).unwrap().value, 0, "made again: returns");
        assert!(ctx.shared.borrow().sync.yielded.is_empty());
        // The first thread (it cannot come off): the others run.
        threads.memory.1 = 1;
        assert_eq!(dispatch(&ctx, &mut threads, "Sleep", &[0]).unwrap().value, 0);
        assert_eq!(threads.read_bytes(0x44, 1), Some(vec![1]));
        assert!(ctx.shared.borrow().sync.yielded.is_empty());
    }

    #[test]
    fn an_exception_is_dispatched_at_once_outside_a_preemption_or_where_the_thread_cannot_come_off() {
        // Run from another thread's wait, the thread under it is where it
        // chose to wait: the exception is dispatched there. So it is by a
        // thread that cannot come off the CPU (the first thread, or one
        // inside a callback).
        let ctx = ApiContext::default();
        let mut threads = Threads { memory: Flat(vec![0; 0x100], 2, 0), ctx: &ctx, waiting: vec![], run: |_, _| ThreadRun::Waiting };
        assert!(!put_off_dispatch(&ctx, &mut threads));
        ctx.shared.borrow_mut().sync.preempting = true;
        threads.memory.1 = 1;
        assert!(!put_off_dispatch(&ctx, &mut threads));
        threads.memory.1 = 2;
        let mut in_callback = InCallback { threads, levels: vec![0x5440_f9d8] };
        assert!(!put_off_dispatch(&ctx, &mut in_callback));
        assert!(put_off_dispatch(&ctx, &mut in_callback.threads));
    }

    #[test]
    fn an_exception_raised_over_a_thread_holding_a_critical_section_is_put_off() {
        // #475, the other way: a thread-pool thread run from the first
        // thread's wait took a section in the handler of its exception and
        // waited there for another; the threads it ran meanwhile raised
        // theirs and, in their handlers, waited for the one it held, for
        // good. While a thread under it holds a section, the exception is
        // put off.
        struct Over {
            memory: Flat,
            beneath: Vec<u32>,
        }
        impl GuestMemory for Over {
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
            fn threads_beneath(&self) -> Vec<u32> {
                self.beneath.clone()
            }
            fn suspend_thread(&mut self) -> bool {
                true
            }
        }
        const SECTION: u32 = 0x80;
        let ctx = ApiContext::default();
        let mut over = Over { memory: Flat(vec![0; 0x100], 4168, 0), beneath: vec![4100] };
        let call = |over: &mut Over, thread: u32, name: &str| {
            let running = std::mem::replace(&mut over.memory.1, thread);
            dispatch(&ctx, over, name, &[SECTION]).unwrap();
            over.memory.1 = running;
        };
        call(&mut over, 4100, "InitializeCriticalSection");
        call(&mut over, 4100, "EnterCriticalSection");
        // Thread 4164, run nested in the first thread's wait.
        over.memory.1 = 4164;
        assert!(held_beneath(&ctx, &mut over));
        assert!(put_off_dispatch(&ctx, &mut over));
        // Still held a while later (4100 waits for 4164, say): raised
        // after all.
        ctx.shared.borrow_mut().sync.put_off_since.insert(4164, std::time::Instant::now() - PUT_OFF_LIMIT);
        assert!(!put_off_dispatch(&ctx, &mut over));
        assert!(put_off_dispatch(&ctx, &mut over), "the next exception is put off again");
        // Given back, the exception is dispatched at once.
        call(&mut over, 4100, "LeaveCriticalSection");
        assert!(!held_beneath(&ctx, &mut over));
        assert!(!put_off_dispatch(&ctx, &mut over));
        // Held by the raising thread itself: dispatched too.
        call(&mut over, 4164, "EnterCriticalSection");
        assert!(!held_beneath(&ctx, &mut over));
        // A deleted section, or one whose memory is gone, is forgotten.
        call(&mut over, 4164, "LeaveCriticalSection");
        call(&mut over, 4164, "DeleteCriticalSection");
        assert!(ctx.shared.borrow().sync.sections.is_empty());
        ctx.shared.borrow_mut().sync.sections.insert(0x1000);
        assert!(!held_beneath(&ctx, &mut over));
        assert!(ctx.shared.borrow().sync.sections.is_empty());
        // Over the first thread alone, holding no section: dispatched.
        over.beneath = vec![4100];
        assert!(!put_off_dispatch(&ctx, &mut over));
        // Over another thread too (which, still under it, is inside a
        // callback: in its own exception's handler, waiting): put off.
        over.beneath = vec![4100, 4148];
        assert!(put_off_dispatch(&ctx, &mut over));
        ctx.shared.borrow_mut().sync.put_off_since.clear();
        over.beneath = vec![4100];
        // A section the program set up itself is known once a thread waits
        // for it (or, in a 32-bit program, takes it).
        call(&mut over, 4100, "EnterCriticalSection");
        assert!(ctx.shared.borrow().sync.sections.contains(&SECTION));
        assert!(held_beneath(&ctx, &mut over));
    }

    #[test]
    fn yielding_inside_a_callback_lets_the_others_run() {
        // Sleep(0) (and SwitchToThread, made as Sleep(0)) or a wait with a
        // timeout, inside a callback: the thread stays on the CPU, the
        // others run nested in it at once.
        for (name, timeout) in [("Sleep", 0u32), ("Sleep", 10), ("WaitForSingleObject", 10)] {
            let ctx = ApiContext::default();
            let event = create(&ctx, None, Object::Event { manual: true, signaled: false });
            let args = if name == "Sleep" { vec![timeout, 0] } else { vec![event, timeout] };
            let threads = Threads {
                memory: Flat(vec![0; 0x100], 2, 0),
                ctx: &ctx,
                waiting: vec![3],
                run: |_, threads| {
                    threads.write_u32(0x40, 1).unwrap();
                    ThreadRun::Exited(0)
                },
            };
            let mut spinning = InCallback { threads, levels: vec![0x5440_f9d8] };
            dispatch(&ctx, &mut spinning, name, &args).unwrap();
            assert_eq!(spinning.read_bytes(0x40, 4), Some(vec![1, 0, 0, 0]), "{name}{args:?}");
        }
    }

    /// A host on which a wait's first look takes `.1` milliseconds: the
    /// time passes on the test's clock as the wait asks whether the
    /// process is ending, before it looks at its deadline.
    struct SlowLook<M>(M, u64);
    impl<M: GuestMemory> GuestMemory for SlowLook<M> {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.0.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.0.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.0.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            self.0.ptr_size()
        }
        fn current_thread(&self) -> u32 {
            self.0.current_thread()
        }
        fn waiting_threads(&self) -> Vec<u32> {
            self.0.waiting_threads()
        }
        fn suspend_thread(&mut self) -> bool {
            self.0.suspend_thread()
        }
        fn run_thread(&mut self, id: u32) -> Option<ThreadRun> {
            self.0.run_thread(id)
        }
        fn callback_levels(&self) -> Vec<u32> {
            self.0.callback_levels()
        }
        fn stopping(&self) -> bool {
            crate::win32::clock::pass(self.1);
            false
        }
    }

    /// #878: Sleep(10), or a wait of 10 ms, whose first look took more
    /// than the 10 ms (a busy host) still lets the others run, as on
    /// Windows, where a thread that sleeps gives the CPU up. Inside a
    /// callback the others run nested in it; elsewhere the thread comes
    /// off the CPU, and is out of time when it is next on. It came back
    /// at once, nobody else having run: `yielding_inside_a_callback_lets_
    /// the_others_run` failed so in 1 or 2 of 60 runs of all the tests on
    /// 64 threads.
    #[test]
    fn a_wait_whose_first_look_took_all_its_time_still_gives_the_cpu_up() {
        let other = |_: &ApiContext, threads: &mut Threads<'_>| {
            threads.write_u32(0x40, 1).unwrap();
            ThreadRun::Exited(0)
        };
        for name in ["Sleep", "WaitForSingleObject"] {
            let ctx = ApiContext::default();
            let event = create(&ctx, None, Object::Event { manual: true, signaled: false });
            let args = if name == "Sleep" { vec![10, 0] } else { vec![event, 10] };
            let threads = Threads { memory: Flat(vec![0; 0x100], 2, 0), ctx: &ctx, waiting: vec![3], run: other };
            let mut slow = SlowLook(InCallback { threads, levels: vec![0x5440_f9d8] }, 50);
            let outcome = dispatch(&ctx, &mut slow, name, &args).unwrap();
            assert_eq!(slow.read_bytes(0x40, 4), Some(vec![1, 0, 0, 0]), "{name}: the other thread ran");
            if name != "Sleep" {
                assert_eq!(outcome.value, WAIT_TIMEOUT);
            }
        }
        // A thread that can come off the CPU does, and its wait made again
        // is out of time.
        let ctx = ApiContext::default();
        let threads = Threads { memory: Flat(vec![0; 0x100], 2, 0), ctx: &ctx, waiting: vec![], run: other };
        let mut slow = SlowLook(threads, 50);
        assert!(matches!(wait(&ctx, &mut slow, Wait::default(), 10), Outcome::Suspended));
        assert!(ctx.shared.borrow().sync.waits.contains_key(&2));
        assert!(matches!(wait(&ctx, &mut slow, Wait::default(), 10), Outcome::Timeout));
        // A look at something (no time to wait) gives nothing up.
        let event = create(&ctx, None, Object::Event { manual: true, signaled: false });
        let spec = Wait { handles: vec![event], ..Wait::default() };
        assert!(matches!(wait(&ctx, &mut slow, spec, 0), Outcome::Timeout));
        assert!(!ctx.shared.borrow().sync.waits.contains_key(&2));
    }

    #[test]
    fn a_short_callback_keeps_the_cpu() {
        // Others run nested in a callback only once it has kept the CPU
        // for a while (a window procedure doing a little work goes on).
        let ctx = ApiContext::default();
        let start = std::time::Instant::now();
        let later = |ms| start + std::time::Duration::from_millis(ms);
        assert!(!kept_cpu_in_callback(&ctx, 2, Some(0x5000), start));
        assert!(!kept_cpu_in_callback(&ctx, 2, Some(0x5000), later(50)));
        assert!(kept_cpu_in_callback(&ctx, 2, Some(0x5000), later(100)));
        assert!(kept_cpu_in_callback(&ctx, 2, Some(0x5000), later(115)));
        // Another callback (or another thread) starts the count again.
        assert!(!kept_cpu_in_callback(&ctx, 2, Some(0x4000), later(130)));
        assert!(!kept_cpu_in_callback(&ctx, 3, Some(0x4000), later(250)));
        assert!(kept_cpu_in_callback(&ctx, 3, Some(0x4000), later(350)));
        // The thread's own code lets others run at once, and ends the
        // count.
        assert!(kept_cpu_in_callback(&ctx, 3, None, later(360)));
        assert!(!kept_cpu_in_callback(&ctx, 3, Some(0x4000), later(370)));
    }

    #[test]
    fn a_thread_off_the_cpu_waiting_for_a_program_goes_on_when_it_ends() {
        // A worker waits (MsgWaitForMultipleObjects, say) for a program
        // its process started, which runs alongside: when that ends, the
        // thread is ready though nothing in this process changed.
        let ctx = ApiContext::default();
        let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        let process = create(&ctx, None, Object::Process { pid, exit: None });
        let mut threads = Threads { memory: Flat(vec![0; 0x100], 2, 0), ctx: &ctx, waiting: vec![2], run: |_, _| ThreadRun::Waiting };
        let spec = Wait { handles: vec![process], ..Wait::default() };
        assert!(matches!(wait(&ctx, &mut threads, spec, INFINITE), Outcome::Suspended));
        threads.memory.1 = 1;
        assert!(!run_ready_threads(&ctx, &mut threads), "not while it runs");
        crate::win32::kobj::end(pid, 0);
        assert!(run_ready_threads(&ctx, &mut threads));
        assert!(!ctx.shared.borrow().sync.waits.contains_key(&2));
    }

    #[test]
    fn a_thread_waiting_on_an_address_is_counted_while_it_waits() {
        // WakeByAddress* without the lock looks at these counts (#102): a
        // waiter is counted while it waits, also off the CPU, and not once
        // its wait is over.
        let ctx = ApiContext::default();
        let waiters = ctx.shared.borrow().sync.address_waiters.clone();
        let mut threads = Threads { memory: Flat(vec![0; 0x100], 2, 0), ctx: &ctx, waiting: vec![2], run: |_, _| ThreadRun::Waiting };
        // The value is not what the thread expects: no wait.
        assert!(wait_on_address(&ctx, &mut threads, 0x40, vec![1, 0, 0, 0], INFINITE));
        assert!(!waiters.any(0x40));
        // It is: the thread (a worker) comes off the CPU, still waiting.
        assert!(wait_on_address(&ctx, &mut threads, 0x40, vec![0, 0, 0, 0], INFINITE));
        assert!(ctx.shared.borrow().sync.waits.contains_key(&2));
        assert!(waiters.any(0x40));
        assert!(!waiters.any(0x80));
    }

    #[test]
    fn looking_for_ended_programs_looks_at_programs_only() {
        // Firefox keeps thousands of events open; each wait looked through
        // all of them for started programs that had ended (#102). Only the
        // processes are looked at, and each until it has ended or is
        // closed.
        let ctx = ApiContext::default();
        for _ in 0..1000 {
            create(&ctx, None, Object::Event { manual: false, signaled: false });
        }
        let (a, b) = (crate::win32::kobj::with(|k| k.new_pid(0, false)), crate::win32::kobj::with(|k| k.new_pid(0, false)));
        let first = create(&ctx, None, Object::Process { pid: a, exit: None });
        let second = create(&ctx, None, Object::Process { pid: b, exit: None });
        assert_eq!(ctx.shared.borrow().sync.processes, [first, second]);
        refresh_processes(&ctx);
        assert_eq!(ctx.shared.borrow().sync.processes.len(), 2, "both still run");
        crate::win32::kobj::end(a, 7);
        refresh_processes(&ctx);
        assert!(matches!(ctx.shared.borrow().sync.objects.get(&first), Some(Object::Process { exit: Some(7), .. })));
        assert_eq!(ctx.shared.borrow().sync.processes, [second]);
        // Closed: forgotten.
        assert!(close(&ctx, second));
        refresh_processes(&ctx);
        assert!(ctx.shared.borrow().sync.processes.is_empty());
    }

    #[test]
    fn startupinfo_gives_the_standard_handles_it_names() {
        // STARTUPINFO: dwFlags at 44 (60), hStdInput at 56 (80) in a 32-bit
        // (64-bit) program; only with STARTF_USESTDHANDLES.
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        memory.write_u32(0x100 + 56, 0x11).unwrap();
        memory.write_u32(0x100 + 60, 0x22).unwrap();
        memory.write_u32(0x100 + 64, 0x33).unwrap();
        assert_eq!(startup_std_handles(&mut memory, 0x100), None);
        memory.write_u32(0x100 + 44, 0x101).unwrap();
        assert_eq!(startup_std_handles(&mut memory, 0x100), Some([0x11, 0x22, 0x33]));
        let mut memory = crate::win32::nt6::testing::Sparse::new(8);
        memory.write_u32(0x100 + 60, 0x100).unwrap();
        for (index, handle) in [0x44u64, 0x55, 0x66].iter().enumerate() {
            memory.write_u64(0x100 + 80 + 8 * index as u32, *handle).unwrap();
        }
        assert_eq!(startup_std_handles(&mut memory, 0x100), Some([0x44, 0x55, 0x66]));
    }

    #[test]
    fn the_wake_up_that_put_a_thread_back_ends_the_wait_made_again() {
        // Thread 2 sleeps on 0x60 and comes off the CPU; a wake-all puts it
        // back, and the call it makes again must see that wake-up (counted
        // from the first call's wait), not sleep on.
        let ctx = ApiContext::default();
        let mut threads = Threads {
            memory: Flat(vec![0; 0x100], 2, 0),
            ctx: &ctx,
            waiting: vec![2],
            run: |ctx, threads| match nap(ctx, threads, 0x60, INFINITE) {
                Nap::OffCpu => ThreadRun::Waiting,
                _ => {
                    threads.write_u32(0x80, 1).unwrap();
                    ThreadRun::Exited(0)
                }
            },
        };
        assert_eq!(nap(&ctx, &mut threads, 0x60, INFINITE), Nap::OffCpu);
        threads.memory.1 = 1;
        wake(&ctx, 0x60, true);
        assert!(run_ready_threads(&ctx, &mut threads));
        assert_eq!(threads.read_u32(0x80), Some(1), "woken");
    }

    #[test]
    fn sleep_condition_variable_srw_made_again_gives_the_lock_up_once() {
        use crate::win32::native::SRW_EXCLUSIVE;
        let ctx = ApiContext::default();
        let (cv, lock) = (0x60, 0x40);
        // Thread 2 holds the lock and sleeps on the condition variable.
        let mut memory = Threads { memory: Flat(vec![0; 0x100], 2, 0), ctx: &ctx, waiting: vec![], run: |_, _| ThreadRun::Waiting };
        memory.write_u32(lock, SRW_EXCLUSIVE).unwrap();
        let sleep = |memory: &mut Threads<'_>| crate::win32::modern::dispatch(&ctx, memory, "SleepConditionVariableSRW", &[cv, lock, INFINITE, 0]).unwrap().value;
        sleep(&mut memory);
        assert!(ctx.shared.borrow().sync.waits_for_thread(2), "off the CPU, sleeping");
        assert_eq!(memory.read_u32(lock), Some(0), "the lock is given up, and not taken back off the CPU");
        // Thread 1 takes the lock and wakes it.
        memory.write_u32(lock, SRW_EXCLUSIVE).unwrap();
        wake(&ctx, cv, true);
        // Made again: woken, it waits for the lock thread 1 holds (and
        // does not give that up as its own).
        sleep(&mut memory);
        assert_eq!(memory.read_u32(lock).map(|w| w & SRW_EXCLUSIVE), Some(SRW_EXCLUSIVE), "thread 1 still holds it");
        assert_eq!(ctx.shared.borrow().sync.waits.get(&2).map(|w| w.srw), Some(lock), "waits for the lock");
        // Thread 1 gives it back, and thread 2 is put back on the CPU: made
        // again, the call takes the lock and returns.
        memory.write_u32(lock, 0).unwrap();
        let wait = ctx.shared.borrow_mut().sync.waits.remove(&2).unwrap();
        ctx.shared.borrow_mut().sync.resumed.insert(2, wait);
        assert_eq!(sleep(&mut memory), 1, "woken");
        assert_eq!(memory.read_u32(lock), Some(SRW_EXCLUSIVE));
        assert!(!ctx.shared.borrow().sync.waits_for_thread(2));
        assert!(ctx.shared.borrow().sync.before_wait.is_empty());
    }

    #[test]
    fn sleep_condition_variable_cs_off_the_cpu_does_not_hold_the_section() {
        use crate::win32::native::{CS_OWNER, CS_RECURSION};
        let ctx = ApiContext::default();
        let (cv, section) = (0x60, 0x20);
        let mut memory = Threads { memory: Flat(vec![0; 0x100], 2, 0), ctx: &ctx, waiting: vec![], run: |_, _| ThreadRun::Waiting };
        memory.write_u32(section + CS_OWNER, 2).unwrap();
        memory.write_u32(section + CS_RECURSION, 1).unwrap();
        let sleep = |memory: &mut Threads<'_>| crate::win32::modern::dispatch(&ctx, memory, "SleepConditionVariableCS", &[cv, section, INFINITE]).unwrap().value;
        sleep(&mut memory);
        assert!(ctx.shared.borrow().sync.waits_for_thread(2));
        assert_eq!(memory.read_u32(section + CS_OWNER), Some(0), "given up");
        // Thread 1 enters, wakes it; made again, it waits for the section.
        memory.write_u32(section + CS_OWNER, 1).unwrap();
        wake(&ctx, cv, true);
        sleep(&mut memory);
        assert_eq!(ctx.shared.borrow().sync.waits.get(&2).map(|w| w.section), Some(section));
        assert_eq!(memory.read_u32(section + CS_OWNER), Some(1));
        memory.write_u32(section + CS_OWNER, 0).unwrap();
        assert_eq!(sleep(&mut memory), 1);
        assert_eq!(memory.read_u32(section + CS_OWNER), Some(2));
    }

    #[test]
    fn a_thread_woken_off_the_cpu_is_not_preempted_before_its_call_made_again() {
        // #409: VLC's thread sleeps on a condition variable, off the CPU;
        // another wakes all its sleepers. Put back on the CPU, the thread
        // makes SleepConditionVariableCS again, and that call (as every
        // call of a 64-bit program) first asks whether its time slice is
        // up. Preempted there, it lost the wait it went on from, and made
        // the call again later counting wake-ups from the one that had
        // woken it: it slept for good (VLC never showed a picture).
        use crate::win32::native::{CS_OWNER, CS_RECURSION};
        let ctx = ApiContext::default();
        let (cv, section) = (0x60, 0x20);
        let mut threads = Threads {
            memory: Flat(vec![0; 0x100], 2, 0),
            ctx: &ctx,
            waiting: vec![2],
            // A call of thread 2, as the 64-bit dispatcher makes it: off
            // the CPU at its start when its slice is up (made again later),
            // else SleepConditionVariableCS, its result at 0x80.
            run: |ctx, threads| {
                if preempt(ctx, threads) {
                    return ThreadRun::Waiting;
                }
                let woken = crate::win32::modern::dispatch(ctx, threads, "SleepConditionVariableCS", &[0x60, 0x20, INFINITE]).unwrap().value;
                threads.write_u32(0x80, 0x100 | woken).unwrap();
                ThreadRun::Waiting
            },
        };
        threads.write_u32(section + CS_OWNER, 2).unwrap();
        threads.write_u32(section + CS_RECURSION, 1).unwrap();
        crate::win32::modern::dispatch(&ctx, &mut threads, "SleepConditionVariableCS", &[cv, section, INFINITE]).unwrap();
        assert!(ctx.shared.borrow().sync.waits_for_thread(2), "off the CPU, sleeping");
        // Thread 1 wakes it, and has had the CPU for longer than a slice.
        threads.memory.1 = 1;
        wake(&ctx, cv, true);
        ctx.shared.borrow_mut().sync.slice_start = Some(std::time::Instant::now() - time_slice() * 2);
        assert!(run_ready_threads(&ctx, &mut threads));
        assert_eq!(threads.read_u32(0x80), Some(0x101), "the call made again saw the wake-up");
        assert_eq!(threads.read_u32(section + CS_OWNER), Some(2), "and took the section back");
        assert!(!ctx.shared.borrow().sync.waits_for_thread(2));
        assert!(ctx.shared.borrow().sync.remaking.is_empty());
        // Its next call is preempted as usual once its slice is up.
        threads.memory.1 = 2;
        ctx.shared.borrow_mut().sync.slice_start = Some(std::time::Instant::now() - time_slice() * 2);
        assert!(preempt(&ctx, &mut threads));
    }

    #[test]
    fn a_wait_made_again_keeps_its_deadline() {
        let ctx = ApiContext::default();
        // Woken, thread 2 finds the word back at 2 and waits again.
        let mut threads = waiting_on_address(&ctx, |ctx, threads| {
            threads.write_u32(0x40, 2).unwrap();
            wait_on_address(ctx, threads, 0x40, vec![2, 0, 0, 0], 60_000);
            ThreadRun::Waiting
        });
        let deadline = ctx.shared.borrow().sync.waits[&2].deadline;
        assert!(deadline.is_some());
        threads.write_u32(0x40, 3).unwrap();
        assert!(run_ready_threads(&ctx, &mut threads));
        assert_eq!(ctx.shared.borrow().sync.waits[&2].deadline, deadline);
        assert!(!ctx.shared.borrow().sync.resumed.contains_key(&2));
    }

    #[test]
    fn slim_locks_share_their_word_with_the_program() {
        let ctx = ApiContext::default();
        let mut memory = Flat(vec![0; 0x100], 1, 0);
        let lock = 0x40;
        assert!(srw_acquire(&ctx, &mut memory, lock, false));
        assert!(srw_try(&mut memory, lock, false));
        assert_eq!(memory.read_u32(lock), Some(2 * SRW_READER));
        assert!(!srw_try(&mut memory, lock, true));
        srw_release(&ctx, &mut memory, lock, false);
        srw_release(&ctx, &mut memory, lock, false);
        assert_eq!(memory.read_u32(lock), Some(0));
        // Taken in the program: not free here.
        memory.write_u32(lock, SRW_EXCLUSIVE).unwrap();
        assert!(!srw_try(&mut memory, lock, false));
        // A waiter sets the waiters bit, the last one clears it; the bit
        // does not hold the lock.
        srw_waiting(&ctx, &mut memory, lock, true);
        srw_waiting(&ctx, &mut memory, lock, true);
        assert_eq!(memory.read_u32(lock), Some(SRW_EXCLUSIVE | SRW_WAITERS));
        srw_release(&ctx, &mut memory, lock, true);
        assert_eq!(memory.read_u32(lock), Some(SRW_WAITERS));
        assert!(srw_try(&mut memory, lock, true));
        assert_eq!(memory.read_u32(lock), Some(SRW_EXCLUSIVE | SRW_WAITERS));
        srw_waiting(&ctx, &mut memory, lock, false);
        assert_eq!(memory.read_u32(lock), Some(SRW_EXCLUSIVE | SRW_WAITERS));
        srw_waiting(&ctx, &mut memory, lock, false);
        assert_eq!(memory.read_u32(lock), Some(SRW_EXCLUSIVE));
    }

    #[test]
    fn open_thread_opens_this_processs_running_threads() {
        // Firefox's about:support (ChromeUtils.requestProcInfo) opens each
        // thread NtQuerySystemInformation lists, for its times and name.
        let ctx = ApiContext::default();
        let mut memory = Flat(vec![0; 0x100], 1, 0);
        let worker = create(&ctx, None, Object::Thread { id: 7, exit: None });
        let mut open = |id: u32| dispatch(&ctx, &mut memory, "OpenThread", &[0x40, 0, id]).unwrap().value as u32;
        for id in [1, 7] {
            let handle = open(id);
            assert!(handle != 0 && handle != worker, "a handle of its own to thread {id}");
            assert_eq!(thread_id_of(&ctx, &Flat(vec![], 1, 0), handle), Some(id));
        }
        // A thread that ended, or one it does not know: NULL and
        // ERROR_INVALID_PARAMETER.
        thread_exited(&ctx, 7, 0);
        for id in [7, 99] {
            assert_eq!(open(id), 0);
            assert_eq!(ctx.shared.borrow().last_error, 87);
        }
    }

    /// Two processes with system-wide thread ids, as the runners start
    /// them: each with its first thread, the second with a thread more.
    fn two_processes(token: crate::win32::security::Token) -> ((ApiContext, u32), (ApiContext, u32, u32)) {
        use crate::kernel::syscall::SystemCalls;
        let (a_pid, b_pid) = crate::win32::kobj::with(|k| (k.new_pid(0, false), k.new_pid(0, false)));
        let a = ApiContext::default();
        let b = ApiContext::default();
        for (ctx, pid) in [(&a, a_pid), (&b, b_pid)] {
            ctx.shared.borrow_mut().pid = pid;
            ctx.shared.borrow_mut().token = token.clone();
            crate::win32::security::handles::register_process(pid, &token);
        }
        let a_main = a.first_thread_id();
        let b_main = b.first_thread_id();
        let b_worker = b.new_thread_id(2);
        create(&b, None, Object::Thread { id: b_worker, exit: None });
        ((a, a_main), (b, b_main, b_worker))
    }

    fn alice() -> crate::win32::security::Token {
        use crate::win32::security::{Sid, Token};
        Token::user("Alice", Sid::parse("S-1-5-21-7-8-9-1000").unwrap(), false, "C:\\Users\\Alice", false)
    }

    #[test]
    fn programs_run_at_the_top_side_by_side_have_first_threads_of_their_own() {
        // #594: the headless runner runs every program it is given at the
        // top as process 1, several at once when tests run side by side.
        // With one first thread id for them all, TerminateThread on one's
        // first thread (SPAWN.EXE m) marked the other's (THREADS64): its
        // WaitForMultipleObjects returned before its workers had ended.
        use crate::kernel::syscall::SystemCalls;
        let (a, b) = (ApiContext::default(), ApiContext::default());
        for ctx in [&a, &b] {
            ctx.shared.borrow_mut().pid = 1;
        }
        let a_main = a.first_thread_id();
        let b_main = b.first_thread_id();
        assert_ne!(a_main, b_main);
        assert!(is_main_thread(&a, a_main) && !is_main_thread(&a, b_main));
        assert!(is_main_thread(&b, b_main) && !is_main_thread(&b, a_main));
        crate::kernel::terminate::mark(a_main, 2);
        assert_eq!(crate::kernel::terminate::code_of(b_main), None, "the other program's first thread runs on");
        crate::kernel::terminate::forget(a_main);
    }

    #[test]
    fn threads_of_two_processes_never_share_an_id() {
        let ((a, a_main), (b, b_main, b_worker)) = two_processes(alice());
        assert_ne!(a_main, b_main);
        assert!(![a_main, b_main, b_worker].contains(&a.shared.borrow().pid));
        assert!([a_main, b_main, b_worker].iter().all(|id| id % 4 == 0));
        assert_eq!(a.shared.borrow().main_thread, a_main);
        assert!(thread_exists(&a, a_main) && !thread_exists(&a, b_main) && !thread_exists(&a, b_worker));
        assert!(thread_exists(&b, b_main) && thread_exists(&b, b_worker));
        // GetCurrentThreadId on each process's first thread.
        assert_eq!(dispatch(&a, &mut Flat(vec![], a_main, 0), "GetCurrentThreadId", &[]).unwrap().value, a_main);
    }

    #[test]
    fn open_thread_of_another_process_opens_that_thread_not_one_of_the_callers() {
        // Firefox's requestProcInfo opens each thread of a child process
        // that NtQuerySystemInformation lists (#86).
        let ((a, a_main), (b, b_main, b_worker)) = two_processes(alice());
        let mut memory = Flat(vec![0; 0x100], a_main, 0);
        for id in [b_main, b_worker] {
            let handle = dispatch(&a, &mut memory, "OpenThread", &[0x800, 0, id]).unwrap().value;
            assert_ne!(handle, 0, "thread {id:#x}");
            assert_eq!(thread_id_of(&a, &memory, handle), Some(id));
            assert_eq!(remote_thread_process(&a, handle), Some(b.shared.borrow().pid));
            assert!(!signaled(&a.shared.borrow().sync, handle, a_main), "it runs");
        }
        // Its end signals the handle; then the id opens nothing.
        let handle = dispatch(&a, &mut memory, "OpenThread", &[0x0010_0000, 0, b_worker]).unwrap().value;
        thread_exited(&b, b_worker, 0);
        assert!(signaled(&a.shared.borrow().sync, handle, a_main));
        assert_eq!(dispatch(&a, &mut memory, "OpenThread", &[0x800, 0, b_worker]).unwrap().value, 0);
        assert_eq!(a.shared.borrow().last_error, 87);
    }

    #[test]
    fn open_thread_of_another_process_checks_the_threads_security() {
        use crate::win32::security::{token, Sid, Token};
        const THREAD_SET_INFORMATION: u32 = 0x20;
        const THREAD_QUERY_LIMITED_INFORMATION: u32 = 0x800;
        let ((a, a_main), (_b, b_main, _)) = two_processes(alice());
        let mut memory = Flat(vec![0; 0x100], a_main, 0);
        let mut open = |token: &Token, access: u32| {
            a.shared.borrow_mut().token = token.clone();
            let handle = dispatch(&a, &mut memory, "OpenThread", &[access, 0, b_main]).unwrap().value;
            (handle != 0, a.shared.borrow().last_error)
        };
        // The same user: anything.
        assert!(open(&alice(), THREAD_SET_INFORMATION).0);
        // Another user: nothing.
        let bob = Token::user("Bob", Sid::parse("S-1-5-21-7-8-9-1001").unwrap(), false, "C:\\Users\\Bob", false);
        assert_eq!(open(&bob, THREAD_QUERY_LIMITED_INFORMATION), (false, 5));
        // A lower integrity level: looking only (no write-up).
        let mut low = alice();
        low.set_integrity(token::LOW);
        assert!(open(&low, THREAD_QUERY_LIMITED_INFORMATION).0);
        assert_eq!(open(&low, THREAD_SET_INFORMATION), (false, 5));
        // A sandbox's restricted token (restricting SID: NULL): nothing.
        let locked = alice().restricted(&[], true, &[Sid::parse(crate::win32::security::sid::NULL).unwrap()]);
        assert_eq!(open(&locked, THREAD_QUERY_LIMITED_INFORMATION), (false, 5));
    }

    #[test]
    fn post_thread_message_to_another_processs_thread_reaches_that_threads_queue() {
        let ((a, a_main), (b, _, b_worker)) = two_processes(alice());
        let mut memory = Flat(vec![0; 0x100], a_main, 0);
        let name = crate::kernel::pe::ImportName::ByName("PostThreadMessageA".into());
        // The worker has made no USER call yet: it has no queue to post
        // to (#879), ERROR_INVALID_THREAD_ID.
        let posted = crate::win32::user::dispatch(&a, &mut memory, &name, &[b_worker, 0x8001, 7, 9], 0).unwrap().value;
        assert_eq!((posted, a.shared.borrow().last_error), (0, 1444));
        // It looked for messages (PeekMessage): a GUI thread.
        crate::win32::user::made_call(&b, b_worker, "USER32.dll", &crate::kernel::pe::ImportName::ByName("PeekMessageA".into()));
        let posted = crate::win32::user::dispatch(&a, &mut memory, &name, &[b_worker, 0x8001, 7, 9], 0).unwrap().value;
        assert_eq!(posted, 1);
        assert!(a.shared.borrow().gui.thread_posted.is_empty(), "not the poster's own queue");
        assert!(crate::win32::xmsg::take(&b));
        let queue: Vec<(u32, u32)> = b.shared.borrow().gui.thread_posted.iter().map(|(t, m)| (*t, m.message)).collect();
        assert_eq!(queue, vec![(b_worker, 0x8001)]);
    }

    /// #137: Qt watches each thread it adopts through
    /// DuplicateHandle(GetCurrentProcess(), GetCurrentThread(), ...) and
    /// frees the thread's QThreadData once a wait on that handle returns.
    /// The copy is a handle to the calling thread that is signalled only
    /// when the thread ends (the pseudo handle itself named no object, and
    /// a wait took it as signalled at once: VLC's interface lost a
    /// thread's QThreadData while the thread was using it).
    #[test]
    fn a_copy_of_the_current_threads_pseudo_handle_is_signalled_when_it_ends() {
        // Thread ids of its own: the ids are system-wide, and ending one
        // that another test was given (a literal id here once) abandoned
        // that test's mutexes in the shared kernel objects (#354).
        use crate::kernel::syscall::SystemCalls;
        let ctx = ApiContext::default();
        let (thread, watcher) = (ctx.new_thread_id(2), ctx.new_thread_id(3));
        let mut memory = Flat(vec![0; 0x100], thread, 0);
        let duplicate = |ctx: &ApiContext, memory: &mut Flat, handle: u32| {
            let name = crate::kernel::pe::ImportName::ByName("DuplicateHandle".into());
            let done = crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &name, &[u32::MAX, handle, u32::MAX, 0x40, 0, 0, 2], 0).unwrap().value;
            assert_eq!(done, 1);
            memory.read_u32(0x40).unwrap()
        };
        let watched = duplicate(&ctx, &mut memory, 0xFFFF_FFFE);
        assert_ne!(watched, 0xFFFF_FFFE, "a real handle");
        assert_eq!(thread_id_of(&ctx, &memory, watched), Some(thread), "to the thread that asked");
        // Another thread (Qt's watcher) waits on it: the thread runs.
        memory.1 = watcher;
        assert_eq!(dispatch(&ctx, &mut memory, "WaitForSingleObject", &[watched, 0]).unwrap().value, 0x102, "WAIT_TIMEOUT");
        // A copy of that handle names the same thread.
        let copy = duplicate(&ctx, &mut memory, watched);
        assert_ne!(copy, watched);
        assert_eq!(thread_id_of(&ctx, &memory, copy), Some(thread));
        assert_eq!(dispatch(&ctx, &mut memory, "WaitForSingleObject", &[copy, 0]).unwrap().value, 0x102);
        // The thread ends: both are signalled.
        thread_exited(&ctx, thread, 0);
        assert_eq!(dispatch(&ctx, &mut memory, "WaitForSingleObject", &[watched, 0]).unwrap().value, 0);
        assert_eq!(dispatch(&ctx, &mut memory, "WaitForSingleObject", &[copy, 0]).unwrap().value, 0);
    }

    #[test]
    fn critical_sections_keep_owner_and_recursion_where_the_program_does() {
        let ctx = ApiContext::default();
        let mut memory = Flat(vec![0; 0x100], 3, 0);
        let section = 0x40;
        dispatch(&ctx, &mut memory, "InitializeCriticalSection", &[section]).unwrap();
        assert_eq!(dispatch(&ctx, &mut memory, "EnterCriticalSection", &[section]).unwrap().value, 1);
        assert_eq!(dispatch(&ctx, &mut memory, "TryEnterCriticalSection", &[section]).unwrap().value, 1);
        assert_eq!(memory.read_u32(section + 8), Some(2));
        assert_eq!(memory.read_u32(section + 12), Some(3));
        // Another thread cannot have it.
        memory.1 = 4;
        assert_eq!(dispatch(&ctx, &mut memory, "TryEnterCriticalSection", &[section]).unwrap().value, 0);
        dispatch(&ctx, &mut memory, "LeaveCriticalSection", &[section]).unwrap();
        assert_eq!(memory.read_u32(section + 8), Some(2), "only the owner leaves it");
        memory.1 = 3;
        dispatch(&ctx, &mut memory, "LeaveCriticalSection", &[section]).unwrap();
        dispatch(&ctx, &mut memory, "LeaveCriticalSection", &[section]).unwrap();
        assert_eq!((memory.read_u32(section + 8), memory.read_u32(section + 12)), (Some(0), Some(0)));
    }

    #[test]
    fn critical_sections_made_with_flags_are_plain_ones() {
        // Notepad++ 8 (32-bit) calls InitializeCriticalSectionEx(cs, spin, flags).
        assert_eq!(arg_count("InitializeCriticalSectionEx"), Some(3));
        let ctx = ApiContext::default();
        let mut memory = Flat(vec![0xAA; 0x100], 3, 0);
        let section = 0x40;
        assert_eq!(dispatch(&ctx, &mut memory, "InitializeCriticalSectionEx", &[section, 4000, 0]).unwrap().value, 1);
        assert_eq!(memory.read_u32(section + 4), Some(u32::MAX));
        assert_eq!(memory.read_u32(section + 8), Some(0));
        assert_eq!(dispatch(&ctx, &mut memory, "EnterCriticalSection", &[section]).unwrap().value, 1);
    }

    #[test]
    fn tls_of_64_bit_threads_is_in_their_tebs() {
        use crate::kernel::syscall::Args;
        use crate::win32::native::TEB_TLS_SLOTS;
        let ctx = ApiContext::default();
        let (first, second) = (0x1000, 0x3000);
        let mut memory = Flat(vec![0; 0x5000], 1, first);
        ctx.shared.borrow_mut().sync.tebs.insert(2, second);
        let index = tls64(&ctx, &mut memory, first, "TlsAlloc", &Args::new(vec![], true)).unwrap().value;
        assert!(index < 64);
        let value = 0x7_0000_1234;
        tls64(&ctx, &mut memory, first, "TlsSetValue", &Args::new(vec![index as u64, value], true)).unwrap();
        assert_eq!(memory.read_u64(first + TEB_TLS_SLOTS + index * 8), Some(value));
        assert_eq!(tls64(&ctx, &mut memory, first, "FlsGetValue", &Args::new(vec![index as u64], true)).unwrap().wide, Some(value));
        ctx.shared.borrow_mut().last_error = 99;
        assert_eq!(tls64(&ctx, &mut memory, first, "FlsGetValue2", &Args::new(vec![index as u64], true)).unwrap().wide, Some(value));
        assert_eq!(tls64(&ctx, &mut memory, first, "FlsGetValue2", &Args::new(vec![64], true)).unwrap().wide, Some(0));
        assert_eq!(ctx.shared.borrow().last_error, 99, "FlsGetValue2 leaves the last error");
        assert_eq!(tls64(&ctx, &mut memory, second, "TlsGetValue", &Args::new(vec![index as u64], true)).unwrap().wide, Some(0));
        // A slot given back and taken again starts empty in every thread.
        memory.write_u64(second + TEB_TLS_SLOTS + index * 8, 5).unwrap();
        assert_eq!(tls64(&ctx, &mut memory, first, "TlsFree", &Args::new(vec![index as u64], true)).unwrap().value, 1);
        assert_eq!(tls64(&ctx, &mut memory, first, "TlsAlloc", &Args::new(vec![], true)).unwrap().value, index);
        assert_eq!(memory.read_u64(first + TEB_TLS_SLOTS + index * 8), Some(0));
        assert_eq!(memory.read_u64(second + TEB_TLS_SLOTS + index * 8), Some(0));
        assert_eq!(tls64(&ctx, &mut memory, first, "TlsGetValue", &Args::new(vec![64], true)).unwrap().value, 0);
        assert_eq!(ctx.shared.borrow().last_error, 87);
    }

    /// The .NET Framework's 32-bit clr.dll reads its Thread object at
    /// fs:[0xE10 + 4 * index], in code it writes over its own GetThread
    /// (#444): a 32-bit thread's TLS values are in its TEB too.
    #[test]
    fn tls_of_32_bit_threads_is_in_their_tebs_too() {
        struct Flat32(Flat);
        impl GuestMemory for Flat32 {
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                self.0.read_bytes(va, len)
            }
            fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
                self.0.write_bytes(va, bytes)
            }
            fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
                self.0.write_u32(va, value)
            }
            fn current_thread(&self) -> u32 {
                self.0 .1
            }
            fn current_tib(&self) -> u32 {
                self.0 .2
            }
        }
        let ctx = ApiContext::default();
        let (first, second) = (0x1000, 0x3000);
        let mut memory = Flat32(Flat(vec![0; 0x5000], 1, first));
        ctx.shared.borrow_mut().main_thread = 1;
        let alloc = |memory: &mut Flat32| {
            crate::win32::dispatch_with_memory(&ctx, memory, "KERNEL32.dll", &crate::kernel::pe::ImportName::ByName("TlsAlloc".into()), &[], 0).unwrap().value
        };
        let index = alloc(&mut memory);
        assert!(index < 64);
        let slot = |teb: u32| teb + TEB32_TLS_SLOTS + index * 4;
        assert_eq!(dispatch(&ctx, &mut memory, "TlsSetValue", &[index, 0x0080_B9F0]).unwrap().value, 1);
        assert_eq!(memory.read_u32(slot(first)), Some(0x0080_B9F0));
        // Another thread's value, in its own TEB.
        memory.0 .1 = 2;
        memory.0 .2 = second;
        assert_eq!(dispatch(&ctx, &mut memory, "TlsGetValue", &[index]).unwrap().value, 0);
        assert_eq!(dispatch(&ctx, &mut memory, "TlsSetValue", &[index, 0x1234]).unwrap().value, 1);
        assert_eq!(memory.read_u32(slot(second)), Some(0x1234));
        assert_eq!(memory.read_u32(slot(first)), Some(0x0080_B9F0));
        // A slot given back and taken again starts empty in every thread.
        let free = crate::win32::dispatch_with_memory(&ctx, &mut memory, "KERNEL32.dll", &crate::kernel::pe::ImportName::ByName("TlsFree".into()), &[index], 0);
        assert_eq!(free.unwrap().value, 1);
        assert_eq!(alloc(&mut memory), index);
        assert_eq!((memory.read_u32(slot(first)), memory.read_u32(slot(second))), (Some(0), Some(0)));
    }

    #[test]
    fn thread_start_passes_parameter_in_x0_on_arm64_and_rcx_on_x64() {
        struct Mock64 {
            arm64: bool,
            resumed: Option<crate::win32::Resume>,
        }
        impl GuestMemory for Mock64 {
            fn ptr_size(&self) -> u32 { 8 }
            fn is_arm64(&self) -> bool { self.arm64 }
            fn read_bytes(&mut self, _va: u32, len: usize) -> Option<Vec<u8>> { Some(vec![0; len]) }
            fn write_bytes(&mut self, _va: u32, _data: &[u8]) -> Option<()> { Some(()) }
            fn write_u32(&mut self, _va: u32, _value: u32) -> Option<()> { Some(()) }
            fn create_thread(&mut self, _entry: u32, _param: u32, _stack_size: u32) -> Option<u32> { Some(8) }
            fn registers(&mut self) -> Option<crate::kernel::memory::Registers> {
                Some(crate::kernel::memory::Registers { esp: 0x10_ff00, ..Default::default() })
            }
            fn request_resume(&mut self, resume: crate::win32::Resume) {
                self.resumed = Some(resume);
            }
        }

        for (arm64, expected_regs) in [
            (false, [0, 0, 0xCAFE_1234, 0, 0, 0]),
            (true, [0xCAFE_1234, 0, 0, 0, 0, 0]),
        ] {
            let ctx = ApiContext::default();
            let mut mem = Mock64 { arm64, resumed: None };
            let handle = dispatch(&ctx, &mut mem, "CreateThread", &[0, 0, 0x0040_2000, 0xCAFE_1234, 0, 0]).unwrap().value;
            assert_ne!(handle, 0);
            let token = ctx.shared.borrow().sync.next_start;
            dispatch(&ctx, &mut mem, "OTW_ThreadStart", &[token]).unwrap();
            let resume = mem.resumed.expect("OTW_ThreadStart must request_resume");
            assert_eq!(resume.eip, 0x0040_2000);
            assert_eq!(resume.esp, 0x10_ff00);
            assert_eq!(resume.regs, Some(expected_regs));
        }
    }

    /// A process's memory as a map, with the registers of one system call.
    #[derive(Default)]
    struct Thread {
        x64: bool,
        arm64: bool,
        bytes: HashMap<u32, u8>,
        resumed: Option<crate::win32::Resume>,
        resumed_full: Option<crate::kernel::memory::FullRegisters>,
        /// The stack size each thread was created with.
        stacks: Vec<u32>,
    }

    impl GuestMemory for Thread {
        fn ptr_size(&self) -> u32 {
            if self.x64 || self.arm64 { 8 } else { 4 }
        }
        fn is_arm64(&self) -> bool {
            self.arm64
        }
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, data: &[u8]) -> Option<()> {
            for (i, &b) in data.iter().enumerate() {
                self.bytes.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn map_region(&mut self, preferred: u32, _size: u32) -> Option<u32> {
            Some(preferred)
        }
        fn create_thread(&mut self, _entry: u32, _param: u32, stack_size: u32) -> Option<u32> {
            self.stacks.push(stack_size);
            Some(8)
        }
        fn registers(&mut self) -> Option<crate::kernel::memory::Registers> {
            Some(crate::kernel::memory::Registers { esp: 0x10_ff00, ..Default::default() })
        }
        fn full_registers(&mut self) -> Option<crate::kernel::memory::FullRegisters> {
            let mut full = crate::kernel::memory::FullRegisters { rip: 0x7000_0000, ..Default::default() };
            full.gpr[4] = 0x10_ff00;
            full.gpr[3] = 0x1234; // rbx: kept
            full.arm64_pc = 0x7000_0000;
            full.arm64_sp = 0x10_ff00;
            full.arm64_x[19] = 0x1234; // kept
            full.arm64_x[30] = 0x7000_0010; // the thread-end thunk
            Some(full)
        }
        fn request_resume(&mut self, resume: crate::win32::Resume) {
            self.resumed = Some(resume);
        }
        fn request_resume_full(&mut self, registers: crate::kernel::memory::FullRegisters) {
            self.resumed_full = Some(registers);
        }
    }

    #[test]
    fn a_thread_s_stack_size_is_committed_out_of_a_reserve() {
        // #482: LibreOffice's _beginthreadex(64 KB) threads need more than
        // 64 KB; on Windows that size is only the first commit.
        let ctx = context(true, true);
        let mut memory = Thread { x64: true, ..Default::default() };
        for (size, flags) in [(0, 0), (0x1_0000, 0), (0x10_0000, 0), (0x18_0000, 0), (0x1_0000, STACK_SIZE_PARAM_IS_A_RESERVATION), (0, STACK_SIZE_PARAM_IS_A_RESERVATION)] {
            assert_ne!(dispatch(&ctx, &mut memory, "CreateThread", &[0, size, 0x40_1000, 0, flags, 0]).unwrap().value, 0);
        }
        assert_eq!(memory.stacks, [0x10_0000, 0x10_0000, 0x10_0000, 0x20_0000, 0x1_0000, 0x10_0000]);
    }

    /// CreateThread(start, parameter), then the new thread's first call.
    fn start_thread(ctx: &ApiContext, memory: &mut Thread, start: u32, parameter: u32) {
        assert_ne!(dispatch(ctx, memory, "CreateThread", &[0, 0, start, parameter, 0, 0]).unwrap().value, 0);
        let token = ctx.shared.borrow().sync.next_start;
        dispatch(ctx, memory, "OTW_ThreadStart", &[token]).unwrap();
    }

    fn context(x64: bool, nt: bool) -> ApiContext {
        let mut ctx = ApiContext::default();
        ctx.builtin = std::rc::Rc::new([("__dynamic_base".to_owned(), 0x7000_0000)].into_iter().collect());
        ctx.shared.borrow_mut().x64 = x64;
        ctx.shared.borrow_mut().needs_nt = nt;
        ctx
    }

    /// #511: a 32-bit program under WOW64 that starts a built-in System32
    /// program (cmd, regsvr32, rundll32, msiexec) gets its 32-bit kind from
    /// SysWOW64 through its file system redirector (by path or bare name);
    /// with the redirector off, or through Sysnative, System32's, which
    /// for cmd, rundll32 and msiexec is the x86-64 kind (#535), as for a
    /// 64-bit caller. A Windows 95 program gets the 32-bit kind told
    /// Windows 95 from SYSTEM.
    #[test]
    fn a_wow64_callers_system32_programs_follow_its_redirector() {
        let _drive = crate::win32::crt::TestDir::drive("wow64-builtins");
        crate::win32::crt::prepare_drive();
        // The program CreateProcess finds, and what kind it is: a WOW64
        // one (32-bit, told Windows NT), a 64-bit one, or neither.
        #[derive(Debug, PartialEq)]
        enum Kind {
            Wow64,
            X64,
            Windows95,
        }
        let started = |ctx: &ApiContext, line: &str| -> (String, Kind) {
            let path = program_path(ctx, b"", line.as_bytes()).expect("found");
            let by_nt = { let shared = ctx.shared.borrow(); shared.x64 || shared.needs_nt };
            let bytes = crate::win32::spawn::builtin_program_for(&path, line.as_bytes(), b"C:\\", by_nt).expect("built in");
            // CreateProcess's probe says the same.
            let probed = crate::win32::spawn::probe(&path, false, line.as_bytes(), b"C:\\", by_nt).is64.unwrap();
            let image = crate::kernel::pe::PeImage::parse(bytes).unwrap();
            assert_eq!(image.is64, probed, "{line}");
            let kind = if image.is64 {
                Kind::X64
            } else if crate::win32::unicode::needs_nt(&image) {
                Kind::Wow64
            } else {
                Kind::Windows95
            };
            (String::from_utf8_lossy(&path).to_ascii_uppercase(), kind)
        };
        let wow64 = |file: &str| (format!("C:\\WINDOWS\\SYSWOW64\\{file}"), Kind::Wow64);
        // System32's: regsvr32 is as wide as its DLL (none here: 32-bit).
        let native = |file: &str| {
            let kind = if file == "REGSVR32.EXE" { Kind::Windows95 } else { Kind::X64 };
            (format!("C:\\WINDOWS\\SYSTEM\\{file}"), kind)
        };
        let windows_95 = |file: &str| (format!("C:\\WINDOWS\\SYSTEM\\{file}"), Kind::Windows95);
        let ctx = context(false, true);
        for file in ["CMD.EXE", "REGSVR32.EXE", "RUNDLL32.EXE", "MSIEXEC.EXE"] {
            assert_eq!(started(&ctx, &format!("C:\\Windows\\System32\\{file} /?")), wow64(file));
            assert_eq!(started(&ctx, &format!("\"C:\\WINDOWS\\system32\\{file}\" /?")), wow64(file));
            assert_eq!(started(&ctx, &format!("C:\\Windows\\Sysnative\\{file} /?")), native(file));
        }
        assert_eq!(started(&ctx, "cmd /c exit"), wow64("CMD.EXE"));
        assert_eq!(started(&ctx, "C:\\WINDOWS\\SysWOW64\\cmd.exe /c exit"), wow64("CMD.EXE"));
        // Wow64DisableWow64FsRedirection: the thread's redirector is off.
        let thread = ctx.shared.borrow().current_thread;
        ctx.shared.borrow_mut().fs_redirection_off.insert(thread);
        assert_eq!(started(&ctx, "C:\\Windows\\System32\\cmd.exe /c exit"), native("CMD.EXE"));
        assert_eq!(started(&ctx, "C:\\Windows\\System32\\msiexec.exe /i x.msi"), native("MSIEXEC.EXE"));
        ctx.shared.borrow_mut().fs_redirection_off.remove(&thread);
        assert_eq!(started(&ctx, "C:\\Windows\\System32\\cmd.exe /c exit"), wow64("CMD.EXE"));
        // A 64-bit caller: the x86-64 kind (#535); a Windows 95 program
        // (no WOW64): the 32-bit kind told Windows 95.
        for (ctx, kind) in [(context(true, false), native as fn(&str) -> (String, Kind)), (context(false, false), windows_95)] {
            assert_eq!(started(&ctx, "C:\\Windows\\System32\\cmd.exe /c exit"), kind("CMD.EXE"));
            assert_eq!(started(&ctx, "cmd /c exit"), kind("CMD.EXE"));
            assert_eq!(started(&ctx, "rundll32 shell32.dll,Control_RunDLL"), kind("RUNDLL32.EXE"));
            assert_eq!(started(&ctx, "msiexec /i x.msi"), kind("MSIEXEC.EXE"));
        }
    }

    /// #659: `%ComSpec%` started by CreateProcess is the command prompt of
    /// the caller's kind: SysWOW64's 32-bit one (a WOW64 process) for a
    /// 32-bit program for Windows NT, through its file system redirector;
    /// System32's x86-64 one for a 64-bit program; the 32-bit one told
    /// Windows 95 for a Windows 95 program.
    #[test]
    fn comspec_starts_the_command_prompt_of_the_callers_kind() {
        let _drive = crate::win32::crt::TestDir::drive("comspec-kind");
        crate::win32::crt::prepare_drive();
        for (x64, needs_nt, folder, is64, nt) in [
            (false, true, "C:\\WINDOWS\\SYSWOW64\\CMD.EXE", false, true),
            (true, false, "C:\\WINDOWS\\SYSTEM\\CMD.EXE", true, true),
            (false, false, "C:\\WINDOWS\\SYSTEM\\CMD.EXE", false, false),
        ] {
            let ctx = context(x64, needs_nt);
            let line = crate::win32::env::expand(&ctx, "%ComSpec% /c exit 3");
            let path = program_path(&ctx, b"", line.as_bytes()).expect("found");
            assert_eq!(String::from_utf8_lossy(&path).to_ascii_uppercase(), folder, "{line} (64-bit {x64})");
            let by_nt = { let shared = ctx.shared.borrow(); shared.x64 || shared.needs_nt };
            let bytes = crate::win32::spawn::builtin_program_for(&path, line.as_bytes(), b"C:\\", by_nt).expect("built in");
            let image = crate::kernel::pe::PeImage::parse(bytes).unwrap();
            assert_eq!(image.is64, is64, "{line}");
            assert_eq!(image.is64 || crate::win32::unicode::needs_nt(&image), nt, "{line}");
        }
    }

    #[test]
    fn x64_threads_start_in_base_thread_init_thunk() {
        // #115: BaseThreadInitThunk(FALSE, start, parameter) in RCX, RDX,
        // R8, at the code GetProcAddress gives for it (where Firefox's
        // DLL blocklist puts its hook), returning to the thread-end thunk.
        let ctx = context(true, false);
        let mut memory = Thread { x64: true, ..Default::default() };
        start_thread(&ctx, &mut memory, 0x0040_2000, 0xCAFE_1234);
        let full = memory.resumed_full.clone().expect("a resume with every register");
        assert!(memory.resumed.is_none());
        let thunk = crate::win32::native::thread_start(&ctx, &mut memory).unwrap();
        assert_eq!(full.rip, thunk as u64);
        let got = crate::win32::native::address(&ctx, &mut memory, "kernel32.dll", "BaseThreadInitThunk", || None);
        assert_eq!(got, Some(thunk), "one copy: GetProcAddress's");
        assert_eq!((full.gpr[1], full.gpr[2], full.gpr[8]), (0, 0x0040_2000, 0xCAFE_1234));
        assert_eq!(full.gpr[4], 0x10_ff00, "the stack as the thread was given it");
        assert_eq!(full.gpr[3], 0x1234);
        // Its code: x64's, the routine called through RAX.
        let code = memory.read_bytes(thunk, 12).unwrap();
        assert_eq!(code[..4], [0x48, 0x83, 0xEC, 0x28]);
    }

    #[test]
    fn x86_threads_start_in_base_thread_init_thunk_for_nt_programs() {
        // #133: __fastcall, ECX = FALSE, EDX = start, the parameter on the
        // stack above the return address.
        let ctx = context(false, true);
        let mut memory = Thread::default();
        start_thread(&ctx, &mut memory, 0x0040_2000, 0xCAFE_1234);
        let resume = memory.resumed.expect("a resume");
        let thunk = crate::win32::native::thread_start(&ctx, &mut memory).unwrap();
        assert_eq!(resume.eip, thunk);
        assert_eq!(resume.esp, 0x10_ff00);
        assert_eq!(resume.regs, Some([0, 0, 0, 0x0040_2000, 0, 0]));
        assert_eq!(memory.read_u32(0x10_ff04), Some(0xCAFE_1234));
        assert_eq!(memory.read_bytes(thunk, 5).unwrap(), [0x8B, 0xFF, 0x55, 0x8B, 0xEC], "hot-patchable");
        assert_eq!(crate::win32::native::address(&ctx, &mut memory, "KERNEL32.dll", "BaseThreadInitThunk", || None), Some(thunk));
        // A program told Windows 95 starts its threads at their routine.
        let ctx = context(false, false);
        let mut memory = Thread::default();
        start_thread(&ctx, &mut memory, 0x0040_2000, 0xCAFE_1234);
        let resume = memory.resumed.expect("a resume");
        assert_eq!((resume.eip, resume.regs), (0x0040_2000, None));
        assert_eq!(memory.read_u32(0x10_ff04), Some(0xCAFE_1234));
        assert!(crate::win32::native::thread_start(&ctx, &mut memory).is_none());
    }

    #[test]
    fn startup_info_gives_the_console_title() {
        use crate::win32::nt6::testing::Sparse;
        let mut memory = Sparse::new(4);
        // STARTUPINFOA's lpTitle (offset 12) points at "My App".
        let _ = memory.write_u32(0x1000 + 12, 0x2000);
        let _ = memory.write_bytes(0x2000, b"My App\0");
        assert_eq!(startup_title(&mut memory, 0x1000, false).as_deref(), Some("My App"));
        // STARTUPINFOW's: UTF-16 text.
        let _ = memory.write_u32(0x1000 + 12, 0x3000);
        let _ = memory.write_bytes(0x3000, &crate::win32::nt6::testing::wide("Zażółć"));
        assert_eq!(startup_title(&mut memory, 0x1000, true).as_deref(), Some("Zażółć"));
        // None given.
        let _ = memory.write_u32(0x1000 + 12, 0);
        assert_eq!(startup_title(&mut memory, 0x1000, true), None);
    }

    #[test]
    fn arm64_threads_start_in_base_thread_init_thunk() {
        // #140: BaseThreadInitThunk(FALSE, start, parameter) in X0, X1,
        // X2, at the ARM64 code GetProcAddress gives for it, LR the
        // thread-end thunk the kernel set.
        let ctx = context(true, false);
        ctx.shared.borrow_mut().arm64 = true;
        let mut memory = Thread { arm64: true, ..Default::default() };
        start_thread(&ctx, &mut memory, 0x0040_2000, 0xCAFE_1234);
        let full = memory.resumed_full.clone().expect("a resume with every register");
        assert!(memory.resumed.is_none());
        let thunk = crate::win32::native::thread_start(&ctx, &mut memory).unwrap();
        assert_eq!(full.arm64_pc, thunk as u64);
        assert_eq!(crate::win32::native::address(&ctx, &mut memory, "KERNEL32.dll", "BaseThreadInitThunk", || None), Some(thunk), "one copy: GetProcAddress's");
        assert_eq!(full.arm64_x[..3], [0, 0x0040_2000, 0xCAFE_1234]);
        assert_eq!((full.arm64_sp, full.arm64_x[30], full.arm64_x[19]), (0x10_ff00, 0x7000_0010, 0x1234));
        assert_eq!(full.arm64_x[29], 0, "the outermost frame");
        // ARM64 code (stp x29, x30, [sp, #-16]!), its literal the
        // system call's thunk (a dynamic one, at __dynamic_base).
        let code = memory.read_bytes(thunk, 40).unwrap();
        assert_eq!(code[..4], [0xFD, 0x7B, 0xBF, 0xA9]);
        let literal = u64::from_le_bytes(code[32..40].try_into().unwrap());
        assert_eq!(literal & !0xFFFF, 0x7000_0000);
        assert_eq!(thunk % 16, 0);
    }

    /// A thread of a program on the bare-metal desktop: on a CPU of its
    /// own, its waits for messages park (`parks_for_messages`). Counts how
    /// often its wait asked whether to stop (twice each look).
    struct OnDesktop(Flat, core::cell::Cell<u32>);
    impl GuestMemory for OnDesktop {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.0.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.0.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.0.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn current_thread(&self) -> u32 {
            self.0.1
        }
        fn is_worker(&self) -> bool {
            true
        }
        fn others_running(&self) -> bool {
            true
        }
        fn has_host(&self) -> bool {
            true
        }
        fn parks_for_messages(&self) -> bool {
            true
        }
        fn pump(&mut self, _block: bool) {
            panic!("a wait for messages pumped (each pump took the process's lock back: #176)");
        }
        fn stopping(&self) -> bool {
            self.1.set(self.1.get() + 1);
            false
        }
    }

    fn on_desktop() -> OnDesktop {
        OnDesktop(Flat(vec![0; 0x100], 5, 0), core::cell::Cell::new(0))
    }

    /// How often a wait asks `stopping` in `ms` when nothing wakes it:
    /// twice a look, a look each `MESSAGE_PARK_LIMIT_MS`, and a few more
    /// for the timer's rounding. (Looking every millisecond, as it did, it
    /// asked 200 times in 100 ms.)
    fn unwoken_looks(ms: u64) -> u32 {
        2 * (ms / MESSAGE_PARK_LIMIT_MS) as u32 + 6
    }

    #[test]
    fn a_wait_for_messages_on_the_desktop_sleeps_rather_than_looking_every_millisecond() {
        // VLC's Qt thread waits in MsgWaitForMultipleObjectsEx. On bare
        // metal the wait slept 1 ms and took the process's lock back to
        // look again, a thousand times a second, and VLC's decoder threads
        // queued behind it for the lock (#176). It now parks, woken by
        // what brings messages, and looks again every 10 ms at most.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut thread = on_desktop();
        let began = std::time::Instant::now();
        let outcome = wait_for(&ctx, &mut thread, Wait { messages: true, ..Wait::default() }, 100);
        assert!(matches!(outcome, Outcome::Timeout));
        assert!(began.elapsed() >= std::time::Duration::from_millis(100));
        // Looking every millisecond asked 200 times. A parked wait asks
        // about unwoken_looks(100) = 26 times; the bound sits between the
        // two, so a loaded host (mini2 at load 25 looked more often, #228)
        // still passes and the old polling still fails.
        assert!(thread.1.get() < 100, "looked {} times in 100 ms", thread.1.get());
    }

    /// Spin until the clock is `from_us`..`from_us + 100` microseconds
    /// into a millisecond.
    fn into_a_millisecond(from_us: u64) {
        while !(from_us..from_us + 100).contains(&(crate::win32::clock::uptime_us() % 1000)) {}
    }

    /// The main thread alone in its process (no other thread, none
    /// running): what made Sleep's old 50 ms shortcut.
    fn lone_main_thread() -> (ApiContext, Flat) {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().main_thread = 1;
        let memory = Flat(vec![0; 0x100], 1, 0);
        assert!(alone(&memory) && is_main_thread(&ctx, memory.current_thread()));
        (ctx, memory)
    }

    /// #472, #563: a call looping on `Sleep` while its process ends (each
    /// wait returns at once) gives the process's lock up each time round:
    /// another thread waiting for it (the one ending the process, the
    /// desktop) has it in the end.
    #[test]
    fn a_sleep_while_its_process_ends_gives_the_lock_up() {
        struct Ending(Flat);
        impl GuestMemory for Ending {
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                self.0.read_bytes(va, len)
            }
            fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
                self.0.write_bytes(va, bytes)
            }
            fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
                self.0.write_u32(va, value)
            }
            fn current_thread(&self) -> u32 {
                self.0.current_thread()
            }
            fn stopping(&self) -> bool {
                true
            }
        }
        let (ctx, memory) = lone_main_thread();
        let mut memory = Ending(memory);
        let lock = crate::kernel::lock::BigLock::new();
        let _hold = crate::kernel::lock::Hold::new(&lock);
        let (had, got) = std::sync::mpsc::channel();
        let other = lock.clone();
        let waiting = std::thread::spawn(move || {
            other.acquire();
            other.release();
            had.send(()).unwrap();
        });
        let began = std::time::Instant::now();
        let mut rounds = 0u32;
        while got.try_recv().is_err() {
            assert!(began.elapsed() < std::time::Duration::from_secs(20), "the lock was never given up ({rounds} sleeps)");
            assert_eq!(dispatch(&ctx, &mut memory, "Sleep", &[1000, 0]).unwrap().value, 0);
            rounds += 1;
        }
        assert!(began.elapsed() < std::time::Duration::from_secs(20), "each sleep returned at once");
        waiting.join().unwrap();
        assert!(lock.held(), "the call has its lock back");
    }

    /// A runner's memory that ends the process as ExitProcess would when
    /// asked (`end_process`): its calls give way from then on.
    struct EndedByAnother {
        memory: Flat,
        ended: Option<u32>,
    }
    impl GuestMemory for EndedByAnother {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn current_thread(&self) -> u32 {
            self.memory.current_thread()
        }
        fn end_process(&mut self, code: u32) -> bool {
            self.ended.get_or_insert(code);
            true
        }
        fn stopping(&self) -> bool {
            self.ended.is_some()
        }
    }

    #[test]
    fn a_process_ended_while_it_waits_ends_as_with_exit_process() {
        // #770: another process ends this one (TerminateProcess) while its
        // thread waits for an event nobody sets, sleeps for good or waits
        // for messages. The wait returns, and the process ends as the call
        // returns, as with ExitProcess, with the code it was ended with:
        // its runner unwinds and lets it go (its VM dropped). (On the
        // Linux runner the wait used to let it go and then park the
        // thread for good, VM and all.) A second TerminateProcess is
        // harmless: the first code stands.
        for case in ["event", "sleep", "messages"] {
            let (ctx, memory) = lone_main_thread();
            let mut memory = EndedByAnother { memory, ended: None };
            let pid = ctx.shared.borrow().pid;
            let event = dispatch(&ctx, &mut memory, "CreateEventW", &[0, 1, 0, 0]).unwrap().value;
            assert!(crate::win32::procs::terminate(pid, 42), "{case}");
            let began = std::time::Instant::now();
            match case {
                "event" => assert_eq!(dispatch(&ctx, &mut memory, "WaitForSingleObject", &[event, INFINITE]).unwrap().value, WAIT_TIMEOUT),
                "sleep" => {
                    dispatch(&ctx, &mut memory, "Sleep", &[INFINITE, 0]).unwrap();
                }
                _ => {
                    let messages = Wait { messages: true, timeout: INFINITE, ..Wait::default() };
                    assert!(matches!(wait(&ctx, &mut memory, messages, INFINITE), Outcome::Timeout), "{case}");
                }
            }
            assert!(began.elapsed() < std::time::Duration::from_secs(5), "{case}: the wait returned at once");
            assert_eq!(memory.ended, Some(42), "{case}: the process ends as the call returns, with the code it was ended with");
            assert!(!crate::win32::kobj::with(|k| k.processes[&pid].released), "{case}: its runner lets it go as it unwinds, not the wait");
            assert!(!crate::win32::procs::terminate(pid, 43), "{case}: a second TerminateProcess ends nothing");
            assert_eq!(crate::win32::kobj::exit_code(pid), Some(42), "{case}");
            assert_eq!(ended_by_another(&ctx), Some(42), "{case}");
        }
    }

    #[test]
    fn a_call_another_process_ended_the_process_in_ends_it_as_it_returns() {
        // #770: whatever the call (one that does not wait), once another
        // process ended this one it ends as the call returns, before the
        // program's code runs again; one not ended goes on.
        use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
        let (ctx, memory) = lone_main_thread();
        let mut memory = EndedByAnother { memory, ended: None };
        let call = |memory: &mut EndedByAnother| SystemCalls::call(&ctx, memory, "KERNEL32.dll", &ImportName::ByName("GetTickCount".into()), &Args::narrow(&[]), 0);
        assert!(call(&mut memory).is_some());
        assert_eq!(memory.ended, None, "not ended: it goes on");
        assert_eq!(ended_by_another(&ctx), None);
        let pid = ctx.shared.borrow().pid;
        assert!(crate::win32::procs::terminate(pid, 7));
        call(&mut memory);
        assert_eq!(memory.ended, Some(7), "ended as the call returns");
        // Running its own code, it ends where its CPU is taken back.
        assert_eq!(SystemCalls::interrupted(&ctx, &mut memory), Some(7));
    }

    #[test]
    fn sleep_alone_in_its_process_lasts_the_time_asked() {
        // #448: the lone main thread slept at most 50 ms whatever it asked,
        // so cmd's `timeout /t 45` (Sleep(1000) a second) was over in about
        // 2 s. The time passes on GetTickCount's clock too.
        for name in ["Sleep", "SleepEx"] {
            let (ctx, mut memory) = lone_main_thread();
            let ticks = ctx.shared.borrow().ticks();
            let began = std::time::Instant::now();
            assert_eq!(dispatch(&ctx, &mut memory, name, &[150, 0]).unwrap().value, 0);
            let took = began.elapsed();
            assert!(took >= std::time::Duration::from_millis(150), "{name}: {took:?}");
            assert!(took < std::time::Duration::from_secs(5), "{name}: {took:?}");
            assert!(ctx.shared.borrow().ticks() - ticks >= 150, "{name}: GetTickCount went on as long");
        }
    }

    #[test]
    fn kernel32s_sleep_lasts_the_time_asked_too() {
        // The other Sleep (kernel32's table) had the same 50 ms cap (#448).
        let (ctx, mut memory) = lone_main_thread();
        let began = std::time::Instant::now();
        assert_eq!(crate::win32::kernel32::dispatch(&ctx, &mut memory, "Sleep", &[120]).unwrap().value, 0);
        assert!(began.elapsed() >= std::time::Duration::from_millis(120), "{:?}", began.elapsed());
    }

    #[test]
    fn a_pause_alone_lasts_the_time_asked() {
        // The subsystem's own waits (the service dispatcher's) went the
        // same way as Sleep alone (#448).
        let (ctx, mut memory) = lone_main_thread();
        let began = std::time::Instant::now();
        assert!(pause(&ctx, &mut memory, 120));
        assert!(began.elapsed() >= std::time::Duration::from_millis(120), "{:?}", began.elapsed());
    }

    #[test]
    fn a_deadline_counts_from_the_next_whole_millisecond() {
        // The tick count drops the part of a millisecond already gone:
        // `ticks() + ms` came up to 1 ms before `ms` had passed (#221).
        for from in [0, 500, 900] {
            into_a_millisecond(from);
            let now = crate::win32::clock::uptime_us();
            let deadline = deadline_after(100);
            assert!(deadline * 1000 >= now + 100_000, "{from} us into a millisecond: deadline {deadline} ms, now {now} us");
            assert!(deadline * 1000 < now + 102_000);
        }
    }

    #[test]
    fn a_wait_made_late_in_a_millisecond_lasts_its_whole_timeout() {
        // A wait made 0.9 ms into a millisecond, its deadline counted from
        // the tick count, timed out after 99.1 ms plus the parks' overshoot:
        // the test above failed whenever other tests had started the clock
        // and the wait began late in a millisecond (#221). Alone it began
        // at the clock's start, 0 us in, and passed.
        for from in [100, 500, 900] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = true;
            ctx.shared.borrow_mut().pid = 0x7_5008;
            let mut thread = on_desktop();
            into_a_millisecond(from);
            let began = std::time::Instant::now();
            let outcome = wait_for(&ctx, &mut thread, Wait { messages: true, ..Wait::default() }, 30);
            assert!(matches!(outcome, Outcome::Timeout));
            let took = began.elapsed();
            assert!(took >= std::time::Duration::from_millis(30), "{from} us into a millisecond: took {took:?}");
        }
    }

    #[test]
    fn a_parked_wait_for_messages_wakes_for_its_window_timer() {
        // A timer's WM_TIMER is a message the wait is for: it sleeps until
        // the timer is due, not past it.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().pid = 0x7_5004;
        let due = ctx.shared.borrow().ticks() + 25;
        ctx.shared.borrow_mut().gui.timers.push(crate::win32::GuestTimer { hwnd: 0, thread: 5, id: 1, interval: 25, proc_va: 0, due });
        let mut thread = on_desktop();
        let began = std::time::Instant::now();
        let outcome = wait_for(&ctx, &mut thread, Wait { messages: true, ..Wait::default() }, 1000);
        assert!(matches!(outcome, Outcome::Signaled(0)), "a message (one past no handles)");
        let took = began.elapsed();
        assert!(took >= std::time::Duration::from_millis(20) && took < std::time::Duration::from_millis(500), "{took:?}");
    }

    #[test]
    fn a_parked_wait_for_messages_sleeps_until_the_next_timer_at_most() {
        let mut gui = crate::win32::GuiState::default();
        assert_eq!(message_park_ms(&gui, 5, 1000), MESSAGE_PARK_LIMIT_MS);
        gui.timers.push(crate::win32::GuestTimer { hwnd: 0, thread: 5, id: 1, interval: 3, proc_va: 0, due: 1003 });
        assert_eq!(message_park_ms(&gui, 5, 1000), 3);
        // Another thread's timer is not this wait's.
        assert_eq!(message_park_ms(&gui, 6, 1000), MESSAGE_PARK_LIMIT_MS);
        // Overdue: no sleep.
        assert_eq!(message_park_ms(&gui, 5, 1010), 0);
    }

    #[test]
    fn get_message_on_the_desktop_parks_until_its_timer_without_pumping() {
        // VLC's Qt thread idles in GetMessageW. Its idle round pumped
        // (slept 1 ms) and then slept up to 10 ms more, all with vlc.exe's
        // lock held: 60-70% of the time, while the decoder threads queued
        // for the lock (#176). On the desktop it parks without the lock
        // (the memory panics if pumped) and returns the timer's WM_TIMER
        // when it is due.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().pid = 0x7_6004;
        let due = ctx.shared.borrow().ticks() + 25;
        ctx.shared.borrow_mut().gui.timers.push(crate::win32::GuestTimer { hwnd: 0, thread: 5, id: 7, interval: 25, proc_va: 0, due });
        let mut thread = on_desktop();
        let began = std::time::Instant::now();
        let message = crate::win32::user::fetch_message(&ctx, &mut thread, 0, 0, 0, true, true).expect("a message");
        let took = began.elapsed();
        assert_eq!((message.message, message.wparam), (0x0113, 7), "WM_TIMER of timer 7");
        assert!(took >= std::time::Duration::from_millis(20) && took < std::time::Duration::from_millis(500), "{took:?}");
        assert!(thread.1.get() <= unwoken_looks(took.as_millis() as u64), "looked {} times in {took:?}", thread.1.get());
    }

    /// #440: .NET's SystemEvents thread waits in GetMessageW for its one
    /// window (the broadcast window). With a message for another window
    /// of the program waiting (a window gone, which every thread's loop
    /// may take), the park looked at all the thread's messages, found
    /// one, returned at once, and GetMessage, whose filter left that
    /// message, looked again: for good, holding the process's lock, so no
    /// other thread of the program made a call again and the WinForms
    /// program never ended once its form closed. It now parks, giving the
    /// lock up, until something the call takes comes (here its window's
    /// timer), and leaves the other message where it is.
    #[test]
    fn get_message_for_one_window_parks_while_another_windows_message_waits() {
        const MINE: u32 = 0x0001_0500;
        const GONE: u32 = 0x0001_0900;
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().pid = 0x7_600C;
        let left = crate::win32::GuestMessage { hwnd: GONE, message: 0x0401, wparam: 1, lparam: 2 };
        ctx.shared.borrow_mut().gui.posted.push_back(left);
        // (GetMessage waits a quarter of a second: with 40 ms, the other
        // thread below, kept off the CPU by 64 test threads on 20 cores,
        // now and then asked for the lock only after the wait, 1 run of
        // all the tests in 100, #878.)
        const WAIT_MS: u64 = 250;
        let due = ctx.shared.borrow().ticks() + WAIT_MS;
        // A timer of another window, overdue, and one of the window the
        // call is for.
        ctx.shared.borrow_mut().gui.timers.push(crate::win32::GuestTimer { hwnd: GONE, thread: 5, id: 3, interval: 1, proc_va: 0, due: 0 });
        ctx.shared.borrow_mut().gui.timers.push(crate::win32::GuestTimer { hwnd: MINE, thread: 5, id: 7, interval: WAIT_MS as u32, proc_va: 0, due });
        let returned = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut thread = on_desktop();
        let (lock, hold, _scope) = crate::win32::slow::testing::enter_with_lock(&ctx, "GetMessageW");
        let other = {
            let returned = returned.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(5));
                // Another thread's call, while GetMessage waits.
                lock.acquire();
                let after = returned.load(std::sync::atomic::Ordering::SeqCst);
                lock.release();
                after
            })
        };
        let began = std::time::Instant::now();
        let message = crate::win32::user::fetch_message(&ctx, &mut thread, MINE, 0, 0, true, true).expect("a message");
        let took = began.elapsed();
        returned.store(true, std::sync::atomic::Ordering::SeqCst);
        drop(hold);
        assert_eq!((message.hwnd, message.message, message.wparam), (MINE, 0x0113, 7), "WM_TIMER of its window's timer");
        assert!(!other.join().unwrap(), "another thread got the lock while GetMessage waited");
        assert!(thread.1.get() <= unwoken_looks(took.as_millis() as u64), "looked {} times in {took:?}", thread.1.get());
        assert_eq!(ctx.shared.borrow().gui.posted.front(), Some(&left), "the other window's message stays");
    }

    #[test]
    fn what_a_get_message_filter_leaves_does_not_count_as_waiting() {
        use crate::win32::user::{messages_for, messages_for_filter, next_timer_due_for, MessageFilter};
        let mut gui = crate::win32::GuiState::default();
        let mine = MessageFilter { hwnd: 0x500, min: 0, max: 0 };
        let any = MessageFilter::default();
        // A message for a window gone: any loop of the thread's takes it,
        // GetMessage for window 0x500 does not.
        gui.posted.push_back(crate::win32::GuestMessage { hwnd: 0x900, message: 0x0401, wparam: 0, lparam: 0 });
        assert!(messages_for(&gui, 1000, 5));
        assert!(messages_for_filter(&gui, 1000, 5, any));
        assert!(!messages_for_filter(&gui, 1000, 5, mine));
        // Nor a range that leaves it out.
        assert!(!messages_for_filter(&gui, 1000, 5, MessageFilter { hwnd: 0, min: 0x0100, max: 0x0109 }));
        assert!(messages_for_filter(&gui, 1000, 5, MessageFilter { hwnd: 0, min: 0x0400, max: 0x0401 }));
        // Another window's timer, overdue: not this call's, and not what
        // it sleeps until either.
        gui.posted.clear();
        gui.timers.push(crate::win32::GuestTimer { hwnd: 0x900, thread: 5, id: 1, interval: 1, proc_va: 0, due: 900 });
        assert!(messages_for(&gui, 1000, 5));
        assert!(!messages_for_filter(&gui, 1000, 5, mine));
        assert_eq!(next_timer_due_for(&gui, 5, mine), None);
        assert_eq!(next_timer_due_for(&gui, 5, any), Some(900));
        gui.timers.push(crate::win32::GuestTimer { hwnd: 0x500, thread: 5, id: 2, interval: 1, proc_va: 0, due: 1005 });
        assert_eq!(next_timer_due_for(&gui, 5, mine), Some(1005));
        assert!(!messages_for_filter(&gui, 1000, 5, mine));
        assert!(messages_for_filter(&gui, 1005, 5, mine));
        // Not for a range without WM_TIMER.
        assert!(!messages_for_filter(&gui, 1005, 5, MessageFilter { hwnd: 0x500, min: 0x0100, max: 0x0109 }));
        // WM_QUIT ends any GetMessage.
        gui.timers.clear();
        gui.quit = true;
        assert!(messages_for_filter(&gui, 1000, 5, mine));
    }

    /// A thread of a program on a host whose pump returns at once (the X11
    /// desktop's, or the headless runner's): its waits for messages do not
    /// park. Says when it was first pumped.
    struct QuickPump(Flat, std::sync::Arc<std::sync::atomic::AtomicBool>);
    impl GuestMemory for QuickPump {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.0.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.0.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.0.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn current_thread(&self) -> u32 {
            self.0.1
        }
        fn has_host(&self) -> bool {
            true
        }
        fn pump(&mut self, _block: bool) {
            self.1.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    #[test]
    fn get_message_idles_without_the_lock_where_waits_do_not_park() {
        // Where a wait for messages does not park, GetMessage's idle round
        // pumps and then sleeps until its next timer (10 ms at most), so
        // that it does not spin beside a pump that returns at once. That
        // sleep held the process's lock: every other thread's call waited
        // for it (#204). Another thread now gets the lock while it sleeps,
        // before GetMessage returns the timer's WM_TIMER.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().pid = 0x7_6008;
        // Nothing waits to be shown (the host's pump shows what was drawn).
        ctx.shared.borrow_mut().gui.take_dirty();
        let due = ctx.shared.borrow().ticks() + 40;
        ctx.shared.borrow_mut().gui.timers.push(crate::win32::GuestTimer { hwnd: 0, thread: 5, id: 9, interval: 40, proc_va: 0, due });
        let pumped = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let returned = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut thread = QuickPump(Flat(vec![0; 0x100], 5, 0), pumped.clone());
        let (lock, hold, _scope) = crate::win32::slow::testing::enter_with_lock(&ctx, "GetMessageW");
        let other = {
            let returned = returned.clone();
            std::thread::spawn(move || {
                while !pumped.load(std::sync::atomic::Ordering::SeqCst) {
                    std::thread::yield_now();
                }
                // A decoder thread's malloc, while GetMessage idles.
                lock.acquire();
                let after = returned.load(std::sync::atomic::Ordering::SeqCst);
                lock.release();
                after
            })
        };
        let message = crate::win32::user::fetch_message(&ctx, &mut thread, 0, 0, 0, true, true).expect("a message");
        returned.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(crate::kernel::lock::holding(), "GetMessage returns with the lock");
        drop(hold);
        assert!(!other.join().unwrap(), "the other thread got the lock only after GetMessage returned");
        assert_eq!((message.message, message.wparam), (0x0113, 9), "WM_TIMER of timer 9");
    }

    #[test]
    fn a_parked_wait_for_messages_is_woken_for_them() {
        // The desktop gives a program input and wakes its threads waiting
        // for messages (`kobj::wake(pid, KEY_MESSAGES)`): a parked wait
        // looks again at once.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().pid = 0x7_6000;
        let mut thread = on_desktop();
        // The waker wakes until the wait is over, and the wait is long, so
        // a busy CI runner that starts the waker late or sleeps it for
        // more than a millisecond still wakes the wait many more times than
        // the unwoken looks (macOS ARM64 CI got too few in 60 ms).
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let waker = {
            let done = done.clone();
            std::thread::spawn(move || {
                while !done.load(std::sync::atomic::Ordering::SeqCst) {
                    crate::win32::kobj::wake(0x7_6000, crate::win32::kobj::KEY_MESSAGES);
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            })
        };
        let outcome = wait_for(&ctx, &mut thread, Wait { messages: true, ..Wait::default() }, 300);
        done.store(true, std::sync::atomic::Ordering::SeqCst);
        waker.join().unwrap();
        assert!(matches!(outcome, Outcome::Timeout));
        assert!(thread.1.get() > unwoken_looks(300), "woken: looked {} times in 300 ms", thread.1.get());
    }

    /// Thread 2 run nested inside a call of thread 1 (its Sleep, say), at
    /// a callback level: it cannot come off the CPU, nothing else is off
    /// it, and thread 1, under it on the host stack, goes on only once it
    /// returns. The process stops after `stop_after` (so a wait that never
    /// ends returns).
    struct Nested {
        memory: Flat,
        beneath: Vec<u32>,
        stop_after: std::time::Instant,
        /// Done at each look (something outside the process).
        meanwhile: Option<Box<dyn Fn()>>,
    }
    impl GuestMemory for Nested {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn current_thread(&self) -> u32 {
            self.memory.1
        }
        fn threads_beneath(&self) -> Vec<u32> {
            self.beneath.clone()
        }
        fn suspend_thread(&mut self) -> bool {
            false
        }
        fn callback_levels(&self) -> Vec<u32> {
            vec![0x1003_ff54]
        }
        fn stopping(&self) -> bool {
            if let Some(meanwhile) = &self.meanwhile {
                meanwhile();
            }
            std::time::Instant::now() >= self.stop_after
        }
    }

    fn nested(beneath: Vec<u32>) -> Nested {
        let stop_after = std::time::Instant::now() + std::time::Duration::from_millis(200);
        Nested { memory: Flat(vec![0; 0x100], 2, 0), beneath, stop_after, meanwhile: None }
    }

    #[test]
    fn a_thread_with_threads_beneath_it_is_not_alone() {
        assert!(alone(&nested(Vec::new())));
        assert!(!alone(&nested(vec![1])));
    }

    #[test]
    fn an_endless_wait_with_its_setter_beneath_on_the_host_stack_does_not_succeed() {
        // #274 (CTRLC.EXE mode 4 before #245): the console handler thread,
        // nested inside the main thread's Sleep at a callback level, waits
        // for an event the main thread sets after the Sleep. It cannot
        // come off the CPU, nothing is off it: "nothing else can run", and
        // the wait returned WAIT_OBJECT_0 at once with the event unset.
        // The main thread, under it, still could set it: no success.
        let ctx = ApiContext::default();
        let event = create(&ctx, None, Object::Event { manual: false, signaled: false });
        let mut memory = nested(vec![1]);
        let start = std::time::Instant::now();
        let outcome = wait(&ctx, &mut memory, Wait { handles: vec![event], ..Wait::default() }, INFINITE);
        assert!(!matches!(outcome, Outcome::Signaled(_)), "it succeeded with nothing set");
        assert!(start.elapsed() >= std::time::Duration::from_millis(200), "it waited on until the process stopped");
    }

    #[test]
    fn an_endless_wait_with_its_setter_beneath_ends_when_something_else_sets_it() {
        // Waiting on, it still looks: an event set meanwhile (by another
        // process, or the sound) ends it.
        let ctx = ApiContext::default();
        let event = create(&ctx, None, Object::Event { manual: false, signaled: false });
        let mut memory = nested(vec![1]);
        memory.stop_after += std::time::Duration::from_secs(10);
        let shared = ctx.shared.clone();
        let set_at = std::time::Instant::now() + std::time::Duration::from_millis(50);
        memory.meanwhile = Some(Box::new(move || {
            if std::time::Instant::now() >= set_at {
                if let Some(Object::Event { signaled, .. }) = shared.borrow_mut().sync.objects.get_mut(&event) {
                    *signaled = true;
                }
            }
        }));
        let start = std::time::Instant::now();
        let outcome = wait(&ctx, &mut memory, Wait { handles: vec![event], ..Wait::default() }, INFINITE);
        assert!(matches!(outcome, Outcome::Signaled(0)));
        assert!(start.elapsed() >= std::time::Duration::from_millis(50), "not before it was set");
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
    }

    /// A thread on a CPU of its own that notes whether the process's lock
    /// is held each time it applies other CPUs' memory changes.
    struct Catching(Worker, Vec<bool>);
    impl GuestMemory for Catching {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.0.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.0.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.0.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn current_thread(&self) -> u32 {
            self.0.current_thread()
        }
        fn is_worker(&self) -> bool {
            true
        }
        fn others_running(&self) -> bool {
            true
        }
        fn sync_memory(&mut self) {
            self.1.push(crate::kernel::lock::holding());
        }
    }

    #[test]
    fn a_waiting_thread_catches_up_on_memory_changes_without_the_lock() {
        // #491: with a CPU per thread (OTW_PARALLEL_THREADS=1) each
        // waiting thread applied the views mapped while it waited right
        // after it took the lock back, under it; ILSpy's UI thread waited
        // minutes for the lock. It catches up while it parks.
        let ctx = ApiContext::default();
        let event = create(&ctx, None, Object::Event { manual: false, signaled: false });
        let mut memory = Catching(Worker(Flat(vec![0; 0x100], 5, 0)), Vec::new());
        let (_lock, hold, _scope) = crate::win32::slow::testing::enter_with_lock(&ctx, "WaitForSingleObject");
        let outcome = wait(&ctx, &mut memory, Wait { handles: vec![event], ..Wait::default() }, 30);
        assert!(matches!(outcome, Outcome::Timeout));
        assert!(crate::kernel::lock::holding(), "the wait returns with the lock");
        drop(hold);
        assert!(!memory.1.is_empty(), "it caught up while it waited");
        assert!(memory.1.iter().all(|&held| !held), "never under the lock: {:?}", memory.1);
    }

    #[test]
    fn an_endless_wait_of_a_thread_truly_alone_still_succeeds() {
        // As the single-threaded VM always did (IE5's setup and others
        // wait for good on what nothing in OTW sets): kept.
        let ctx = ApiContext::default();
        let event = create(&ctx, None, Object::Event { manual: false, signaled: false });
        let mut memory = nested(Vec::new());
        let outcome = wait(&ctx, &mut memory, Wait { handles: vec![event], ..Wait::default() }, INFINITE);
        assert!(matches!(outcome, Outcome::Signaled(0)));
    }

    /// Thread `thread`, alone in its process (nothing off the CPU, nothing
    /// under it), whose process stops after 10 s; `meanwhile` is done at
    /// each look once `after` has passed. A thread that waits on objects
    /// the processes share (the kernel objects, `kobj`) is one the test
    /// was given (`two_processes`): thread ids are system-wide there, and
    /// a mutex a literal id like 2 took was abandoned whenever another
    /// test's thread 2 ended (#354).
    fn alone_with(thread: u32, after: std::time::Duration, meanwhile: impl Fn() + 'static) -> Nested {
        let mut memory = nested(Vec::new());
        memory.memory.1 = thread;
        memory.stop_after += std::time::Duration::from_secs(10);
        let at = std::time::Instant::now() + after;
        memory.meanwhile = Some(Box::new(move || {
            if std::time::Instant::now() >= at {
                meanwhile();
            }
        }));
        assert!(alone(&memory));
        memory
    }

    /// An endless wait of a thread alone in its process on `handles`,
    /// which `outside` sets after 50 ms: it waits for it (#281).
    fn waits_for_what_comes_from_outside(ctx: &ApiContext, handles: Vec<u32>, outside: impl Fn() + 'static) {
        let after = std::time::Duration::from_millis(50);
        let mut memory = alone_with(b_main_of(ctx), after, outside);
        let start = std::time::Instant::now();
        let outcome = wait(ctx, &mut memory, Wait { handles, ..Wait::default() }, INFINITE);
        assert!(matches!(outcome, Outcome::Signaled(0)));
        assert!(start.elapsed() >= after, "it succeeded at once, with nothing set");
        assert!(start.elapsed() < std::time::Duration::from_secs(5), "it was not woken");
    }

    #[test]
    fn a_lone_threads_endless_wait_on_an_event_another_process_shares_waits_for_it() {
        // #281: process B's only thread waits for good on an event process
        // A shared with it (DuplicateHandle, as the NSIS UAC plug-in's two
        // installers do). "Nothing else can run" in B, but A may still set
        // it: it got WAIT_OBJECT_0 at once, with the event unset.
        let ((a, _), (b, _, _)) = two_processes(alice());
        let (a_pid, b_pid) = (a.shared.borrow().pid, b.shared.borrow().pid);
        let event = create(&a, None, Object::Event { manual: false, signaled: false });
        assert!(share(&a, event));
        let theirs = crate::win32::kobj::with(|k| k.duplicate(a_pid, event, b_pid, None)).unwrap();
        waits_for_what_comes_from_outside(&b, vec![theirs], move || {
            crate::win32::kobj::with(|k| k.set_event(a_pid, event, Some(true)));
        });
        // The wait took the auto-reset event.
        assert_eq!(crate::win32::kobj::with(|k| k.event_signaled(a_pid, event, false)), Some(false));
    }

    #[test]
    fn a_lone_threads_endless_wait_on_a_completion_port_waits_for_its_job() {
        // A process waits on its job's completion port (as
        // GetQueuedCompletionStatus does) for the process it started to
        // end: the packet comes from outside, when the other ends.
        let ((a, _), (b, _, _)) = two_processes(alice());
        let (a_pid, b_pid) = (a.shared.borrow().pid, b.shared.borrow().pid);
        let port = create(&a, None, Object::Event { manual: true, signaled: false });
        a.shared.borrow_mut().nt.ports.insert(port, Default::default());
        crate::win32::kobj::with(|k| {
            let job = k.new_job(a_pid);
            k.job(a_pid, job).unwrap().port = Some((a_pid, port, 7));
            k.assign(a_pid, job, b_pid);
        });
        // (JOB_MSG_NEW_PROCESS: taken.)
        assert_eq!(crate::win32::kobj::take_packets(a_pid).len(), 1);
        waits_for_what_comes_from_outside(&a, vec![port], move || {
            crate::win32::kobj::end(b_pid, 0);
        });
        let messages: Vec<u32> = a.shared.borrow().nt.ports[&port].iter().map(|p| p.0).collect();
        assert_eq!(messages, vec![crate::win32::kobj::JOB_MSG_EXIT_PROCESS, crate::win32::kobj::JOB_MSG_ACTIVE_PROCESS_ZERO]);
    }

    #[test]
    fn a_lone_threads_endless_wait_on_another_processs_thread_waits_for_its_end() {
        // CreateRemoteThread, then WaitForSingleObject(INFINITE) on it: the
        // thread runs in the other process.
        let ((a, _), (_b, _, b_worker)) = two_processes(alice());
        let b_pid = crate::win32::tid::process_of(b_worker).unwrap();
        let handle = create(&a, None, Object::RemoteThread { id: b_worker, pid: b_pid });
        waits_for_what_comes_from_outside(&a, vec![handle], move || crate::win32::tid::thread_ended(b_worker));
    }

    #[test]
    fn a_lone_threads_endless_wait_on_a_set_timer_waits_until_it_is_due() {
        // Nothing sets a waitable timer that is set but time: it ended at
        // once, long before its due time.
        let ctx = ApiContext::default();
        let timer = create_timer(&ctx, false, None, false);
        assert!(set_timer(&ctx, timer, 100, 0));
        let mut memory = alone_with(2, std::time::Duration::ZERO, || {});
        let start = std::time::Instant::now();
        let outcome = wait(&ctx, &mut memory, Wait { handles: vec![timer], ..Wait::default() }, INFINITE);
        assert!(matches!(outcome, Outcome::Signaled(0)));
        assert!(start.elapsed() >= std::time::Duration::from_millis(90), "ended after {:?}", start.elapsed());
        // (A timer never set: nothing can set it, the wait succeeds as before.)
        let unset = create_timer(&ctx, false, None, false);
        let mut memory = nested(Vec::new());
        assert!(matches!(wait(&ctx, &mut memory, Wait { handles: vec![unset], ..Wait::default() }, INFINITE), Outcome::Signaled(0)));
    }

    // ── Named and duplicated objects: one per name for every process (#290, #291) ──

    /// Process `ctx`'s thread `thread` calls `name` with `args`; `text`
    /// (UTF-16) is at 0x100. Its result (DuplicateHandle: the handle it
    /// wrote at 0x200), with the thread's last error.
    fn call_with(ctx: &ApiContext, thread: u32, name: &str, args: &[u32], text: &str) -> (u32, u32) {
        let mut memory = Flat(vec![0; 0x400], thread, 0);
        let wide: Vec<u8> = text.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
        memory.write_bytes(0x100, &wide).unwrap();
        ctx.shared.borrow_mut().last_error = 0;
        let value = match dispatch(ctx, &mut memory, name, args) {
            Some(outcome) => outcome.value,
            None => {
                let wide_args: Vec<u64> = args.iter().map(|&a| a as u64).collect();
                let outcome = crate::win32::ipc::call(ctx, &mut memory, name, &wide_args).expect(name);
                outcome.wide.unwrap_or(outcome.value as u64) as u32
            }
        };
        if name == "DuplicateHandle" {
            return (memory.read_u32(0x200).unwrap(), ctx.shared.borrow().last_error);
        }
        (value, ctx.shared.borrow().last_error)
    }

    /// WaitForSingleObject(handle, 0) by `thread` of `ctx`.
    fn poll(ctx: &ApiContext, thread: u32, handle: u32) -> u32 {
        call_with(ctx, thread, "WaitForSingleObject", &[handle, 0], "").0
    }

    const WAIT_ABANDONED: u32 = 0x80;

    #[test]
    fn a_named_event_is_one_object_for_every_process() {
        // #290: process B opening the name got an event of its own, which
        // A's SetEvent never set.
        let ((a, a_main), (b, b_main, _)) = two_processes(alice());
        let name = "otw-290-ready";
        let (ours, error) = call_with(&a, a_main, "CreateEventW", &[0, 0, 0, 0x100], name);
        assert!(ours != 0 && error == 0);
        let (theirs, error) = call_with(&b, b_main, "CreateEventW", &[0, 1, 1, 0x100], name);
        assert_ne!(theirs, 0);
        assert_eq!(error, ERROR_ALREADY_EXISTS, "the second CreateEvent of the name");
        // (As the first made it: auto-reset, not set.)
        assert_eq!(poll(&b, b_main, theirs), WAIT_TIMEOUT);
        let (opened, _) = call_with(&b, b_main, "OpenEventW", &[0x1F_0003, 0, 0x100], &format!("Local\\{name}"));
        assert_ne!(opened, 0, "Local\\ is the session's namespace, as no prefix");
        call_with(&a, a_main, "SetEvent", &[ours], "");
        assert_eq!(poll(&b, b_main, opened), WAIT_OBJECT_0);
        assert_eq!(poll(&b, b_main, theirs), WAIT_TIMEOUT, "auto-reset: the wait in B took it");
        // A lone thread of A waits for B to set it, and is woken.
        let setter = b.shared.clone();
        let mut memory = alone_with(a_main, std::time::Duration::from_millis(50), move || {
            let b = ApiContext { shared: setter.clone(), ..ApiContext::default() };
            call_with(&b, b_main, "SetEvent", &[theirs], "");
        });
        let start = std::time::Instant::now();
        let outcome = wait(&a, &mut memory, Wait { handles: vec![ours], ..Wait::default() }, INFINITE);
        assert!(matches!(outcome, Outcome::Signaled(0)));
        assert!(start.elapsed() >= std::time::Duration::from_millis(50) && start.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn object_names_are_case_sensitive_with_global_a_namespace_of_its_own() {
        let ((a, a_main), (b, b_main, _)) = two_processes(alice());
        let name = "otw-290-Names";
        let (event, _) = call_with(&a, a_main, "CreateEventW", &[0, 1, 0, 0x100], name);
        assert_ne!(event, 0);
        for other in ["OTW-290-NAMES", "Global\\otw-290-Names"] {
            assert_eq!(call_with(&b, b_main, "OpenEventW", &[0x1F_0003, 0, 0x100], other), (0, 2), "{other}");
        }
        // (The prefix itself in any case.)
        assert_ne!(call_with(&b, b_main, "OpenEventW", &[0x1F_0003, 0, 0x100], &format!("LOCAL\\{name}")).0, 0);
        let (global, error) = call_with(&b, b_main, "CreateEventW", &[0, 1, 0, 0x100], &format!("Global\\{name}"));
        assert!(global != 0 && error == 0, "a new object in the global namespace");
        assert_ne!(call_with(&a, a_main, "OpenEventW", &[0x1F_0003, 0, 0x100], &format!("global\\{name}")).0, 0);
    }

    #[test]
    fn an_app_containers_names_are_in_a_namespace_of_its_own() {
        // #396: a process in an AppContainer (Firefox's media-engine CDM)
        // makes its objects named with no prefix or with `Local\` in its
        // package's directory, not in the session's; its broker reaches
        // them by the full name GetAppContainerNamedObjectPath gives.
        use crate::win32::security::token::AppContainer;
        let ((user, user_main), (_, _, _)) = two_processes(alice());
        let package = crate::win32::security::sid::app_container("fx.sb.cdm.otw-396");
        let lowbox = alice().lowbox(AppContainer { package: package.clone(), capabilities: Vec::new(), lpac: true });
        let ((cdm, cdm_main), (other_cdm, other_main, _)) = two_processes(lowbox);
        let name = "otw-396-ready";
        let (session, _) = call_with(&user, user_main, "CreateEventW", &[0, 1, 0, 0x100], name);
        assert_ne!(session, 0);
        // Not the session's object: a new one, in the AppContainer's.
        for spelled in [name.to_string(), format!("Local\\{name}")] {
            assert_eq!(call_with(&cdm, cdm_main, "OpenEventW", &[0x1F_0003, 0, 0x100], &spelled), (0, 2), "{spelled}");
        }
        let (own, error) = call_with(&cdm, cdm_main, "CreateEventW", &[0, 1, 0, 0x100], &format!("Local\\{name}"));
        assert!(own != 0 && error == 0, "a new object in the AppContainer's namespace");
        // Another process of the same package shares it.
        assert_ne!(call_with(&other_cdm, other_main, "OpenEventW", &[0x1F_0003, 0, 0x100], name).0, 0);
        // The broker, by its full name (the SID in any case).
        let full = format!("AppContainerNamedObjects\\{}\\{name}", package.to_string().to_lowercase());
        let (broker_view, error) = call_with(&user, user_main, "CreateEventW", &[0, 1, 0, 0x100], &full);
        assert!(broker_view != 0 && error == ERROR_ALREADY_EXISTS, "the broker opens the AppContainer's object");
        // Global names stay global for everyone; what the session's
        // process made there grants the AppContainer nothing (#421): the
        // name is found, access is denied.
        let (global, _) = call_with(&user, user_main, "CreateEventW", &[0, 1, 0, 0x100], "Global\\otw-396-global");
        assert_ne!(global, 0);
        assert_eq!(call_with(&cdm, cdm_main, "OpenEventW", &[0x1F_0003, 0, 0x100], "Global\\otw-396-global"), (0, 5));
        assert_eq!(call_with(&cdm, cdm_main, "OpenEventW", &[0x1F_0003, 0, 0x100], "Global\\otw-396-none"), (0, 2));
        // A mutex and a section of the same kind of name, likewise.
        let (mutex, _) = call_with(&cdm, cdm_main, "CreateMutexW", &[0, 0, 0x100], "otw-396-lock");
        assert_ne!(mutex, 0);
        assert_eq!(call_with(&user, user_main, "OpenMutexW", &[0x1F_0001, 0, 0x100], "otw-396-lock"), (0, 2));
    }

    /// `name` (CreateX/OpenX) by `thread` of `ctx` with SECURITY_ATTRIBUTES
    /// at 0x200 whose descriptor's DACL is `aces` (None: no attributes).
    fn call_secured(ctx: &ApiContext, thread: u32, name: &str, args: &[u32], text: &str, aces: Option<&[crate::win32::security::acl::Ace]>) -> (u32, u32) {
        let mut memory = Flat(vec![0; 0x400], thread, 0);
        let wide: Vec<u8> = text.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
        memory.write_bytes(0x100, &wide).unwrap();
        if let Some(aces) = aces {
            let acl = crate::win32::security::acl::build(aces);
            let descriptor = crate::win32::security::descriptor::self_relative(None, None, Some(&acl));
            memory.write_bytes(0x200, &[12, 0, 0, 0, 0x40, 0x02, 0, 0, 0, 0, 0, 0]).unwrap();
            memory.write_bytes(0x240, &descriptor).unwrap();
        }
        ctx.shared.borrow_mut().last_error = 0;
        let value = dispatch(ctx, &mut memory, name, args).expect(name).value;
        (value, ctx.shared.borrow().last_error)
    }

    #[test]
    fn an_app_container_opens_the_sessions_objects_its_package_is_granted() {
        // #421: Windows' second check for an AppContainer's token: an
        // object outside its own directory must grant its package, one of
        // its capabilities or its ALL APPLICATION PACKAGES group the
        // rights asked for, as a broker's SECURITY_ATTRIBUTES or
        // SetSecurityInfo do, or as its own package's process made it.
        // #449: and its user and groups too (the first pass), and its
        // `Global\` names are its directory's own Global, shadowing the
        // global one for opening.
        use crate::win32::security::{acl::{Ace, ACCESS_ALLOWED}, token::AppContainer};
        let ((broker, broker_main), (_, _, _)) = two_processes(alice());
        let package = crate::win32::security::sid::app_container("fx.sb.cdm.otw-421");
        let lowbox = alice().lowbox(AppContainer { package: package.clone(), capabilities: Vec::new(), lpac: true });
        let ((cdm, cdm_main), (other_cdm, other_main, _)) = two_processes(lowbox);
        let stranger = alice().lowbox(AppContainer { package: crate::win32::security::sid::app_container("otw-421-stranger"), capabilities: Vec::new(), lpac: true });
        let ((stranger, stranger_main), _) = two_processes(stranger);
        // Everyone, and SYNCHRONIZE | EVENT_MODIFY_STATE for the package.
        let everyone_sid = crate::win32::security::Sid::parse(crate::win32::security::sid::EVERYONE).unwrap();
        let granted = [Ace::new(ACCESS_ALLOWED, 0, 0x1000_0000, everyone_sid.clone()), Ace::new(ACCESS_ALLOWED, 0, 0x10_0002, package.clone())];
        let (event, error) = call_secured(&broker, broker_main, "CreateEventW", &[0x200, 1, 0, 0x100], "Global\\otw-421-ready", Some(&granted));
        assert!(event != 0 && error == 0);
        assert_ne!(call_secured(&cdm, cdm_main, "OpenEventW", &[0x10_0002, 0, 0x100], "Global\\otw-421-ready", None).0, 0);
        assert_eq!(call_secured(&cdm, cdm_main, "OpenEventW", &[0x1F_0003, 0, 0x100], "Global\\otw-421-ready", None), (0, 5), "EVENT_ALL_ACCESS");
        assert_eq!(call_secured(&stranger, stranger_main, "OpenEventW", &[0x10_0000, 0, 0x100], "Global\\otw-421-ready", None), (0, 5), "another package");
        // CreateEvent makes one in its own Global, beside the global one.
        let (own_ready, error) = call_secured(&cdm, cdm_main, "CreateEventW", &[0, 1, 0, 0x100], "Global\\otw-421-ready", None);
        assert!(own_ready != 0 && error == 0, "a new one");
        assert_ne!(call_secured(&cdm, cdm_main, "OpenEventW", &[0x1F_0003, 0, 0x100], "Global\\otw-421-ready", None).0, 0, "its own, first");
        // A grant to the package alone fails the first pass.
        let package_only = [Ace::new(ACCESS_ALLOWED, 0, 0x10_0002, package.clone())];
        assert_ne!(call_secured(&broker, broker_main, "CreateEventW", &[0x200, 1, 0, 0x100], "Global\\otw-421-package", Some(&package_only)).0, 0);
        assert_eq!(call_secured(&stranger, stranger_main, "OpenEventW", &[0x10_0000, 0, 0x100], "Global\\otw-421-package", None), (0, 5));
        assert_eq!(call_secured(&other_cdm, other_main, "OpenEventW", &[0x10_0000, 0, 0x100], "Global\\otw-421-package", None), (0, 5), "no grant to its user");
        // GENERIC_ALL for ALL RESTRICTED APPLICATION PACKAGES: every LPAC.
        let everyone = [
            Ace::new(ACCESS_ALLOWED, 0, 0x1000_0000, everyone_sid.clone()),
            Ace::new(ACCESS_ALLOWED, 0, 0x1000_0000, crate::win32::security::Sid::parse(crate::win32::security::sid::ALL_RESTRICTED_APP_PACKAGES).unwrap()),
        ];
        let (mutex, _) = call_secured(&broker, broker_main, "CreateMutexW", &[0x200, 0, 0x100], "Global\\otw-421-lock", Some(&everyone));
        assert_ne!(mutex, 0);
        assert_ne!(call_secured(&stranger, stranger_main, "OpenMutexW", &[0x1F_0001, 0, 0x100], "Global\\otw-421-lock", None).0, 0);
        // What a process of the package makes in its Global is its
        // package's: another package's process does not find it.
        let (own, _) = call_secured(&cdm, cdm_main, "CreateSemaphoreW", &[0, 1, 1, 0x100], "Global\\otw-421-own", None);
        assert_ne!(own, 0);
        assert_ne!(call_secured(&other_cdm, other_main, "OpenSemaphoreW", &[0x1F_0003, 0, 0x100], "Global\\otw-421-own", None).0, 0);
        assert_eq!(call_secured(&stranger, stranger_main, "OpenSemaphoreW", &[0x10_0000, 0, 0x100], "Global\\otw-421-own", None), (0, 2));
        // A grant given afterwards, on the handle (SetSecurityInfo).
        let (later, _) = call_with(&broker, broker_main, "CreateEventW", &[0, 1, 0, 0x100], "Global\\otw-421-later");
        assert_eq!(call_secured(&cdm, cdm_main, "OpenEventW", &[0x10_0000, 0, 0x100], "Global\\otw-421-later", None), (0, 5));
        let mut memory = Flat(vec![0; 0x400], broker_main, 0);
        memory.write_bytes(0x300, &crate::win32::security::acl::build(&[Ace::new(ACCESS_ALLOWED, 0, 0x10_0000, everyone_sid.clone()), Ace::new(ACCESS_ALLOWED, 0, 0x10_0000, package.clone())])).unwrap();
        // (handle, SE_KERNEL_OBJECT, DACL_SECURITY_INFORMATION, .., DACL, ..)
        let set = crate::win32::security::api::dispatch(&broker, &mut memory, "SetSecurityInfo", &[later, 6, 4, 0, 0, 0x300, 0]).unwrap().value;
        assert_eq!(set, 0, "ERROR_SUCCESS");
        assert_ne!(call_secured(&cdm, cdm_main, "OpenEventW", &[0x10_0000, 0, 0x100], "Global\\otw-421-later", None).0, 0);
    }

    /// Alice, an administrator, elevated or not (the two halves of her
    /// split token).
    fn admin_alice(elevated: bool) -> crate::win32::security::Token {
        use crate::win32::security::{Sid, Token};
        Token::user("Alice", Sid::parse("S-1-5-21-7-8-9-1000").unwrap(), true, "C:\\Users\\Alice", elevated)
    }

    /// `name` by `thread` of `ctx` with SECURITY_ATTRIBUTES at 0x200 whose
    /// descriptor (at 0x240, self-relative) has the DACL `dacl` (None: no
    /// DACL present) and a SACL with the mandatory label `label` (RID,
    /// policy), if any. CreateFileMapping goes to `ipc`.
    fn call_labelled(ctx: &ApiContext, thread: u32, name: &str, args: &[u32], text: &str, dacl: Option<&[crate::win32::security::acl::Ace]>, label: Option<(u32, u32)>) -> (u32, u32) {
        use crate::win32::security::{acl, Sid};
        let mut memory = Flat(vec![0; 0x400], thread, 0);
        let wide: Vec<u8> = text.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
        memory.write_bytes(0x100, &wide).unwrap();
        let mut control: u16 = 0x8000; // SE_SELF_RELATIVE
        let mut body = Vec::new();
        let (mut sacl_at, mut dacl_at) = (0u32, 0u32);
        if let Some((rid, policy)) = label {
            control |= 0x10; // SE_SACL_PRESENT
            let mut ace_body = policy.to_le_bytes().to_vec();
            ace_body.extend_from_slice(&Sid::new(16, &[rid]).to_bytes());
            let ace = acl::Ace { kind: 0x11, flags: 0, mask: 0, sid: None, body: ace_body };
            sacl_at = 20 + body.len() as u32;
            body.extend_from_slice(&acl::build(&[ace]));
        }
        if let Some(aces) = dacl {
            control |= 0x4; // SE_DACL_PRESENT
            dacl_at = 20 + body.len() as u32;
            body.extend_from_slice(&acl::build(aces));
        }
        let mut descriptor = vec![1, 0];
        descriptor.extend_from_slice(&control.to_le_bytes());
        for offset in [0u32, 0, sacl_at, dacl_at] {
            descriptor.extend_from_slice(&offset.to_le_bytes());
        }
        descriptor.extend_from_slice(&body);
        memory.write_bytes(0x200, &[12, 0, 0, 0, 0x40, 0x02, 0, 0, 0, 0, 0, 0]).unwrap();
        memory.write_bytes(0x240, &descriptor).unwrap();
        ctx.shared.borrow_mut().last_error = 0;
        let value = match dispatch(ctx, &mut memory, name, args) {
            Some(outcome) => outcome.value,
            None => {
                let wide_args: Vec<u64> = args.iter().map(|&a| a as u64).collect();
                let outcome = crate::win32::ipc::call(ctx, &mut memory, name, &wide_args).expect(name);
                outcome.wide.unwrap_or(outcome.value as u64) as u32
            }
        };
        (value, ctx.shared.borrow().last_error)
    }

    // CreateFileMappingW(INVALID_HANDLE_VALUE, attributes, PAGE_READWRITE, 0, 4096, name).
    const PAGEFILE: u32 = u32::MAX;

    #[test]
    fn the_users_unelevated_processes_open_what_the_elevated_ones_made_in_the_session() {
        // #438, as real Windows does it (scripts/windows-oracle/namedsec.c):
        // what is made with no descriptor in the session's namespace takes
        // what its BaseNamedObjects directory hands down, SYSTEM, the
        // creator's owner and the session's logon SID, all access. A UAC
        // split token's two halves share the logon session: the
        // unelevated copy opens and "creates" the elevated copy's objects
        // fully (NotepadNext's SingleApplication hands its file over).
        let ((high, high_main), _) = two_processes(admin_alice(true));
        let ((medium, medium_main), _) = two_processes(admin_alice(false));
        for (create, open, all, name) in [
            ("CreateEventW", "OpenEventW", 0x1F_0003, "otw-438-event"),
            ("CreateMutexW", "OpenMutexW", 0x1F_0001, "otw-438-mutex"),
            ("CreateSemaphoreW", "OpenSemaphoreW", 0x1F_0003, "otw-438-semaphore"),
        ] {
            let args: &[u32] = match create {
                "CreateEventW" => &[0, 1, 0, 0x100],
                "CreateMutexW" => &[0, 0, 0x100],
                _ => &[0, 0, 1, 0x100],
            };
            let (made, error) = call_with(&high, high_main, create, args, name);
            assert!(made != 0 && error == 0, "{name}");
            assert_ne!(call_with(&medium, medium_main, open, &[all, 0, 0x100], name).0, 0, "{name}: all access");
            let (again, error) = call_with(&medium, medium_main, create, args, name);
            assert!(again != 0 && error == ERROR_ALREADY_EXISTS, "{name}: Create opens it");
        }
        let (section, error) = call_with(&high, high_main, "CreateFileMappingW", &[PAGEFILE, 0, 4, 0, 4096, 0x100], "otw-438-section");
        assert!(section != 0 && error == 0);
        assert_ne!(call_with(&medium, medium_main, "OpenFileMappingW", &[0xF_001F, 0, 0x100], "otw-438-section").0, 0, "FILE_MAP_ALL_ACCESS");
        let (again, error) = call_with(&medium, medium_main, "CreateFileMappingW", &[PAGEFILE, 0, 4, 0, 4096, 0x100], "otw-438-section");
        assert!(again != 0 && error == ERROR_ALREADY_EXISTS);
        // An administrator elevated over the shoulder (another account, a
        // logon of its own) does not hold the session's logon SID: what the
        // user made is closed to it; what it made is open to the user.
        let mut other = crate::win32::security::Token::user("Admin", crate::win32::security::Sid::parse("S-1-5-21-7-8-9-500").unwrap(), true, "C:\\Users\\Admin", true);
        other.separate_logon = true;
        let ((other, other_main), _) = two_processes(other);
        let ((user, user_main), _) = two_processes(alice());
        assert_ne!(call_with(&user, user_main, "CreateEventW", &[0, 1, 0, 0x100], "otw-438-users").0, 0);
        assert_eq!(call_with(&other, other_main, "OpenEventW", &[0x10_0000, 0, 0x100], "otw-438-users"), (0, 5));
        assert_eq!(call_with(&other, other_main, "CreateEventW", &[0, 1, 0, 0x100], "otw-438-users"), (0, 5));
        assert_ne!(call_with(&other, other_main, "CreateEventW", &[0, 1, 0, 0x100], "otw-438-admins").0, 0);
        assert_ne!(call_with(&user, user_main, "OpenEventW", &[0x1F_0003, 0, 0x100], "otw-438-admins").0, 0);
    }

    /// The tokens Chromium's sandbox (Firefox's) makes from `user`'s:
    /// USER_LIMITED (every group but Users, Everyone, Interactive and the
    /// logon SID deny-only; Users, Everyone, RESTRICTED and, if
    /// `logon`, the logon SID TokenLogonSid gives restricting) at Low,
    /// USER_LOCKDOWN (all deny-only, the NULL SID restricting) at Low,
    /// and USER_RESTRICTED_SAME_ACCESS (all its SIDs restricting) at Low.
    fn sandbox_tokens(user: &crate::win32::security::Token, logon: bool) -> [crate::win32::security::Token; 3] {
        use crate::win32::security::{sid, token, Sid};
        let parse = |text: &str| Sid::parse(text).unwrap();
        let logon_sid = user.logon_sid();
        let groups: Vec<Sid> = user.groups().into_iter().map(|(sid, _)| sid).filter(|sid| sid.authority != 16).collect();
        let keep = [parse(sid::USERS), parse(sid::EVERYONE), parse(sid::INTERACTIVE), logon_sid.clone()];
        let deny: Vec<Sid> = groups.iter().filter(|sid| !keep.contains(sid)).cloned().collect();
        let mut restricting = vec![parse(sid::USERS), parse(sid::EVERYONE), parse(sid::RESTRICTED)];
        if logon {
            restricting.push(logon_sid.clone());
        }
        let mut limited = user.restricted(&deny, true, &restricting);
        assert!(limited.set_integrity(token::LOW));
        let mut all_denied: Vec<Sid> = groups.iter().filter(|sid| **sid != logon_sid).cloned().collect();
        all_denied.push(user.user.sid.clone());
        let mut lockdown = user.restricted(&all_denied, true, &[parse(sid::NULL)]);
        assert!(lockdown.set_integrity(token::LOW));
        let mut everything = groups.clone();
        everything.push(user.user.sid.clone());
        let mut same = user.restricted(&[], false, &everything);
        assert!(same.set_integrity(token::LOW));
        [limited, lockdown, same]
    }

    #[test]
    fn a_sandboxs_tokens_are_held_to_named_objects_and_their_implicit_medium_label() {
        // #441, as the windows-latest runner showed (namedsec.c): a
        // restricted token is checked a second time with its restricting
        // SIDs; the session's objects grant the logon SID, which Chromium
        // adds to them from TokenLogonSid. Below Medium, no writing to an
        // object with no label (Medium); a Low process's objects are Low.
        let user = alice();
        let ((parent, parent_main), _) = two_processes(user.clone());
        assert_ne!(call_with(&parent, parent_main, "CreateEventW", &[0, 1, 0, 0x100], "otw-441-parents").0, 0);
        let [limited, lockdown, same] = sandbox_tokens(&user, true);
        let ((child, child_main), (sibling, sibling_main, _)) = two_processes(limited);
        assert_ne!(call_with(&child, child_main, "OpenEventW", &[0x10_0000, 0, 0x100], "otw-441-parents").0, 0, "SYNCHRONIZE");
        assert_eq!(call_with(&child, child_main, "OpenEventW", &[0x2, 0, 0x100], "otw-441-parents"), (0, 5), "EVENT_MODIFY_STATE: no write up");
        assert_eq!(call_with(&child, child_main, "CreateEventW", &[0, 1, 0, 0x100], "otw-441-parents"), (0, 5), "all access");
        // What it makes is Low: its sibling (Low too) sets it, the parent too.
        assert_ne!(call_with(&child, child_main, "CreateEventW", &[0, 1, 0, 0x100], "otw-441-childs").0, 0);
        assert_ne!(call_with(&sibling, sibling_main, "OpenEventW", &[0x1F_0003, 0, 0x100], "otw-441-childs").0, 0);
        assert_ne!(call_with(&parent, parent_main, "OpenEventW", &[0x1F_0003, 0, 0x100], "otw-441-childs").0, 0);
        // Without the logon SID among its restricting SIDs: nothing of the
        // session's, and it makes nothing there (it may in Global\).
        let [no_logon, ..] = sandbox_tokens(&user, false);
        let ((blind, blind_main), _) = two_processes(no_logon);
        assert_eq!(call_with(&blind, blind_main, "OpenEventW", &[0x10_0000, 0, 0x100], "otw-441-parents"), (0, 5));
        assert_eq!(call_with(&blind, blind_main, "CreateEventW", &[0, 1, 0, 0x100], "otw-441-blind"), (0, 5));
        assert_ne!(call_with(&blind, blind_main, "CreateEventW", &[0, 1, 0, 0x100], "Global\\otw-441-blind").0, 0);
        // A lockdown token: nothing anywhere, unless its thread runs on
        // the sandbox's initial token (impersonating it) for now.
        let ((locked, locked_main), _) = two_processes(lockdown);
        assert_eq!(call_with(&locked, locked_main, "OpenEventW", &[0x10_0000, 0, 0x100], "otw-441-parents"), (0, 5));
        assert_eq!(call_with(&locked, locked_main, "CreateEventW", &[0, 1, 0, 0x100], "Global\\otw-441-locked"), (0, 5));
        assert_eq!(call_with(&locked, locked_main, "CreateFileMappingW", &[PAGEFILE, 0, 4, 0, 4096, 0x100], "otw-441-locked"), (0, 5));
        let pid = locked.shared.borrow().pid;
        locked.shared.borrow_mut().current_thread = locked_main;
        crate::win32::security::handles::set_thread_token(pid, locked_main, Some(same));
        assert_ne!(call_with(&locked, locked_main, "OpenEventW", &[0x10_0000, 0, 0x100], "otw-441-parents").0, 0, "the initial token");
        crate::win32::security::handles::set_thread_token(pid, locked_main, None);
        assert_eq!(call_with(&locked, locked_main, "OpenEventW", &[0x10_0000, 0, 0x100], "otw-441-parents"), (0, 5), "lowered");
    }

    #[test]
    fn a_pipe_made_with_no_descriptor_lets_others_only_read() {
        // #442, as the windows-latest runner showed (namedsec.c): a named
        // pipe made with no descriptor grants SYSTEM, Administrators and
        // its creator's owner all access, Everyone and ANONYMOUS LOGON
        // reading. An unelevated client of an elevated server may open it
        // for reading only, and may not make another instance of it; a
        // descriptor the server gives (Qt's QLocalServer::WorldAccessOption)
        // is what holds instead. A Low process's pipe is Low.
        use crate::win32::security::acl::{Ace, ACCESS_ALLOWED};
        use crate::win32::security::Sid;
        const FAILED: u32 = u32::MAX;
        let ((high, high_main), _) = two_processes(admin_alice(true));
        let ((medium, medium_main), _) = two_processes(admin_alice(false));
        let pipe = "\\\\.\\pipe\\otw-442-elevated";
        // CreateNamedPipeW(name, PIPE_ACCESS_DUPLEX, byte, unlimited, ...).
        let make = [0x100, 3, 0, 255, 4096, 4096, 0, 0];
        let open = |access: u32| [0x100, access, 0, 0, 3, 0, 0];
        for _ in 0..3 {
            assert_ne!(call_with(&high, high_main, "CreateNamedPipeW", &make, pipe).0, FAILED);
        }
        assert_eq!(call_with(&medium, medium_main, "CreateFileW", &open(0xC000_0000), pipe), (FAILED, 5), "GENERIC_READ|GENERIC_WRITE");
        assert_eq!(call_with(&medium, medium_main, "CreateFileW", &open(0x4000_0000), pipe), (FAILED, 5), "GENERIC_WRITE");
        assert_eq!(call_with(&medium, medium_main, "CreateFileW", &open(0x3), pipe), (FAILED, 5), "FILE_READ_DATA|FILE_WRITE_DATA");
        assert_ne!(call_with(&medium, medium_main, "CreateFileW", &open(0x8000_0000), pipe).0, FAILED, "GENERIC_READ");
        assert_eq!(call_with(&medium, medium_main, "CreateNamedPipeW", &make, pipe), (FAILED, 5), "another instance");
        assert_ne!(call_with(&high, high_main, "CreateFileW", &open(0xC000_0000), pipe).0, FAILED);
        // The unelevated side's pipe: the elevated side (an administrator)
        // opens it fully.
        assert_ne!(call_with(&medium, medium_main, "CreateNamedPipeW", &make, "\\\\.\\pipe\\otw-442-unelevated").0, FAILED);
        assert_ne!(call_with(&high, high_main, "CreateFileW", &open(0xC000_0000), "\\\\.\\pipe\\otw-442-unelevated").0, FAILED);
        // A descriptor for Everyone: the unelevated side writes too.
        let everyone = [Ace::new(ACCESS_ALLOWED, 0, 0x1000_0000, Sid::parse("S-1-1-0").unwrap())];
        let world = "\\\\.\\pipe\\otw-442-world";
        let made = call_labelled(&high, high_main, "CreateNamedPipeW", &[0x100, 3, 0, 255, 4096, 4096, 0, 0x200], world, Some(&everyone), None);
        assert_ne!(made.0, FAILED);
        assert_ne!(call_with(&medium, medium_main, "CreateFileW", &open(0xC000_0000), world).0, FAILED);
        // A Low process: it reads the world's pipe, writes it not (no
        // label: Medium); its own pipe is Low, so another Low one writes.
        let mut low = alice();
        assert!(low.set_integrity(crate::win32::security::token::LOW));
        let ((low, low_main), (other_low, other_low_main, _)) = two_processes(low);
        assert_ne!(call_with(&high, high_main, "CreateNamedPipeW", &make, world).0, FAILED);
        assert_eq!(call_with(&low, low_main, "CreateFileW", &open(0xC000_0000), world), (FAILED, 5));
        assert_ne!(call_with(&low, low_main, "CreateFileW", &open(0x8000_0000), world).0, FAILED);
        assert_ne!(call_with(&low, low_main, "CreateNamedPipeW", &make, "\\\\.\\pipe\\otw-442-low").0, FAILED);
        assert_ne!(call_with(&other_low, other_low_main, "CreateFileW", &open(0xC000_0000), "\\\\.\\pipe\\otw-442-low").0, FAILED);
        // A sandbox's lockdown token makes no pipe.
        let [_, lockdown, _] = sandbox_tokens(&alice(), true);
        let ((locked, locked_main), _) = two_processes(lockdown);
        assert_eq!(call_with(&locked, locked_main, "CreateNamedPipeW", &make, "\\\\.\\pipe\\otw-442-locked"), (FAILED, 5));
    }

    #[test]
    fn an_app_container_meets_pipes_as_windows_holds_it() {
        // #447, as the windows-latest runner showed (namedsec.c
        // `appcontainer`): an AppContainer process opens a pipe only when
        // its DACL grants its user or groups and also its package, a
        // capability of its or ALL APPLICATION PACKAGES (an LPAC one: ALL
        // RESTRICTED APPLICATION PACKAGES); a pipe made with no descriptor
        // grants none of them. It makes no pipe of a new plain name; its
        // `LOCAL\` names are in its own directory, which others name in
        // full (`\\.\pipe\Sessions\<n>\AppContainerNamedObjects\<SID>\`).
        use crate::win32::security::acl::{Ace, ACCESS_ALLOWED};
        use crate::win32::security::{sid, token::AppContainer, Sid};
        const FAILED: u32 = u32::MAX;
        let ((broker, broker_main), _) = two_processes(admin_alice(false));
        let package = sid::app_container("fx.sb.cdm.otw-447");
        let boxed = |lpac: bool| admin_alice(false).lowbox(AppContainer { package: package.clone(), capabilities: Vec::new(), lpac });
        let ((cdm, cdm_main), (other_cdm, other_main, _)) = two_processes(boxed(false));
        let ((lpac, lpac_main), _) = two_processes(boxed(true));
        let make = [0x100, 3, 0, 255, 4096, 4096, 0, 0];
        let open = |access: u32| [0x100, access, 0, 0, 3, 0, 0];
        // The broker's pipe with no descriptor: refused, even for reading.
        let plain = "\\\\.\\pipe\\otw-447-broker";
        for _ in 0..2 {
            assert_ne!(call_with(&broker, broker_main, "CreateNamedPipeW", &make, plain).0, FAILED);
        }
        assert_eq!(call_with(&cdm, cdm_main, "CreateFileW", &open(0x8000_0000), plain), (FAILED, 5));
        assert_eq!(call_with(&cdm, cdm_main, "CreateNamedPipeW", &make, plain), (FAILED, 5), "another instance");
        // One for Everyone and ALL APPLICATION PACKAGES, with no label:
        // read and written (an unlabelled pipe is not Medium to it); the
        // LPAC one is not of that group.
        let everyone = Sid::parse(sid::EVERYONE).unwrap();
        let granted = [Ace::new(ACCESS_ALLOWED, 0, 0x1000_0000, everyone.clone()), Ace::new(ACCESS_ALLOWED, 0, 0x1000_0000, Sid::parse(sid::ALL_APP_PACKAGES).unwrap())];
        let shared = "\\\\.\\pipe\\otw-447-shared";
        for _ in 0..3 {
            assert_ne!(call_labelled(&broker, broker_main, "CreateNamedPipeW", &[0x100, 3, 0, 255, 4096, 4096, 0, 0x200], shared, Some(&granted), None).0, FAILED);
        }
        assert_ne!(call_with(&cdm, cdm_main, "CreateFileW", &open(0xC000_0000), shared).0, FAILED);
        assert_eq!(call_with(&lpac, lpac_main, "CreateFileW", &open(0x8000_0000), shared), (FAILED, 5));
        // A NULL DACL grants it nothing.
        let null = "\\\\.\\pipe\\otw-447-null";
        assert_ne!(call_labelled(&broker, broker_main, "CreateNamedPipeW", &[0x100, 3, 0, 255, 4096, 4096, 0, 0x200], null, None, Some((0x1000, 1))).0, FAILED);
        assert_eq!(call_with(&cdm, cdm_main, "CreateFileW", &open(0x8000_0000), null), (FAILED, 5));
        // Its own pipes: not of a new plain name; `LOCAL\` in its
        // directory, open to it and to another process of its package.
        assert_eq!(call_with(&cdm, cdm_main, "CreateNamedPipeW", &make, "\\\\.\\pipe\\otw-447-mine"), (FAILED, 5));
        let local = "\\\\.\\pipe\\LOCAL\\otw-447-mine";
        for _ in 0..4 {
            assert_ne!(call_with(&cdm, cdm_main, "CreateNamedPipeW", &make, local).0, FAILED);
        }
        assert_ne!(call_with(&cdm, cdm_main, "CreateFileW", &open(0xC000_0000), local).0, FAILED);
        assert_ne!(call_with(&other_cdm, other_main, "CreateFileW", &open(0xC000_0000), local).0, FAILED);
        // The broker: `LOCAL\` is part of its name (not found); the full
        // name finds it, and it is the owner.
        assert_eq!(call_with(&broker, broker_main, "CreateFileW", &open(0xC000_0000), local), (FAILED, 2));
        assert_eq!(call_with(&broker, broker_main, "CreateFileW", &open(0xC000_0000), "\\\\.\\pipe\\otw-447-mine"), (FAILED, 2));
        let full = format!("\\\\.\\pipe\\Sessions\\1\\AppContainerNamedObjects\\{package}\\otw-447-mine");
        assert_ne!(call_with(&broker, broker_main, "CreateFileW", &open(0xC000_0000), &full).0, FAILED);
    }

    #[test]
    fn in_global_an_elevated_processs_objects_let_the_unelevated_ones_only_read_and_wait() {
        // #438: `\BaseNamedObjects` hands nothing down, so an object made
        // there with no descriptor takes the creator's default DACL: an
        // elevated administrator's grants Administrators and SYSTEM all,
        // the logon SID GENERIC_READ|GENERIC_EXECUTE. The unelevated half
        // holds Administrators deny-only: it may wait and query, not set,
        // and CreateX (all access) is refused (ERROR_ACCESS_DENIED).
        let ((high, high_main), _) = two_processes(admin_alice(true));
        let ((medium, medium_main), _) = two_processes(admin_alice(false));
        assert_ne!(call_with(&high, high_main, "CreateEventW", &[0, 1, 0, 0x100], "Global\\otw-438-event").0, 0);
        assert_ne!(call_with(&medium, medium_main, "OpenEventW", &[0x10_0000, 0, 0x100], "Global\\otw-438-event").0, 0, "SYNCHRONIZE");
        assert_ne!(call_with(&medium, medium_main, "OpenEventW", &[0x8000_0000, 0, 0x100], "Global\\otw-438-event").0, 0, "GENERIC_READ");
        assert_eq!(call_with(&medium, medium_main, "OpenEventW", &[0x2, 0, 0x100], "Global\\otw-438-event"), (0, 5), "EVENT_MODIFY_STATE");
        assert_eq!(call_with(&medium, medium_main, "OpenEventW", &[0x1F_0003, 0, 0x100], "Global\\otw-438-event"), (0, 5));
        assert_eq!(call_with(&medium, medium_main, "CreateEventW", &[0, 1, 0, 0x100], "Global\\otw-438-event"), (0, 5));
        // A mutex's MUTEX_MODIFY_STATE is its query bit: granted.
        assert_ne!(call_with(&high, high_main, "CreateMutexW", &[0, 0, 0x100], "Global\\otw-438-mutex").0, 0);
        assert_ne!(call_with(&medium, medium_main, "OpenMutexW", &[0x10_0001, 0, 0x100], "Global\\otw-438-mutex").0, 0);
        assert_eq!(call_with(&medium, medium_main, "OpenMutexW", &[0x1F_0001, 0, 0x100], "Global\\otw-438-mutex"), (0, 5));
        // What the unelevated half made there grants its user: the elevated
        // half, the same user, opens it fully.
        assert_ne!(call_with(&medium, medium_main, "CreateSemaphoreW", &[0, 0, 1, 0x100], "Global\\otw-438-semaphore").0, 0);
        assert_ne!(call_with(&high, high_main, "OpenSemaphoreW", &[0x1F_0003, 0, 0x100], "Global\\otw-438-semaphore").0, 0);
        // Sections: making one in Global\ takes SeCreateGlobalPrivilege,
        // which the unelevated half lacks; the elevated one's may be mapped
        // for reading only.
        assert_eq!(call_with(&medium, medium_main, "CreateFileMappingW", &[PAGEFILE, 0, 4, 0, 4096, 0x100], "Global\\otw-438-mine"), (0, 5));
        assert_ne!(call_with(&high, high_main, "CreateFileMappingW", &[PAGEFILE, 0, 4, 0, 4096, 0x100], "Global\\otw-438-section").0, 0);
        assert_ne!(call_with(&medium, medium_main, "OpenFileMappingW", &[0x4, 0, 0x100], "Global\\otw-438-section").0, 0, "FILE_MAP_READ");
        assert_eq!(call_with(&medium, medium_main, "OpenFileMappingW", &[0x2, 0, 0x100], "Global\\otw-438-section"), (0, 5), "FILE_MAP_WRITE");
        assert_eq!(call_with(&medium, medium_main, "CreateFileMappingW", &[PAGEFILE, 0, 4, 0, 4096, 0x100], "Global\\otw-438-section"), (0, 5));
    }

    #[test]
    fn a_descriptor_given_at_creation_decides_and_its_label_takes_writing_up() {
        // #438: an explicit DACL is the object's, for every opener; a
        // descriptor with a label and no DACL keeps the default DACL; a
        // High label with no-write-up lets a Medium process wait, not
        // modify (no-read-up: not map for reading either).
        use crate::win32::security::{acl::{Ace, ACCESS_ALLOWED}, Sid};
        let ((high, high_main), _) = two_processes(admin_alice(true));
        let ((medium, medium_main), _) = two_processes(admin_alice(false));
        let everyone = [Ace::new(ACCESS_ALLOWED, 0, 0x1000_0000, Sid::parse("S-1-1-0").unwrap())];
        let made = |name: &str, dacl: Option<&[Ace]>, label: Option<(u32, u32)>| {
            let (handle, error) = call_labelled(&high, high_main, "CreateEventW", &[0x200, 1, 0, 0x100], name, dacl, label);
            assert!(handle != 0 && error == 0, "{name}");
        };
        made("Global\\otw-438-everyone", Some(&everyone), None);
        assert_ne!(call_with(&medium, medium_main, "OpenEventW", &[0x1F_0003, 0, 0x100], "Global\\otw-438-everyone").0, 0);
        made("Global\\otw-438-high", Some(&everyone), Some((0x3000, 1)));
        assert_ne!(call_with(&medium, medium_main, "OpenEventW", &[0x10_0000, 0, 0x100], "Global\\otw-438-high").0, 0, "SYNCHRONIZE");
        assert_eq!(call_with(&medium, medium_main, "OpenEventW", &[0x2, 0, 0x100], "Global\\otw-438-high"), (0, 5), "no write up");
        assert_ne!(call_with(&high, high_main, "OpenEventW", &[0x1F_0003, 0, 0x100], "Global\\otw-438-high").0, 0, "not above the elevated one");
        // A label only: the default DACL stays (the session's: open).
        made("otw-438-label-only", None, Some((0x1000, 1)));
        assert_ne!(call_with(&medium, medium_main, "OpenEventW", &[0x1F_0003, 0, 0x100], "otw-438-label-only").0, 0);
        // A DACL granting SYSTEM only: closed to both halves.
        made("otw-438-system", Some(&[Ace::new(ACCESS_ALLOWED, 0, 0x1000_0000, Sid::parse("S-1-5-18").unwrap())]), None);
        assert_eq!(call_with(&medium, medium_main, "OpenEventW", &[0x10_0000, 0, 0x100], "otw-438-system"), (0, 5));
        assert_eq!(call_with(&high, high_main, "OpenEventW", &[0x10_0000, 0, 0x100], "otw-438-system"), (0, 5));
        // A descriptor with no DACL present: the default, not a NULL DACL
        // (in Global\, the medium half may only wait).
        let (bare, _) = call_labelled(&high, high_main, "CreateMutexW", &[0x200, 0, 0x100], "Global\\otw-438-bare", None, None);
        assert_ne!(bare, 0);
        assert_eq!(call_with(&medium, medium_main, "OpenMutexW", &[0x1F_0001, 0, 0x100], "Global\\otw-438-bare"), (0, 5));
        // No-read-up on a section: FILE_MAP_READ refused.
        let (section, _) = call_labelled(&high, high_main, "CreateFileMappingW", &[PAGEFILE, 0x200, 4, 0, 4096, 0x100], "otw-438-nr", Some(&everyone), Some((0x3000, 3)));
        assert_ne!(section, 0);
        assert_eq!(call_with(&medium, medium_main, "OpenFileMappingW", &[0x4, 0, 0x100], "otw-438-nr"), (0, 5));
        assert_ne!(call_with(&high, high_main, "OpenFileMappingW", &[0x4, 0, 0x100], "otw-438-nr").0, 0);
    }

    #[test]
    fn a_name_another_kind_of_object_has_gives_invalid_handle() {
        let ((a, a_main), (b, b_main, _)) = two_processes(alice());
        let name = "otw-290-kinds";
        assert_ne!(call_with(&a, a_main, "CreateEventW", &[0, 1, 0, 0x100], name).0, 0);
        assert_eq!(call_with(&b, b_main, "CreateMutexW", &[0, 0, 0x100], name), (0, 6));
        assert_eq!(call_with(&b, b_main, "CreateSemaphoreW", &[0, 1, 1, 0x100], name), (0, 6));
        assert_eq!(call_with(&b, b_main, "OpenMutexW", &[0x1F_0001, 0, 0x100], name), (0, 6));
        assert_eq!(call_with(&b, b_main, "OpenSemaphoreW", &[0x1F_0003, 0, 0x100], name), (0, 6));
        assert_eq!(call_with(&b, b_main, "OpenEventW", &[0x1F_0003, 0, 0x100], "otw-290-nothing"), (0, 2));
    }

    #[test]
    fn a_named_mutex_guards_a_single_instance_across_processes() {
        // "Is the program already running?": the second instance's
        // CreateMutex of the name says it exists, and does not own it.
        let ((a, a_main), (b, b_main, _)) = two_processes(alice());
        let name = "otw-290-single-instance";
        let (first, error) = call_with(&a, a_main, "CreateMutexW", &[0, 1, 0x100], name);
        assert!(first != 0 && error == 0);
        let (second, error) = call_with(&b, b_main, "CreateMutexW", &[0, 1, 0x100], name);
        assert!(second != 0 && error == ERROR_ALREADY_EXISTS);
        assert_eq!(poll(&b, b_main, second), WAIT_TIMEOUT, "A owns it");
        assert_eq!(call_with(&b, b_main, "ReleaseMutex", &[second], ""), (0, 288), "not B's to release");
        assert_eq!(poll(&a, a_main, first), WAIT_OBJECT_0, "A takes it again (recursively)");
        call_with(&a, a_main, "ReleaseMutex", &[first], "");
        assert_eq!(poll(&b, b_main, second), WAIT_TIMEOUT, "A still holds it once");
        call_with(&a, a_main, "ReleaseMutex", &[first], "");
        assert_eq!(poll(&b, b_main, second), WAIT_OBJECT_0, "free: now B's");
        assert_eq!(poll(&a, a_main, first), WAIT_TIMEOUT);
        assert_eq!(call_with(&b, b_main, "ReleaseMutex", &[second], "").0, 1);
        // It lives while a process has a handle to it; then the name is
        // free, and the next instance is the first again.
        let (third, _) = call_with(&b, b_main, "OpenMutexW", &[0x1F_0001, 0, 0x100], name);
        assert_ne!(third, 0);
        for (ctx, thread, handle) in [(&a, a_main, first), (&b, b_main, second)] {
            call_with(ctx, thread, "CloseHandle", &[handle], "");
        }
        assert_eq!(call_with(&a, a_main, "CreateMutexW", &[0, 1, 0x100], name).1, ERROR_ALREADY_EXISTS, "B still has a handle");
        call_with(&b, b_main, "CloseHandle", &[third], "");
        crate::win32::kobj::with(|k| k.close_all(a.shared.borrow().pid));
        assert_eq!(call_with(&b, b_main, "CreateMutexW", &[0, 1, 0x100], name).1, 0, "a new one");
    }

    #[test]
    fn a_shared_mutex_its_owners_process_ends_holding_is_abandoned() {
        let ((a, a_main), (b, _, _)) = two_processes(alice());
        let name = "otw-290-abandoned-by-process";
        let (ours, _) = call_with(&a, a_main, "CreateMutexW", &[0, 1, 0x100], name);
        let (theirs, _) = call_with(&b, b_main_of(&b), "OpenMutexW", &[0x1F_0001, 0, 0x100], name);
        assert!(ours != 0 && theirs != 0);
        let a_pid = a.shared.borrow().pid;
        // B's lone thread waits for good; A ends holding it.
        let mut memory = alone_with(b_main_of(&b), std::time::Duration::from_millis(50), move || {
            crate::win32::kobj::with(|k| k.close_all(a_pid));
        });
        let outcome = wait(&b, &mut memory, Wait { handles: vec![theirs], ..Wait::default() }, INFINITE);
        assert!(matches!(outcome, Outcome::Abandoned(0)), "WAIT_ABANDONED_0");
        // The waiting thread owns it now, plainly.
        assert_eq!(poll(&b, memory.current_thread(), theirs), WAIT_OBJECT_0);
    }

    fn b_main_of(ctx: &ApiContext) -> u32 {
        ctx.shared.borrow().main_thread
    }

    #[test]
    fn a_shared_mutex_its_owning_thread_ends_holding_is_abandoned_once() {
        let ((a, a_main), (b, b_main, b_worker)) = two_processes(alice());
        let name = "otw-290-abandoned-by-thread";
        let (theirs, _) = call_with(&b, b_worker, "CreateMutexW", &[0, 1, 0x100], name);
        let (ours, _) = call_with(&a, a_main, "OpenMutexW", &[0x1F_0001, 0, 0x100], name);
        assert_eq!(poll(&a, a_main, ours), WAIT_TIMEOUT);
        assert_eq!(poll(&b, b_main, theirs), WAIT_TIMEOUT, "the worker's, not any thread's of its process");
        thread_exited(&b, b_worker, 0);
        assert_eq!(poll(&a, a_main, ours), WAIT_ABANDONED);
        call_with(&a, a_main, "ReleaseMutex", &[ours], "");
        assert_eq!(poll(&b, b_main, theirs), WAIT_OBJECT_0, "told only once");
    }

    #[test]
    fn a_mutex_its_owning_thread_ends_holding_is_abandoned_in_its_own_process_too() {
        let (_, (b, b_main, b_worker)) = two_processes(alice());
        let (mutex, _) = call_with(&b, b_worker, "CreateMutexW", &[0, 1, 0], "");
        assert!(b.shared.borrow().sync.objects.contains_key(&mutex), "an unnamed mutex stays the process's own");
        thread_exited(&b, b_worker, 0);
        assert_eq!(poll(&b, b_main, mutex), WAIT_ABANDONED);
        assert_eq!(poll(&b, b_main, mutex), WAIT_OBJECT_0);
    }

    #[test]
    fn a_wait_on_all_with_an_abandoned_mutex_among_them_says_which() {
        let ((a, a_main), (b, _, b_worker)) = two_processes(alice());
        let (event, _) = call_with(&a, a_main, "CreateEventW", &[0, 1, 1, 0x100], "otw-290-all-event");
        let (mutex, _) = call_with(&b, b_worker, "CreateMutexW", &[0, 1, 0x100], "otw-290-all-mutex");
        let (theirs, _) = call_with(&a, a_main, "OpenMutexW", &[0x1F_0001, 0, 0x100], "otw-290-all-mutex");
        assert!(event != 0 && mutex != 0 && theirs != 0);
        thread_exited(&b, b_worker, 0);
        let mut memory = Flat(vec![0; 0x400], a_main, 0);
        for (i, h) in [event, theirs].iter().enumerate() {
            memory.write_u32(0x300 + 8 * i as u32, *h).unwrap();
        }
        assert_eq!(dispatch(&a, &mut memory, "WaitForMultipleObjects", &[2, 0x300, 1, 0]).unwrap().value, WAIT_ABANDONED + 1);
    }

    #[test]
    fn a_mutex_given_to_another_process_signals_there_when_released() {
        // #291: DuplicateHandle of a mutex gave the other process an
        // event nothing ever set (a sandbox broker's "alive" mutex).
        let ((a, a_main), (b, b_main, _)) = two_processes(alice());
        let b_pid = b.shared.borrow().pid;
        let (mutex, _) = call_with(&a, a_main, "CreateMutexW", &[0, 1, 0], "");
        let process = open_process(&a, b_pid);
        let (theirs, _) = call_with(&a, a_main, "DuplicateHandle", &[u32::MAX, mutex, process, 0x200, 0, 0, 2], "");
        assert_ne!(theirs, 0);
        assert_eq!(object_kind(&a, mutex), Some(ObjectKind::Mutex));
        assert_eq!(poll(&b, b_main, theirs), WAIT_TIMEOUT, "A owns it");
        let releaser = a.shared.clone();
        let mut memory = alone_with(b_main, std::time::Duration::from_millis(50), move || {
            let a = ApiContext { shared: releaser.clone(), ..ApiContext::default() };
            call_with(&a, a_main, "ReleaseMutex", &[mutex], "");
        });
        let start = std::time::Instant::now();
        let outcome = wait(&b, &mut memory, Wait { handles: vec![theirs], ..Wait::default() }, INFINITE);
        assert!(matches!(outcome, Outcome::Signaled(0)), "{outcome:?} after {:?}", start.elapsed());
        assert!(start.elapsed() >= std::time::Duration::from_millis(50), "it succeeded at once, owned by A");
        assert_eq!(poll(&a, a_main, mutex), WAIT_TIMEOUT, "B's now");
    }

    #[test]
    fn a_mutex_given_to_another_process_is_abandoned_there_when_its_owner_ends() {
        let ((a, a_main), (b, _, _)) = two_processes(alice());
        let (a_pid, b_pid) = (a.shared.borrow().pid, b.shared.borrow().pid);
        let (alive, _) = call_with(&a, a_main, "CreateMutexW", &[0, 1, 0], "");
        let process = open_process(&a, b_pid);
        let (theirs, _) = call_with(&a, a_main, "DuplicateHandle", &[u32::MAX, alive, process, 0x200, 0, 0, 2], "");
        assert_ne!(theirs, 0);
        let mut memory = alone_with(b_main_of(&b), std::time::Duration::from_millis(50), move || {
            crate::win32::kobj::with(|k| k.close_all(a_pid));
        });
        let outcome = wait(&b, &mut memory, Wait { handles: vec![theirs], ..Wait::default() }, INFINITE);
        assert!(matches!(outcome, Outcome::Abandoned(0)));
    }

    #[test]
    fn a_semaphore_given_to_another_process_counts_the_same_in_both() {
        // #291: DuplicateHandle of a semaphore failed ("not shareable").
        let ((a, a_main), (b, b_main, _)) = two_processes(alice());
        let b_pid = b.shared.borrow().pid;
        let (semaphore, _) = call_with(&a, a_main, "CreateSemaphoreW", &[0, 0, 2, 0], "");
        let process = open_process(&a, b_pid);
        let (theirs, error) = call_with(&a, a_main, "DuplicateHandle", &[u32::MAX, semaphore, process, 0x200, 0, 0, 2], "");
        assert!(theirs != 0 && error == 0);
        let mut memory = Flat(vec![0; 0x400], b_main, 0);
        assert_eq!(dispatch(&b, &mut memory, "ReleaseSemaphore", &[theirs, 2, 0x300]).unwrap().value, 1);
        assert_eq!(memory.read_u32(0x300), Some(0), "its count before");
        assert_eq!(call_with(&b, b_main, "ReleaseSemaphore", &[theirs, 1, 0], ""), (0, 298), "past its maximum");
        assert_eq!(poll(&a, a_main, semaphore), WAIT_OBJECT_0);
        assert_eq!(poll(&b, b_main, theirs), WAIT_OBJECT_0);
        assert_eq!(poll(&a, a_main, semaphore), WAIT_TIMEOUT, "both counts taken, one in each process");
    }

    #[test]
    fn unnamed_objects_stay_the_processs_own() {
        // Waits on them take no lock but the process's (VLC waits on its
        // own thousands of times a second).
        let ctx = ApiContext::default();
        let mut memory = Flat(vec![0; 0x400], 1, 0);
        for (name, args) in [("CreateEventW", vec![0, 0, 0, 0]), ("CreateMutexW", vec![0, 0, 0]), ("CreateSemaphoreW", vec![0, 0, 1, 0])] {
            let handle = dispatch(&ctx, &mut memory, name, &args).unwrap().value;
            assert!(ctx.shared.borrow().sync.objects.contains_key(&handle) && !ctx.shared.borrow().sync.shared.contains_key(&handle), "{name}");
        }
    }

    // ── CloseHandle (#305) ──

    /// `name(args)` by process `ctx`'s thread `thread`, answered as the
    /// program's call is (`sync`, then `ipc`, `nt`, KERNEL32): its result,
    /// the thread's last error and the memory (0x300 for what it writes).
    fn program_call(ctx: &ApiContext, thread: u32, name: &str, args: &[u32]) -> (u32, u32, Flat) {
        let mut memory = Flat(vec![0; 0x400], thread, 0);
        ctx.shared.borrow_mut().last_error = 0;
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        let outcome = dispatch(ctx, &mut memory, name, args)
            .or_else(|| crate::win32::ipc::call(ctx, &mut memory, name, &wide))
            .or_else(|| crate::win32::nt::call(ctx, &mut memory, name, &wide))
            .or_else(|| crate::win32::kernel32::dispatch(ctx, &mut memory, name, args))
            .unwrap_or_else(|| panic!("{name}"));
        let value = outcome.wide.unwrap_or(u64::from(outcome.value)) as u32;
        let error = ctx.shared.borrow().last_error;
        (value, error, memory)
    }

    fn closes(ctx: &ApiContext, thread: u32, handle: u32) -> (u32, u32) {
        let (value, error, _) = program_call(ctx, thread, "CloseHandle", &[handle]);
        (value, error)
    }

    #[test]
    fn a_closed_handle_is_no_longer_valid_and_its_object_is_gone() {
        // #305: CloseHandle of an event, mutex, semaphore, timer, thread
        // or process handle did nothing: each stayed valid (and kept) for
        // the life of the process.
        let ((a, a_main), (b, _, _)) = two_processes(alice());
        let b_pid = b.shared.borrow().pid;
        let event = program_call(&a, a_main, "CreateEventW", &[0, 1, 0, 0]).0;
        let mutex = program_call(&a, a_main, "CreateMutexW", &[0, 0, 0]).0;
        let semaphore = program_call(&a, a_main, "CreateSemaphoreW", &[0, 1, 2, 0]).0;
        let timer = program_call(&a, a_main, "CreateWaitableTimerW", &[0, 1, 0]).0;
        let thread = new_thread_handle(&a, a_main);
        let process = open_process(&a, b_pid);
        for handle in [event, mutex, semaphore, timer, thread, process] {
            assert!(a.shared.borrow().sync.objects.contains_key(&handle), "{handle:#x}");
            assert_eq!(closes(&a, a_main, handle), (1, 0), "{handle:#x}");
            assert!(!a.shared.borrow().sync.objects.contains_key(&handle), "{handle:#x} is gone");
            let (result, error, _) = program_call(&a, a_main, "WaitForSingleObject", &[handle, 0]);
            assert_eq!((result, error), (WAIT_FAILED, ERROR_INVALID_HANDLE), "{handle:#x}: a wait on it");
            assert_eq!(closes(&a, a_main, handle), (0, ERROR_INVALID_HANDLE), "{handle:#x} closed twice");
            let (copied, error, _) = program_call(&a, a_main, "DuplicateHandle", &[u32::MAX, handle, u32::MAX, 0x200, 0, 0, 2]);
            assert_eq!((copied, error), (0, ERROR_INVALID_HANDLE), "{handle:#x}: a copy of it");
        }
        assert!(a.shared.borrow().sync.processes.is_empty());
        let refused = |name: &str, args: &[u32]| {
            let (result, error, _) = program_call(&a, a_main, name, args);
            assert_eq!(error, ERROR_INVALID_HANDLE, "{name}");
            result
        };
        assert_eq!(refused("SetEvent", &[event]), 0);
        assert_eq!(refused("ResetEvent", &[event]), 0);
        assert_eq!(refused("ReleaseMutex", &[mutex]), 0);
        assert_eq!(refused("ReleaseSemaphore", &[semaphore, 1, 0]), 0);
        assert_eq!(refused("GetExitCodeThread", &[thread, 0x300]), 0);
        assert_eq!(refused("GetExitCodeProcess", &[process, 0x300]), 0);
        assert_eq!(refused("ResumeThread", &[thread]), u32::MAX);
        // NtClose of one: STATUS_INVALID_HANDLE.
        assert_eq!(program_call(&a, a_main, "NtClose", &[event]).0, 0xC000_0008);
    }

    #[test]
    fn a_thread_whose_handles_are_all_closed_runs_on_and_keeps_its_exit_code() {
        // `thread_ended`, `thread_exists` and a handle made later learnt a
        // thread's end from its handles; with every handle closed (the
        // usual CloseHandle(CreateThread(..))), it must not be lost.
        let (_, (b, b_main, worker)) = two_processes(alice());
        let handle = b.shared.borrow().sync.objects.iter().find(|(_, o)| matches!(o, Object::Thread { id, .. } if *id == worker)).map(|(&h, _)| h).unwrap();
        assert_eq!(closes(&b, b_main, handle), (1, 0));
        assert!(thread_exists(&b, worker), "it runs on (PostThreadMessage reaches it)");
        assert!(!thread_ended(&b, worker));
        let opened = program_call(&b, b_main, "OpenThread", &[0x10_0000, 0, worker]).0;
        assert_ne!(opened, 0);
        assert_eq!(program_call(&b, b_main, "WaitForSingleObject", &[opened, 0]).0, WAIT_TIMEOUT);
        thread_exited(&b, worker, 5);
        assert!(thread_ended(&b, worker) && !thread_exists(&b, worker));
        assert_eq!(program_call(&b, b_main, "WaitForSingleObject", &[opened, 0]).0, WAIT_OBJECT_0);
        let (result, _, mut memory) = program_call(&b, b_main, "GetExitCodeThread", &[opened, 0x300]);
        assert_eq!((result, memory.read_u32(0x300)), (1, Some(5)));
        assert_eq!(closes(&b, b_main, opened), (1, 0));
        assert!(thread_ended(&b, worker), "known to have ended with no handle left");
        // Ended, with no handle: no thread has that id any more.
        assert_eq!(program_call(&b, b_main, "OpenThread", &[0x10_0000, 0, worker]).0, 0);
    }

    #[test]
    fn closing_a_handle_a_thread_waits_on_keeps_the_object_until_the_wait_ends() {
        // On Windows a wait holds its objects: another thread closing the
        // handle does not end it. Here the waiting thread makes its call
        // again when it runs, with the closed handle's number.
        let ctx = ApiContext::default();
        let event = create(&ctx, None, Object::Event { manual: true, signaled: false });
        let mut threads = Threads { memory: Flat(vec![0; 0x100], 2, 0), ctx: &ctx, waiting: vec![2], run: |_, _| ThreadRun::Waiting };
        let spec = || Wait { handles: vec![event], ..Wait::default() };
        assert!(matches!(wait(&ctx, &mut threads, spec(), INFINITE), Outcome::Suspended));
        assert!(close(&ctx, event), "thread 1 closes it");
        assert!(was_closed(&ctx, event));
        assert!(ctx.shared.borrow().sync.objects.contains_key(&event), "the wait holds it");
        // A new wait on it fails at once.
        let mut other = Flat(vec![0; 0x100], 3, 0);
        assert!(matches!(wait(&ctx, &mut other, spec(), INFINITE), Outcome::Failed));
        assert!(!close(&ctx, event), "closed already");
        // What the subsystem sets for the program (an overlapped
        // operation's event) ends the wait made again.
        signal(&ctx, event);
        assert!(matches!(wait(&ctx, &mut threads, spec(), INFINITE), Outcome::Signaled(0)));
        assert!(!ctx.shared.borrow().sync.objects.contains_key(&event), "gone with the wait");
        assert!(ctx.shared.borrow().sync.zombies.is_empty());
    }

    #[test]
    fn a_shared_object_lives_while_any_process_has_a_handle_and_its_name_goes_with_the_last() {
        let ((a, a_main), (b, b_main, _)) = two_processes(alice());
        let name = "otw-305-named";
        let (ours, _) = call_with(&a, a_main, "CreateEventW", &[0, 1, 0, 0x100], name);
        let (theirs, _) = call_with(&b, b_main, "OpenEventW", &[0x1F_0003, 0, 0x100], name);
        assert!(ours != 0 && theirs != 0);
        assert_eq!(closes(&a, a_main, ours), (1, 0));
        assert_eq!(call_with(&a, a_main, "WaitForSingleObject", &[ours, 0], ""), (WAIT_FAILED, ERROR_INVALID_HANDLE));
        assert_eq!(call_with(&a, a_main, "SetEvent", &[ours], ""), (0, ERROR_INVALID_HANDLE));
        // B's handle still names the event.
        assert_eq!(call_with(&b, b_main, "SetEvent", &[theirs], "").0, 1);
        assert_eq!(poll(&b, b_main, theirs), WAIT_OBJECT_0);
        let (reopened, error) = call_with(&b, b_main, "OpenEventW", &[0x1F_0003, 0, 0x100], name);
        assert!(reopened != 0 && error == 0, "the name is there while B has a handle");
        for handle in [theirs, reopened] {
            assert_eq!(closes(&b, b_main, handle), (1, 0));
        }
        // The last handle closed: the name is free, a new event's.
        let (again, error) = call_with(&a, a_main, "CreateEventW", &[0, 1, 0, 0x100], name);
        assert!(again != 0 && error == 0, "made anew, not ERROR_ALREADY_EXISTS");
        assert_eq!(poll(&a, a_main, again), WAIT_TIMEOUT);
    }

    #[test]
    fn a_mutex_whose_owners_handle_is_closed_is_abandoned_when_its_owner_ends() {
        let ((a, a_main), (b, b_main, _)) = two_processes(alice());
        let b_pid = b.shared.borrow().pid;
        let (mutex, _) = call_with(&a, a_main, "CreateMutexW", &[0, 1, 0], "");
        let process = open_process(&a, b_pid);
        let (theirs, _) = call_with(&a, a_main, "DuplicateHandle", &[u32::MAX, mutex, process, 0x200, 0, 0, 2], "");
        assert_ne!(theirs, 0);
        assert_eq!(closes(&a, a_main, mutex), (1, 0));
        assert_eq!(poll(&b, b_main, theirs), WAIT_TIMEOUT, "A's thread still owns it");
        thread_exited(&a, a_main, 0);
        assert_eq!(poll(&b, b_main, theirs), WAIT_ABANDONED);
    }

    #[test]
    fn duplicate_close_source_closes_the_source() {
        let ((a, a_main), _) = two_processes(alice());
        let event = program_call(&a, a_main, "CreateEventW", &[0, 1, 0, 0]).0;
        let thread = new_thread_handle(&a, a_main);
        for handle in [event, thread] {
            let (done, _, mut memory) = program_call(&a, a_main, "DuplicateHandle", &[u32::MAX, handle, u32::MAX, 0x200, 0, 0, 3]);
            let copy = memory.read_u32(0x200).unwrap();
            assert!(done == 1 && copy != 0 && copy != handle, "{handle:#x}");
            assert_eq!(program_call(&a, a_main, "WaitForSingleObject", &[handle, 0]).0, WAIT_FAILED, "{handle:#x} closed");
            assert_eq!(program_call(&a, a_main, "WaitForSingleObject", &[copy, 0]).0, WAIT_TIMEOUT, "{copy:#x} works");
        }
    }

    #[test]
    fn duplicate_close_source_from_another_process_closes_the_handle_there() {
        // #330: DuplicateHandle(B, h, A, ..., DUPLICATE_CLOSE_SOURCE)
        // closed B's handle in `kobj` only; B's own state kept the number,
        // and a wait on it there was taken as signalled.
        let ((a, a_main), (b, b_main, _)) = two_processes(alice());
        let b_pid = b.shared.borrow().pid;
        let process = open_process(&a, b_pid);
        let (event, _) = call_with(&a, a_main, "CreateEventW", &[0, 1, 0, 0], "");
        let (theirs, _) = call_with(&a, a_main, "DuplicateHandle", &[u32::MAX, event, process, 0x200, 0, 0, 2], "");
        assert_eq!(poll(&b, b_main, theirs), WAIT_TIMEOUT, "B uses its handle");
        // A takes B's handle back, closing it in B.
        let (back, _) = call_with(&a, a_main, "DuplicateHandle", &[process, theirs, u32::MAX, 0x200, 0, 0, 3], "");
        assert!(back != 0 && back != event);
        assert_eq!(call_with(&b, b_main, "WaitForSingleObject", &[theirs, 0], ""), (WAIT_FAILED, ERROR_INVALID_HANDLE));
        assert_eq!(call_with(&b, b_main, "SetEvent", &[theirs], ""), (0, ERROR_INVALID_HANDLE));
        assert_eq!(closes(&b, b_main, theirs), (0, ERROR_INVALID_HANDLE));
        assert!(!b.shared.borrow().sync.shared.contains_key(&theirs));
        // A's handles to the event work on.
        assert_eq!(call_with(&a, a_main, "SetEvent", &[back], "").0, 1);
        assert_eq!(poll(&a, a_main, event), WAIT_OBJECT_0);
    }

    #[test]
    fn a_handle_another_process_took_back_is_closed_though_never_used() {
        // #335: B had not used its handle yet (not taken into its state),
        // so nothing told it the handle was gone: the number counted as
        // one B never had, and a wait on it as signalled.
        let ((a, a_main), (b, b_main, _)) = two_processes(alice());
        let process = open_process(&a, b.shared.borrow().pid);
        let (event, _) = call_with(&a, a_main, "CreateEventW", &[0, 1, 0, 0], "");
        let (theirs, _) = call_with(&a, a_main, "DuplicateHandle", &[u32::MAX, event, process, 0x200, 0, 0, 2], "");
        let (back, _) = call_with(&a, a_main, "DuplicateHandle", &[process, theirs, u32::MAX, 0x200, 0, 0, 3], "");
        assert_ne!(back, 0);
        // Taken back, it is no longer B's to pass on either.
        let (again, error) = call_with(&a, a_main, "DuplicateHandle", &[process, theirs, u32::MAX, 0x200, 0, 0, 2], "");
        assert_eq!((again, error), (0, ERROR_INVALID_HANDLE));
        assert_eq!(call_with(&b, b_main, "WaitForSingleObject", &[theirs, 0], ""), (WAIT_FAILED, ERROR_INVALID_HANDLE));
        assert_eq!(closes(&b, b_main, theirs), (0, ERROR_INVALID_HANDLE));
        let b_pid = b.shared.borrow().pid;
        assert!(crate::win32::kobj::with(|k| k.get(b_pid, theirs).is_none()), "gone from the kernel objects too");
    }

    #[test]
    fn a_wait_under_way_on_a_handle_another_process_took_back_goes_on() {
        // #335: on Windows a wait holds its object; B's wait, made again
        // after A took B's handle back, took the object's absence as
        // signalled.
        let ((a, a_main), (b, b_main, _)) = two_processes(alice());
        let process = open_process(&a, b.shared.borrow().pid);
        let (event, _) = call_with(&a, a_main, "CreateEventW", &[0, 1, 0, 0], "");
        let (theirs, _) = call_with(&a, a_main, "DuplicateHandle", &[u32::MAX, event, process, 0x200, 0, 0, 2], "");
        assert_eq!(poll(&b, b_main, theirs), WAIT_TIMEOUT);
        let mut threads = Threads { memory: Flat(vec![0; 0x100], 2, 0), ctx: &b, waiting: vec![2], run: |_, _| ThreadRun::Waiting };
        let spec = || Wait { handles: vec![theirs], ..Wait::default() };
        assert!(matches!(wait(&b, &mut threads, spec(), INFINITE), Outcome::Suspended));
        let (back, _) = call_with(&a, a_main, "DuplicateHandle", &[process, theirs, u32::MAX, 0x200, 0, 0, 3], "");
        assert_ne!(back, 0);
        // Made again, not yet set: it goes on waiting.
        assert!(matches!(wait(&b, &mut threads, spec(), INFINITE), Outcome::Suspended));
        // A new use in B fails, but the wait under way holds the event.
        assert_eq!(call_with(&b, b_main, "SetEvent", &[theirs], ""), (0, ERROR_INVALID_HANDLE));
        assert_eq!(call_with(&a, a_main, "SetEvent", &[back], "").0, 1);
        assert!(matches!(wait(&b, &mut threads, spec(), INFINITE), Outcome::Signaled(0)));
        // The wait over, B's handle is gone.
        let b_pid = b.shared.borrow().pid;
        assert!(crate::win32::kobj::with(|k| k.get(b_pid, theirs).is_none()));
        assert!(b.shared.borrow().sync.zombies.is_empty());
    }

    #[test]
    fn a_timers_routine_lives_with_the_timer_in_any_process_until_it_is_set_again() {
        // #330: the routine is the timer's: closing the handle it was set
        // through leaves it while another handle (here another process's)
        // keeps the timer; setting the timer again anywhere replaces it.
        let ((a, a_main), (b, b_main, _)) = two_processes(alice());
        let b_pid = b.shared.borrow().pid;
        let process = open_process(&a, b_pid);
        let timer = program_call(&a, a_main, "CreateWaitableTimerW", &[0, 0, 0]).0;
        let (theirs, _) = call_with(&a, a_main, "DuplicateHandle", &[u32::MAX, timer, process, 0x200, 0, 0, 2], "");
        assert_ne!(theirs, 0);
        // (Due at once: a due time of 0 at 0x300.)
        assert_eq!(program_call(&a, a_main, "SetWaitableTimer", &[timer, 0x300, 0, 0x1234, 7, 0]).0, 1);
        let routine_due = |ctx: &ApiContext, thread: u32| {
            forget_closed_timers(ctx);
            ctx.shared.borrow().sync.apcs.next_due(thread).is_some()
        };
        assert!(routine_due(&a, a_main));
        assert_eq!(closes(&a, a_main, timer), (1, 0));
        assert!(routine_due(&a, a_main), "B's handle keeps the timer, and with it A's routine");
        // B sets it again without a routine: A's is gone, as a timer has
        // one routine.
        assert_eq!(program_call(&b, b_main, "SetWaitableTimer", &[theirs, 0x300, 0, 0, 0, 0]).0, 1);
        assert!(!routine_due(&a, a_main));
        assert!(!routine_due(&b, b_main));
        // B's own routine goes with the timer's last handle.
        assert_eq!(program_call(&b, b_main, "SetWaitableTimer", &[theirs, 0x300, 0, 0x1234, 7, 0]).0, 1);
        assert!(routine_due(&b, b_main));
        assert_eq!(closes(&b, b_main, theirs), (1, 0));
        assert!(!routine_due(&b, b_main));
    }

    // ── A debug monitor (DbgView) receives OutputDebugString's strings (#285) ──

    /// `name(args)` by process `ctx`'s thread `thread`, answered as the
    /// program's call is, with the UTF-16 `text` at 0x100: its result.
    fn program_call_with(ctx: &ApiContext, thread: u32, name: &str, args: &[u32], text: &str) -> u32 {
        let mut memory = Flat(vec![0; 0x400], thread, 0);
        let wide: Vec<u8> = text.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
        memory.write_bytes(0x100, &wide).unwrap();
        let args64: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        let outcome = dispatch(ctx, &mut memory, name, args)
            .or_else(|| crate::win32::ipc::call(ctx, &mut memory, name, &args64))
            .or_else(|| crate::win32::nt::call(ctx, &mut memory, name, &args64))
            .or_else(|| crate::win32::kernel32::dispatch(ctx, &mut memory, name, args))
            .unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value)) as u32
    }

    #[test]
    fn a_debug_monitor_receives_another_processs_debug_strings() {
        use crate::win32::kobj::{self, DebugMonitor, Object as Kernel};
        // M listens as DbgView does: the DBWIN_BUFFER section, and the
        // DBWIN_BUFFER_READY and DBWIN_DATA_READY events (auto-reset).
        let ((m, m_main), (w, w_main, _)) = two_processes(alice());
        let w_pid = w.shared.borrow().pid;
        let m_pid = m.shared.borrow().pid;
        let buffer = program_call_with(&m, m_main, "CreateFileMappingW", &[u32::MAX, 0, 4, 0, 4096, 0x100], "DBWIN_BUFFER");
        let ready = program_call_with(&m, m_main, "CreateEventW", &[0, 0, 0, 0x100], "DBWIN_BUFFER_READY");
        let data = program_call_with(&m, m_main, "CreateEventW", &[0, 0, 0, 0x100], "DBWIN_DATA_READY");
        assert!(buffer != 0 && ready != 0 && data != 0);
        assert!(kobj::debug_monitor_maybe());
        let record = || {
            kobj::with(|k| match k.get(m_pid, buffer) {
                Some(Kernel::Section { memory, .. }) => memory.read(0, 4096),
                _ => panic!("no section"),
            })
        };
        // (Other tests' processes may write to it meanwhile: M takes
        // strings until it has W's.)
        let mut received = None;
        for _ in 0..20 {
            assert_eq!(program_call_with(&m, m_main, "SetEvent", &[ready], ""), 1);
            program_call_with(&w, w_main, "OutputDebugStringW", &[0x100], "hello, monitor\n");
            if program_call_with(&m, m_main, "WaitForSingleObject", &[data, 1_000], "") != 0 {
                continue;
            }
            let bytes = record();
            if u32::from_le_bytes(bytes[..4].try_into().unwrap()) == w_pid {
                received = Some(bytes);
                break;
            }
        }
        let bytes = received.expect("W's string reached the monitor");
        assert_eq!(&bytes[4..20], b"hello, monitor\n\0", "the ANSI string with its NUL, after W's id");
        // Not ready (M has not set BUFFER_READY again): busy, nothing written.
        assert_eq!(kobj::with(|k| k.debug_monitor_write(w_pid, b"later")), DebugMonitor::Busy);
        // A long string: 4091 bytes of it and a NUL, 4 KiB in all.
        assert_eq!(program_call_with(&m, m_main, "SetEvent", &[ready], ""), 1);
        let long = vec![b'a'; 5000];
        let (written, bytes) = kobj::with(|k| {
            let written = k.debug_monitor_write(w_pid, &long);
            let Some(Kernel::Section { memory, .. }) = k.get(m_pid, buffer) else { panic!("no section") };
            (written, memory.read(0, 4096))
        });
        assert_eq!(written, DebugMonitor::Written);
        assert_eq!(u32::from_le_bytes(bytes[..4].try_into().unwrap()), w_pid);
        assert!(bytes[4..4095].iter().all(|&b| b == b'a'));
        assert_eq!(bytes[4095], 0);
        // The monitor gone (its events closed): no one listens.
        for handle in [ready, data, buffer] {
            assert_eq!(program_call_with(&m, m_main, "CloseHandle", &[handle], ""), 1);
        }
        assert_eq!(kobj::with(|k| k.debug_monitor_write(w_pid, b"x")), DebugMonitor::None);
    }
    // ── SuspendThread and ResumeThread (#642) ──

    #[test]
    fn suspend_counts_go_as_on_windows() {
        // scripts/windows-oracle/susp642.c (testdata/susp642-windows.txt):
        // the count before each time, up to MAXIMUM_SUSPEND_COUNT (127);
        // one more fails with ERROR_SIGNAL_REFUSED; ResumeThread says the
        // count before, 0 for a thread not suspended, and leaves the last
        // error as it was.
        let (_, (b, main, worker)) = two_processes(alice());
        let handle = new_thread_handle(&b, worker);
        let call = |name: &str, handle: u32| {
            let (value, error, _) = program_call(&b, main, name, &[handle]);
            (value as i32, error)
        };
        let windows = include_str!("testdata/susp642-windows.txt");
        let says = |line: &str| windows.lines().any(|l| l == line);
        for i in 0..127 {
            assert_eq!(call("SuspendThread", handle), (i, 0));
        }
        assert!(says("suspend #127 -> 126") && says("suspend #128 -> -1 error 156"));
        assert_eq!(call("SuspendThread", handle), (-1, ERROR_SIGNAL_REFUSED));
        assert_eq!(call("SuspendThread", handle), (-1, ERROR_SIGNAL_REFUSED));
        // (Not run meanwhile.)
        let mut memory = Flat(vec![0; 0x400], main, 0);
        assert!(!ready(&b, &mut memory, worker, 0));
        assert!(says("resume at the limit -> 127 error 48879"));
        assert_eq!(call("ResumeThread", handle), (127, 0));
        assert_eq!(call("SuspendThread", handle), (126, 0));
        let mut last = 0;
        while last != 1 {
            last = call("ResumeThread", handle).0;
        }
        assert!(says("resume not suspended -> 0 error 48879"));
        assert_eq!(call("ResumeThread", handle), (0, 0));
        assert!(ready(&b, &mut memory, worker, 0));
        // Nested.
        assert_eq!(call("SuspendThread", handle), (0, 0));
        assert_eq!(call("SuspendThread", handle), (1, 0));
        assert_eq!(call("ResumeThread", handle), (2, 0));
        assert_eq!(call("ResumeThread", handle), (1, 0));
        assert!(!crate::kernel::suspend::asked(worker));
    }

    #[test]
    fn suspend_and_resume_of_an_ended_thread_or_a_bad_handle_answer_as_windows_does() {
        // testdata/susp642-windows.txt: a thread that ended:
        // SuspendThread -1 with ERROR_ACCESS_DENIED, ResumeThread 0 with
        // the last error untouched; a handle that is no thread's (none, an
        // event): -1, ERROR_INVALID_HANDLE.
        let windows = include_str!("testdata/susp642-windows.txt");
        for line in ["ended: suspend -> -1 error 5", "ended: resume -> 0 error 0", "bad handle: suspend -> -1 error 6", "an event: resume -> -1 error 6"] {
            assert!(windows.lines().any(|l| l == line), "{line}");
        }
        let (_, (b, main, _)) = two_processes(alice());
        let ended = create(&b, None, Object::Thread { id: 0x6420_0100, exit: Some(3) });
        let call = |name: &str, handle: u32| {
            let (value, error, _) = program_call(&b, main, name, &[handle]);
            (value as i32, error)
        };
        assert_eq!(call("SuspendThread", ended), (-1, 5));
        assert_eq!(call("ResumeThread", ended), (0, 0));
        assert!(!crate::kernel::suspend::asked(0x6420_0100));
        let event = program_call(&b, main, "CreateEventW", &[0, 1, 0, 0]).0;
        for handle in [0x1234, event] {
            assert_eq!(call("SuspendThread", handle), (-1, ERROR_INVALID_HANDLE));
            assert_eq!(call("ResumeThread", handle), (-1, ERROR_INVALID_HANDLE));
        }
    }

    #[test]
    fn a_thread_created_suspended_counts_one() {
        // testdata/susp642-windows.txt: "created suspended: suspend -> 1".
        let (_, (b, main, worker)) = two_processes(alice());
        crate::kernel::suspend::suspend(worker);
        assert!(thread_suspended(&b, worker));
        let handle = new_thread_handle(&b, worker);
        assert_eq!(program_call(&b, main, "SuspendThread", &[handle]).0, 1);
        assert_eq!(program_call(&b, main, "ResumeThread", &[handle]).0, 2);
        assert_eq!(program_call(&b, main, "ResumeThread", &[handle]).0, 1);
        assert!(!thread_suspended(&b, worker));
        // Its end forgets its count.
        crate::kernel::suspend::suspend(worker);
        thread_exited(&b, worker, 0);
        assert!(!crate::kernel::suspend::asked(worker));
    }

}

/// Command lines are Unicode end to end (#726): what a W caller starts a
/// program with reaches it whole (GetCommandLineW, wide argv, `_wcmdln`,
/// CommandLineToArgvW), its narrow forms (GetCommandLineA, argv,
/// `_acmdln`) in the code page; for 32- and 64-bit programs, as their
/// imports call the functions.
#[cfg(test)]
mod unicode_command_lines {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
    use crate::win32::{nt6::testing::Sparse, unicode, ApiContext, GuestMemory, LaunchOptions, Launcher, LauncherSlot};

    const LINE: &str = "\"C:\\Programy\\Żółw\\app.exe\" \"C:\\Dane\\Zażółć 漢字 🐢.txt\" /D=C:\\Programy\\Żółw";
    const ARG: u32 = 0x0001_0000;
    const ARG2: u32 = 0x0001_4000;
    const OUT: u32 = 0x0002_0000;
    const NARROW: u32 = 0x0003_0000;

    thread_local! {
        static STARTED: std::cell::RefCell<Vec<(String, String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    /// Records what it is asked to start (path, command line, folder: as
    /// OTW keeps them, UTF-8).
    struct Recorder;

    impl Launcher for Recorder {
        fn start(&self, _parent: &ApiContext, path: &[u8], command_line: &[u8], directory: &[u8], _options: LaunchOptions) -> Result<u32, String> {
            let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).unwrap_or_else(|_| panic!("not UTF-8: {bytes:x?}"));
            STARTED.with(|s| s.borrow_mut().push((text(path), text(command_line), text(directory))));
            Ok(0x7A6)
        }
    }

    struct Program {
        ctx: ApiContext,
        memory: Sparse,
        x64: bool,
        root: std::path::PathBuf,
    }

    impl Program {
        fn new(tag: &str, x64: bool) -> Self {
            let root = crate::win32::crt::TestDir::drive(&format!("unicmd-{tag}-{}", if x64 { 64 } else { 32 })).kept();
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = x64;
            STARTED.with(|s| s.borrow_mut().clear());
            Self { ctx, memory: Sparse::new(if x64 { 8 } else { 4 }), x64, root }
        }

        /// A process started with `line`: whole for the W readers, the
        /// code page's form at its narrow pointer (as the loader places
        /// them, `Image::load`).
        fn started_with(tag: &str, x64: bool, line: &str) -> Self {
            let mut p = Self::new(tag, x64);
            let narrow = unicode::string_to_cp(line);
            let _ = p.memory.write_bytes(NARROW, &[narrow.as_slice(), &[0]].concat());
            p.ctx.command_line_va = NARROW;
            p.ctx.shared.borrow_mut().command_line = line.to_string();
            p
        }

        fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
            let import = ImportName::ByName(name.into());
            let args = if self.x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
            SystemCalls::call(&self.ctx, &mut self.memory, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
        }

        fn wide(&mut self, va: u32, text: &str) -> u32 {
            unicode::write_wide(&mut self.memory, va, &text.encode_utf16().collect::<Vec<_>>(), true);
            va
        }

        fn read_wide(&mut self, va: u32) -> String {
            String::from_utf16_lossy(&unicode::read_wstr(&mut self.memory, va))
        }

        fn read_narrow(&mut self, va: u32) -> Vec<u8> {
            crate::win32::read_cstr(&mut self.memory, va)
        }

        fn ptr(&mut self, va: u32) -> u32 {
            self.memory.read_ptr(va).unwrap_or(0) as u32
        }

        /// The strings of an argv-style list at `list`, `count` of them.
        fn wide_list(&mut self, list: u32, count: u32) -> Vec<String> {
            let size = self.memory.ptr_size();
            (0..count).map(|i| { let at = self.ptr(list + i * size); self.read_wide(at) }).collect()
        }

        fn narrow_list(&mut self, list: u32, count: u32) -> Vec<Vec<u8>> {
            let size = self.memory.ptr_size();
            (0..count).map(|i| { let at = self.ptr(list + i * size); self.read_narrow(at) }).collect()
        }

        fn launches(&mut self) {
            self.ctx.shared.borrow_mut().launcher = LauncherSlot(Some(std::rc::Rc::new(Recorder)));
        }
    }

    fn both(test: impl Fn(bool)) {
        for x64 in [false, true] {
            test(x64);
        }
    }

    fn started() -> Vec<(String, String, String)> {
        STARTED.with(|s| s.borrow().clone())
    }

    #[test]
    fn create_process_w_starts_the_program_with_its_command_line_whole() {
        both(|x64| {
            let mut p = Program::new("cpw", x64);
            std::fs::create_dir_all(p.root.join("Programy/Żółw")).unwrap();
            std::fs::create_dir_all(p.root.join("Dane")).unwrap();
            std::fs::write(p.root.join("Programy/Żółw/app.exe"), b"MZ").unwrap();
            p.launches();
            let (line, folder) = (p.wide(ARG, LINE), p.wide(ARG2, "C:\\Dane"));
            let made = p.call("KERNEL32.dll", "CreateProcessW", &[0, line, 0, 0, 0, 0, 0, folder, OUT + 0x100, OUT]);
            assert_eq!(made, 1, "error {}", p.ctx.shared.borrow().last_error);
            let started = started();
            assert_eq!(started.len(), 1);
            assert_eq!(started[0].0, "C:\\Programy\\Żółw\\app.exe", "found by its name whole");
            assert_eq!(started[0].1, LINE, "the command line whole");
            assert_eq!(started[0].2, "C:\\Dane");
        });
    }

    #[test]
    fn create_process_a_takes_its_command_line_in_the_code_page() {
        both(|x64| {
            let mut p = Program::new("cpa", x64);
            std::fs::create_dir_all(p.root.join("Café")).unwrap();
            std::fs::write(p.root.join("Café/app.exe"), b"MZ").unwrap();
            p.launches();
            // Windows-1252: é is 0xE9, ï 0xEF.
            let _ = p.memory.write_bytes(ARG, b"\"C:\\Caf\xe9\\app.exe\" na\xefve.txt\0");
            assert_eq!(p.call("KERNEL32.dll", "CreateProcessA", &[0, ARG, 0, 0, 0, 0, 0, 0, OUT + 0x100, OUT]), 1);
            let started = started();
            assert_eq!(started[0].0, "C:\\Café\\app.exe");
            assert_eq!(started[0].1, "\"C:\\Café\\app.exe\" naïve.txt");
        });
    }

    #[test]
    fn shell_execute_w_passes_its_parameters_whole() {
        both(|x64| {
            let mut p = Program::new("sew", x64);
            std::fs::create_dir_all(p.root.join("Programy/Żółw")).unwrap();
            std::fs::write(p.root.join("Programy/Żółw/app.exe"), b"MZ").unwrap();
            p.launches();
            p.ctx.shared.borrow_mut().token.elevated = true;
            let (file, parameters) = (p.wide(ARG, "C:\\Programy\\Żółw\\app.exe"), p.wide(ARG2, "\"C:\\Dane\\Zażółć 漢字 🐢.txt\""));
            let value = p.call("SHELL32.dll", "ShellExecuteW", &[0, 0, file, parameters, 0, 1]);
            assert!(value > 32, "ShellExecuteW: {value}");
            assert_eq!(started()[0].1, "\"C:\\Programy\\Żółw\\app.exe\" \"C:\\Dane\\Zażółć 漢字 🐢.txt\"");
        });
    }

    #[test]
    fn the_command_line_is_whole_to_w_readers_and_in_the_code_page_to_a_ones() {
        both(|x64| {
            let mut p = Program::started_with("get", x64, LINE);
            let narrow = unicode::string_to_cp(LINE);
            assert!(narrow.contains(&b'?'), "the code page lacks some of it");
            assert!(narrow.starts_with(b"\"C:\\Programy\\Z\xF3lw\\app.exe\" \"C:\\Dane\\Zaz\xF3lc"), "best fits (#777)");
            // GetCommandLineW / GetCommandLineA.
            let wide = p.call("KERNEL32.dll", "GetCommandLineW", &[]);
            assert_eq!(p.read_wide(wide), LINE);
            let ansi = p.call("KERNEL32.dll", "GetCommandLineA", &[]);
            assert_eq!(p.read_narrow(ansi), narrow);
            // CommandLineToArgvW of it: each argument whole.
            let count = OUT;
            let list = p.call("SHELL32.dll", "CommandLineToArgvW", &[wide, count]);
            let n = p.memory.read_u32(count).unwrap();
            assert_eq!(p.wide_list(list, n), ["C:\\Programy\\Żółw\\app.exe", "C:\\Dane\\Zażółć 漢字 🐢.txt", "/D=C:\\Programy\\Żółw"]);
            // The C library's `_wcmdln` and `_acmdln`.
            let w = p.call("msvcrt.dll", "__p__wcmdln", &[]);
            let at = p.ptr(w);
            assert_eq!(p.read_wide(at), LINE);
            let a = p.call("msvcrt.dll", "__p__acmdln", &[]);
            let at = p.ptr(a);
            assert_eq!(p.read_narrow(at), narrow);
        });
    }

    #[test]
    fn the_c_librarys_wide_argv_is_whole_and_its_narrow_one_in_the_code_page() {
        both(|x64| {
            let mut p = Program::started_with("argv", x64, LINE);
            // UCRT's __p___wargv / __p___argv.
            let argc = p.call("ucrtbase.dll", "__p___argc", &[]);
            let n = p.memory.read_u32(argc).unwrap();
            assert_eq!(n, 3);
            let wargv = p.call("ucrtbase.dll", "__p___wargv", &[]);
            let list = p.ptr(wargv);
            assert_eq!(p.wide_list(list, n)[1], "C:\\Dane\\Zażółć 漢字 🐢.txt");
            let argv = p.call("ucrtbase.dll", "__p___argv", &[]);
            let list = p.ptr(argv);
            assert_eq!(p.narrow_list(list, n)[1], unicode::string_to_cp("C:\\Dane\\Zażółć 漢字 🐢.txt"));
            // Best fits as GetCommandLineA's, '?' for the rest (#777).
            assert_eq!(p.narrow_list(list, n)[1], b"C:\\Dane\\Zaz\xF3lc ?? ??.txt");
            // _get_wide_winmain_command_line: the arguments, whole.
            let rest = p.call("ucrtbase.dll", "_get_wide_winmain_command_line", &[]);
            assert_eq!(p.read_wide(rest), "\"C:\\Dane\\Zażółć 漢字 🐢.txt\" /D=C:\\Programy\\Żółw");
            // _get_narrow_winmain_command_line: in the code page, best fits (#777).
            let rest = p.call("ucrtbase.dll", "_get_narrow_winmain_command_line", &[]);
            assert_eq!(p.read_narrow(rest), b"\"C:\\Dane\\Zaz\xF3lc ?? ??.txt\" /D=C:\\Programy\\Z\xF3lw");
        });
    }

    #[test]
    fn msvcrt_s_wgetmainargs_gives_a_64_bit_program_its_arguments_whole() {
        let mut p = Program::started_with("wmain", true, LINE);
        let (argc, argv, env) = (OUT, OUT + 8, OUT + 16);
        assert_eq!(p.call("msvcrt.dll", "__wgetmainargs", &[argc, argv, env, 0, OUT + 24]), 0);
        let n = p.memory.read_u32(argc).unwrap();
        let list = p.ptr(argv);
        assert_eq!(p.wide_list(list, n), ["C:\\Programy\\Żółw\\app.exe", "C:\\Dane\\Zażółć 漢字 🐢.txt", "/D=C:\\Programy\\Żółw"]);
        assert_eq!(p.call("msvcrt.dll", "__getmainargs", &[argc, argv, env, 0, OUT + 24]), 0);
        let list = p.ptr(argv);
        assert_eq!(p.narrow_list(list, n)[2], unicode::string_to_cp("/D=C:\\Programy\\Żółw"));
    }

    /// A 32-bit `wmain`/`main` program built against msvcrt.dll (MinGW,
    /// older Visual C++) gets its arguments split, not the whole line as
    /// `argv[0]` (#756): `__wgetmainargs` whole, `__getmainargs`,
    /// `__p___argc`/`__p___argv` and the variables `__argc`, `__argv`,
    /// `__wargv` the same, the narrow ones in the code page.
    #[test]
    fn msvcrt_s_wgetmainargs_gives_a_32_bit_program_its_arguments_whole() {
        let mut p = Program::started_with("wmain", false, LINE);
        let want = ["C:\\Programy\\Żółw\\app.exe", "C:\\Dane\\Zażółć 漢字 🐢.txt", "/D=C:\\Programy\\Żółw"];
        let (argc, argv, env) = (OUT, OUT + 4, OUT + 8);
        assert_eq!(p.call("msvcrt.dll", "__wgetmainargs", &[argc, argv, env, 0, OUT + 12]), 0);
        let n = p.memory.read_u32(argc).unwrap();
        assert_eq!(n, 3);
        let list = p.ptr(argv);
        assert_eq!(p.wide_list(list, n), want);
        assert_eq!(p.ptr(list + 12), 0, "ended by NULL");
        let narrow: Vec<Vec<u8>> = want.iter().map(|a| unicode::string_to_cp(a)).collect();
        assert_eq!(narrow[2], b"/D=C:\\Programy\\Z\xF3lw", "best fits (#777)");
        assert_eq!(p.call("msvcrt.dll", "__getmainargs", &[argc + 0x40, argv + 0x40, env + 0x40, 0, OUT + 0x50]), 0);
        assert_eq!(p.memory.read_u32(argc + 0x40), Some(3));
        let list = p.ptr(argv + 0x40);
        assert_eq!(p.narrow_list(list, 3), narrow);
        // The same list through __p___argc and __p___argv.
        let count = p.call("msvcrt.dll", "__p___argc", &[]);
        assert_eq!(p.memory.read_u32(count), Some(3));
        let slot = p.call("msvcrt.dll", "__p___argv", &[]);
        assert_eq!(p.ptr(slot), list);
        // The variables, as GetProcAddress finds them.
        let variable = |p: &mut Program, name: &str| {
            let at = crate::win32::msvcrt::variable(&p.ctx, &mut p.memory, name).unwrap();
            p.ptr(at)
        };
        assert_eq!(variable(&mut p, "__argc"), 3);
        let list = variable(&mut p, "__argv");
        assert_eq!(p.narrow_list(list, 3), narrow);
        let list = variable(&mut p, "__wargv");
        assert_eq!(p.wide_list(list, 3), want);
    }

    #[test]
    fn without_a_whole_line_the_code_page_form_is_read() {
        // Code run without an image (no line kept whole): its narrow line.
        let mut p = Program::new("bare", false);
        let _ = p.memory.write_bytes(NARROW, b"app.exe caf\xe9\0");
        p.ctx.command_line_va = NARROW;
        assert_eq!(crate::win32::command_line_text(&p.ctx, &mut p.memory), "app.exe café");
    }

}
