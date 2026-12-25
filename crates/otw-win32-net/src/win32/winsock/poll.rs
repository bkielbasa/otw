//! WSAPoll (#1594), as `bind1246.c ev1594` saw it on Windows Server 2025
//! and 2022, 32-bit and 64-bit alike (a WSAPOLLFD 8 and 16 bytes: the
//! SOCKET, events, revents):
//!
//! - Every revents is written (0 first). events may ask POLLRDNORM,
//!   POLLRDBAND and POLLWRNORM (POLLIN, POLLOUT) only: another bit
//!   (POLLPRI, POLLWRBAND, POLLERR, POLLHUP) fails the call with WSAEINVAL;
//!   so does no fd at all.
//! - POLLRDNORM: data, a datagram, a connection to accept (POLLRDBAND is
//!   never given); POLLWRNORM: a connected or a UDP socket (bound or not;
//!   after its own shutdown too), not a listener nor a stream socket not
//!   yet connected. POLLHUP whatever was asked: the peer closed (with
//!   POLLRDNORM while data is left), reset (POLLERR too, no POLLRDNORM), a
//!   connect failed (POLLERR, POLLWRNORM; the failed connect is said once
//!   it fails, SO_ERROR kept).
//! - A value that is no socket (a negative fd, a closed socket) gets
//!   POLLNVAL and is not counted; with none that is one the call fails
//!   with WSAENOTSOCK at once, whatever the timeout. The value is the
//!   number of the others whose revents is not 0.
//! - Timeout 0 answers at once, a negative one waits until one is ready,
//!   another waits as many milliseconds at most. A socket's copy is the
//!   socket.
//!
//! What is ready is `events::ready`'s, as `select` and the selections see
//! it (a peer's close behind unread data is seen once it is read).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const POLLRDNORM: u16 = 0x0100;
const POLLRDBAND: u16 = 0x0200;
const POLLWRNORM: u16 = 0x0010;
const POLLERR: u16 = 0x0001;
const POLLHUP: u16 = 0x0002;
const POLLNVAL: u16 = 0x0004;
/// What events may ask.
const ASKED: u16 = POLLRDNORM | POLLRDBAND | POLLWRNORM;

/// The revents of a socket ready as `r` for `events`.
fn revents(r: events::Ready, events: u16) -> u16 {
    let mut out = 0;
    if events & POLLRDNORM != 0 && r.read {
        out |= POLLRDNORM;
    }
    if events & POLLWRNORM != 0 && r.write {
        out |= POLLWRNORM;
    }
    if r.hup {
        out |= POLLHUP;
    }
    if r.error {
        out |= POLLERR;
    }
    out
}

/// The revents of `handle` (a socket or a copy): POLLNVAL for no socket.
fn look_at(shared: &mut SharedState, handle: u64, events: u16) -> u16 {
    let Ok(handle) = u32::try_from(handle) else { return POLLNVAL };
    let socket = file_handle::own(shared, handle);
    // (An AF_UNIX socket's, #2175.)
    if let Some(revents) = super::unix::revents(shared, socket, events) {
        return revents;
    }
    let state = shared.ext.get_mut::<WinSockState>();
    let program = state.program.clone();
    match state.sockets.get_mut(&socket) {
        Some(entry) => revents(events::ready(entry, &program, false), events),
        None => POLLNVAL,
    }
}

/// Whether any of a waiting WSAPoll's sockets has something to say.
pub(super) fn any_due(shared: &mut SharedState, sockets: &[(u32, u16)]) -> bool {
    sockets.iter().any(|&(handle, events)| !matches!(look_at(shared, u64::from(handle), events), 0 | POLLNVAL))
}

/// The WSAPOLLFDs at `fds` (whole: a 64-bit program's may be above 4 GiB,
/// #2055): each one's revents' place, SOCKET and events. (A WSAPOLLFD is a
/// SOCKET, events and revents: 8 bytes, 16 in a 64-bit process.)
fn read_fds(memory: &mut dyn GuestMemory, fds: u64, count: u32) -> Vec<(u64, u64, u16)> {
    let size = u64::from(memory.ptr_size());
    (0..u64::from(count.min(4096)))
        .map(|i| {
            let at = fds.wrapping_add(i * 2 * size);
            let fd = memory.read_ptr_at(at).unwrap_or(u64::MAX);
            let events = memory.read_bytes_at(at + size, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
            (at + size + 2, fd, events)
        })
        .collect()
}

/// One look at the sockets: the outcome when the call answers now.
fn look(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], count: usize, expired: bool) -> Option<ApiOutcome> {
    let mut shared = ctx.shared.borrow_mut();
    if args[1] == 0 {
        return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAEINVAL, count));
    }
    let fds = read_fds(memory, whole_arg_in(&shared, args, 0), args[1]);
    for &(revents_at, _, _) in &fds {
        let _ = memory.write_bytes_at(revents_at, &[0, 0]);
    }
    if fds.iter().any(|&(_, _, events)| events & !ASKED != 0) {
        return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAEINVAL, count));
    }
    let got: Vec<u16> = fds.iter().map(|&(_, fd, events)| look_at(&mut shared, fd, events)).collect();
    let sockets = got.iter().filter(|&&r| r != POLLNVAL).count();
    let ready = got.iter().filter(|&&r| r != POLLNVAL && r != 0).count();
    if sockets != 0 && ready == 0 && !expired {
        return None;
    }
    for (&(revents_at, _, _), r) in fds.iter().zip(&got) {
        let _ = memory.write_bytes_at(revents_at, &r.to_le_bytes());
    }
    if sockets == 0 {
        return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAENOTSOCK, count));
    }
    Some(ok(shared.ext.get_mut::<WinSockState>(), ready as u32, count))
}

/// WSAPoll(fds, count, timeout): looked at until one is ready or the time
/// is up, the thread off the CPU meanwhile where it can be (the call made
/// again when it next runs), as `select` waits. CancelIoEx(s, NULL) of
/// one of its sockets ends it with WSAEINTR, closesocket with POLLNVAL
/// for that one, counted (`blocking`, `cl-wsapoll-ov-*`, #1715).
pub(super) fn poll(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], count: usize) -> ApiOutcome {
    let outcome = poll_wait(ctx, memory, args, count);
    super::blocking::leave(ctx, memory);
    outcome
}

/// A WSAPoll ended by `end` (`cl-wsapoll-ov-close-end`: 1, revents
/// POLLNVAL; `-shrd-then`, CancelIoEx: WSAEINTR, revents 0). The others
/// are looked at as ever (Windows was seen with the one socket only).
fn ended(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], count: usize, end: super::blocking::End) -> ApiOutcome {
    let mut shared = ctx.shared.borrow_mut();
    let super::blocking::End::Closed { socket: closed, .. } = end else {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAEINTR, count);
    };
    let mut ready = 0;
    for (revents_at, fd, events) in read_fds(memory, whole_arg_in(&shared, args, 0), args[1]) {
        let r = if fd == u64::from(closed) { POLLNVAL } else { look_at(&mut shared, fd, events) };
        if fd == u64::from(closed) || !matches!(r, 0 | POLLNVAL) {
            ready += 1;
        }
        let _ = memory.write_bytes_at(revents_at, &r.to_le_bytes());
    }
    ok(shared.ext.get_mut::<WinSockState>(), ready, count)
}

fn poll_wait(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], count: usize) -> ApiOutcome {
    let thread = memory.current_thread();
    let timeout = args[2] as i32;
    // (Taken out first: a `match` on it would hold the borrow through
    // `ended`, which borrows again, #1906.)
    let pending = ctx.shared.borrow_mut().ext.get_mut::<WinSockState>().selects.remove(&thread);
    let deadline = match pending {
        Some(super::select::PendingSelect { ended: Some(end), .. }) => return ended(ctx, memory, args, count, end),
        Some(pending) => pending.deadline,
        None if timeout < 0 => None,
        None => Some(Instant::now() + Duration::from_millis(timeout as u64)),
    };
    loop {
        let seen = super::asleep::seen(); // (Before the look, #2254.)
        // (Before the sockets are looked at again: one closed may be a new
        // socket by now, #1715.)
        if let Some(end) = super::blocking::cancelled(ctx, memory) {
            return ended(ctx, memory, args, count, end);
        }
        let expired = deadline.is_some_and(|deadline| Instant::now() >= deadline);
        if let Some(outcome) = look(ctx, memory, args, count, expired) {
            return outcome;
        }
        if memory.suspend_thread() {
            let sockets = read_fds(memory, crate::win32::x64::whole_arg(ctx, args, 0), args[1]).into_iter().filter_map(|(_, fd, events)| u32::try_from(fd).ok().map(|fd| (fd, events))).collect();
            ctx.shared.borrow_mut().ext.get_mut::<WinSockState>().selects.insert(thread, super::select::PendingSelect::poll(deadline, sockets));
            return ApiOutcome::new(0, count);
        }
        for (_, fd, _) in read_fds(memory, crate::win32::x64::whole_arg(ctx, args, 0), args[1]) {
            if let Ok(fd) = u32::try_from(fd) {
                super::blocking::enter(ctx, memory, fd);
            }
        }
        if crate::win32::sync::run_ready_threads(ctx, memory) {
            continue;
        }
        if memory.stopping() {
            return look(ctx, memory, args, count, true).expect("expired");
        }
        // (What another process asked of this one meanwhile, #1533.)
        if crate::win32::remote::serve(ctx, memory) {
            continue;
        }
        super::asleep::sleep(ctx, memory, seen, deadline);
    }
}
