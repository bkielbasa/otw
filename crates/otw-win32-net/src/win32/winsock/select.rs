//! `select`: fd_sets, readiness and the wait off the CPU (#1560: moved
//! out of `winsock.rs`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::blocking::End;

/// The sockets of the fd_set at `va`, whole (a 64-bit program's may be
/// above 4 GiB, #2021).
pub(super) fn read_fd_set(memory: &mut dyn GuestMemory, va: u64) -> Option<Vec<u32>> {
    if va == 0 {
        return Some(Vec::new());
    }
    let count = memory.read_u32_at(va)? as usize;
    if count > FD_SETSIZE {
        return None;
    }
    // fd_set: a count, then SOCKETs (pointer-sized, so aligned to 8 in a
    // 64-bit process).
    let size = u64::from(memory.ptr_size());
    let mut sockets = Vec::with_capacity(count);
    for index in 0..count {
        sockets.push(memory.read_ptr_at(va.wrapping_add(size + index as u64 * size))? as u32);
    }
    Some(sockets)
}

pub(super) fn write_fd_set(memory: &mut dyn GuestMemory, va: u64, sockets: &[u32]) -> Option<()> {
    if va == 0 {
        return Some(());
    }
    let count = sockets.len().min(FD_SETSIZE);
    memory.write_u32_at(va, count as u32)?;
    let size = u64::from(memory.ptr_size());
    for (index, socket) in sockets.iter().take(count).enumerate() {
        memory.write_ptr_at(va.wrapping_add(size + index as u64 * size), *socket as u64)?;
    }
    Some(())
}

/// Whether `select` sees `entry` readable (`events::ready`, which
/// WSAPoll and the selections ask too, #1594).
pub(super) fn is_readable(entry: &mut SocketEntry, program: &str) -> bool {
    events::readable(entry, program)
}

/// A `select` waiting off the CPU: its deadline and the sockets it reads
/// and writes.
pub(super) struct PendingSelect {
    pub(super) deadline: Option<Instant>,
    read: Vec<u32>,
    write: Vec<u32>,
    /// A WSAPoll's sockets and the events asked (#1594).
    poll: Vec<(u32, u16)>,
    /// CancelIoEx of one of its sockets came (#1579), or closesocket
    /// (#1715).
    pub(super) ended: Option<End>,
}

impl PendingSelect {
    /// A WSAPoll waiting off the CPU.
    pub(super) fn poll(deadline: Option<Instant>, sockets: Vec<(u32, u16)>) -> Self {
        Self { deadline, read: Vec::new(), write: Vec::new(), poll: sockets, ended: None }
    }
}

/// Whether a thread waiting in `select` can go on: `None` when it is not
/// in `select`.
pub fn select_ready(shared: &mut SharedState, thread: u32) -> Option<bool> {
    let state = shared.ext.find_mut::<WinSockState>()?;
    let pending = state.selects.get(&thread)?;
    if pending.ended.is_some() || pending.deadline.is_some_and(|deadline| Instant::now() >= deadline) {
        return Some(true);
    }
    if !pending.poll.is_empty() {
        let sockets = pending.poll.clone();
        return Some(super::poll::any_due(shared, &sockets));
    }
    let (read, write) = (pending.read.clone(), pending.write.clone());
    // (A socket's copy is the socket, #1553.)
    let read: Vec<u32> = read.iter().map(|&h| file_handle::own(shared, h)).collect();
    let write: Vec<u32> = write.iter().map(|&h| file_handle::own(shared, h)).collect();
    // (AF_UNIX sockets, #2175.)
    let unix = read.iter().any(|&h| super::unix::look(shared, h).is_some_and(|l| l.read)) || write.iter().any(|&h| super::unix::look(shared, h).is_some_and(|l| l.write));
    if unix {
        return Some(true);
    }
    let state = shared.ext.find_mut::<WinSockState>()?;
    let program = state.program.clone();
    let writable = write.iter().any(|h| state.sockets.get_mut(h).is_some_and(writable));
    Some(writable || read.iter().any(|h| state.entry(*h).is_some_and(|e| !still_connecting(e) && is_readable(e, &program))))
}

/// How long until a thread waiting in `select` or WSAPoll off the CPU
/// goes on by time alone, in ms (`Some(None)`: it has no timeout); `None`
/// when it is not in one (#2251).
pub fn select_due(shared: &mut SharedState, thread: u32) -> Option<Option<u64>> {
    let pending = shared.ext.find::<WinSockState>()?.selects.get(&thread)?;
    if pending.ended.is_some() {
        return Some(Some(0));
    }
    Some(pending.deadline.map(|deadline| deadline.saturating_duration_since(Instant::now()).as_micros().div_ceil(1000) as u64))
}

/// Whether `select` sees `entry` writable: connected (or UDP), and a
/// stream's sends would take more: nothing they took is kept (#1620;
/// `rd-fdw-full-select`, #1618).
fn writable(entry: &mut SocketEntry) -> bool {
    // (Reset under it: writable, `rd-cancel-select`, #1649.)
    // (An AF_UNIX socket's is `unix::look`'s, #2199.)
    entry.end.aborted || !matches!(entry.kind, GuestSocket::Unbound { .. } | GuestSocket::TcpListener { .. } | GuestSocket::Unix) && !still_connecting(entry) && !(matches!(entry.kind, GuestSocket::TcpStream(_)) && entry.unsent.waiting())
}

/// `select`: sockets are polled; while none is ready and the timeout has
/// not passed, a thread that can come off the CPU does (the call is made
/// again when it next runs), so the program's other threads keep running.
/// CancelIoEx(s, NULL) of one of its sockets ends it with WSAEINTR
/// (`bind1246.c cx-select-ov-cix`, #1579).
pub(super) fn select_waiting(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], count: usize) -> ApiOutcome {
    // (Its sets and timeout whole, each time it is made again, #2021.)
    let whole = crate::win32::x64::whole_args(ctx, args);
    let outcome = select_wait(ctx, memory, &whole, count);
    super::blocking::leave(ctx, memory);
    outcome
}

/// CancelIoEx(socket, NULL): the selects off the CPU that look at it end
/// (with WSAEINTR); whether there were any. (One waiting where it stands
/// is `blocking`'s.)
pub(super) fn cancel(ctx: &ApiContext, socket: u32) -> bool {
    closed(ctx, socket, End::Cancelled)
}

/// CancelIoEx(socket, NULL) or closesocket (`end`): the selects and
/// WSAPolls off the CPU that look at it end; whether there were any.
pub(super) fn closed(ctx: &ApiContext, socket: u32, end: End) -> bool {
    let mut shared = ctx.shared.borrow_mut();
    let Some(state) = shared.ext.find_mut::<WinSockState>() else { return false };
    let mut any = false;
    for pending in state.selects.values_mut().filter(|p| p.read.contains(&socket) || p.write.contains(&socket) || p.poll.iter().any(|&(s, _)| s == socket)) {
        pending.ended.get_or_insert(end);
        any = true;
    }
    any
}

/// A select ended by `end`: a cancel's WSAEINTR, a close's sets.
fn ended(ctx: &ApiContext, memory: &mut dyn GuestMemory, whole: &[u64], count: usize, end: End) -> ApiOutcome {
    match end {
        End::Cancelled => fail(ctx.shared.borrow_mut().ext.get_mut::<WinSockState>(), WSAEINTR, count),
        End::Closed { socket, .. } => closed_outcome(&mut ctx.shared.borrow_mut(), memory, whole, count, socket),
    }
}

/// A select ended by closesocket of `closed` (`cl-select-ov-close-end`:
/// 1, the read set left holding it): the closed socket stays in the sets
/// it is in, counted, and the others are looked at as ever. (Windows was
/// seen with that one socket only.)
fn closed_outcome(shared: &mut SharedState, memory: &mut dyn GuestMemory, whole: &[u64], count: usize, closed: u32) -> ApiOutcome {
    let mut total = 0;
    for at in [whole[1], whole[2]] {
        let given = read_fd_set(memory, at).unwrap_or_default();
        let mut ready = Vec::new();
        for &handle in &given {
            let socket = file_handle::own(shared, handle);
            let state = shared.ext.get_mut::<WinSockState>();
            let program = state.program.clone();
            let yes = socket == closed
                || match state.sockets.get_mut(&socket) {
                    Some(entry) if at == whole[1] => !still_connecting(entry) && is_readable(entry, &program),
                    Some(entry) => writable(entry),
                    None => false,
                };
            if yes {
                ready.push(handle);
            }
        }
        total += ready.len();
        let _ = write_fd_set(memory, at, &ready);
    }
    let _ = write_fd_set(memory, whole[3], &[]);
    ok(shared.ext.get_mut::<WinSockState>(), total as u32, count)
}

fn select_wait(ctx: &ApiContext, memory: &mut dyn GuestMemory, whole: &[u64], count: usize) -> ApiOutcome {
    let thread = memory.current_thread();
    // (Taken out first: a `match` on it would hold the borrow through
    // `ended`, which borrows again, #1906.)
    let pending = ctx.shared.borrow_mut().ext.get_mut::<WinSockState>().selects.remove(&thread);
    let deadline = match pending {
        Some(PendingSelect { ended: Some(end), .. }) => return ended(ctx, memory, whole, count, end),
        Some(pending) => pending.deadline,
        None if whole[4] == 0 => None,
        None => {
            let seconds = memory.read_u32_at(whole[4]).unwrap_or(0);
            let micros = memory.read_u32_at(whole[4].wrapping_add(4)).unwrap_or(0);
            Some(Instant::now() + Duration::from_secs(seconds as u64) + Duration::from_micros(micros as u64))
        }
    };
    loop {
        let seen = super::asleep::seen(); // (Before the look, #2254.)
        // (Before the sockets are looked at again: one closed may be a new
        // socket by now, #1715.)
        if let Some(end) = super::blocking::cancelled(ctx, memory) {
            return ended(ctx, memory, whole, count, end);
        }
        let expired = deadline.is_some_and(|deadline| Instant::now() >= deadline);
        if let Some(outcome) = select_poll(&mut ctx.shared.borrow_mut(), memory, whole, count, expired) {
            return outcome;
        }
        let suspended = memory.suspend_thread();
        if std::env::var_os("OTW_TRACE_THREADS").is_some() {
            eprintln!("[thread] {thread} select: not ready, suspended={suspended} deadline in {:?}", deadline.map(|d| d.saturating_duration_since(Instant::now())));
        }
        if suspended {
            let read = read_fd_set(memory, whole[1]).unwrap_or_default();
            let write = read_fd_set(memory, whole[2]).unwrap_or_default();
            ctx.shared.borrow_mut().ext.get_mut::<WinSockState>().selects.insert(thread, PendingSelect { deadline, read, write, poll: Vec::new(), ended: None });
            return ApiOutcome::new(0, count);
        }
        for socket in read_fd_set(memory, whole[1]).unwrap_or_default().into_iter().chain(read_fd_set(memory, whole[2]).unwrap_or_default()) {
            super::blocking::enter(ctx, memory, socket);
        }
        if crate::win32::sync::run_ready_threads(ctx, memory) {
            continue;
        }
        if memory.stopping() {
            return select_poll(&mut ctx.shared.borrow_mut(), memory, whole, count, true).expect("expired");
        }
        // (What another process asked of this one meanwhile, #1533.)
        if crate::win32::remote::serve(ctx, memory) {
            continue;
        }
        super::asleep::sleep(ctx, memory, seen, deadline);
    }
}

/// One look at the sockets of a `select`: the result when some are ready
/// or the time is up.
pub(super) fn select_poll(
    shared: &mut SharedState,
    memory: &mut dyn GuestMemory,
    whole: &[u64],
    count: usize,
    expired: bool,
) -> Option<ApiOutcome> {
    let read = read_fd_set(memory, whole[1]).unwrap_or_default();
    let write = read_fd_set(memory, whole[2]).unwrap_or_default();
    let except = read_fd_set(memory, whole[3]).unwrap_or_default();
    // Windows' select is no way to sleep: with no socket at all (no sets,
    // or empty ones) it fails at once.
    if read.is_empty() && write.is_empty() && except.is_empty() {
        return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAEINVAL, count));
    }
    // A socket's copy (DuplicateHandle's) is the socket, the set keeping
    // the value given (#1553).
    let own = |shared: &SharedState, handle: &u32| file_handle::own(shared, *handle);
    for handle in read.iter().chain(&write).chain(&except) {
        let socket = own(shared, handle);
        if !shared.ext.get_mut::<WinSockState>().sockets.contains_key(&socket) && !super::unix::is_unix(shared, socket) {
            return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAENOTSOCK, count));
        }
    }
    // (AF_UNIX sockets: `unix`, #2175.)
    let unix = |shared: &SharedState, handle: &u32| super::unix::look(shared, own(shared, handle));
    let mut ready_read = Vec::new();
    for handle in &read {
        let socket = own(shared, handle);
        if unix(shared, handle).is_some_and(|l| l.read) {
            ready_read.push(*handle);
        }
        let state = shared.ext.get_mut::<WinSockState>();
        if let Some(entry) = state.sockets.get_mut(&socket) {
            if !still_connecting(entry) && is_readable(entry, &state.program) {
                ready_read.push(*handle);
            }
        }
    }
    let ready_write: Vec<u32> = write
        .iter()
        .copied()
        .filter(|handle| {
            let socket = own(shared, handle);
            unix(shared, handle).is_some_and(|l| l.write) || shared.ext.get_mut::<WinSockState>().sockets.get_mut(&socket).is_some_and(writable)
        })
        .collect();
    // (A TCP socket is never in it here; an AF_UNIX socket whose connect
    // failed is: `ready-after-failed`.)
    let ready_except: Vec<u32> = except.iter().copied().filter(|handle| unix(shared, handle).is_some_and(|l| l.except)).collect();
    let total = ready_read.len() + ready_write.len() + ready_except.len();
    if total == 0 && !expired {
        return None;
    }
    let _ = write_fd_set(memory, whole[1], &ready_read);
    let _ = write_fd_set(memory, whole[2], &ready_write);
    let _ = write_fd_set(memory, whole[3], &ready_except);
    Some(ok(shared.ext.get_mut::<WinSockState>(), total as u32, count))
}

#[cfg(test)]
#[path = "select_tests.rs"]
mod tests;
