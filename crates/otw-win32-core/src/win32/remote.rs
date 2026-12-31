//! Another process's memory: ReadProcessMemory, WriteProcessMemory,
//! VirtualAllocEx and their kin on a process other than the caller.
//!
//! Each process's memory belongs to the thread (or kernel task) that runs
//! it, so the caller does not touch it: it asks, and the process does the
//! work in its own context and answers. A process serves these requests
//! while it waits to be resumed (created suspended: loaded, its memory
//! mapped, not yet run) and, once running, between its calls into the
//! subsystem. That is what a sandbox's broker needs: it creates its
//! target suspended, then reads the target's PEB and headers, allocates
//! and writes its interception thunks, patches the target's NTDLL and
//! sets the target's variables, all before the target runs.
//!
//! A process is asked the same way to share an event, mutex, semaphore or
//! waitable timer of its own another duplicates out of it (#1450).
//! (A process created suspended answers before it first came to be asked,
//! `can_ask`.)
//!
//! On Windows the target's state does not matter: the kernel reads and
//! writes its memory whatever its threads do. Here a process answers
//! whatever its threads do too (#1528): between its calls (`serve`, as
//! each call starts), in every wait of the subsystem (`sync::wait`: the
//! waits on objects, Sleep, keyed events, a blocking pipe read's naps,
//! the message waits), suspended in such a wait, created suspended
//! (`ApiContext::starting`), and, on a CPU of its own, held suspended in
//! its own code or created suspended (the runners' holds:
//! `SystemCalls::serve_requests`). Since #1533 too while it waits for
//! another's answer (`ask`: two processes asking each other at once), in
//! the C runtime's blocking pipe reads (`wait_change`; its console reads
//! are waits as any, `console_base::reads`, #2633) and in the modal loops'
//! waits for input, and since #1545 while it plays a sound to its end,
//! tries a connect again, or waits for an installer's custom action. Asked,
//! a thread of it asleep in a wait is woken to look (`ask_with`); a wait
//! that served one looks at what it waits for again and goes on waiting,
//! its deadline the same.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

use crate::kernel::pe::ImportName;
use crate::win32::{kobj, ApiContext, GuestMemory};

/// What one process asks of another's memory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Read { address: u64, size: u32 },
    Write { address: u64, bytes: Vec<u8> },
    /// VirtualAlloc there (address, size, allocation type, protection).
    Alloc { address: u64, size: u64, kind: u32, protect: u32 },
    /// VirtualProtect there; the answer is the old protection.
    Protect { address: u64, size: u64, protect: u32 },
    Free { address: u64, size: u64, kind: u32 },
    /// VirtualQuery there: the MEMORY_BASIC_INFORMATION.
    Query { address: u64 },
    /// Its PEB's address (NtQueryInformationProcess).
    Peb,
    /// A thread of it, by id (NtQueryInformationThread, #1327): the
    /// answer is its TEB and its start address, 8 bytes each.
    Thread { id: u32 },
    /// Map a view of a section there (NtMapViewOfSection, #208): its
    /// handle to the section (given to it for the request), the view's
    /// page protection, offset, size (0: the rest of the section) and
    /// address (0: anywhere). The answer is the view's address and size.
    /// `image`: the handle is to an executable's file mapped as an image
    /// (SEC_IMAGE, #2349).
    MapView { section: u32, protect: u32, offset: u64, size: u64, address: u64, image: bool },
    /// Unmap the view at `address` there (NtUnmapViewOfSection).
    UnmapView { address: u64 },
    /// Share its own event, mutex, semaphore or waitable timer `handle`
    /// (`sync::share`), for another process to duplicate it out (#1450).
    /// Served at its next call and by its waits (`serve`), as every
    /// request is, and by a thread of it waiting for another's answer
    /// (`ask`).
    Share { handle: u32 },
    /// The name of the file mapped at `address` there
    /// (MemoryMappedFilenameInformation, GetMappedFileName: #1410): the
    /// answer is the name in UTF-8, or the status.
    MappedName { address: u64 },
    /// The registers of thread `id` of it, suspended (GetThreadContext,
    /// #1108): the answer is `Reply::Registers`. Its first thread before
    /// it first runs: its initial context (`sync::note_first_start`).
    /// `wow64`: for Wow64GetThreadContext, which a 64-bit process's thread
    /// refuses (ERROR_INVALID_PARAMETER).
    Context { id: u32, wow64: bool },
    /// SetThreadContext of thread `id` of it, suspended (#1108): the byte
    /// ranges `parts` of the CONTEXT `context` (AMD64's, ARM64's or x86's
    /// as `x64` and `arm64` say) put in its registers; `wow64` as for
    /// `Context`.
    SetContext { id: u32, context: Vec<u8>, parts: Vec<(usize, usize)>, x64: bool, arm64: bool, wow64: bool },
}

/// The answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    Bytes(Vec<u8>),
    Value(u64),
    /// A thread's registers (`Request::Context`).
    Registers(Box<crate::kernel::memory::FullRegisters>),
    /// It could not be done (ERROR_PARTIAL_COPY, ERROR_INVALID_ADDRESS…).
    Failed(u32),
}

#[derive(Default)]
struct Channel {
    /// Requests waiting to be served, with their numbers.
    requests: Vec<(u64, Request)>,
    replies: HashMap<u64, Reply>,
}

#[derive(Default)]
struct Board {
    channels: HashMap<u32, Channel>,
    /// Processes that serve requests now (loaded; suspended or running).
    serving: std::collections::HashSet<u32>,
    next: u64,
}

fn board() -> MutexGuard<'static, Board> {
    static BOARD: OnceLock<Mutex<Board>> = OnceLock::new();
    BOARD.get_or_init(|| Mutex::new(Board::default())).lock().unwrap_or_else(|p| p.into_inner())
}

/// Requests waiting anywhere: a process between calls only looks when
/// there are some.
static WAITING: AtomicUsize = AtomicUsize::new(0);

/// How long a caller waits for a process that does not answer.
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(10);

/// Process `pid` can be asked now (its memory is there).
pub fn open(pid: u32) {
    board().serving.insert(pid);
    kobj::notify();
}

/// Process `pid` ended: requests to it fail.
pub fn close(pid: u32) {
    {
        let mut board = board();
        board.serving.remove(&pid);
        if let Some(channel) = board.channels.get_mut(&pid) {
            let gone: Vec<u64> = channel.requests.drain(..).map(|(id, _)| id).collect();
            WAITING.fetch_sub(gone.len(), Ordering::Relaxed);
            for id in gone {
                channel.replies.insert(id, Reply::Failed(299));
            }
        }
    }
    kobj::notify();
}

/// Ask process `pid` to do `request` and wait for its answer (`None`: it
/// does not answer — not running, ended, or too busy). Meanwhile the
/// caller (`ctx` and `memory`: its process and thread) serves whatever is
/// asked of its own process (#1533): two processes asking each other at
/// the same moment, each with one thread (a debugger or crash handler and
/// its target, a sandbox's broker reading its target while the target
/// duplicates a handle into it or reads its PEB), answer each other at
/// once rather than both waiting out `PATIENCE`.
pub fn ask(ctx: &ApiContext, memory: &mut dyn GuestMemory, pid: u32, request: Request) -> Option<Reply> {
    ask_with(pid, request, || {
        serve_synced(ctx, memory);
    })
}

/// Whether any process is asked anything now: one look at a counter, all
/// a wait costs while none is.
pub fn asked() -> bool {
    WAITING.load(Ordering::Relaxed) != 0
}

/// `serve`, from a thread that waited without the lock (other CPUs of its
/// process may have changed its address space meanwhile: `sync_memory`
/// first, as the waits do). While nothing is asked anywhere it costs one
/// look at a counter. For a call that waits in a loop of its own.
pub fn serve_synced(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    if !asked() {
        return false;
    }
    memory.sync_memory();
    serve(ctx, memory)
}

/// Wait (without the lock) for a change after `generation`, or `timeout`,
/// serving first what other processes asked of this one: the wait of a
/// loop that looks again after each change (the C runtime's blocking pipe
/// and console reads, #1533). Served, it returns at once, for the loop to
/// look again. While nothing is asked anywhere it costs one look at a
/// counter more than `kobj::wait_change`; a request posted after that look
/// changes the generation (`ask_with` notifies), so the wait does not
/// sleep past it.
pub fn wait_change(ctx: &ApiContext, memory: &mut dyn GuestMemory, generation: u64, timeout: std::time::Duration) {
    if serve_synced(ctx, memory) {
        return;
    }
    crate::kernel::lock::unlocked(|| kobj::wait_change(generation, timeout));
}

/// `ask`, doing `meanwhile` (with the caller's process's lock) each time
/// it looks for the answer. A share wakes every thread of `pid` that
/// sleeps in a wait, one of which serves it (#1450); the other requests
/// wake one of them, which serves it and every other waiting (#1528: a
/// process blocked for good in a wait answers at once). The others are
/// served too by whichever of its threads looks next. A
/// process that ended, unasked, is given up on at once, not after the
/// `PATIENCE` meant for one that is still about to answer.
fn ask_with(pid: u32, request: Request, mut meanwhile: impl FnMut()) -> Option<Reply> {
    let share = matches!(request, Request::Share { .. });
    let id = {
        let mut board = board();
        board.next += 1;
        let id = board.next;
        board.channels.entry(pid).or_default().requests.push((id, request));
        // Counted as it is posted, under the board's lock: a call of
        // `pid` that sees the request there (or anything that follows)
        // sees the count, and serves it; counted after, it could look at
        // a count of 0 and skip it (#1471).
        WAITING.fetch_add(1, Ordering::Relaxed);
        id
    };
    kobj::notify();
    if share {
        kobj::wake_process(pid);
    } else {
        kobj::wake_one_of_process(pid);
    }
    let started = std::time::Instant::now();
    // Whether all its sleeping threads were woken: when the one woken did
    // not answer soon. A thread asleep inside a callback is woken as any
    // (on the runner's one host thread the sleeper is the one that runs
    // them all; on a CPU of its own it sleeps on its own parker), and one
    // whose wait ended as it was woken hands the request on (`hand_on`),
    // so this finds little to do: threads that all look or run (#1545;
    // with OTW_TRACE_REMOTE the log says each time).
    let mut woke_all = share || only_first_wake();
    loop {
        if !woke_all && started.elapsed() >= std::time::Duration::from_millis(20) {
            woke_all = true;
            if std::env::var_os("OTW_TRACE_REMOTE").is_some() {
                eprintln!("[remote] process {pid:#x} has not answered for 20 ms: all its waiting threads woken");
            }
            kobj::wake_process(pid);
        }
        // The change count before the look (`meanwhile` too): a request
        // of its own process or the answer posted after it ends the sleep
        // below at once, not after the sleep's 20 ms (#1471).
        let generation = kobj::generation();
        meanwhile();
        // (Looked at before the board's lock is taken: `kobj`'s is not
        // taken under it.)
        let ended = kobj::exit_code(pid).is_some();
        {
            let mut board = board();
            if let Some(reply) = board.channels.get_mut(&pid).and_then(|c| c.replies.remove(&id)) {
                return Some(reply);
            }
            // (Ended and no longer serving: `close` answered what it
            // had, so nothing will answer this. One not yet serving that
            // has not ended is still on its way: `starting`.)
            let gone = ended && !board.serving.contains(&pid);
            if gone || started.elapsed() > PATIENCE {
                // Withdraw it.
                if let Some(channel) = board.channels.get_mut(&pid) {
                    let before = channel.requests.len();
                    channel.requests.retain(|(other, _)| *other != id);
                    WAITING.fetch_sub(before - channel.requests.len(), Ordering::Relaxed);
                }
                return None;
            }
        }
        crate::kernel::lock::unlocked(|| kobj::wait_change(generation, std::time::Duration::from_millis(20)));
    }
}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    static ONLY_FIRST_WAKE: core::cell::Cell<bool> = core::cell::Cell::new(false);
}

/// This host thread's requests wake the process asked once, not again
/// after 20 ms (a test's): a wake that does not reach a thread that
/// serves it leaves the request unanswered, whatever the host's load.
#[cfg(any(test, feature = "testing"))]
pub fn only_first_wake_on_this_thread() {
    ONLY_FIRST_WAKE.with(|only| only.set(true));
}

fn only_first_wake() -> bool {
    #[cfg(any(test, feature = "testing"))]
    return ONLY_FIRST_WAKE.with(|only| only.get());
    #[cfg(not(any(test, feature = "testing")))]
    false
}

/// A thread of `ctx`'s process leaves its wait: what others asked of the
/// process and nobody has served yet is another waiting thread's. The one
/// woken for it may have been on its way out of its wait: back in the
/// program's code, it serves nothing before its next call, and the others
/// slept on until the asker woke them all 20 ms later (#1545).
pub fn hand_on(ctx: &ApiContext) {
    if !asked() {
        return;
    }
    let pid = ctx.shared.borrow().pid;
    let waiting = board().channels.get(&pid).is_some_and(|c| !c.requests.is_empty());
    if waiting {
        kobj::wake_one_of_process(pid);
    }
}

/// How many requests to process `pid` wait to be served: what tells a
/// test that a process asked another, without measuring time (#1471).
#[cfg(test)]
pub(crate) fn asked_of(pid: u32) -> usize {
    board().channels.get(&pid).map_or(0, |c| c.requests.len())
}

/// Serve what other processes asked of this one (`ctx` and `memory` are
/// its own), whatever its thread is doing: about to make a call, asleep
/// in a wait, held suspended (#1528). Whether it served one. The thread's
/// last error is its own again afterwards (a request's VirtualAlloc that
/// failed sets it, and a GetLastError of the program's own, or the wait
/// it is in, must not see that).
pub fn serve(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    // Other processes' COM calls into this one's multithreaded apartment:
    // its threads for them (#1673).
    crate::win32::nt6::xcall::look(ctx, memory);
    if WAITING.load(Ordering::Relaxed) == 0 {
        return false;
    }
    let pid = ctx.shared.borrow().pid;
    let last_error = ctx.shared.borrow().last_error;
    let me = memory.current_thread();
    // (The first thread not yet run answers from its initial context.)
    let me = if ctx.shared.borrow().sync.first_start.as_ref().is_some_and(|s| s.thread == me) { 0 } else { me };
    // (Its own registers it gives once it has stopped, in its wait or
    // held at its call's return: not at the start of a call, where it has
    // not yet, #1570. Another of its threads, or it then, answers.)
    let later = |request: &Request| matches!(request, Request::Context { id, .. } | Request::SetContext { id, .. } if *id == me && crate::kernel::suspend::parked(me).is_none());
    let mut served = false;
    loop {
        let next = {
            let mut board = board();
            let next = board.channels.get_mut(&pid).and_then(|c| c.requests.iter().position(|(_, r)| !later(r)).map(|at| c.requests.remove(at)));
            if next.is_some() {
                WAITING.fetch_sub(1, Ordering::Relaxed);
            }
            next
        };
        let Some((id, request)) = next else {
            if served {
                ctx.shared.borrow_mut().last_error = last_error;
            }
            return served;
        };
        let reply = perform(ctx, memory, request);
        board().channels.entry(pid).or_default().replies.insert(id, reply);
        kobj::notify();
        served = true;
    }
}

/// Share this process's `handle` for another (`Request::Share`).
fn share(ctx: &ApiContext, handle: u32) -> Reply {
    if crate::win32::sync::share(ctx, handle) {
        Reply::Value(1)
    } else {
        Reply::Failed(6) // ERROR_INVALID_HANDLE: no such object here
    }
}

/// Process `source` shares its own event, mutex, semaphore or waitable
/// timer `handle` (one it never shared: its state is its own, #102), for
/// the caller to duplicate it out of it as it was shared (#1450): asked,
/// it does so at its next call, or one of its threads asleep in a wait is
/// woken to; the caller serves meanwhile what is asked of its own process
/// (`ask`: two processes duplicating out of each other at once, or one
/// reading the other's memory as that one duplicates out of it). Whether
/// it is shared now: false when it is no such handle there, or `source`
/// does not answer (`PATIENCE`); `Err(ended)` when `source` ended before it
/// answered (`ended`: the error the caller gives for an ended source).
/// One created suspended that has not yet come to be asked (`starting`)
/// is asked all the same, as for its memory (`can_ask`, #1533).
pub fn share_out(ctx: &ApiContext, memory: &mut dyn GuestMemory, source: u32, handle: u32, ended: u32) -> Result<bool, u32> {
    if !can_ask(source) {
        return if kobj::exit_code(source).is_some() { Err(ended) } else { Ok(false) };
    }
    match ask(ctx, memory, source, Request::Share { handle }) {
        Some(Reply::Value(_)) => Ok(true),
        // (`close`: it ended with the request unanswered.)
        Some(Reply::Failed(299)) => Err(ended),
        // (It ended before it was asked: given up on at once.)
        None if kobj::exit_code(source).is_some() => Err(ended),
        _ => Ok(false),
    }
}

fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
}

/// [`call`] with the arguments whole in a 64-bit process (NTDLL's own
/// VirtualAlloc and kin, which take addresses above 4 GiB), cut to 32
/// bits in a 32-bit one.
fn call_whole(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u64 {
    if memory.ptr_size() == 8 {
        return crate::win32::nt::call(ctx, memory, name, args).map_or(0, |o| o.wide.unwrap_or(u64::from(o.value)));
    }
    let cut: Vec<u32> = args.iter().map(|&a| a as u32).collect();
    u64::from(call(ctx, memory, name, &cut))
}

/// Do one request, here.
pub fn perform(ctx: &ApiContext, memory: &mut dyn GuestMemory, request: Request) -> Reply {
    const PARTIAL_COPY: u32 = 299;
    match request {
        // (A 64-bit process's addresses whole: the MSYS2 runtime's fork
        // writes its stack at 0x6_0000_0000 and its heap at 0x8_0000_0000
        // into the child, #1894.)
        Request::Read { address, size } => match memory.read_bytes_at(address, size as usize) {
            Some(bytes) if memory.ptr_size() == 8 || address >> 32 == 0 => Reply::Bytes(bytes),
            _ => Reply::Failed(PARTIAL_COPY),
        },
        // (No bytes: whether WriteProcessMemory is done there, #2406.)
        Request::Write { address, bytes } if bytes.is_empty() => match crate::win32::xview::takes_no_bytes(ctx, memory, address) {
            true => Reply::Value(0),
            false => Reply::Failed(PARTIAL_COPY),
        },
        Request::Write { address, bytes } => {
            if (memory.ptr_size() == 8 || address >> 32 == 0) && memory.write_bytes_at(address, &bytes).is_some() {
                Reply::Value(bytes.len() as u64)
            } else {
                // (The pages before the first it cannot write are
                // written, and counted: `xmap2349.c`, #2349.)
                match crate::win32::xview::write_pages(memory, address, &bytes) {
                    0 => Reply::Failed(PARTIAL_COPY),
                    written => Reply::Value(written),
                }
            }
        }
        Request::Alloc { address, size, kind, protect } => {
            let at = call_whole(ctx, memory, "VirtualAlloc", &[address, size, kind.into(), protect.into()]);
            if at == 0 {
                Reply::Failed(ctx.shared.borrow().last_error)
            } else {
                Reply::Value(at)
            }
        }
        Request::Protect { address, size, protect } => {
            let scratch = ctx.shared.borrow_mut().heap.alloc(8).unwrap_or(0);
            let done = call_whole(ctx, memory, "VirtualProtect", &[address, size, protect.into(), scratch.into()]);
            let old = memory.read_u32(scratch).unwrap_or(0);
            ctx.shared.borrow_mut().heap.free(scratch);
            if done == 0 {
                Reply::Failed(ctx.shared.borrow().last_error)
            } else {
                Reply::Value(u64::from(old))
            }
        }
        Request::Free { address, size, kind } => {
            if call_whole(ctx, memory, "VirtualFree", &[address, size, kind.into()]) == 0 {
                Reply::Failed(ctx.shared.borrow().last_error)
            } else {
                Reply::Value(1)
            }
        }
        Request::Query { address } => {
            let size = 6 * memory.ptr_size() + 12;
            let scratch = ctx.shared.borrow_mut().heap.alloc(64).unwrap_or(0);
            let written = call_whole(ctx, memory, "VirtualQuery", &[address, scratch.into(), size.into()]) as u32;
            // The structure, not the room it was given.
            let bytes = memory.read_bytes(scratch, written.min(size) as usize).unwrap_or_default();
            ctx.shared.borrow_mut().heap.free(scratch);
            if written == 0 {
                Reply::Failed(87)
            } else {
                Reply::Bytes(bytes)
            }
        }
        Request::Peb => {
            let teb = memory.current_tib();
            let peb = if memory.ptr_size() == 8 { memory.read_u64(teb + 0x60).unwrap_or(0) } else { u64::from(memory.read_u32(teb + 0x30).unwrap_or(0)) };
            Reply::Value(peb)
        }
        Request::Thread { id } => {
            let (teb, start) = crate::win32::sync::thread_facts(ctx, memory, id);
            Reply::Bytes([teb.to_le_bytes(), start.to_le_bytes()].concat())
        }
        Request::MapView { section, protect, offset, size, address, image } => {
            match crate::win32::xview::map_given(ctx, memory, section, protect, offset, size, address, image) {
                Ok((view, length)) => {
                    let mut bytes = view.to_le_bytes().to_vec();
                    bytes.extend_from_slice(&length.to_le_bytes());
                    Reply::Bytes(bytes)
                }
                Err(code) => Reply::Failed(code),
            }
        }
        Request::UnmapView { address } => {
            if address >> 32 == 0 && crate::win32::ntfile::unmap_here(ctx, memory, address as u32) {
                Reply::Value(1)
            } else {
                Reply::Failed(487) // ERROR_INVALID_ADDRESS
            }
        }
        Request::Share { handle } => share(ctx, handle),
        Request::MappedName { address } => match crate::win32::vmem::mapped_name::here(ctx, memory, address) {
            Ok(name) => Reply::Bytes(name.into_bytes()),
            Err(status) => Reply::Failed(status),
        },
        Request::Context { wow64: true, .. } | Request::SetContext { wow64: true, .. } if memory.ptr_size() == 8 => Reply::Failed(87),
        Request::Context { id, .. } => match crate::win32::sync::registers_here(ctx, memory, id) {
            Some(full) => Reply::Registers(Box::new(full)),
            None => Reply::Failed(50), // ERROR_NOT_SUPPORTED
        },
        Request::SetContext { id, context, parts, x64, arm64, .. } => {
            let set = crate::win32::sync::set_registers_here(ctx, memory, id, |registers| {
                *registers = crate::win32::nt6::merged_context(registers, &context, &parts, x64, arm64);
            });
            if set { Reply::Value(1) } else { Reply::Failed(50) }
        }
    }
}

/// Map a view of `section`, one of the caller's handles, in process
/// `pid` (NtMapViewOfSection with another process's handle, #208): the
/// process gets a handle of its own to the section for as long as it
/// takes to map it (the view keeps the section's memory, as on Windows),
/// and maps it as NtMapViewOfSection would there. (The view's address and
/// size), or the Win32 error.
pub fn map_view(ctx: &ApiContext, memory: &mut dyn GuestMemory, section: u32, pid: u32, protect: u32, offset: u64, size: u64, address: u64) -> Result<(u64, u64), u32> {
    // A section processes share (`ipc`'s, in the paging file), or a
    // file's mapping, an executable's too (#2349: `xview::lend`), which
    // the process takes in for the view and closes itself.
    let (theirs, image, closes) = crate::win32::xview::lend(ctx, section, pid)?;
    let reply = ask(ctx, memory, pid, Request::MapView { section: theirs, protect, offset, size, address, image });
    if !closes || reply.is_none() {
        kobj::with(|k| k.close(pid, theirs));
    }
    if std::env::var_os("OTW_TRACE_REMOTE").is_some() {
        eprintln!("[remote] NtMapViewOfSection {section:#x} in {pid:#x} at {address:#x}: {reply:x?}");
    }
    match reply {
        Some(Reply::Bytes(bytes)) if bytes.len() == 16 => {
            let word = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap_or([0; 8]));
            Ok((word(0), word(8)))
        }
        Some(Reply::Failed(code)) => Err(code),
        _ => Err(299), // ERROR_PARTIAL_COPY: it did not answer
    }
}

/// Unmap the view at `address` in process `pid`.
pub fn unmap_view(ctx: &ApiContext, memory: &mut dyn GuestMemory, pid: u32, address: u64) -> bool {
    let reply = ask(ctx, memory, pid, Request::UnmapView { address });
    if std::env::var_os("OTW_TRACE_REMOTE").is_some() {
        eprintln!("[remote] NtUnmapViewOfSection in {pid:#x} at {address:#x}: {reply:x?}");
    }
    matches!(reply, Some(Reply::Value(_)))
}

/// Whether `pid` can be asked now.
pub fn serving(pid: u32) -> bool {
    board().serving.contains(&pid)
}

/// Whether `pid` answers when asked: it serves now, or it was created
/// suspended and is about to (CreateProcess returned before the child
/// came to wait for its resume in `starting`; a sandbox or a launcher
/// reads and patches it right away), as ReadProcessMemory finds (#1533).
pub fn can_ask(pid: u32) -> bool {
    serving(pid) || crate::win32::spawn::suspended(pid)
}

#[cfg(all(any(test, feature = "testing"), feature = "std"))]
#[path = "remote_testing.rs"]
pub mod testing;

#[cfg(all(test, feature = "std"))]
#[path = "remote_tests.rs"]
mod tests;

#[cfg(all(test, feature = "std"))]
#[path = "remote_high_tests.rs"]
mod high_tests;
