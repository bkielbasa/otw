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
    let id = {
        let mut board = board();
        board.next += 1;
        let id = board.next;
        board.channels.entry(pid).or_default().requests.push((id, request));
        id
    };
    WAITING.fetch_add(1, Ordering::Relaxed);
    kobj::notify();
    let started = std::time::Instant::now();
    loop {
        let generation = kobj::generation();
        {
            let mut board = board();
            if let Some(reply) = board.channels.get_mut(&pid).and_then(|c| c.replies.remove(&id)) {
                return Some(reply);
            }
            if started.elapsed() > PATIENCE {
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

/// Serve what other processes asked of this one (`ctx` and `memory` are
/// its own).
pub fn serve<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M) {
    if WAITING.load(Ordering::Relaxed) == 0 {
        return;
    }
    let pid = ctx.shared.borrow().pid;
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
            return;
        };
        let reply = perform(ctx, memory, request);
        board().channels.entry(pid).or_default().replies.insert(id, reply);
        kobj::notify();
    }
}

fn call<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
}

/// Do one request, here.
pub fn perform<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, request: Request) -> Reply {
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
            let bytes = memory.read_bytes(scratch, size as usize).unwrap_or_default();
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
    }
}

/// Whether `pid` can be asked now.
pub fn serving(pid: u32) -> bool {
    board().serving.contains(&pid)
}
