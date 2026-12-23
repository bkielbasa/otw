//! `select`: fd_sets, readiness and the wait off the CPU (#1560: moved
//! out of `winsock.rs`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn read_fd_set(memory: &mut dyn GuestMemory, va: u32) -> Option<Vec<u32>> {
    if va == 0 {
        return Some(Vec::new());
    }
    let count = memory.read_u32(va)? as usize;
    if count > FD_SETSIZE {
        return None;
    }
    // fd_set: a count, then SOCKETs (pointer-sized, so aligned to 8 in a
    // 64-bit process).
    let size = memory.ptr_size();
    let mut sockets = Vec::with_capacity(count);
    for index in 0..count {
        sockets.push(memory.read_ptr(va.wrapping_add(size + index as u32 * size))? as u32);
    }
    Some(sockets)
}

pub(super) fn write_fd_set(memory: &mut dyn GuestMemory, va: u32, sockets: &[u32]) -> Option<()> {
    if va == 0 {
        return Some(());
    }
    let count = sockets.len().min(FD_SETSIZE);
    memory.write_u32(va, count as u32)?;
    let size = memory.ptr_size();
    for (index, socket) in sockets.iter().take(count).enumerate() {
        memory.write_ptr(va.wrapping_add(size + index as u32 * size), *socket as u64)?;
    }
    Some(())
}

pub(super) fn is_readable(entry: &mut SocketEntry, program: &str) -> bool {
    // Probes never block: the socket is non-blocking for the peek and then
    // restored to the guest's mode.
    let restore = !entry.nonblocking;
    let mut probe = [0u8; 1];
    let filter = entry_view(entry);
    match &mut entry.kind {
        GuestSocket::TcpStream(stream) => {
            let _ = stream.set_nonblocking(true);
            let ready = !matches!(stream.peek(&mut probe), Err(ref error) if error.kind() == io::ErrorKind::WouldBlock);
            if restore {
                let _ = stream.set_nonblocking(false);
            }
            ready
        }
        GuestSocket::Udp(socket) => {
            let _ = socket.set_nonblocking(true);
            // Datagrams the firewall drops do not count.
            let ready = !matches!(receive_allowed(socket, &filter, program, &mut probe, true), Err(ref error) if error.kind() == io::ErrorKind::WouldBlock);
            if restore {
                let _ = socket.set_nonblocking(false);
            }
            ready
        }
        GuestSocket::TcpListener { listener, pending } => {
            if !pending.is_empty() {
                return true;
            }
            let _ = listener.set_nonblocking(true);
            match accept_allowed(listener, program) {
                Ok(accepted) => {
                    pending.push_back(accepted);
                    true
                }
                Err(error) => error.kind() != io::ErrorKind::WouldBlock,
            }
        }
        GuestSocket::Unbound { .. } => false,
    }
}

/// A `select` waiting off the CPU: its deadline and the sockets it reads
/// and writes.
pub(super) struct PendingSelect {
    deadline: Option<Instant>,
    read: Vec<u32>,
    write: Vec<u32>,
}

/// Whether a thread waiting in `select` can go on: `None` when it is not
/// in `select`.
pub fn select_ready(shared: &mut SharedState, thread: u32) -> Option<bool> {
    let state = shared.ext.find_mut::<WinSockState>()?;
    let pending = state.selects.get(&thread)?;
    if pending.deadline.is_some_and(|deadline| Instant::now() >= deadline) {
        return Some(true);
    }
    let (read, write) = (pending.read.clone(), pending.write.clone());
    // (A socket's copy is the socket, #1553.)
    let read: Vec<u32> = read.iter().map(|&h| file_handle::own(shared, h)).collect();
    let write: Vec<u32> = write.iter().map(|&h| file_handle::own(shared, h)).collect();
    let state = shared.ext.find_mut::<WinSockState>()?;
    let program = state.program.clone();
    let writable = write.iter().any(|h| state.sockets.get_mut(h).is_some_and(|e| !matches!(e.kind, GuestSocket::Unbound { .. } | GuestSocket::TcpListener { .. }) && !still_connecting(e)));
    Some(writable || read.iter().any(|h| state.entry(*h).is_some_and(|e| !still_connecting(e) && is_readable(e, &program))))
}

/// `select`: sockets are polled; while none is ready and the timeout has
/// not passed, a thread that can come off the CPU does (the call is made
/// again when it next runs), so the program's other threads keep running.
pub(super) fn select_waiting(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], count: usize) -> ApiOutcome {
    let thread = memory.current_thread();
    let deadline = match ctx.shared.borrow_mut().ext.get_mut::<WinSockState>().selects.remove(&thread) {
        Some(pending) => pending.deadline,
        None if args[4] == 0 => None,
        None => {
            let seconds = memory.read_u32(args[4]).unwrap_or(0);
            let micros = memory.read_u32(args[4].wrapping_add(4)).unwrap_or(0);
            Some(Instant::now() + Duration::from_secs(seconds as u64) + Duration::from_micros(micros as u64))
        }
    };
    loop {
        let expired = deadline.is_some_and(|deadline| Instant::now() >= deadline);
        if let Some(outcome) = select_poll(&mut ctx.shared.borrow_mut(), memory, args, count, expired) {
            return outcome;
        }
        let suspended = memory.suspend_thread();
        if std::env::var_os("OTW_TRACE_THREADS").is_some() {
            eprintln!("[thread] {thread} select: not ready, suspended={suspended} deadline in {:?}", deadline.map(|d| d.saturating_duration_since(Instant::now())));
        }
        if suspended {
            let read = read_fd_set(memory, args[1]).unwrap_or_default();
            let write = read_fd_set(memory, args[2]).unwrap_or_default();
            ctx.shared.borrow_mut().ext.get_mut::<WinSockState>().selects.insert(thread, PendingSelect { deadline, read, write });
            return ApiOutcome::new(0, count);
        }
        if crate::win32::sync::run_ready_threads(ctx, memory) {
            continue;
        }
        if memory.stopping() {
            return select_poll(&mut ctx.shared.borrow_mut(), memory, args, count, true).expect("expired");
        }
        // (What another process asked of this one meanwhile, #1533.)
        if crate::win32::remote::serve(ctx, memory) {
            continue;
        }
        crate::kernel::lock::unlocked(|| std::thread::sleep(Duration::from_millis(2)));
    }
}

/// One look at the sockets of a `select`: the result when some are ready
/// or the time is up.
pub(super) fn select_poll(
    shared: &mut SharedState,
    memory: &mut dyn GuestMemory,
    args: &[u32],
    count: usize,
    expired: bool,
) -> Option<ApiOutcome> {
    let read = read_fd_set(memory, args[1]).unwrap_or_default();
    let write = read_fd_set(memory, args[2]).unwrap_or_default();
    let except = read_fd_set(memory, args[3]).unwrap_or_default();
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
        if !shared.ext.get_mut::<WinSockState>().sockets.contains_key(&socket) {
            return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAENOTSOCK, count));
        }
    }
    let mut ready_read = Vec::new();
    for handle in &read {
        let socket = own(shared, handle);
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
            shared.ext.get_mut::<WinSockState>().sockets.get_mut(&socket).is_some_and(|e| !matches!(e.kind, GuestSocket::Unbound { .. } | GuestSocket::TcpListener { .. }) && !still_connecting(e))
        })
        .collect();
    let ready_except: Vec<u32> = Vec::new();
    let total = ready_read.len() + ready_write.len() + ready_except.len();
    if total == 0 && !expired {
        return None;
    }
    let _ = write_fd_set(memory, args[1], &ready_read);
    let _ = write_fd_set(memory, args[2], &ready_write);
    let _ = write_fd_set(memory, args[3], &ready_except);
    Some(ok(shared.ext.get_mut::<WinSockState>(), total as u32, count))
}
