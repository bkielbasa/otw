//! Threads and synchronisation: `CreateThread`, events, mutexes,
//! semaphores, critical sections, thread-local storage and the wait
//! functions.
//!
//! The kernel runs a process's threads one at a time and switches only when
//! the running one waits. A thread that waits on something not yet
//! signalled comes off the CPU (its wait is made again when it next runs);
//! the first thread instead gives the CPU to the threads that can go on,
//! in turn, until its wait is over. What the loaded DLLs are told of a
//! thread, as Windows does: `dll_notices`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{HashMap, HashSet};

use crate::win32::{ApiContext, ApiOutcome, GuestMemory, ThreadRun};

mod asked;
mod objects;
mod locks;
mod threads;
mod schedule;
mod leave;
pub mod launch;
mod wait;
mod wakes;
pub mod blank;
mod pulse;
pub mod limits;
mod settle;
mod turn;
mod trace;
mod dispatch;
pub mod access;
pub mod refuse;
pub mod native;
mod remote_threads;
mod unstarted;
mod files;
mod quoted_program;
mod batch_file;
pub mod asleep;
pub mod idle;
mod sound_keeper;
pub use self::idle::wait_in_place;
pub use self::leave::{first_thread_ended, leaving};
pub use self::{objects::*, locks::*, threads::*, remote_threads::*, schedule::*, wait::*, trace::*, dispatch::*, files::*};
pub use self::launch::*;
pub(crate) use self::settle::released;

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
/// What a 64-bit program's thread gets where its own stack has no room
/// below 4 GiB: the size linkers ask for.
const SMALLER_STACK: u64 = 0x10_0000;

/// The stack (reserved) a new thread gets for CreateThread's size and
/// flags in a program whose header says `header`. Without
/// STACK_SIZE_PARAM_IS_A_RESERVATION the size is what is committed at
/// first, and the thread still has the header's reserve to grow into
/// (`stack::Header::reserve_for`, #2587). LibreOffice starts threads with
/// 64 KB through _beginthreadex: given only that, one of them wrote past
/// its stack on bare metal (#482).
fn thread_stack(header: crate::kernel::stack::Header, size: u64, flags: u32) -> u64 {
    if flags & STACK_SIZE_PARAM_IS_A_RESERVATION != 0 { header.reserve_for(0, size) } else { header.reserve_for(size, 0) }
}

/// A new thread of the process at the built-in entry `start`, with a
/// stack of `reserve` bytes: its id, or the error Windows gives when a
/// 32-bit process has no room for the stack (one as large as its address
/// space: ERROR_INVALID_ADDRESS; else ERROR_NOT_ENOUGH_MEMORY). A 64-bit
/// one has 128 TiB for stacks on Windows and what is free below 4 GiB
/// here: its thread is made with a smaller stack rather than not at all,
/// and its TEB says how large. As the process ends there are none to be
/// had: ERROR_ACCESS_DENIED (#2620).
fn make_thread(ctx: &ApiContext, memory: &mut dyn GuestMemory, start: u32, argument: u32, reserve: u64) -> Result<u32, u32> {
    const ERROR_ACCESS_DENIED: u32 = 5;
    const ERROR_NOT_ENOUGH_MEMORY: u32 = 8;
    const ERROR_INVALID_ADDRESS: u32 = 487;
    if crate::win32::dll_notices::shutting_down(ctx).is_some() {
        return Err(ERROR_ACCESS_DENIED);
    }
    let note_teb = |memory: &mut dyn GuestMemory, id: u32| {
        if let Some(teb) = memory.thread_teb(id).and_then(|t| u32::try_from(t).ok()) {
            crate::win32::vmem::stack::fresh_teb(ctx, memory, id, teb);
        }
        id
    };
    if !ctx.shared.borrow().x64 {
        return match u32::try_from(reserve) {
            Ok(size) if size < 0x7FFF_0000 => memory.create_thread(start, argument, size).map(|id| note_teb(memory, id)).ok_or(ERROR_NOT_ENOUGH_MEMORY),
            _ => Err(ERROR_INVALID_ADDRESS),
        };
    }
    let size = reserve.min(crate::kernel::stack::MOST_64);
    if let Some(id) = memory.create_thread(start, argument, size as u32) {
        return Ok(note_teb(memory, id));
    }
    if size <= SMALLER_STACK {
        return Err(ERROR_NOT_ENOUGH_MEMORY);
    }
    eprintln!("[thread] no room below 4 GiB for a stack of {size:#x} bytes: {SMALLER_STACK:#x} instead");
    memory.create_thread(start, argument, SMALLER_STACK as u32).map(|id| note_teb(memory, id)).ok_or(ERROR_NOT_ENOUGH_MEMORY)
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
    /// `thread`: the handle is the program's first thread's
    /// (PROCESS_INFORMATION's hThread), that thread's id (its
    /// dwThreadId, #1220); None for the process's handle.
    Process { pid: u32, exit: Option<u32>, thread: Option<u32> },
    /// A waitable timer: signalled from its due time (in VM ticks); an
    /// auto-reset one is taken by a wait and, if periodic, set again.
    Timer { manual: bool, due: Option<u64>, period: u64 },
}

/// What a thread that came off the CPU waits for.
#[derive(Clone, Debug, Default)]
pub struct Wait {
    handles: Vec<u32>,
    all: bool,
    /// A critical section to own. (This and the other addresses whole: a
    /// 64-bit program's locks may be above 4 GiB, #1982.)
    section: u64,
    /// Ticks when it gives up waiting.
    deadline: Option<u64>,
    /// Messages also end the wait.
    messages: bool,
    /// MsgWaitForMultipleObjects(Ex)'s wake mask; none: any message
    /// (`asked`, #2497).
    asked: Option<asked::Asked>,
    /// A wait for messages: the win32u function Windows waits in for the
    /// USER32 call making it (`asleep::GET_MESSAGE`, ..., #1602).
    win32u: Option<&'static str>,
    /// WaitOnAddress: the address and the value it had; a different value
    /// ends the wait.
    address: u64,
    compare: Vec<u8>,
    /// The timeout the wait was made with (to tell the same call made
    /// again from another).
    timeout: u32,
    /// A slim reader/writer lock to take (shared or exclusive).
    srw: u64,
    srw_exclusive: bool,
    /// A wake-up on this address (condition variable, WakeByAddress*)
    /// ends the wait: the address's wake count when it began.
    wake_key: u64,
    wake_count: u64,
    /// The wait's number among those on that address (`Wakes::arrive`):
    /// it takes no single wake made before it (#2525).
    arrival: u64,
    /// An alertable wait: the calls of timers' completion routines due to
    /// the thread end it (`apc`).
    alertable: bool,
    /// NTDLL's wait (NtWaitForSingleObject, NtWaitForMultipleObjects,
    /// NtDelayExecution): alertable, NtAlertThread ends it with
    /// STATUS_ALERTED; KERNEL32's alertable waits use the alert up and go
    /// on waiting (`native`, #1412).
    native: bool,
    /// The handles that are a console's input (handle, console): signalled
    /// while input waits in the console.
    inputs: Vec<(u32, u32)>,
    /// A read's wait on a console's input (`console_base::reads`, #2633).
    console: Option<crate::win32::console_base::Waiting>,
    /// A wait for the screen's next frame: what `gdi::duplicate::moment`
    /// was at the look that found none (#2754).
    screen: Option<u64>,
    /// The handles that are never signalled as OTW keeps them (a
    /// console's output, an empty completion port, a job: #1373).
    never: Vec<u32>,
    /// SuspendThread on the waiting thread itself (#642): the wait ends
    /// once the thread is resumed, and only then.
    until_resumed: bool,
    /// A pipe call waiting for what `ipc::wait_over` looks at: an
    /// instance that listens, a synchronous handle's turn (#1577, #1578).
    ipc: bool,
    /// A wait on handles: its number, in the order they began.
    began: u64,
    /// A call that signalled one of its objects ended it: the index, and
    /// whether that is a mutex that was abandoned (`settle`, #2632).
    ended: Option<(u32, bool)>,
    /// A wait on objects shared with other processes: what those that
    /// signal one of them see of it (`kobj::waiting`).
    shared: Option<std::sync::Arc<crate::win32::kobj::waiting::SharedWait>>,
}

fn address_changed(memory: &mut dyn GuestMemory, wait: &Wait) -> bool {
    wait.address != 0 && memory.read_bytes_at(wait.address, wait.compare.len()).is_some_and(|now| now != wait.compare)
}

/// WaitOnAddress: wait until the value at `address` differs from
/// `compare` or the timeout passes. Returns whether it changed (or the
/// thread came off the CPU, to make the call again).
pub fn wait_on_address(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: impl Into<u64>, compare: Vec<u8>, timeout: u32) -> bool {
    let address = address.into();
    let wake_count = ctx.shared.borrow().sync.wakes.get(&address).map(|w| w.all).unwrap_or(0);
    let spec = Wait { address, compare, wake_key: address, wake_count, ..Wait::default() };
    !matches!(wait(ctx, memory, spec, timeout), Outcome::Timeout)
}

/// Threads and synchronisation objects of a process.
#[derive(Debug, Default)]
pub struct SyncState {
    pub objects: HashMap<u32, Object>,
    /// Leaves' handles waited on as their file objects (a socket, #1552).
    files: FileObjects,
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
    /// The waiting thread that looks at the sound playing, and the tick
    /// its time as that runs out (`sound_keeper`, #2929).
    sound_keeper: Option<(u32, u64)>,
    /// Waits of threads that are off the CPU.
    pub waits: HashMap<u32, Wait>,
    /// Threads asleep in a wait on a CPU of their own (without the
    /// process's lock), by thread: the NTDLL function Windows has them
    /// in (`asleep::sleeps`), None for a wait it has no stub for.
    pub(crate) sleeping: HashMap<u32, Option<asleep::Stub>>,
    /// Threads in a blocking read (a pipe's or a console's ReadFile), by
    /// thread: the NTDLL function Windows has them in (`asleep::reads`).
    pub(crate) reads: HashMap<u32, &'static str>,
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
    /// The time limits of the calls threads are off the CPU in
    /// (`limits::limited`), by thread.
    limits: limits::Limits,
    /// The last error each I/O call was made with that its thread came
    /// off the CPU in (`overlapped_error::MadeWith`, #2968).
    pub(crate) made_with: crate::win32::overlapped_error::MadeWith,
    /// The wake-ups of each address threads wait on.
    wakes: HashMap<u64, wakes::Wakes>,
    /// Thread-local storage of threads other than the first, by (thread, slot).
    tls: HashMap<(u32, u32), u32>,
    /// Start routines of new threads and their parameters (pointer-sized:
    /// a 64-bit program's whole, #283), by start token.
    pub starts: HashMap<u32, (u32, u64)>,
    /// The start routine of each thread CreateThread made, by thread id
    /// (NtQueryInformationThread's ThreadQuerySetWin32StartAddress, #1327).
    pub(crate) start_routines: HashMap<u32, u32>,
    next_start: u32,
    /// Modules that asked for no thread notifications.
    pub quiet_modules: HashSet<u32>,
    /// When the running thread got the CPU (64-bit processes are
    /// time-sliced at API calls).
    slice_start: Option<std::time::Instant>,
    /// The main thread is letting others run.
    preempting: bool,
    /// `preempt` just took the running thread off the CPU before its call.
    pub(crate) preempted: bool,
    /// Threads that came off the CPU in Sleep(0) (`yield_cpu`): the call
    /// made again when they next run returns at once.
    yielded: HashSet<u32>,
    /// The last error of each thread off the CPU, and of each 32-bit
    /// thread on a CPU of its own (#395).
    last_errors: HashMap<u32, u32>,
    /// The TEB of each thread of a 64-bit process that made a call (which
    /// hold their TLS slots).
    pub tebs: HashMap<u32, u32>,
    /// The number of threads waiting in the subsystem for each slim
    /// reader/writer lock (while any do, the lock's waiters bit is set).
    srw_waiters: HashMap<u64, u32>,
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
    /// The process's first thread called ExitThread inside a callback and
    /// is on its way out of it (#2655).
    first_leaves: bool,
    /// `kobj::TERMINATIONS` as [`ended_by_another`] last looked, and the
    /// exit code another process ended this one with once it saw it did
    /// (#770).
    seen_terminations: u64,
    ended_by: Option<u32>,
    /// Handles the program closed (#305): a later use fails with
    /// ERROR_INVALID_HANDLE, as on Windows, until the value is handed out
    /// again for a new handle (`handle_values`, #1466: `forget_closed`).
    closed: HashSet<u32>,
    /// Closed handles whose object a wait under way still holds (on
    /// Windows a wait keeps a reference to its objects): gone once no
    /// wait has them (`sweep`).
    zombies: HashSet<u32>,
    /// The wait on handles each thread is in now, while it is in it
    /// (a thread off the CPU has its wait in `waits` instead).
    active: settle::Waits,
    /// How many waits on handles have begun (`Wait::began`).
    waits_begun: u64,
    /// The locks programs make of events, and whose turn it is (#2762).
    turns: turn::Turns,
    /// Whether a pulse (`pulse`, #2536), or a call that signalled an
    /// object (`settle`, #2632), ever ended a wait here: until then no
    /// wait looks whether one did.
    pulsed: bool,
    settled: bool,
    /// The access of each process or thread handle granted less than
    /// every right (#1336: `access`); one not here has them all.
    pub(crate) access: HashMap<u32, u32>,
    /// The access of each file mapping handle granted less than every
    /// right (#1368: `access`); one not here has them all.
    pub(crate) section_access: HashMap<u32, u32>,
    /// The page protection NtMapViewOfSection asks for of the view it
    /// maps through MapViewOfFileEx, until that takes it
    /// (`access::pass_protect`).
    pub(crate) view_protect: Option<u32>,
    /// The first thread's initial context while the process waits to be
    /// resumed, not yet run, as another process reads and changes it
    /// (#1108: `remote_threads`).
    pub(crate) first_start: Option<FirstStart>,
    /// The threads CreateThread made suspended that have not run yet, by
    /// thread id (#2348).
    unstarted: HashMap<u32, unstarted::Unstarted>,
}

impl SyncState {
    /// Whether `handle` is one of the process's synchronisation objects,
    /// its own or one shared with other processes (#1383).
    pub fn has(&self, handle: u32) -> bool {
        self.objects.contains_key(&handle) || self.shared.contains_key(&handle)
    }

    /// Process `pid` inherited a handle to a shared event, mutex or
    /// semaphore (`spawn::prepare`), by its parent's number for it: its
    /// state is in `kobj`. (`adopt` takes in only `kobj`'s own numbers,
    /// and the parent's are its own, #296.)
    pub fn inherited(&mut self, pid: u32, handle: u32) {
        self.shared.insert(handle, pid);
    }

    /// A process or thread handle the process inherited (`spawn::prepare`),
    /// at its parent's number for it, as `handed_down` made it (#299), with
    /// the access its parent's had (`access`, #1380).
    pub fn inherit_object(&mut self, handle: u32, object: Object, granted: u32) {
        if matches!(object, Object::Process { exit: None, .. }) {
            self.processes.push(handle);
        }
        self.objects.insert(handle, object);
        if granted & access::ALL_ACCESS != access::ALL_ACCESS {
            self.access.insert(handle, granted);
        }
    }

    /// The process's handle of another kind (a file's mapping) was closed
    /// for good: a later use fails with ERROR_INVALID_HANDLE, as one of its
    /// own objects' does (#305, #1429).
    pub fn closed_mark(&mut self, handle: u32) {
        self.closed.insert(handle);
    }

    /// Whether anything here names the value `handle` but its closed mark
    /// (#1466: `handle_values`): an object, one shared, one a wait under
    /// way holds, its access.
    pub fn names(&self, handle: u32) -> bool {
        self.has(handle)
            || self.zombies.contains(&handle)
            || self.access.contains_key(&handle)
            || self.section_access.contains_key(&handle)
            || self.waits.values().chain(self.resumed.values()).any(|wait| wait.handles.contains(&handle))
            || self.active.iter().any(|(_, active)| active.handles.contains(&handle))
    }

    /// The value `handle` is handed out again (`handle_values`): a new
    /// handle's, closed no more.
    pub fn forget_closed(&mut self, handle: u32) {
        self.closed.remove(&handle);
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

    /// Whether `thread` waits off the CPU in a console read (or is
    /// remaking one, with `include_resumed`).
    pub fn in_console_read(&self, thread: u32, include_resumed: bool) -> bool {
        let is = |w: &Wait| w.console.is_some_and(|c| c.wants != crate::win32::console_base::Wants::Signal);
        self.waits.get(&thread).is_some_and(is) || (include_resumed && self.resumed.get(&thread).is_some_and(is))
    }

    /// Forget a console read wait `thread` left without remaking.
    pub fn clear_console_read(&mut self, thread: u32) {
        let is = |w: &Wait| w.console.is_some_and(|c| c.wants != crate::win32::console_base::Wants::Signal);
        if self.waits.get(&thread).is_some_and(is) {
            self.waits.remove(&thread);
        }
        if self.resumed.get(&thread).is_some_and(is) {
            self.resumed.remove(&thread);
        }
    }

    /// How many waits on objects were begun so far.
    #[cfg(test)]
    pub(crate) fn waits_begun(&self) -> u64 {
        self.waits_begun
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
        | "ResumeThread" | "SuspendThread" | "Wow64SuspendThread" | "EnterCriticalSection" | "LeaveCriticalSection"
        | "TryEnterCriticalSection" | "InitializeCriticalSection" | "DeleteCriticalSection"
        | "ReinitializeCriticalSection" | "OTW_ThreadStart" | "TlsGetValue"
        | "DisableThreadLibraryCalls" => 1,
        "OTW_RunDll32" | "OTW_RegSvr32" | "OTW_OpenWith" => 0,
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

/// An object's name at `va`, a whole address (#2019).
fn name_arg(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Option<String> {
    if va == 0 {
        return None;
    }
    // (An A call's in the ANSI code page, not UTF-8, #1506.)
    let name = crate::win32::ipc::name_in(memory, va, wide);
    // (An empty name is no name.)
    (!name.is_empty()).then_some(name)
}

/// Take the running thread off the CPU until a message comes for it, if
/// it can come off (another thread is under it): GetMessage is then made
/// again when it next runs. A thread that cannot (the first, or one that
/// is inside a callback) waits where it is. `win32u`: the function
/// Windows waits in for the call (`asleep::GET_MESSAGE`,
/// `asleep::WAIT_MESSAGE`, #1602).
pub fn suspend_for_messages(ctx: &ApiContext, memory: &mut dyn GuestMemory, win32u: &'static str) -> bool {
    let thread = memory.current_thread();
    let wait = Wait { messages: true, win32u: Some(win32u), timeout: INFINITE, ..Wait::default() };
    // (Its frames as Windows' while it is off the CPU: written before it
    // comes off, while its registers are at the call.)
    asleep::frame(ctx, memory, thread, &wait);
    if !memory.suspend_thread() {
        return false;
    }
    ctx.shared.borrow_mut().sync.waits.insert(thread, wait);
    if crate::win32::dlls::registry::console().any_off_cpu() {
        crate::win32::dlls::registry::console().left(ctx, thread);
    }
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
    if crate::win32::dlls::registry::console().any_off_cpu() {
        crate::win32::dlls::registry::console().left(ctx, thread);
    }
    true
}

/// Take the running thread off the CPU until `ipc::wait_over` says what
/// its pipe call waits for came, or for `ms` (INFINITE: no time limit), if
/// it can come off; the call is made again when it next runs.
pub fn off_cpu_for_pipe(ctx: &ApiContext, memory: &mut dyn GuestMemory, ms: u32) -> bool {
    off_cpu_for_pipe_as(ctx, memory, ms, false)
}

/// `off_cpu_for_pipe`; an `alertable` wait ends for the thread's APCs too
/// (GetOverlappedResultEx's, #2493).
pub fn off_cpu_for_pipe_as(ctx: &ApiContext, memory: &mut dyn GuestMemory, ms: u32, alertable: bool) -> bool {
    let thread = memory.current_thread();
    if !memory.suspend_thread() {
        return false;
    }
    let deadline = (ms != INFINITE).then(|| deadline_after(ms));
    let wait = Wait { deadline, timeout: ms, ipc: true, alertable, ..Wait::default() };
    ctx.shared.borrow_mut().sync.waits.insert(thread, wait);
    if crate::win32::dlls::registry::console().any_off_cpu() {
        crate::win32::dlls::registry::console().left(ctx, thread);
    }
    true
}

/// Thread `thread` of this process, off the CPU in a nap of
/// [`nap_off_cpu`], runs again now: what its call waits for came (its
/// blocking pipe read cancelled, #1571). A wait of another kind is left.
pub fn end_nap(ctx: &ApiContext, thread: u32) {
    if let Some(wait) = ctx.shared.borrow_mut().sync.waits.get_mut(&thread) {
        if wait.handles.is_empty() && wait.deadline.is_some() && wait.address == 0 && wait.section == 0 && wait.srw == 0 {
            wait.deadline = Some(0);
        }
    }
    threads::wake_thread(ctx, thread);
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
    create(ctx, None, Object::Process { pid, exit: None, thread: None })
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

#[cfg(any(test, feature = "testing"))] pub mod limit_testing;
#[cfg(test)]
mod limit_tests;
#[cfg(test)]
mod run_tests;
#[cfg(test)]
mod high_tests;
#[cfg(test)]
mod launch_tests;
#[cfg(test)]
mod launch_search_tests;
#[cfg(test)]
mod launch_crt2874_tests;
#[cfg(test)]
mod terminate_tests;
#[cfg(test)]
mod leave_tests;
#[cfg(test)]
mod cpu_tests;
#[cfg(test)]
mod wake_tests;
#[cfg(test)]
mod thread_tests;
#[cfg(test)]
mod stack_size_tests;
#[cfg(test)]
mod park_tests;
#[cfg(test)]
mod message_wake_tests;
#[cfg(test)]
mod single_wake_tests;
#[cfg(test)]
mod wake_order_tests;
#[cfg(test)]
mod alone_tests;
#[cfg(test)]
mod named_tests;
#[cfg(test)]
mod handle_tests;
#[cfg(test)]
mod suspend_tests;
#[cfg(test)]
mod access_tests;
#[cfg(test)]
mod map_access_tests;
#[cfg(test)]
mod xproc_access_tests;
#[cfg(test)]
mod dacl_dup_tests;
#[cfg(test)]
mod pull_tests;
#[cfg(test)]
mod call_access_tests;
#[cfg(test)]
mod file_access_tests;
#[cfg(test)]
mod pseudo_wait_tests;
#[cfg(test)]
mod refuse_tests;
#[cfg(test)]
mod given_process_tests;
#[cfg(test)]
mod tag_tests;
#[cfg(test)]
mod by_four_tests;
#[cfg(test)]
mod unique_tests;
#[cfg(test)]
mod host_files_tests;
#[cfg(test)]
mod section_life_tests;
#[cfg(test)]
mod ab_names_tests;
#[cfg(test)]
mod reuse_tests;
#[cfg(test)]
mod shared_reuse_tests;
#[cfg(test)]
mod native_tests;
#[cfg(all(test, feature = "std"))]
mod remote_thread_tests;
#[cfg(all(test, feature = "std"))]
mod asleep_tests;
#[cfg(all(test, feature = "std"))]
mod unsuspended_tests;
#[cfg(all(test, feature = "std"))]
mod win32u_waits_tests;
#[cfg(all(test, feature = "std"))]
mod ended_tests;

/// Command lines are Unicode end to end (#726): what a W caller starts a
/// program with reaches it whole (GetCommandLineW, wide argv, `_wcmdln`,
/// CommandLineToArgvW), its narrow forms (GetCommandLineA, argv,
/// `_acmdln`) in the code page; for 32- and 64-bit programs, as their
/// imports call the functions.
#[cfg(test)]
mod unicode_command_lines;
