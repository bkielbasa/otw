//! What is due on a socket, and the three ways a program hears of it:
//! WSAEventSelect with WSAEnumNetworkEvents, WSAAsyncSelect (#1594,
//! #1595), and WSAPoll and `select`, which ask [`ready`] too. As
//! `bind1246.c ev1594` saw it on Windows Server 2025 and 2022, 32-bit and
//! 64-bit alike:
//!
//! - WSAEventSelect(s, event, events) and WSAAsyncSelect(s, window,
//!   message, events) replace each other (the record cleared), make the
//!   socket non-blocking, and record at once what holds and may be
//!   recorded: FD_WRITE of a connected socket (and of a UDP one), FD_READ
//!   of data there, FD_ACCEPT of a connection waiting, FD_CLOSE of a peer
//!   that closed. ioctlsocket(FIONBIO, 0) through the handle it was asked
//!   with fails with WSAEINVAL until one with no events (an event kept or
//!   not); through another handle of the socket (a copy) it does not.
//! - An event recorded is not recorded again until its function re-enables
//!   it: FD_READ any receive (one that fails too), FD_ACCEPT accept,
//!   FD_WRITE a send that would block (then once there is room); FD_CLOSE
//!   and FD_CONNECT once. A re-enabling call records again at once what
//!   still holds (data left after a recv). Selected again, what was
//!   recorded and not re-enabled stays so.
//! - With WSAEventSelect new data, a new datagram and a new connection
//!   record FD_READ and FD_ACCEPT again though not re-enabled; with
//!   WSAAsyncSelect they do not (one message until the receive).
//! - FD_CONNECT carries the connect's error (WSAECONNREFUSED, no FD_WRITE);
//!   FD_CLOSE 0, or WSAECONNABORTED for a reset (recv then WSAECONNRESET).
//!   A peer that sends and closes records FD_READ and FD_CLOSE together.
//! - The event is set as an event is recorded; WSAEnumNetworkEvents gives
//!   the events recorded and their errors (the other iErrorCode untouched),
//!   clears the record and unsets the event it is given (none: left as it
//!   is; another: that one). A socket's copy has the socket's one
//!   selection. An accepted socket is selected as its listener is.
//! - WSAAsyncSelect's messages are posted (as Windows posts them, a moment
//!   after) to its window, wParam the handle it was asked with, lParam the
//!   event and the error in the high word.
//!
//! - (Round rd1618, #1618.) A peer's FIN is recorded as it comes, the data
//!   before it read or not: FD_CLOSE then (with FD_READ if that is new
//!   too), WSAPoll POLLHUP with POLLRDNORM while data is left. Each
//!   datagram that comes records FD_READ again with WSAEventSelect, those
//!   before it unread; a recv that leaves datagrams records it again, a
//!   peek of one does not. FIONREAD of a UDP socket is every datagram's
//!   bytes. FD_WRITE is posted again once the peer has read after a send
//!   that would block, the socket not writable for WSAPoll and select
//!   meanwhile.
//!
//! The host's sockets say only what is there now (`peek`, `accept`,
//! `connected`; the platform's `tcp_end` whether the peer's FIN came), so
//! the selected sockets are looked at in the leaf's poll, which every call
//! and every wait of the process makes (a wait comes back for them every
//! few milliseconds while there are any, `busy`): new data is more bytes
//! than were there, a new connection one more taken in, a new datagram
//! more held (a selected UDP socket's datagrams are taken off its host
//! socket and held, `hold_datagrams`, as the host says only what the
//! first one is); a stream socket has room once nothing its sends took is
//! kept (`stream_send`, #1620: a send fails with WSAEWOULDBLOCK only while
//! bytes are kept).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) const FD_OOB: u16 = 0x0004;
/// The events FD_MAX_EVENTS covers (iErrorCode's length).
const EVENTS: usize = 10;
/// How much of a stream's data is looked at to see that more came.
const LOOK: usize = 16 * 1024;
/// The leaf's polls look at the sockets at most this often.
const EVERY: Duration = Duration::from_millis(1);

/// What a socket is ready for now, as its host socket says.
#[derive(Clone, Copy, Default, Debug)]
pub(super) struct Ready {
    /// Data to read (a stream's bytes, a datagram).
    pub(super) read: bool,
    /// The bytes there (up to `LOOK`; a datagram's size and one).
    pub(super) bytes: usize,
    /// Connections waiting to be accepted.
    pub(super) pending: usize,
    /// A send goes (connected, or UDP).
    pub(super) write: bool,
    /// The peer closed (or reset the connection, or the connect failed).
    pub(super) hup: bool,
    /// The connection was reset, or the connect failed.
    pub(super) error: bool,
}

/// What `entry` is ready for, tried without waiting. `deep`: the bytes
/// there counted and every connection waiting taken in (a selected
/// socket's); else as `select` always looked (one byte, one connection).
pub(super) fn ready(entry: &mut SocketEntry, program: &str, deep: bool) -> Ready {
    let mut r = Ready::default();
    if still_connecting(entry) {
        return r;
    }
    // Reset under it (a cancelled synchronous TransmitFile, #1649:
    // `rd-cancel-poll` 0x13).
    if entry.end.aborted {
        return Ready { write: true, hup: true, error: true, ..Ready::default() };
    }
    // A reset the host says came behind data (#1649).
    super::stream_end::reset_seen(entry);
    // A connect that failed (the host's, or one that failed in the call).
    if entry.failed != 0 && !matches!(entry.kind, GuestSocket::TcpListener { .. } | GuestSocket::Udp(_)) {
        return Ready { write: true, hup: true, error: true, ..Ready::default() };
    }
    let restore = !entry.nonblocking;
    let filter = entry_view(entry);
    let mut look = [0u8; LOOK];
    let look = &mut look[..if deep { LOOK } else { 1 }];
    match &mut entry.kind {
        GuestSocket::TcpStream(stream) => {
            // (Room once nothing its sends took is kept, #1620.)
            r.write = !entry.unsent.waiting();
            if entry.failed != 0 || entry.reset {
                r.hup = true;
                r.error = true;
                return r;
            }
            let _ = stream.set_nonblocking(true);
            let peeked = stream.peek(look);
            if restore {
                let _ = stream.set_nonblocking(false);
            }
            match peeked {
                Ok(0) => r.hup = true,
                Ok(n) => {
                    r.read = true;
                    r.bytes = n;
                    // The peer's FIN behind the data (#1618).
                    r.hup = std::tcp_end::peer_closed(stream);
                }
                Err(ref error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(ref error) if matches!(error.kind(), io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted) => {
                    // (The host says it once: it stays so, #1594.)
                    entry.reset = true;
                    r.hup = true;
                    r.error = true;
                }
                Err(_) => r.hup = true,
            }
        }
        GuestSocket::Udp(socket) => {
            r.write = true;
            let _ = socket.set_nonblocking(true);
            if deep {
                // Every datagram there held, so that each new one counts
                // (`bytes`: theirs and one each; the firewall's only).
                let (datagrams, bytes) = hold_datagrams(socket, &filter, program);
                r.read = datagrams > 0;
                r.bytes = bytes + datagrams;
            }
            if !r.read {
                match receive_allowed(socket, &filter, program, look, true) {
                    Ok(_) => r.read = true,
                    Err(ref error) if error.kind() == io::ErrorKind::WouldBlock => {}
                    Err(_) => r.read = true,
                }
            }
            if restore {
                let _ = socket.set_nonblocking(false);
            }
        }
        GuestSocket::TcpListener { listener, pending } => {
            let _ = listener.set_nonblocking(true);
            let mut failed = false;
            while pending.is_empty() || (deep && pending.len() < 64) {
                match accept_allowed(listener, program) {
                    Ok(accepted) => pending.push_back(accepted),
                    Err(error) => {
                        failed = error.kind() != io::ErrorKind::WouldBlock;
                        break;
                    }
                }
            }
            r.pending = pending.len();
            r.read = r.pending > 0 || failed;
        }
        GuestSocket::Unbound { kind, .. } => r.write = *kind == SOCK_DGRAM,
        // (An AF_UNIX socket's readiness is `unix::look`'s.)
        GuestSocket::Unix => {}
    }
    r
}

/// Whether `select` sees `entry` readable: data, a connection, a close.
pub(super) fn readable(entry: &mut SocketEntry, program: &str) -> bool {
    let r = ready(entry, program, false);
    r.read || r.hup
}

/// How a selection tells the program.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Notify {
    Message { window: u32, message: u32 },
    Event(u32),
}

/// A socket's selection and what its events have done.
struct Socket {
    /// Its WSAEventSelect or WSAAsyncSelect: none with no events.
    notify: Option<Notify>,
    events: u32,
    /// The handle it was asked through (a copy's): its messages' wParam,
    /// the one FIONBIO is refused through.
    asked: u32,
    /// The events that may be recorded (each recorded until its function
    /// re-enables it).
    armed: u32,
    /// WSAEventSelect's record: the events and their errors.
    recorded: u32,
    errors: [u32; EVENTS],
    /// What was there when last looked at.
    bytes: usize,
    pending: usize,
    /// FD_CLOSE recorded (once).
    closed: bool,
    /// A connect under way (FD_CONNECT when it ends).
    connecting: bool,
    /// A send would have blocked: FD_WRITE once there is room.
    write_blocked: bool,
}

impl Socket {
    fn new() -> Self {
        Self { notify: None, events: 0, asked: 0, armed: u32::MAX, recorded: 0, errors: [0; EVENTS], bytes: 0, pending: 0, closed: false, connecting: false, write_blocked: false }
    }

    fn selected(&self) -> bool {
        self.notify.is_some() && self.events != 0
    }
}

/// The process's selected sockets (and those that were: what stays
/// recorded), by the value WinSock keeps them by.
#[derive(Default)]
pub(super) struct Selections {
    sockets: HashMap<u32, Socket>,
    /// When the leaf's poll last looked, and the count of socket activity
    /// then.
    looked: Option<Instant>,
    seen: u64,
}

/// An event told to the program.
struct Notice {
    notify: Notify,
    asked: u32,
    event: u32,
    error: u32,
}

/// The order messages are posted in: FD_CONNECT first.
const ORDER: [u16; 6] = [FD_CONNECT, FD_READ, FD_WRITE, FD_OOB, FD_ACCEPT, FD_CLOSE];

fn bit(event: u16) -> usize {
    event.trailing_zeros() as usize
}

/// Look at `socket` and record what is due. `polled`: the leaf's poll
/// (room after a send that would block is taken to have come).
fn check(shared: &mut SharedState, socket: u32, polled: bool) -> Vec<Notice> {
    let Some(was_connecting) = shared.ext.find::<Selections>().and_then(|s| s.sockets.get(&socket)).filter(|sel| sel.selected()).map(|sel| sel.connecting) else {
        return Vec::new();
    };
    let Some(state) = shared.ext.find_mut::<WinSockState>() else { return Vec::new() };
    let program = state.program.clone();
    let Some(entry) = state.sockets.get_mut(&socket) else { return Vec::new() };
    let r = ready(entry, &program, true);
    let connected = was_connecting && !entry.connecting;
    let failed = entry.failed;
    let connect_error = if connected { failed } else { 0 };
    let stream = matches!(entry.kind, GuestSocket::TcpStream(_)) || entry.end.aborted;
    let listener = matches!(entry.kind, GuestSocket::TcpListener { .. });
    let sel = shared.ext.get_mut::<Selections>().sockets.get_mut(&socket).expect("selected");
    let level = |event: u16| -> bool {
        match event {
            FD_READ => r.read && !listener,
            FD_ACCEPT => r.pending > 0,
            FD_WRITE => r.write && failed == 0,
            FD_CLOSE => r.hup && failed == 0 && stream,
            _ => false,
        }
    };
    let arrived = |event: u16| -> bool {
        match event {
            FD_READ => r.read && !listener && r.bytes > sel.bytes,
            FD_ACCEPT => r.pending > sel.pending,
            FD_CONNECT => connected,
            FD_WRITE => (connected && connect_error == 0) || (polled && sel.write_blocked && r.write),
            _ => false,
        }
    };
    let events_mode = matches!(sel.notify, Some(Notify::Event(_)));
    let mut due = 0u32;
    for event in ORDER {
        let e = u32::from(event);
        if sel.events & e == 0 {
            continue;
        }
        let now = match event {
            FD_CLOSE => level(event) && !sel.closed,
            FD_CONNECT => arrived(event),
            // A connect's FD_WRITE, and room after a blocked send, come
            // whatever was recorded before.
            FD_WRITE => arrived(event) || (level(event) && sel.armed & e != 0 && !was_connecting),
            // WSAEventSelect records new data and connections again.
            _ => (level(event) && sel.armed & e != 0) || (events_mode && arrived(event)),
        };
        if now {
            due |= e;
        }
    }
    sel.bytes = if r.pending == 0 { r.bytes } else { 0 };
    sel.pending = r.pending;
    if connected {
        sel.connecting = false;
    }
    if due & u32::from(FD_WRITE) != 0 {
        sel.write_blocked = false;
    }
    if due == 0 {
        return Vec::new();
    }
    sel.armed &= !due;
    if due & u32::from(FD_CLOSE) != 0 {
        sel.closed = true;
    }
    let error_of = |event: u16| -> u32 {
        match event {
            FD_CONNECT => connect_error,
            FD_CLOSE if r.error => WSAECONNABORTED,
            _ => 0,
        }
    };
    let notify = sel.notify.expect("selected");
    let mut notices = Vec::new();
    for event in ORDER {
        if due & u32::from(event) == 0 {
            continue;
        }
        let error = error_of(event);
        sel.recorded |= u32::from(event);
        sel.errors[bit(event)] = error;
        if !events_mode || notices.is_empty() {
            notices.push(Notice { notify, asked: sel.asked, event: u32::from(event), error });
        }
    }
    if !events_mode {
        sel.recorded = 0;
    }
    notices
}

/// Tell the program: set the event, post the messages.
fn tell(ctx: &ApiContext, notices: Vec<Notice>) {
    for notice in notices {
        match notice.notify {
            Notify::Event(event) => crate::win32::sync::signal(ctx, event),
            Notify::Message { window, message } => crate::win32::user::post(ctx, window, message, notice.asked, notice.event | (notice.error << 16)),
        }
    }
}

/// Look at `socket` now (a call of it has ended).
fn check_now(ctx: &ApiContext, socket: u32) {
    let notices = check(&mut ctx.shared.borrow_mut(), socket, false);
    tell(ctx, notices);
}

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "WSAEventSelect" | "WSAEnumNetworkEvents" | "WSAPoll" => 3,
        _ => return None,
    })
}

/// WSAEventSelect, WSAAsyncSelect, WSAEnumNetworkEvents and WSAPoll, and
/// ioctlsocket(FIONBIO, 0) refused through a selected handle; `None` for
/// the rest. `asked`: the first argument as the program gave it (a copy's
/// value; `args` has the socket's).
pub(super) fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], asked: u32, count: usize) -> Option<ApiOutcome> {
    match name {
        "WSAEventSelect" => Some(select(ctx, args[0], asked, (args[1] != 0).then_some(Notify::Event(args[1])), args[2], count)),
        "WSAAsyncSelect" => Some(select(ctx, args[0], asked, Some(Notify::Message { window: args[1], message: args[2] }), args[3], count)),
        "WSAEnumNetworkEvents" => Some(enumerate(ctx, memory, args, count)),
        "WSAPoll" => Some(super::poll::poll(ctx, memory, args, count)),
        // (The value's place whole, #1979.)
        "ioctlsocket" if args[1] == FIONBIO && memory.read_u32_at(whole_arg(ctx, args, 2)) == Some(0) && refuses_blocking(ctx, args[0], asked) => {
            let mut shared = ctx.shared.borrow_mut();
            Some(fail(shared.ext.get_mut::<WinSockState>(), WSAEINVAL, count))
        }
        _ => None,
    }
}

/// Whether `socket` was selected through `asked` (with events).
fn refuses_blocking(ctx: &ApiContext, socket: u32, asked: u32) -> bool {
    let shared = ctx.shared.borrow();
    shared.ext.find::<Selections>().and_then(|s| s.sockets.get(&socket)).is_some_and(|sel| sel.events != 0 && sel.asked == asked)
}

fn select(ctx: &ApiContext, socket: u32, asked: u32, notify: Option<Notify>, events: u32, count: usize) -> ApiOutcome {
    {
        let mut shared = ctx.shared.borrow_mut();
        let state = shared.ext.get_mut::<WinSockState>();
        let program = state.program.clone();
        let Some(entry) = state.sockets.get_mut(&socket) else {
            return fail(state, WSAENOTSOCK, count);
        };
        // Non-blocking, whatever the events.
        entry.nonblocking = true;
        set_system_nonblocking(entry, true);
        let connecting = entry.connecting;
        let r = ready(entry, &program, true);
        let sel = shared.ext.get_mut::<Selections>().sockets.entry(socket).or_insert_with(Socket::new);
        sel.notify = notify;
        sel.events = if notify.is_some() { events & 0x3ff } else { 0 };
        sel.asked = asked;
        sel.recorded = 0;
        sel.errors = [0; EVENTS];
        sel.connecting = connecting;
        // What is there now is no news: it is recorded only if it may be.
        sel.bytes = if r.pending == 0 { r.bytes } else { 0 };
        sel.pending = r.pending;
        ok(shared.ext.get_mut::<WinSockState>(), 0, count);
    }
    check_now(ctx, socket);
    crate::win32::sync::idle::watch_sockets(ctx);
    ApiOutcome::new(0, count)
}

/// WSAEnumNetworkEvents(s, event, &WSANETWORKEVENTS).
fn enumerate(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], count: usize) -> ApiOutcome {
    // (The WSANETWORKEVENTS whole: a 64-bit program's may be above 4 GiB,
    // #2055.)
    let (socket, event, out) = (args[0], args[1], whole_arg(ctx, args, 2));
    if !ctx.shared.borrow().ext.get::<WinSockState>().sockets.contains_key(&socket) {
        return fail(ctx.shared.borrow_mut().ext.get_mut::<WinSockState>(), WSAENOTSOCK, count);
    }
    // (No WSANETWORKEVENTS: `ev-enum-no-struct`.)
    if out == 0 {
        return fail(ctx.shared.borrow_mut().ext.get_mut::<WinSockState>(), WSAEINVAL, count);
    }
    check_now(ctx, socket);
    let mut shared = ctx.shared.borrow_mut();
    let (recorded, errors) = match shared.ext.get_mut::<Selections>().sockets.get_mut(&socket) {
        Some(sel) => (std::mem::take(&mut sel.recorded), sel.errors),
        None => (0, [0; EVENTS]),
    };
    let _ = memory.write_u32_at(out, recorded);
    for at in 0..EVENTS {
        // (The others' iErrorCode are left as they were.)
        if recorded & (1 << at) != 0 {
            let _ = memory.write_u32_at(out + 4 + 4 * at as u64, errors[at]);
        }
    }
    if event != 0 {
        crate::win32::sync::reset_event(&mut shared.sync, event);
    }
    ok(shared.ext.get_mut::<WinSockState>(), 0, count)
}

const RECEIVES: [&str; 6] = ["recv", "recvfrom", "WSARecv", "WSARecvFrom", "WSARecvEx", "WSARecvMsg"];
const SENDS: [&str; 5] = ["send", "sendto", "WSASend", "WSASendTo", "WSASendMsg"];

/// A WinSock call of a socket has ended (`outcome`): the events it
/// re-enables, an accepted socket's selection, a connect's FD_CONNECT,
/// then the socket looked at again. A selected socket's connect that
/// failed at once (the host's connect may) pends as Windows' does, its
/// FD_CONNECT carrying the error.
pub(super) fn after_call(ctx: &ApiContext, name: &str, args: &[u32], outcome: Option<ApiOutcome>) -> Option<ApiOutcome> {
    let Some(&socket) = args.first() else { return outcome };
    let selected = ctx.shared.borrow().ext.find::<Selections>().and_then(|s| s.sockets.get(&socket)).is_some_and(Socket::selected);
    if name == "closesocket" {
        if outcome.is_some_and(|o| o.value == 0) && !ctx.shared.borrow().ext.get::<WinSockState>().sockets.contains_key(&socket) {
            if let Some(selections) = ctx.shared.borrow_mut().ext.find_mut::<Selections>() {
                selections.sockets.remove(&socket);
            }
        }
        return outcome;
    }
    if !selected {
        return outcome;
    }
    let mut outcome = outcome?;
    let error = ctx.shared.borrow().ext.get::<WinSockState>().last_error;
    let failed = outcome.value == SOCKET_ERROR;
    let mut shared = ctx.shared.borrow_mut();
    let rearm = |shared: &mut SharedState, socket: u32, event: u16| {
        if let Some(sel) = shared.ext.get_mut::<Selections>().sockets.get_mut(&socket) {
            sel.armed |= u32::from(event);
        }
    };
    // (A datagram peeked at re-enables nothing: `rd-udp-peek-enum`.)
    let peeked_datagram = matches!(name, "recv" | "recvfrom")
        && args.get(3).is_some_and(|&flags| flags & 0x02 != 0)
        && shared.ext.get::<WinSockState>().sockets.get(&socket).is_some_and(|entry| matches!(entry.kind, GuestSocket::Udp(_)));
    match name {
        _ if RECEIVES.contains(&name) && !peeked_datagram => rearm(&mut shared, socket, FD_READ),
        _ if SENDS.contains(&name) => {
            if failed && error == WSAEWOULDBLOCK {
                rearm(&mut shared, socket, FD_WRITE);
                shared.ext.get_mut::<Selections>().sockets.get_mut(&socket).expect("selected").write_blocked = true;
            }
        }
        "accept" | "WSAAccept" => {
            // (A connection its callback deferred is not said again:
            // `ws2265.c acc-event-after-defer`, #2265.)
            if !(failed && error == WSATRY_AGAIN) {
                rearm(&mut shared, socket, FD_ACCEPT);
            }
            if !failed && outcome.value != INVALID_SOCKET {
                // Selected as its listener is.
                let accepted = outcome.value;
                let selections = shared.ext.get_mut::<Selections>();
                let (notify, events) = selections.sockets.get(&socket).map_or((None, 0), |l| (l.notify, l.events));
                let mut sel = Socket::new();
                sel.notify = notify;
                sel.events = events;
                sel.asked = accepted;
                selections.sockets.insert(accepted, sel);
                if let Some(entry) = shared.ext.get_mut::<WinSockState>().entry(accepted) {
                    entry.nonblocking = true;
                    set_system_nonblocking(entry, true);
                }
                drop(shared);
                check_now(ctx, accepted);
                shared = ctx.shared.borrow_mut();
            }
        }
        "connect" | "WSAConnect" => {
            let state = shared.ext.get_mut::<WinSockState>();
            let refused = failed && matches!(error, WSAECONNREFUSED | WSAETIMEDOUT | WSAENETDOWN | 10051 | 10065);
            if let Some(entry) = state.entry(socket) {
                if refused {
                    entry.error = error;
                    entry.failed = error;
                }
            }
            if refused {
                state.last_error = WSAEWOULDBLOCK;
                outcome.value = SOCKET_ERROR;
            }
            if !failed || refused || error == WSAEWOULDBLOCK {
                shared.ext.get_mut::<Selections>().sockets.get_mut(&socket).expect("selected").connecting = true;
            }
        }
        _ => {}
    }
    drop(shared);
    check_now(ctx, socket);
    Some(outcome)
}

/// The leaf's poll: the selected sockets looked at (at most every
/// millisecond).
pub(super) fn poll(ctx: &ApiContext) {
    let sockets: Vec<u32> = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(selections) = shared.ext.find_mut::<Selections>() else { return };
        // (Socket activity since the last look is looked at whenever it
        // came: the thread it woke is the one looking, #2254.)
        let activity = crate::win32::kobj::socket_generation();
        if selections.seen == activity && selections.looked.is_some_and(|at| at.elapsed() < EVERY) {
            return;
        }
        selections.seen = activity;
        selections.looked = Some(Instant::now());
        selections.sockets.iter().filter(|(_, sel)| sel.selected()).map(|(&socket, _)| socket).collect()
    };
    for socket in sockets {
        let notices = check(&mut ctx.shared.borrow_mut(), socket, true);
        tell(ctx, notices);
    }
}

/// Whether sockets are selected (the process's waits come back for them).
pub(super) fn busy(ctx: &ApiContext) -> bool {
    ctx.shared.borrow().ext.find::<Selections>().is_some_and(|s| s.sockets.values().any(Socket::selected))
}

#[cfg(test)]
#[path = "events_tests.rs"]
mod tests;
