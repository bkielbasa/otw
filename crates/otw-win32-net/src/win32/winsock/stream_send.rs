//! A stream socket's sends (#1620), as `bind1246.c sd1620` saw them on
//! Windows Server 2025 and 2022, 32-bit and 64-bit alike, a loopback
//! peer not reading (runs 51313416788 and 51315251494):
//!
//! - A send takes all it is given or nothing: never a short count. With
//!   room it takes the whole buffer at once, many times what the buffers
//!   hold (two sends of 32 MB with SO_SNDBUF 128 KB; WSASend of 16 buffers
//!   of 1 MB, twice); then a non-blocking one fails with WSAEWOULDBLOCK, a
//!   second later too and after the peer read 4 KB, until the peer has
//!   read what was taken. The peer reads every byte in order.
//! - A blocking send with room answers at once with the count (32 MB, the
//!   peer not reading yet); without room it waits for it. SO_SNDTIMEO ends
//!   the wait with WSAETIMEDOUT, and the bytes still go (the peer read
//!   them after the 32 MB).
//! - FD_WRITE comes again once the peer has read after a send that failed
//!   with WSAEWOULDBLOCK, not after one that took all.
//! - An overlapped WSASend with room is done in the call (0, the count);
//!   one made while what was taken has not gone pends (WSA_IO_PENDING,
//!   Internal STATUS_PENDING) and ends with its whole count once the peer
//!   has read. Of a non-blocking socket both are done in the call. With a
//!   completion routine: done in the call, the routine run later with the
//!   whole count.
//! - (With SO_SNDBUF 0 a non-blocking send of 1 MB did not come back at
//!   all: not followed.)
//!
//! The host's socket says only how much it took of a write, so a stream
//! socket keeps what it took and the host's did not (`Unsent`): a send
//! with nothing kept takes all (what the host's socket does not take now
//! is kept), one with bytes kept fails with WSAEWOULDBLOCK (a blocking
//! one waits for them to go, without the process's lock; an overlapped one
//! is queued behind them). The kept bytes are written as the host's socket
//! takes them, in the leaf's poll (which every call and every wait makes),
//! and before anything else is written to it (TransmitFile's too); a
//! shutdown asked meanwhile comes after them, and so does the close
//! (closesocket: they still go, as Windows' graceful close sends what it
//! took; overlapped sends still queued end aborted; a close that resets
//! the connection, `stream_end`, drops them). The socket is
//! writable (`select`, WSAPoll, FD_WRITE) once nothing is kept.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::Shutdown;

use super::*;

const STATUS_CANCELLED: u64 = 0xC000_0120;
const STATUS_CONNECTION_RESET: u64 = 0xC000_020D;
const STATUS_CONNECTION_ABORTED: u64 = 0xC000_0241;

/// What a stream socket took that its host socket has not yet.
#[derive(Default)]
pub(super) struct Unsent {
    bytes: Vec<u8>,
    /// How much of `bytes` went already.
    at: usize,
    /// Overlapped sends made meanwhile: their OVERLAPPED (whole: a 64-bit
    /// program's may be above 4 GiB, #1979) and bytes.
    queued: VecDeque<(u64, Vec<u8>)>,
    /// Overlapped sends taken since the last poll: their OVERLAPPED, how
    /// they ended and their count.
    ended: Vec<(u64, u64, u32)>,
    /// A shutdown asked while bytes were kept: done once they are out.
    shut: Option<Shutdown>,
    /// The host's socket failed taking them: the next send's error.
    failed: Option<io::ErrorKind>,
    /// SO_SNDTIMEO: how long a blocking send waits for room.
    pub(super) timeout: Option<Duration>,
    /// The next send takes all though bytes are kept (one whose wait
    /// timed out; an overlapped one of a non-blocking socket).
    force: bool,
}

impl Unsent {
    /// Whether bytes are kept (or overlapped sends queued).
    pub(super) fn waiting(&self) -> bool {
        self.at < self.bytes.len() || !self.queued.is_empty()
    }

    fn keep(&mut self, bytes: &[u8]) {
        if self.at >= self.bytes.len() {
            self.bytes.clear();
            self.at = 0;
        }
        self.bytes.extend_from_slice(bytes);
    }
}

/// Write what the host's socket takes now of `bytes`, without waiting:
/// the count (some), WouldBlock when it took none, or its error when it
/// failed before taking any.
fn write_some(stream: &mut Host<TcpStream>, nonblocking: bool, bytes: &[u8]) -> io::Result<usize> {
    let _ = stream.set_nonblocking(true);
    let mut written = 0;
    let mut failed = None;
    while written < bytes.len() {
        match stream.write(&bytes[written..]) {
            Ok(0) => break,
            Ok(n) => written += n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
            Err(error) => {
                failed = Some(error);
                break;
            }
        }
    }
    let _ = stream.set_nonblocking(nonblocking);
    match failed {
        Some(error) if written == 0 => Err(error),
        _ if written == 0 && !bytes.is_empty() => Err(io::ErrorKind::WouldBlock.into()),
        _ => Ok(written),
    }
}

/// The NTSTATUS an overlapped send the host's `error` ended has.
fn status_of(error: io::ErrorKind) -> u64 {
    if error == io::ErrorKind::ConnectionReset {
        STATUS_CONNECTION_RESET
    } else {
        STATUS_CONNECTION_ABORTED
    }
}

/// The kept bytes written as far as the host's socket takes them, the
/// overlapped sends queued taken in turn (then a shutdown asked
/// meanwhile): whether none are left.
pub(super) fn flush(entry: &mut SocketEntry) -> bool {
    let nonblocking = entry.nonblocking;
    let GuestSocket::TcpStream(stream) = &mut entry.kind else {
        return true;
    };
    let unsent = &mut entry.unsent;
    loop {
        if unsent.at < unsent.bytes.len() {
            match write_some(stream, nonblocking, &unsent.bytes[unsent.at..]) {
                Ok(n) => unsent.at += n,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(error) => {
                    unsent.failed = Some(error.kind());
                    unsent.at = unsent.bytes.len();
                    for (overlapped, _) in std::mem::take(&mut unsent.queued) {
                        unsent.ended.push((overlapped, status_of(error.kind()), 0));
                    }
                }
            }
            if unsent.at < unsent.bytes.len() {
                return false;
            }
            unsent.bytes = Vec::new();
            unsent.at = 0;
        }
        // The next overlapped send queued is taken: it ends.
        let Some((overlapped, bytes)) = unsent.queued.pop_front() else { break };
        match write_some(stream, nonblocking, &bytes) {
            Ok(n) => unsent.keep(&bytes[n..]),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => unsent.keep(&bytes),
            Err(error) => {
                unsent.ended.push((overlapped, status_of(error.kind()), 0));
                continue;
            }
        }
        unsent.ended.push((overlapped, 0, bytes.len() as u32));
    }
    if let Some(how) = unsent.shut.take() {
        let _ = stream.shutdown(how);
    }
    true
}

/// A send of `bytes` on a stream socket, as Windows' takes it: all (the
/// count), or none (WouldBlock) while bytes are kept; the error of one
/// the host's socket failed.
pub(super) fn take(entry: &mut SocketEntry, bytes: &[u8]) -> io::Result<usize> {
    if let Some(kind) = entry.unsent.failed.take() {
        return Err(kind.into());
    }
    let room = flush(entry);
    if let Some(kind) = entry.unsent.failed.take() {
        return Err(kind.into());
    }
    let force = std::mem::take(&mut entry.unsent.force);
    if !room && !force {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    if bytes.is_empty() {
        return Ok(0);
    }
    if !room {
        // (Behind what is kept.)
        entry.unsent.keep(bytes);
        return Ok(bytes.len());
    }
    let nonblocking = entry.nonblocking;
    let GuestSocket::TcpStream(stream) = &mut entry.kind else {
        return Err(io::ErrorKind::NotConnected.into());
    };
    let written = match write_some(stream, nonblocking, bytes) {
        Ok(n) => n,
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => 0,
        Err(error) => return Err(error),
    };
    entry.unsent.keep(&bytes[written..]);
    Ok(bytes.len())
}

/// The connection aborted under the socket (a cancelled synchronous
/// TransmitFile, #1646): nothing kept goes (its sends fail from now on:
/// `stream_end::abort`).
pub(super) fn abort(entry: &mut SocketEntry) {
    entry.unsent.at = entry.unsent.bytes.len();
}

/// How much of a send of `length` bytes is read: a stream socket's whole
/// (Windows took 32 MB in one call), up to 256 MB; else as before.
pub(super) fn length(entry: &SocketEntry, length: u32) -> usize {
    match entry.kind {
        GuestSocket::TcpStream(_) => (length as usize).min(256 << 20),
        _ => bounded_length(length),
    }
}

/// An overlapped WSASend of `bytes` (gathered from its buffers): done in
/// the call (`Some`, `send`'s outcome), or queued behind what the socket
/// keeps (`None`: it pends). A non-blocking socket's takes all at once.
pub(super) fn overlapped_send(shared: &mut SharedState, socket: u32, overlapped: u64, bytes: Vec<u8>, count: usize) -> Option<ApiOutcome> {
    if let Some(entry) = shared.ext.get_mut::<WinSockState>().entry(socket) {
        if matches!(entry.kind, GuestSocket::TcpStream(_)) && entry.unsent.failed.is_none() {
            if entry.nonblocking {
                entry.unsent.force = true;
            } else if !flush(entry) {
                entry.unsent.queued.push_back((overlapped, bytes));
                return None;
            }
        }
    }
    let outcome = send_given(shared, socket, &bytes, count);
    if let Some(entry) = shared.ext.get_mut::<WinSockState>().entry(socket) {
        entry.unsent.force = false;
    }
    Some(outcome)
}

/// shutdown of a stream socket with bytes kept: done once they are out
/// (`None`: none kept, shut it now).
pub(super) fn shut_after(entry: &mut SocketEntry, how: Shutdown) -> Option<()> {
    if !entry.unsent.waiting() {
        return None;
    }
    entry.unsent.shut = Some(match (entry.unsent.shut, how) {
        (Some(Shutdown::Both), _) | (_, Shutdown::Both) => Shutdown::Both,
        (Some(Shutdown::Read), Shutdown::Write) | (Some(Shutdown::Write), Shutdown::Read) => Shutdown::Both,
        _ => how,
    });
    Some(())
}

/// Closed sockets' kept bytes still going: the host's socket (a copy of
/// its handle) and what is left.
#[derive(Default)]
struct Orphans(Vec<(TcpStream, Vec<u8>)>);

/// The calls that send on a socket.
const SENDS: [&str; 4] = ["send", "sendto", "WSASend", "WSASendTo"];

/// The process's sockets' kept bytes written as far as the host's sockets
/// take them, and the overlapped sends taken ended (the leaf's poll).
pub(super) fn poll(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let mut ended = Vec::new();
    {
        let mut shared = ctx.shared.borrow_mut();
        if let Some(state) = shared.ext.find_mut::<WinSockState>() {
            for (&socket, entry) in state.sockets.iter_mut() {
                if entry.unsent.waiting() {
                    flush(entry);
                }
                ended.extend(entry.unsent.ended.drain(..).map(|(overlapped, status, bytes)| (socket, overlapped, status, bytes)));
            }
        }
        if let Some(orphans) = shared.ext.find_mut::<Orphans>() {
            orphans.0.retain_mut(|(stream, bytes)| {
                let _ = stream.set_nonblocking(true);
                loop {
                    match stream.write(bytes) {
                        Ok(n) if n > 0 => {
                            bytes.drain(..n);
                            if bytes.is_empty() {
                                return false;
                            }
                        }
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => return true,
                        // (Gone: what was left is lost, as the peer's reset says.)
                        _ => return false,
                    }
                }
            });
        }
    }
    for (socket, overlapped, status, bytes) in ended {
        crate::win32::kernel32::end_handle_io(ctx, memory, socket, overlapped, status, bytes, false, true);
    }
}

/// Whether bytes are kept (the process's waits come back for them).
pub(super) fn busy(ctx: &ApiContext) -> bool {
    let shared = ctx.shared.borrow();
    shared.ext.find::<WinSockState>().is_some_and(|state| state.sockets.values().any(|entry| entry.unsent.waiting() || !entry.unsent.ended.is_empty()))
        || shared.ext.find::<Orphans>().is_some_and(|orphans| !orphans.0.is_empty())
}

/// Whether `socket`'s overlapped send of `overlapped` is queued.
pub(super) fn pending(ctx: &ApiContext, socket: u32, overlapped: u64) -> bool {
    let shared = ctx.shared.borrow();
    shared.ext.find::<WinSockState>().and_then(|state| state.sockets.get(&socket)).is_some_and(|entry| entry.unsent.queued.iter().any(|&(o, _)| o == overlapped))
}

/// CancelIo or CancelIoEx: `socket`'s overlapped sends still queued (of
/// `overlapped` only, if given) end cancelled: whether there were any.
pub(super) fn cancel(ctx: &ApiContext, memory: &mut dyn GuestMemory, socket: u32, overlapped: Option<u64>) -> bool {
    let cancelled: Vec<u64> = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(entry) = shared.ext.find_mut::<WinSockState>().and_then(|state| state.entry(socket)) else {
            return false;
        };
        let ours = |o: u64| overlapped.is_none_or(|wanted| wanted == o);
        let cancelled = entry.unsent.queued.iter().map(|&(o, _)| o).filter(|&o| ours(o)).collect();
        entry.unsent.queued.retain(|&(o, _)| !ours(o));
        cancelled
    };
    for &o in &cancelled {
        crate::win32::kernel32::end_handle_io(ctx, memory, socket, o, STATUS_CANCELLED, 0, false, true);
    }
    !cancelled.is_empty()
}

/// Whether `socket` is a blocking stream socket whose send must wait for
/// room: bytes kept (and the call is not an overlapped one, which is
/// queued instead).
fn must_wait(ctx: &ApiContext, name: &str, args: &[u32]) -> Option<bool> {
    let shared = ctx.shared.borrow();
    let entry = shared.ext.find::<WinSockState>()?.sockets.get(&args[0])?;
    if !matches!(entry.kind, GuestSocket::TcpStream(_)) {
        return None;
    }
    // (Whole: an OVERLAPPED whose low half is 0 is one, #1979.)
    let overlapped = match name {
        "WSASend" => whole_arg_in(&shared, args, 5) != 0,
        "WSASendTo" => whole_arg_in(&shared, args, 7) != 0,
        _ => false,
    };
    if overlapped && !entry.synchronous {
        return None;
    }
    Some(!entry.nonblocking && entry.unsent.waiting())
}

/// How a wait for room ended.
enum Waited {
    Room,
    /// SO_SNDTIMEO: the send takes its bytes all the same and fails.
    TimedOut,
    /// CancelIoEx(socket, NULL) (or CancelSynchronousIo of a socket
    /// without overlapped I/O): the same, with WSAEINTR (`bind1246.c
    /// cx-send-*`: the peer got the byte, #1579).
    Cancelled,
    /// The WinSock error that ends it (the process stopping: WSAEINTR;
    /// the socket closed meanwhile: WSAENOTSOCK).
    Failed(u32),
}

/// A blocking socket's kept bytes waited for, without the process's lock
/// (its other threads go on meanwhile).
fn wait_room(ctx: &ApiContext, memory: &mut dyn GuestMemory, socket: u32) -> Waited {
    super::blocking::enter(ctx, memory, socket);
    let waited = waiting_room(ctx, memory, socket);
    super::blocking::leave(ctx, memory);
    waited
}

fn waiting_room(ctx: &ApiContext, memory: &mut dyn GuestMemory, socket: u32) -> Waited {
    let started = Instant::now();
    loop {
        let seen = super::asleep::seen(); // (Before the look, #2254.)
        let mut deadline = None;
        // (Looked at first: closed, its value may be a new socket's, #1715.)
        match super::blocking::cancelled(ctx, memory) {
            Some(super::blocking::End::Cancelled) => {
                if let Some(entry) = ctx.shared.borrow_mut().ext.get_mut::<WinSockState>().entry(socket) {
                    entry.unsent.force = true;
                }
                return Waited::Cancelled;
            }
            Some(end) => return Waited::Failed(super::blocking::error(end, "send")),
            None => {}
        }
        {
            let mut shared = ctx.shared.borrow_mut();
            let Some(entry) = shared.ext.get_mut::<WinSockState>().entry(socket) else {
                return Waited::Failed(WSAENOTSOCK);
            };
            if flush(entry) {
                return Waited::Room;
            }
            if entry.unsent.timeout.is_some_and(|timeout| started.elapsed() >= timeout) {
                entry.unsent.force = true;
                return Waited::TimedOut;
            }
            deadline = deadline.or(entry.unsent.timeout.map(|timeout| started + timeout));
        }
        if memory.stopping() {
            return Waited::Failed(WSAEINTR);
        }
        if crate::win32::sync::run_ready_threads(ctx, memory) {
            continue;
        }
        if crate::win32::remote::serve(ctx, memory) {
            continue;
        }
        // (Room comes back when the host socket takes more: told.)
        super::asleep::sleep(ctx, memory, seen, deadline);
    }
}

/// The sends of a blocking stream socket: room waited for first, then the
/// call (`call`); closesocket of one with bytes kept: they go on after
/// it. `None`: not one of these.
pub(super) fn around(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &String,
    args: &[u32],
    count: usize,
    call: fn(&ApiContext, &mut dyn GuestMemory, &String, &[u32], usize) -> Option<ApiOutcome>,
) -> Option<ApiOutcome> {
    args.first()?;
    if name == "closesocket" {
        return Some(closing(ctx, memory, name, args, count, call));
    }
    if !SENDS.contains(&name.as_str()) || !must_wait(ctx, name, args)? {
        return None;
    }
    let failed = match wait_room(ctx, memory, args[0]) {
        Waited::Room => None,
        Waited::TimedOut => Some(WSAETIMEDOUT),
        Waited::Cancelled => Some(WSAEINTR),
        Waited::Failed(code) => return Some(fail(ctx.shared.borrow_mut().ext.get_mut::<WinSockState>(), code, count)),
    };
    let outcome = call(ctx, memory, name, args, count)?;
    if let Some(code) = failed {
        let mut shared = ctx.shared.borrow_mut();
        if let Some(entry) = shared.ext.get_mut::<WinSockState>().entry(args[0]) {
            entry.unsent.force = false;
        }
        if outcome.value != SOCKET_ERROR {
            return Some(fail(shared.ext.get_mut::<WinSockState>(), code, count));
        }
    }
    Some(outcome)
}

/// closesocket: a socket's kept bytes go on after it (to a copy of its
/// host socket's handle) once its value is gone; its overlapped sends
/// still queued end aborted.
fn closing(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &String,
    args: &[u32],
    count: usize,
    call: fn(&ApiContext, &mut dyn GuestMemory, &String, &[u32], usize) -> Option<ApiOutcome>,
) -> ApiOutcome {
    let socket = args[0];
    poll(ctx, memory);
    // A close that resets the connection (SO_LINGER on, data unread,
    // #1649): what was kept is dropped, its overlapped sends end aborted.
    let dropped: Vec<u64> = {
        let mut shared = ctx.shared.borrow_mut();
        match shared.ext.find_mut::<WinSockState>().and_then(|state| state.entry(socket)) {
            Some(entry) => {
                if super::stream_end::close_resets(entry) {
                    std::mem::take(&mut entry.unsent).queued.into_iter().map(|(o, _)| o).collect()
                } else {
                    // (Its FIN goes now, unless shutdown sent it: #1575.)
                    if !entry.end.shut_sending {
                        super::fin_sent(entry);
                    }
                    Vec::new()
                }
            }
            None => Vec::new(),
        }
    };
    let kept = {
        let mut shared = ctx.shared.borrow_mut();
        shared.ext.find_mut::<WinSockState>().and_then(|state| state.entry(socket)).and_then(|entry| {
            if !entry.unsent.waiting() {
                return None;
            }
            let GuestSocket::TcpStream(stream) = &entry.kind else { return None };
            let copy = stream.try_clone().ok()?;
            Some((copy, std::mem::take(&mut entry.unsent)))
        })
    };
    let outcome = call(ctx, memory, name, args, count).unwrap_or_else(|| ApiOutcome::new(SOCKET_ERROR, count));
    for overlapped in dropped {
        crate::win32::kernel32::end_handle_io(ctx, memory, socket, overlapped, STATUS_CONNECTION_ABORTED, 0, false, true);
    }
    let Some((copy, unsent)) = kept else { return outcome };
    let aborted = {
        let mut shared = ctx.shared.borrow_mut();
        match shared.ext.get_mut::<WinSockState>().entry(socket) {
            // (Still there: a copy's value was closed.)
            Some(entry) => {
                entry.unsent = unsent;
                Vec::new()
            }
            None => {
                let left = unsent.bytes[unsent.at.min(unsent.bytes.len())..].to_vec();
                shared.ext.get_mut::<Orphans>().0.push((copy, left));
                unsent.queued.into_iter().map(|(o, _)| o).collect()
            }
        }
    };
    for overlapped in aborted {
        crate::win32::kernel32::end_handle_io(ctx, memory, socket, overlapped, STATUS_CONNECTION_ABORTED, 0, false, true);
    }
    outcome
}

/// The C runtime's write of `bytes` to a socket (#1551): as a blocking
/// send, waiting for room (without the process's memory: the waits only
/// give up the lock); `None` when it failed.
pub(super) fn write_waiting(ctx: &ApiContext, socket: u32, bytes: &[u8]) -> Option<usize> {
    loop {
        {
            let mut shared = ctx.shared.borrow_mut();
            let entry = shared.ext.get_mut::<WinSockState>().entry(socket)?;
            match &entry.kind {
                GuestSocket::TcpStream(_) => match take(entry, bytes) {
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                    other => return other.ok(),
                },
                GuestSocket::Udp(udp) => return udp.send(bytes).ok(),
                _ => return None,
            }
        }
        crate::kernel::lock::unlocked(|| std::thread::sleep(Duration::from_millis(1)));
    }
}

#[cfg(test)]
#[path = "stream_send_tests.rs"]
mod tests;
