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
//!
//! On Windows the target's state does not matter: the kernel reads and
//! writes its memory whatever its threads do. Here a process answers
//! whatever its threads do too (#1528): between its calls (`serve`, as
//! each call starts), in every wait of the subsystem (`sync::wait`: the
//! waits on objects, Sleep, keyed events, a blocking pipe read's naps,
//! the message waits), suspended in such a wait, created suspended
//! (`ApiContext::starting`), and, on a CPU of its own, held suspended in
//! its own code or created suspended (the runners' holds:
//! `SystemCalls::serve_requests`). Asked, every thread of it asleep in a
//! wait is woken to look (`ask_with`); a wait that served one looks at
//! what it waits for again and goes on waiting, its deadline the same.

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
    MapView { section: u32, protect: u32, offset: u64, size: u64, address: u64 },
    /// Unmap the view at `address` there (NtUnmapViewOfSection).
    UnmapView { address: u64 },
    /// Share its own event, mutex, semaphore or waitable timer `handle`
    /// (`sync::share`), for another process to duplicate it out (#1450).
    /// Served at its next call and by its waits (`serve`), and by a
    /// thread of it waiting for another's share (`serve_shares`).
    Share { handle: u32 },
    /// The name of the file mapped at `address` there
    /// (MemoryMappedFilenameInformation, GetMappedFileName: #1410): the
    /// answer is the name in UTF-8, or the status.
    MappedName { address: u64 },
}

/// The answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    Bytes(Vec<u8>),
    Value(u64),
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
/// does not answer — not running, ended, or too busy).
pub fn ask(pid: u32, request: Request) -> Option<Reply> {
    ask_with(pid, request, || {})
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
    // not answer soon (it sleeps where the wake does not reach, on a host
    // stack inside a callback; its wait ended and it went back to its
    // code).
    let mut woke_all = share;
    loop {
        if !woke_all && started.elapsed() >= std::time::Duration::from_millis(20) {
            woke_all = true;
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
    if WAITING.load(Ordering::Relaxed) == 0 {
        return false;
    }
    let pid = ctx.shared.borrow().pid;
    let last_error = ctx.shared.borrow().last_error;
    let mut served = false;
    loop {
        let next = {
            let mut board = board();
            let next = board.channels.get_mut(&pid).and_then(|c| (!c.requests.is_empty()).then(|| c.requests.remove(0)));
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

/// Serve the shares other processes asked of this one (`Request::Share`,
/// #1450), and nothing else: what a thread of it that has no memory at
/// hand does while it waits for another's answer (`share_out`: two
/// processes duplicating out of each other at once). Whether it served
/// one. While none is asked anywhere it costs one look at a counter.
pub fn serve_shares(ctx: &ApiContext) -> bool {
    if WAITING.load(Ordering::Relaxed) == 0 {
        return false;
    }
    let pid = ctx.shared.borrow().pid;
    let mut served = false;
    loop {
        let next = {
            let mut board = board();
            let next = board.channels.get_mut(&pid).and_then(|c| {
                let at = c.requests.iter().position(|(_, r)| matches!(r, Request::Share { .. }))?;
                Some(c.requests.remove(at))
            });
            if next.is_some() {
                WAITING.fetch_sub(1, Ordering::Relaxed);
            }
            next
        };
        let Some((id, Request::Share { handle })) = next else {
            return served;
        };
        let reply = share(ctx, handle);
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
/// woken to; the caller serves meanwhile the shares asked of its own
/// process (two processes duplicating out of each other at once). Whether
/// it is shared now: false when it is no such handle there, or `source`
/// does not answer (`PATIENCE`); `Err(ended)` when `source` ended before it
/// answered (`ended`: the error the caller gives for an ended source).
pub fn share_out(ctx: &ApiContext, source: u32, handle: u32, ended: u32) -> Result<bool, u32> {
    if !serving(source) {
        return if kobj::exit_code(source).is_some() { Err(ended) } else { Ok(false) };
    }
    match ask_with(source, Request::Share { handle }, || {
        serve_shares(ctx);
    }) {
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

/// Do one request, here.
pub fn perform(ctx: &ApiContext, memory: &mut dyn GuestMemory, request: Request) -> Reply {
    const PARTIAL_COPY: u32 = 299;
    match request {
        Request::Read { address, size } => match memory.read_bytes(address as u32, size as usize) {
            Some(bytes) if address >> 32 == 0 => Reply::Bytes(bytes),
            _ => Reply::Failed(PARTIAL_COPY),
        },
        Request::Write { address, bytes } => {
            if address >> 32 == 0 && memory.write_bytes(address as u32, &bytes).is_some() {
                Reply::Value(bytes.len() as u64)
            } else {
                Reply::Failed(PARTIAL_COPY)
            }
        }
        Request::Alloc { address, size, kind, protect } => {
            let at = call(ctx, memory, "VirtualAlloc", &[address as u32, size as u32, kind, protect]);
            if at == 0 {
                Reply::Failed(ctx.shared.borrow().last_error)
            } else {
                Reply::Value(u64::from(at))
            }
        }
        Request::Protect { address, size, protect } => {
            let scratch = ctx.shared.borrow_mut().heap.alloc(8).unwrap_or(0);
            let done = call(ctx, memory, "VirtualProtect", &[address as u32, size as u32, protect, scratch]);
            let old = memory.read_u32(scratch).unwrap_or(0);
            ctx.shared.borrow_mut().heap.free(scratch);
            if done == 0 {
                Reply::Failed(ctx.shared.borrow().last_error)
            } else {
                Reply::Value(u64::from(old))
            }
        }
        Request::Free { address, size, kind } => {
            if call(ctx, memory, "VirtualFree", &[address as u32, size as u32, kind]) == 0 {
                Reply::Failed(ctx.shared.borrow().last_error)
            } else {
                Reply::Value(1)
            }
        }
        Request::Query { address } => {
            let size = 6 * memory.ptr_size() + 12;
            let scratch = ctx.shared.borrow_mut().heap.alloc(64).unwrap_or(0);
            let written = call(ctx, memory, "VirtualQuery", &[address as u32, scratch, size]);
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
        Request::MapView { section, protect, offset, size, address } => {
            match crate::win32::ntfile::map_here(ctx, memory, section, protect, offset, size, address) {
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
    }
}

/// Map a view of `section`, one of the caller's handles, in process
/// `pid` (NtMapViewOfSection with another process's handle, #208): the
/// process gets a handle of its own to the section for as long as it
/// takes to map it (the view keeps the section's memory, as on Windows),
/// and maps it as NtMapViewOfSection would there. (The view's address and
/// size), or the Win32 error.
pub fn map_view(ctx: &ApiContext, section: u32, pid: u32, protect: u32, offset: u64, size: u64, address: u64) -> Result<(u64, u64), u32> {
    let me = ctx.shared.borrow().pid;
    // Only the sections processes share (`ipc`'s, in the paging file)
    // can be mapped in another.
    let shared = kobj::with(|k| matches!(k.get(me, section), Some(kobj::Object::Section { .. } | kobj::Object::ReservedSection { .. })));
    if !shared {
        return Err(6); // ERROR_INVALID_HANDLE
    }
    let theirs = kobj::with(|k| k.duplicate(me, section, pid, None)).ok_or(6u32)?;
    let reply = ask(pid, Request::MapView { section: theirs, protect, offset, size, address });
    kobj::with(|k| k.close(pid, theirs));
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
pub fn unmap_view(pid: u32, address: u64) -> bool {
    let reply = ask(pid, Request::UnmapView { address });
    if std::env::var_os("OTW_TRACE_REMOTE").is_some() {
        eprintln!("[remote] NtUnmapViewOfSection in {pid:#x} at {address:#x}: {reply:x?}");
    }
    matches!(reply, Some(Reply::Value(_)))
}

/// Whether `pid` can be asked now.
pub fn serving(pid: u32) -> bool {
    board().serving.contains(&pid)
}

#[cfg(all(test, feature = "std"))]
#[path = "remote_tests.rs"]
mod tests;
