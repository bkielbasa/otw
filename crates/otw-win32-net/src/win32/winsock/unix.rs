//! AF_UNIX stream sockets (#2175), as Windows 10 1803+ has them and as
//! `scripts/windows-oracle/afunix2175.c` measured them (round 1 and
//! `st2175`, Windows Server 2025 and 2022, x86 and x64 alike; kept as
//! `testdata/afunix2175-windows.txt` and `afunix2175-st-windows.txt`):
//!
//! - `socket(AF_UNIX, SOCK_STREAM or 0, 0)` makes one; a protocol other
//!   than 0 is WSAEPROTONOSUPPORT, SOCK_DGRAM and SOCK_RAW are
//!   WSAEAFNOSUPPORT, SOCK_SEQPACKET (and the others) WSAESOCKTNOSUPPORT.
//!   WS2_32 has no `socketpair`.
//! - bind takes a SOCKADDR_UN of 2 bytes or more (fewer, or none:
//!   WSAEFAULT; another family WSAEAFNOSUPPORT; longer than 110 bytes is
//!   taken). Its path is `sun_path` up to its NUL or the length given,
//!   108 bytes at most, UTF-8 (`u-\xc3\xa9` made `u-é`), relative to the
//!   current folder, `/` a separator. It makes the socket file there; a
//!   file or socket file there already is WSAEADDRINUSE, a folder
//!   WSAEINVAL, a folder not there WSAENETDOWN; a second bind WSAEINVAL.
//!   A name that starts with a NUL (an abstract one, an empty one, a
//!   2-byte address) binds with no file, nobody can connect to it.
//! - The file stays after closesocket (a bind of it then is
//!   WSAEADDRINUSE, a connect to it WSAECONNREFUSED) until DeleteFile,
//!   which deletes it whenever (the socket listening keeps its name, a
//!   connect finds nothing).
//! - getsockname of a socket bound to a path gives the path as it was
//!   bound and its NUL (`len=9` for `sock-a`; 110 for a 107- or 108-byte
//!   path); of an unbound one WSAEINVAL; of a connected client that was
//!   not bound, and of a name that starts with a NUL, all 110 bytes (the
//!   zeros, the name). A length too short for it is WSAEFAULT, the length
//!   left. getpeername gives 110 bytes: the client its listener's path
//!   (padded with zeros), the accepted socket zeros; unconnected,
//!   WSAENOTCONN. accept gives the client's name as getpeername does,
//!   and 110 as its length.
//! - listen of an unbound socket is WSAEINVAL, again is 0. connect to a
//!   path not there, a plain file, a socket file nobody listens on is
//!   WSAECONNREFUSED; to a folder, an empty or abstract name WSAEINVAL;
//!   a folder not there WSAENETDOWN; from a listener WSAEOPNOTSUPP,
//!   connected already WSAEISCONN. It is made at once: a blocking
//!   connect returns 0, a non-blocking one WSAEWOULDBLOCK and is writable
//!   at once; one that fails fails at once either way (select's except
//!   set, WSAPoll POLLERR|POLLHUP|POLLWRNORM, SO_ERROR 0). The backlog
//!   refuses nobody.
//! - send and recv as `conn` says; MSG_PEEK and MSG_WAITALL as on TCP,
//!   MSG_DONTROUTE taken, another flag WSAEOPNOTSUPP; a receive with
//!   MSG_OOB waits for what never comes. A zero-length send is 0; a
//!   zero-length receive 0 with data there, else it waits. After its own
//!   shutdown a socket's sends (SD_SEND) and receives (SD_RECEIVE) fail
//!   with WSAESHUTDOWN; a listener's and an unconnected socket's shutdown,
//!   recv and send fail with WSAENOTCONN, a `how` above 2 is WSAEINVAL.
//! - select and WSAPoll: a listener is readable (POLLRDNORM) with a
//!   connection waiting; a connected socket writable (POLLWRNORM) unless
//!   its sends filled its peer's buffer, readable with data (POLLRDNORM),
//!   after its peer's FIN (POLLHUP) or a reset (POLLHUP|POLLERR, no
//!   POLLRDNORM); after its own SD_RECEIVE not readable.
//! - Options: SO_TYPE 1, SO_ACCEPTCONN, SO_RCVBUF and SO_SNDBUF (131072,
//!   kept as set), SO_REUSEADDR (kept), SO_EXCLUSIVEADDRUSE 0 (setting it
//!   WSAEINVAL), SO_OOBINLINE 0 (setting it WSAEOPNOTSUPP), SO_DONTLINGER
//!   1, SO_LINGER {0, 0} (kept), SO_ERROR 0, SO_RCVTIMEO and SO_SNDTIMEO
//!   (kept), SO_PROTOCOL_INFO (the catalogue's AF_UNIX entry, 628 bytes);
//!   SO_KEEPALIVE and TCP_NODELAY WSAENOPROTOOPT with the length set to 0,
//!   SO_BROADCAST WSAENOPROTOOPT. SIO_AF_UNIX_GETPEERPID gives the peer's
//!   process id and 0 bytes returned (a listener: WSAEOPNOTSUPP).
//!
//! Overlapped I/O, completion ports, AcceptEx, ConnectEx, DisconnectEx,
//! completion routines and the socket as a file handle (#2199) are the
//! code a TCP socket has them by (`overlapped`, `ex`, `routines`,
//! `file_handle`, the core's ports), with this transport under it:
//! `transport` says what `afunix2199.c` measured of them.
//!
//! A poll of `\Device\Afd` is `afd`'s (#2289), for these sockets as for
//! the others.
//!
//! What OTW does not do yet: an AF_UNIX socket handed to another process; the socket
//! file's reparse point (Windows' is FILE_ATTRIBUTE_REPARSE_POINT with
//! IO_REPARSE_TAG_AF_UNIX, which CreateFile opens only with
//! FILE_FLAG_OPEN_REPARSE_POINT; OTW's is a plain empty file).
//!
//! A socket is in `WinSockState`'s table as every socket is (its kind
//! `GuestSocket::Unix`: whether it does overlapped I/O, its port), and
//! what AF_UNIX keeps of it is here; the connections and listeners the
//! machine's processes share are `conn`'s. What a peer does wakes the
//! process whose socket has something that ends with it (`conn::wake`):
//! no thread comes back on a timer for an AF_UNIX socket.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

mod conn;
mod notify;
mod transport;

pub(super) use transport::{
    accept_into, accept_ready, addresses, cancel_sends, connect_ex_ready, connect_now, connection_waits, first_data, overlapped_send, receive, receive_refused, send_first, send_pending, shut_send,
};

use conn::Name;

pub(super) const AF_UNIX: u32 = 1;
const WSAESOCKTNOSUPPORT: u32 = 10044;
const WSAENOPROTOOPT: u32 = 10042;
const SOL_SOCKET: u32 = 0xFFFF;
const SO_ACCEPTCONN: u32 = 0x0002;
const SO_DEBUG: u32 = 0x0001;
const SO_REUSEADDR: u32 = 0x0004;
const SO_BROADCAST: u32 = 0x0020;
const SO_LINGER: u32 = 0x0080;
const SO_OOBINLINE: u32 = 0x0100;
const SO_DONTLINGER: u32 = !SO_LINGER;
const SO_EXCLUSIVEADDRUSE: u32 = !SO_REUSEADDR;
const SO_SNDBUF: u32 = 0x1001;
const SO_RCVBUF: u32 = 0x1002;
const SO_SNDTIMEO: u32 = 0x1005;
const SO_ERROR: u32 = 0x1007;
const SO_GROUP_ID: u32 = 0x2001;
const SO_GROUP_PRIORITY: u32 = 0x2002;
const SO_MAX_MSG_SIZE: u32 = 0x2003;
const SO_PROTOCOL_INFOA: u32 = 0x2004;
const SO_PROTOCOL_INFOW: u32 = 0x2005;
const SO_CONDITIONAL_ACCEPT: u32 = 0x3002;
const SO_UPDATE_ACCEPT_CONTEXT: u32 = 0x700B;
const SO_CONNECT_TIME: u32 = 0x700C;
const SO_UPDATE_CONNECT_CONTEXT: u32 = 0x7010;
const MSG_OOB: u32 = 0x1;
const MSG_PEEK: u32 = 0x2;
const MSG_DONTROUTE: u32 = 0x4;
const MSG_WAITALL: u32 = 0x8;
const SIO_AF_UNIX_GETPEERPID: u32 = 0x5800_0100;
const SIO_BASE_HANDLE: u32 = 0x4800_0022;
const SIO_GET_EXTENSION_FUNCTION_POINTER: u32 = 0xC800_0006;
/// A socket's receive and send buffers at first.
const BUFFER: u32 = 131_072;

/// The AF_UNIX entry of the provider catalogue (WSAEnumProtocols,
/// SO_PROTOCOL_INFO), as Windows gives it: XP1_GUARANTEED_DELIVERY |
/// GUARANTEED_ORDER | GRACEFUL_CLOSE | IFS_HANDLES, PFL_MATCHES_PROTOCOL_ZERO,
/// one base provider, version 2, SOCKADDRs of 2 to 110 bytes, SOCK_STREAM,
/// protocol 0, named "AF_UNIX". (Its catalogue entry id is OTW's.)
pub(in super::super) fn protocol_info(wide: bool) -> Vec<u8> {
    let mut bytes = vec![0u8; if wide { 628 } else { 372 }];
    let put = |bytes: &mut Vec<u8>, at: usize, value: u32| bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    put(&mut bytes, 0, 0x2_0026);
    put(&mut bytes, 16, 0x8);
    // {A00943D9-9C2E-4633-9B59-0057A3160994}
    bytes[20..36].copy_from_slice(&[0xD9, 0x43, 0x09, 0xA0, 0x2E, 0x9C, 0x33, 0x46, 0x9B, 0x59, 0x00, 0x57, 0xA3, 0x16, 0x09, 0x94]);
    put(&mut bytes, 36, 1003);
    put(&mut bytes, 40, 1);
    put(&mut bytes, 72, 2);
    put(&mut bytes, 76, AF_UNIX);
    put(&mut bytes, 80, conn::SOCKADDR_UN as u32);
    put(&mut bytes, 84, 2);
    put(&mut bytes, 88, SOCK_STREAM as u32);
    for (index, unit) in "AF_UNIX".bytes().enumerate() {
        if wide {
            bytes[116 + 2 * index] = unit;
        } else {
            bytes[116 + index] = unit;
        }
    }
    bytes
}

/// What a socket is.
enum State {
    /// Made, perhaps bound.
    Fresh,
    Listening(Arc<conn::Listener>),
    /// Connected (side 0 its client, 1 the accepted one), and its peer's
    /// name as getpeername gives it.
    Connected { conn: conn::Shared, side: usize, peer: Name },
}

/// An AF_UNIX socket of the process.
pub(super) struct Socket {
    nonblocking: bool,
    /// Its name, once bound (an accepted socket's is its listener's).
    local: Option<Name>,
    /// Its socket file's key (`conn`'s listeners), once bound to a path.
    key: Option<String>,
    state: State,
    receive_buffer: u32,
    send_buffer: u32,
    debug: bool,
    reuse: bool,
    conditional_accept: bool,
    /// SO_LINGER: on, seconds.
    linger: [u16; 2],
    receive_timeout: u32,
    send_timeout: u32,
    shut_send: bool,
    shut_receive: bool,
    /// Why its last connect failed (0: it did not).
    failed: u32,
    selection: Option<notify::Selection>,
    /// Its overlapped sends its peer has no room for yet, in the order
    /// made: each one's OVERLAPPED and bytes (`transport`, #2199).
    sends: VecDeque<(u64, Vec<u8>)>,
}

impl Socket {
    fn new(nonblocking: bool) -> Self {
        Self {
            nonblocking,
            local: None,
            key: None,
            state: State::Fresh,
            receive_buffer: BUFFER,
            send_buffer: BUFFER,
            debug: false,
            reuse: false,
            conditional_accept: false,
            linger: [0, 0],
            receive_timeout: 0,
            send_timeout: 0,
            shut_send: false,
            shut_receive: false,
            failed: 0,
            selection: None,
            sends: VecDeque::new(),
        }
    }

    /// It has something that ends when its peer acts (a connection comes,
    /// for a listener): the peer's acts wake this process from now.
    fn watch(&self) {
        match &self.state {
            State::Fresh => {}
            State::Listening(listener) => listener.queue().watched = true,
            State::Connected { conn, side, .. } => conn::lock(conn).watched[*side] = true,
        }
    }

    /// A connection of its listener's becomes its own (accept, AcceptEx):
    /// it is the accepted side, its name the listener's, its peer's the
    /// client's.
    fn adopt(&mut self, pending: conn::Pending, listener: &conn::Listener, pid: u32) {
        {
            let mut c = conn::lock(&pending.conn);
            c.pids[1] = pid;
            c.room[1] = self.receive_buffer as usize;
        }
        self.local = Some(listener.name.clone());
        self.state = State::Connected { conn: pending.conn, side: 1, peer: pending.client };
    }

    /// What it is ready for now.
    fn look(&self) -> Look {
        match &self.state {
            State::Fresh if self.failed != 0 => Look { except: true, poll_write: true, hup: true, error: true, ..Look::default() },
            State::Fresh => Look::default(),
            State::Listening(listener) => {
                let pending = listener.queue().pending.len();
                Look { read: pending > 0, rdnorm: pending > 0, pending, ..Look::default() }
            }
            State::Connected { conn, side, .. } => {
                let c = conn::lock(conn);
                let (me, peer) = (*side, 1 - *side);
                let reset = c.reset[me] != 0;
                let bytes = if self.shut_receive { 0 } else { c.waiting[me].len() };
                let fin = c.fin[peer];
                let write = reset || !c.filled[me];
                Look {
                    read: !self.shut_receive && (bytes > 0 || fin || reset),
                    rdnorm: bytes > 0 && !reset,
                    write,
                    poll_write: write,
                    hup: fin || reset,
                    error: reset,
                    bytes,
                    ..Look::default()
                }
            }
        }
    }
}

impl Drop for Socket {
    /// closesocket (or the process ends): a listener stops, a connection
    /// ends (resetting its peer with bytes unread or SO_LINGER {1, 0}).
    fn drop(&mut self) {
        match &self.state {
            State::Fresh => {}
            State::Listening(listener) => match &self.key {
                Some(key) => conn::unlisten(key, listener),
                None => listener.queue().open = false,
            },
            State::Connected { conn, side, .. } => conn::lock(conn).close(*side, self.linger == [1, 0]),
        }
    }
}

/// What a socket is ready for: `select`'s read, write and except sets,
/// WSAPoll's bits, what the selections look at.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Look {
    pub(super) read: bool,
    pub(super) write: bool,
    pub(super) except: bool,
    rdnorm: bool,
    poll_write: bool,
    hup: bool,
    error: bool,
    bytes: usize,
    pending: usize,
}

/// The process's AF_UNIX sockets, by handle.
#[derive(Default)]
pub(super) struct Sockets {
    sockets: HashMap<u32, Socket>,
}

fn socket_mut(shared: &mut SharedState, handle: u32) -> Result<&mut Socket, u32> {
    shared.ext.find_mut::<Sockets>().and_then(|s| s.sockets.get_mut(&handle)).ok_or(WSAENOTSOCK)
}

/// Whether `handle` is an AF_UNIX socket of the process.
pub(super) fn is_unix(shared: &SharedState, handle: u32) -> bool {
    shared.ext.find::<Sockets>().is_some_and(|s| s.sockets.contains_key(&handle))
}

/// `handle`'s non-blocking mode set (ReadFile and WriteFile wait whatever
/// it is): what it was, if it is an AF_UNIX socket.
pub(super) fn set_nonblocking(shared: &mut SharedState, handle: u32, nonblocking: bool) -> Option<bool> {
    let socket = shared.ext.find_mut::<Sockets>()?.sockets.get_mut(&handle)?;
    Some(std::mem::replace(&mut socket.nonblocking, nonblocking))
}

/// What `handle` is ready for, if it is an AF_UNIX socket (`select`,
/// WSAPoll). What its peer does wakes this process from now
/// ([`Socket::watch`]): a `select` that waits sleeps until then (#2254).
pub(super) fn look(shared: &SharedState, handle: u32) -> Option<Look> {
    let socket = shared.ext.find::<Sockets>()?.sockets.get(&handle)?;
    socket.watch();
    Some(socket.look())
}

/// WSAPoll's revents of `handle` for `events`, if it is an AF_UNIX socket.
pub(super) fn revents(shared: &SharedState, handle: u32, events: u16) -> Option<u16> {
    let look = look(shared, handle)?;
    let mut out = 0;
    if events & 0x0100 != 0 && look.rdnorm {
        out |= 0x0100;
    }
    if events & 0x0010 != 0 && look.poll_write {
        out |= 0x0010;
    }
    if look.hup {
        out |= 0x0002;
    }
    if look.error {
        out |= 0x0001;
    }
    Some(out)
}

/// What a poll of `\Device\Afd` says of `handle` (`afd`, #2289), if it is
/// an AF_UNIX socket: its AFD_POLL_* events and the status beside them,
/// as `afunix2199.c` saw them (`afd-*`): a listener with a connection
/// waiting 0x80, a connected socket 0x44 (0x40 alone with no room), with
/// data 0x45, its peer's end 0x08 more, a reset 0x54, a connect that
/// failed 0x100 with STATUS_CONNECTION_REFUSED; a fresh one nothing.
pub(super) fn afd_events(shared: &SharedState, handle: u32) -> Option<(u32, u32)> {
    let socket = shared.ext.find::<Sockets>()?.sockets.get(&handle)?;
    let look = socket.look();
    Some(match &socket.state {
        State::Fresh if socket.failed != 0 => (0x100, 0xC000_0236),
        State::Fresh => (0, 0),
        State::Listening(_) => (if look.pending > 0 { 0x80 } else { 0 }, 0),
        State::Connected { .. } => {
            let end = if look.error { 0x10 } else if look.hup { 0x08 } else { 0 };
            (0x40 | if look.write { 0x04 } else { 0 } | u32::from(look.bytes > 0 && !look.error) | end, 0)
        }
    })
}

/// A poll of `\Device\Afd` waits for `handle` (#2289): what its peer does
/// wakes this process from now ([`Socket::watch`]).
pub(super) fn afd_watch(shared: &SharedState, handle: u32) {
    if let Some(socket) = shared.ext.find::<Sockets>().and_then(|s| s.sockets.get(&handle)) {
        socket.watch();
    }
}

/// The leaf's poll: the selected sockets looked at, the overlapped sends
/// under way tried again. (No thread comes back for it on a timer: what
/// a peer does wakes the process, `conn::wake`.)
pub(super) fn poll(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    notify::poll(ctx);
    transport::poll(ctx, memory);
}

/// socket and WSASocket of AF_UNIX, and WSACleanup's part here: None for
/// the others.
pub(super) fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], count: usize) -> Option<ApiOutcome> {
    match name {
        "socket" | "WSASocketW" | "WSASocketA" if args.first() == Some(&AF_UNIX) => {
            let outcome = finish(ctx, create(ctx, name, args), count);
            // (One made with WSA_FLAG_NO_HANDLE_INHERIT, as a TCP socket.)
            file_handle::after(ctx, memory, name, args, Some(&outcome));
            Some(outcome)
        }
        // (The last WSAStartup's, #2265.)
        "WSACleanup" if ctx.shared.borrow().ext.find::<WinSockState>().is_none_or(|state| state.startups <= 1) => {
            let handles: Vec<u32> = ctx.shared.borrow().ext.find::<Sockets>().map(|s| s.sockets.keys().copied().collect()).unwrap_or_default();
            for handle in handles {
                let _ = close_socket(ctx, memory, handle);
                file_handle::after(ctx, memory, "closesocket", &[handle], Some(&ApiOutcome::new(0, 1)));
            }
            None
        }
        _ => None,
    }
}

/// A WinSock call of the AF_UNIX socket `args[0]` (a copy's value its
/// socket's already, `file_handle::enter`): None for another socket's.
/// Its overlapped calls and the extension functions are the code every
/// socket has them by.
pub(super) fn socket_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], count: usize) -> Option<ApiOutcome> {
    let handle = *args.first()?;
    if !file_handle::SOCKET_FIRST.contains(&name) || !is_unix(&ctx.shared.borrow(), handle) {
        return None;
    }
    // (The extension functions' pointers, as every socket's: `ext-*`.)
    if name == "WSAIoctl" && args.get(1) == Some(&SIO_GET_EXTENSION_FUNCTION_POINTER) {
        return Some(ex::lookup(ctx, memory, args));
    }
    // (Its pointers whole: a 64-bit program's may be above 4 GiB, #1979.)
    let w = crate::win32::x64::whole_args(ctx, args);
    let common = match name {
        "AcceptEx" | "ConnectEx" | "DisconnectEx" | "WSAGetOverlappedResult" | "getpeername" | "getsockname" => true,
        "WSASend" | "WSARecv" => w.get(5).is_some_and(|&overlapped| overlapped != 0),
        "setsockopt" => args.get(1) == Some(&SOL_SOCKET) && matches!(args.get(2), Some(&SO_UPDATE_ACCEPT_CONTEXT | &SO_UPDATE_CONNECT_CONTEXT)),
        _ => false,
    };
    if common {
        if let Some(outcome) = overlapped::dispatch(ctx, memory, name, args, count) {
            let failed = if matches!(name, "AcceptEx" | "ConnectEx" | "DisconnectEx" | "WSAGetOverlappedResult") { outcome.value == 0 } else { outcome.value == SOCKET_ERROR };
            let result = if failed { Err(ctx.shared.borrow().ext.get::<WinSockState>().last_error) } else { Ok(outcome.value) };
            notify::after_call(ctx, name, handle, &result);
            file_object::after_call(ctx, name, args, Some(&outcome));
            return Some(outcome);
        }
    }
    let result = call(ctx, memory, name, handle, &w);
    notify::after_call(ctx, name, handle, &result);
    let outcome = finish(ctx, result, count);
    if name == "closesocket" {
        // (Its I/O under way, its port, its value and its file object,
        // as a TCP socket's.)
        file_handle::after(ctx, memory, name, args, Some(&outcome));
    }
    Some(outcome)
}

fn finish(ctx: &ApiContext, result: Result<u32, u32>, count: usize) -> ApiOutcome {
    let mut shared = ctx.shared.borrow_mut();
    let state = shared.ext.get_mut::<WinSockState>();
    match result {
        Ok(value) => ok(state, value, count),
        Err(code) => fail(state, code, count),
    }
}

fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, s: u32, w: &[u64]) -> Result<u32, u32> {
    let arg = |index: usize| w.get(index).copied().unwrap_or(0);
    match name {
        "closesocket" => close_socket(ctx, memory, s),
        "bind" => bind(ctx, memory, s, arg(1), arg(2) as u32),
        "listen" => listen(ctx, s),
        "connect" | "WSAConnect" => connect(ctx, memory, s, arg(1), arg(2) as u32),
        // (A condition callback is not asked, `condition`, #2265.)
        "WSAAccept" if arg(3) != 0 => Err(WSAEOPNOTSUPP),
        "WSASendDisconnect" => shutdown(ctx, s, 1),
        "WSARecvDisconnect" => shutdown(ctx, s, 0),
        "accept" | "WSAAccept" => accept(ctx, memory, s, arg(1), arg(2)),
        "send" | "sendto" => send(ctx, memory, s, &[(arg(1), arg(2) as u32)], arg(3) as u32),
        "recv" | "recvfrom" => recv(ctx, memory, s, &[(arg(1), arg(2) as u32)], arg(3) as u32),
        "WSARecvEx" => {
            let flags = if arg(3) == 0 { 0 } else { memory.read_u32_at(arg(3)).ok_or(WSAEFAULT)? };
            let got = recv(ctx, memory, s, &[(arg(1), arg(2) as u32)], flags)?;
            if arg(3) != 0 {
                let _ = memory.write_u32_at(arg(3), 0);
            }
            Ok(got)
        }
        "WSASend" | "WSARecv" => gathered(ctx, memory, name, s, w),
        "getsockname" => name_out(ctx, memory, s, arg(1), arg(2), false),
        "getpeername" => name_out(ctx, memory, s, arg(1), arg(2), true),
        "shutdown" => shutdown(ctx, s, arg(1) as u32),
        "getsockopt" => get_option(ctx, memory, s, arg(1) as u32, arg(2) as u32, arg(3), arg(4)),
        "setsockopt" => set_option(ctx, memory, s, arg(1) as u32, arg(2) as u32, arg(3), arg(4) as u32),
        "ioctlsocket" => ioctl(ctx, memory, s, arg(1) as u32, arg(2), 4).map(|_| 0),
        "WSAIoctl" => wsa_ioctl(ctx, memory, s, w),
        "WSAEventSelect" => notify::select(ctx, s, (arg(1) != 0).then_some(notify::Notify::Event(arg(1) as u32)), arg(2) as u32),
        "WSAAsyncSelect" => notify::select(ctx, s, Some(notify::Notify::Message { window: arg(1) as u32, message: arg(2) as u32 }), arg(3) as u32),
        "WSAEnumNetworkEvents" => notify::enumerate(ctx, memory, s, arg(1) as u32, arg(2)),
        // (TransmitFile, the datagram calls, WSADuplicateSocket: not yet.)
        _ => Err(WSAEOPNOTSUPP),
    }
}

/// `handle` is an AF_UNIX socket of the process from now: in WinSock's
/// table as every socket (`synchronous`: made without overlapped I/O),
/// and here.
fn insert(shared: &mut SharedState, handle: u32, socket: Socket, synchronous: bool) {
    let state = shared.ext.get_mut::<WinSockState>();
    state.insert(handle, GuestSocket::Unix, socket.nonblocking);
    if let Some(entry) = state.entry(handle) {
        entry.synchronous = synchronous;
    }
    shared.ext.get_mut::<Sockets>().sockets.insert(handle, socket);
}

/// socket and WSASocket (`name`) of AF_UNIX: the new socket's handle. One
/// WSASocket makes without WSA_FLAG_OVERLAPPED does no overlapped I/O
/// (`sync-wsarecv-ov`, `sync-port`).
fn create(ctx: &ApiContext, name: &str, args: &[u32]) -> Result<u32, u32> {
    let mut shared = ctx.shared.borrow_mut();
    if !shared.ext.get_mut::<WinSockState>().started {
        return Err(WSANOTINITIALISED);
    }
    let (kind, protocol) = (args.get(1).copied().unwrap_or(0) as i32, args.get(2).copied().unwrap_or(0));
    match kind {
        0 | SOCK_STREAM if protocol != 0 => return Err(WSAEPROTONOSUPPORT),
        0 | SOCK_STREAM => {}
        SOCK_DGRAM | 3 => return Err(WSAEAFNOSUPPORT),
        _ => return Err(WSAESOCKTNOSUPPORT),
    }
    // (A kernel handle of the process's, as a TCP socket's, #1451.)
    let handle = shared.pinned_stand_in("socket").ok_or(WSAENOBUFS)?;
    let synchronous = name != "socket" && args.get(5).copied().unwrap_or(WSA_FLAG_OVERLAPPED) & WSA_FLAG_OVERLAPPED == 0;
    insert(&mut shared, handle, Socket::new(false), synchronous);
    Ok(handle)
}

/// closesocket: the socket goes (its `Drop` ends what it had), its sends
/// under way ended first; its receives and the rest are the caller's to
/// end (`file_handle::after`, as a TCP socket's). (Its own name: the
/// pointer guard knows a helper by its name and shape, and another
/// `close(ctx, memory, at)` takes an address where this takes a socket.)
fn close_socket(ctx: &ApiContext, memory: &mut dyn GuestMemory, s: u32) -> Result<u32, u32> {
    if !is_unix(&ctx.shared.borrow(), s) {
        return Err(WSAENOTSOCK);
    }
    transport::closing(ctx, memory, s);
    let socket = {
        let mut shared = ctx.shared.borrow_mut();
        let socket = shared.ext.find_mut::<Sockets>().and_then(|sockets| sockets.sockets.remove(&s)).ok_or(WSAENOTSOCK)?;
        shared.ext.get_mut::<WinSockState>().sockets.remove(&s);
        shared.stand_ins.remove(&s);
        shared.pinned.remove(&s);
        socket
    };
    drop(socket);
    // (A call of another thread that waits in it ends, #2254.)
    asleep::tell();
    Ok(0)
}

/// A SOCKADDR_UN at `at`, `len` bytes long, as bind and connect read it.
fn read_name(memory: &mut dyn GuestMemory, at: u64, len: u32) -> Result<Name, u32> {
    if at == 0 || len < 2 {
        return Err(WSAEFAULT);
    }
    let take = (len as usize - 2).min(conn::PATH_ROOM);
    let bytes = memory.read_bytes_at(at, 2 + take).ok_or(WSAEFAULT)?;
    if u16::from_le_bytes([bytes[0], bytes[1]]) != AF_UNIX as u16 {
        return Err(WSAEAFNOSUPPORT);
    }
    let mut path = bytes[2..].to_vec();
    if path.first().is_none_or(|&b| b == 0) {
        path.resize(conn::PATH_ROOM, 0);
        return Ok(Name::Whole(path));
    }
    if let Some(end) = path.iter().position(|&b| b == 0) {
        path.truncate(end);
    }
    Ok(Name::Path(path))
}

/// The host file a socket path names (UTF-8, `/` a separator).
fn host_file(ctx: &ApiContext, path: &[u8], op: crate::win32::security::FileOp) -> Result<std::path::PathBuf, u32> {
    let guest = String::from_utf8_lossy(path).replace('/', "\\");
    crate::win32::crt::resolve(ctx, guest.as_bytes(), op).map_err(|code| if code == 5 { WSAEACCES } else { WSAENETDOWN })
}

/// A socket file's key among the listeners.
fn key_of(host: &std::path::Path) -> String {
    host.to_string_lossy().to_lowercase()
}

fn bind(ctx: &ApiContext, memory: &mut dyn GuestMemory, s: u32, at: u64, len: u32) -> Result<u32, u32> {
    {
        let mut shared = ctx.shared.borrow_mut();
        let socket = socket_mut(&mut shared, s)?;
        if socket.local.is_some() || !matches!(socket.state, State::Fresh) {
            return Err(WSAEINVAL);
        }
    }
    let name = read_name(memory, at, len)?;
    let key = match &name {
        Name::Whole(_) => None,
        Name::Path(path) => {
            let host = host_file(ctx, path, crate::win32::security::FileOp::Write)?;
            if host.exists() {
                return Err(if host.is_dir() { WSAEINVAL } else { WSAEADDRINUSE });
            }
            if !host.parent().is_some_and(|parent| parent.is_dir()) {
                return Err(WSAENETDOWN);
            }
            std::fs::File::create(&host).map_err(|_| WSAEACCES)?;
            Some(key_of(&host))
        }
    };
    let mut shared = ctx.shared.borrow_mut();
    let socket = socket_mut(&mut shared, s)?;
    socket.local = Some(name);
    socket.key = key;
    Ok(0)
}

fn listen(ctx: &ApiContext, s: u32) -> Result<u32, u32> {
    let mut shared = ctx.shared.borrow_mut();
    let pid = shared.pid;
    let socket = socket_mut(&mut shared, s)?;
    match socket.state {
        State::Listening(_) => return Ok(0),
        State::Connected { .. } => return Err(WSAEISCONN),
        State::Fresh => {}
    }
    let Some(name) = socket.local.clone() else { return Err(WSAEINVAL) };
    let listener = match &socket.key {
        Some(key) => conn::listen(key, name, pid),
        // (A name that starts with a NUL: nobody can connect to it.)
        None => Arc::new(conn::Listener { name, pid, queue: std::sync::Mutex::new(conn::Queue::default()) }),
    };
    socket.state = State::Listening(listener);
    // (Selected before it listened: its connections wake the process.)
    if socket.selection.is_some() {
        socket.watch();
    }
    Ok(0)
}

/// connect: made at once; a non-blocking socket's says WSAEWOULDBLOCK
/// all the same.
fn connect(ctx: &ApiContext, memory: &mut dyn GuestMemory, s: u32, at: u64, len: u32) -> Result<u32, u32> {
    let nonblocking = socket_mut(&mut ctx.shared.borrow_mut(), s)?.nonblocking;
    connect_to(ctx, memory, s, at, len)?;
    if nonblocking {
        Err(WSAEWOULDBLOCK)
    } else {
        Ok(0)
    }
}

/// The connection of `s` to the listener the SOCKADDR_UN at `at` names,
/// made at once or refused (connect's, ConnectEx's).
fn connect_to(ctx: &ApiContext, memory: &mut dyn GuestMemory, s: u32, at: u64, len: u32) -> Result<(), u32> {
    let (pid, room, client) = {
        let mut shared = ctx.shared.borrow_mut();
        let pid = shared.pid;
        let socket = socket_mut(&mut shared, s)?;
        match socket.state {
            State::Listening(_) => return Err(WSAEOPNOTSUPP),
            State::Connected { .. } => return Err(WSAEISCONN),
            State::Fresh => {}
        }
        (pid, socket.receive_buffer as usize, socket.local.clone().unwrap_or_else(Name::unnamed))
    };
    let made = find_listener(ctx, memory, at, len).and_then(|listener| {
        let conn = conn::Conn::new(pid, [room, BUFFER as usize]);
        listener.connected(conn::Pending { conn: conn.clone(), client }).map_err(|()| WSAECONNREFUSED)?;
        Ok((conn, listener.name.clone()))
    });
    let mut shared = ctx.shared.borrow_mut();
    let socket = socket_mut(&mut shared, s)?;
    match made {
        Ok((conn, peer)) => {
            socket.failed = 0;
            socket.state = State::Connected { conn, side: 0, peer };
            if let Some(sel) = socket.selection.as_mut() {
                sel.connect_started();
                socket.watch();
            }
            Ok(())
        }
        Err(code) => {
            if matches!(code, WSAECONNREFUSED | WSAENETDOWN) {
                socket.failed = code;
                if let Some(sel) = socket.selection.as_mut() {
                    sel.connect_started();
                }
            }
            Err(code)
        }
    }
}

/// The listener a connect's SOCKADDR_UN names, or why there is none.
fn find_listener(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64, len: u32) -> Result<Arc<conn::Listener>, u32> {
    let Name::Path(path) = read_name(memory, at, len)? else { return Err(WSAEINVAL) };
    let host = host_file(ctx, &path, crate::win32::security::FileOp::Read)?;
    if host.is_dir() {
        return Err(WSAEINVAL);
    }
    if !host.exists() {
        return Err(if host.parent().is_some_and(|parent| parent.is_dir()) { WSAECONNREFUSED } else { WSAENETDOWN });
    }
    conn::find(&key_of(&host)).ok_or(WSAECONNREFUSED)
}

/// A call that may wait (`attempt` fails with WSAEWOULDBLOCK while it
/// would): tried again after a sleep without the process's lock while the
/// socket blocks, as `waiting` does for a TCP socket; `timeout` (ms, 0:
/// none) ends it with WSAETIMEDOUT, closesocket with WSAEINTR.
fn waiting(ctx: &ApiContext, memory: &mut dyn GuestMemory, s: u32, timeout: u32, mut attempt: impl FnMut(&ApiContext, &mut dyn GuestMemory) -> Result<u32, u32>) -> Result<u32, u32> {
    let started = Instant::now();
    let deadline = (timeout != 0).then(|| started + Duration::from_millis(u64::from(timeout)));
    let mut watched = false;
    loop {
        let seen = asleep::seen(); // (Before the look, #2254.)
        let result = attempt(ctx, memory);
        if result != Err(WSAEWOULDBLOCK) {
            return result;
        }
        match socket_mut(&mut ctx.shared.borrow_mut(), s) {
            Ok(socket) if socket.nonblocking => return result,
            // (It waits: what its peer does wakes the process from now,
            // and it looks once more, for what came before that, #2320.)
            Ok(socket) if !watched => {
                socket.watch();
                watched = true;
                continue;
            }
            Ok(_) => {}
            Err(_) => return Err(WSAEINTR),
        }
        if timeout != 0 && started.elapsed() >= Duration::from_millis(u64::from(timeout)) {
            return Err(WSAETIMEDOUT);
        }
        if memory.stopping() {
            return Err(WSAEINTR);
        }
        if crate::win32::sync::run_ready_threads(ctx, memory) {
            continue;
        }
        // (What another process asked of this one meanwhile, #1533.)
        if crate::win32::remote::serve(ctx, memory) {
            continue;
        }
        // (Until its peer acts, `conn::wake`, its socket is closed or its
        // timeout runs out: it looked every millisecond, #2320.)
        asleep::sleep(ctx, memory, seen, deadline);
        // (The process's other sockets' selections meanwhile.)
        notify::poll(ctx);
    }
}

fn accept(ctx: &ApiContext, memory: &mut dyn GuestMemory, s: u32, address: u64, length: u64) -> Result<u32, u32> {
    if address != 0 && length == 0 {
        return Err(WSAEFAULT);
    }
    let room = if address != 0 { memory.read_u32_at(length).ok_or(WSAEFAULT)? } else { 0 };
    let listener = match &socket_mut(&mut ctx.shared.borrow_mut(), s)?.state {
        State::Listening(listener) => listener.clone(),
        _ => return Err(WSAEINVAL),
    };
    let mut taken = None;
    waiting(ctx, memory, s, 0, |_, _| match listener.queue().pending.pop_front() {
        Some(pending) => {
            taken = Some(pending);
            Ok(0)
        }
        None => Err(WSAEWOULDBLOCK),
    })?;
    let pending = taken.expect("taken");
    let mut shared = ctx.shared.borrow_mut();
    let pid = shared.pid;
    let nonblocking = socket_mut(&mut shared, s)?.nonblocking;
    // (Without overlapped I/O if its listener is, as a TCP socket.)
    let synchronous = shared.ext.get::<WinSockState>().sockets.get(&s).is_some_and(|entry| entry.synchronous);
    let Some(handle) = shared.pinned_stand_in("socket") else {
        conn::lock(&pending.conn).close(1, true);
        return Err(WSAENOBUFS);
    };
    let client = pending.client.clone();
    let mut socket = Socket::new(nonblocking);
    socket.adopt(pending, &listener, pid);
    insert(&mut shared, handle, socket, synchronous);
    drop(shared);
    if address != 0 {
        let whole = client.whole();
        let _ = memory.write_bytes_at(address, &whole[..(room as usize).min(whole.len())]);
        let _ = memory.write_u32_at(length, whole.len() as u32);
    }
    Ok(handle)
}

/// The buffers (address, length) of a send or a receive.
type Buffers = [(u64, u32)];

fn send(ctx: &ApiContext, memory: &mut dyn GuestMemory, s: u32, buffers: &Buffers, flags: u32) -> Result<u32, u32> {
    let mut bytes = Vec::new();
    for &(at, len) in buffers {
        if len != 0 {
            bytes.extend(memory.read_bytes_at(at, len as usize).ok_or(WSAEFAULT)?);
        }
    }
    let state = {
        let mut shared = ctx.shared.borrow_mut();
        let socket = socket_mut(&mut shared, s)?;
        let State::Connected { conn, side, .. } = &socket.state else { return Err(WSAENOTCONN) };
        (conn.clone(), *side, socket.send_timeout, socket.shut_send)
    };
    let (conn, side, timeout, shut) = state;
    {
        let mut c = conn::lock(&conn);
        // (A reset before its own shutdown: `send-after-shutdown` 10053.)
        if c.reset[side] != 0 {
            return Err(c.reset[side]);
        }
        if shut {
            return Err(WSAESHUTDOWN);
        }
        if flags & MSG_OOB != 0 {
            c.abort(side);
            return Err(WSAEINVAL);
        }
    }
    if flags & !MSG_DONTROUTE != 0 {
        return Err(WSAEOPNOTSUPP);
    }
    if bytes.is_empty() {
        return Ok(0);
    }
    waiting(ctx, memory, s, timeout, |_, _| {
        let mut c = conn::lock(&conn);
        if c.reset[side] != 0 {
            return Err(c.reset[side]);
        }
        c.send(side, &bytes).map(|n| n as u32).ok_or(WSAEWOULDBLOCK)
    })
}

fn recv(ctx: &ApiContext, memory: &mut dyn GuestMemory, s: u32, buffers: &Buffers, flags: u32) -> Result<u32, u32> {
    let state = {
        let mut shared = ctx.shared.borrow_mut();
        let socket = socket_mut(&mut shared, s)?;
        let State::Connected { conn, side, .. } = &socket.state else { return Err(WSAENOTCONN) };
        (conn.clone(), *side, socket.receive_timeout, socket.shut_receive)
    };
    let (conn, side, timeout, shut) = state;
    let wanted: usize = buffers.iter().map(|&(_, len)| len as usize).sum();
    let mut got = Vec::new();
    let result = waiting(ctx, memory, s, timeout, |_, _| {
        let mut c = conn::lock(&conn);
        if c.reset[side] != 0 {
            return Err(c.reset[side]);
        }
        if shut {
            return Err(WSAESHUTDOWN);
        }
        // (Out-of-band data never comes: `recv-oob-nothing` waits.)
        if flags & MSG_OOB != 0 {
            return Err(WSAEWOULDBLOCK);
        }
        let there = c.waiting[side].len();
        let fin = c.fin[1 - side];
        if there == 0 {
            return if fin { Ok(0) } else { Err(WSAEWOULDBLOCK) };
        }
        if flags & MSG_WAITALL != 0 && flags & MSG_PEEK == 0 && there < wanted && !fin {
            return Err(WSAEWOULDBLOCK);
        }
        got = c.take(side, wanted, flags & MSG_PEEK != 0);
        Ok(got.len() as u32)
    })?;
    let mut rest = &got[..];
    for &(at, len) in buffers {
        let n = (len as usize).min(rest.len());
        if n != 0 {
            memory.write_bytes_at(at, &rest[..n]).ok_or(WSAEFAULT)?;
        }
        rest = &rest[n..];
    }
    Ok(result)
}

/// WSASend and WSARecv done in the call: without an OVERLAPPED, or with
/// one of a socket made without overlapped I/O, which waits all the same
/// and whose OVERLAPPED then says the bytes (`sync-wsarecv-ov`; one of a
/// socket with overlapped I/O is `overlapped`'s). `send` and `recv` of
/// their WSABUFs (a 64-bit one 16 bytes: the length, padding, the
/// pointer), the count and WSARecv's flags written.
fn gathered(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, s: u32, w: &[u64]) -> Result<u32, u32> {
    let arg = |index: usize| w.get(index).copied().unwrap_or(0);
    let overlapped = arg(5);
    let size = u64::from(memory.ptr_size());
    let mut buffers = Vec::new();
    for index in 0..arg(2).min(1024) {
        let at = arg(1) + index * 2 * size;
        let len = memory.read_u32_at(at).ok_or(WSAEFAULT)?;
        let buffer = memory.read_ptr_at(at + size).ok_or(WSAEFAULT)?;
        buffers.push((buffer, len));
    }
    let n = if name == "WSASend" {
        send(ctx, memory, s, &buffers, arg(4) as u32)?
    } else {
        let flags = if arg(4) == 0 { 0 } else { memory.read_u32_at(arg(4)).ok_or(WSAEFAULT)? };
        let n = recv(ctx, memory, s, &buffers, flags)?;
        if arg(4) != 0 {
            let _ = memory.write_u32_at(arg(4), 0);
        }
        n
    };
    if arg(3) != 0 {
        let _ = memory.write_u32_at(arg(3), n);
    }
    if overlapped != 0 {
        crate::win32::kernel32::start_handle_io(ctx, memory, overlapped);
        crate::win32::kernel32::end_handle_io(ctx, memory, s, overlapped, 0, n, true, false);
    }
    Ok(0)
}

/// getsockname (`peer` false) and getpeername.
fn name_out(ctx: &ApiContext, memory: &mut dyn GuestMemory, s: u32, at: u64, length: u64, peer: bool) -> Result<u32, u32> {
    let bytes = {
        let mut shared = ctx.shared.borrow_mut();
        let socket = socket_mut(&mut shared, s)?;
        match (&socket.state, peer) {
            (State::Connected { peer, .. }, true) => peer.whole(),
            (_, true) => return Err(WSAENOTCONN),
            (_, false) => match (&socket.local, &socket.state) {
                (Some(local), _) => local.own(),
                (None, State::Connected { .. }) => Name::unnamed().own(),
                (None, _) => return Err(WSAEINVAL),
            },
        }
    };
    if at == 0 || length == 0 {
        return Err(WSAEFAULT);
    }
    let room = memory.read_u32_at(length).ok_or(WSAEFAULT)?;
    if (room as usize) < bytes.len() {
        return Err(WSAEFAULT);
    }
    memory.write_bytes_at(at, &bytes).ok_or(WSAEFAULT)?;
    memory.write_u32_at(length, bytes.len() as u32).ok_or(WSAEFAULT)?;
    Ok(0)
}

fn shutdown(ctx: &ApiContext, s: u32, how: u32) -> Result<u32, u32> {
    let mut shared = ctx.shared.borrow_mut();
    let socket = socket_mut(&mut shared, s)?;
    let State::Connected { conn, side, .. } = &socket.state else { return Err(WSAENOTCONN) };
    if how > 2 {
        return Err(WSAEINVAL);
    }
    conn::lock(conn).shut(*side, how != 0, how != 1);
    socket.shut_send |= how != 0;
    socket.shut_receive |= how != 1;
    Ok(0)
}

fn get_option(ctx: &ApiContext, memory: &mut dyn GuestMemory, s: u32, level: u32, option: u32, at: u64, length: u64) -> Result<u32, u32> {
    if !is_unix(&ctx.shared.borrow(), s) {
        return Err(WSAENOTSOCK);
    }
    if at == 0 || length == 0 {
        return Err(WSAEFAULT);
    }
    let room = memory.read_u32_at(length).ok_or(WSAEFAULT)?;
    if (room as i32) <= 0 {
        return Err(WSAEFAULT);
    }
    let flex = |v: u32| v.to_le_bytes()[..(room.min(4) as usize)].to_vec();
    let int = |v: u32| v.to_le_bytes().to_vec();
    let (value, exact): (Vec<u8>, bool) = {
        let mut shared = ctx.shared.borrow_mut();
        let socket = socket_mut(&mut shared, s)?;
        match (level, option) {
            (SOL_SOCKET, SO_DEBUG) => (flex(u32::from(socket.debug)), false),
            (SOL_SOCKET, SO_ACCEPTCONN) => (flex(u32::from(matches!(socket.state, State::Listening(_)))), false),
            (SOL_SOCKET, SO_REUSEADDR) => (flex(u32::from(socket.reuse)), false),
            (SOL_SOCKET, SO_EXCLUSIVEADDRUSE | SO_OOBINLINE) => (flex(0), false),
            (SOL_SOCKET, SO_DONTLINGER) => (flex(u32::from(socket.linger[0] == 0)), false),
            (SOL_SOCKET, SO_CONDITIONAL_ACCEPT) => (flex(u32::from(socket.conditional_accept)), false),
            (SOL_SOCKET, SO_TYPE) => (int(SOCK_STREAM as u32), true),
            (SOL_SOCKET, SO_RCVBUF) => (int(socket.receive_buffer), true),
            (SOL_SOCKET, SO_SNDBUF) => (int(socket.send_buffer), true),
            (SOL_SOCKET, SO_ERROR | SO_GROUP_ID | SO_GROUP_PRIORITY) => (int(0), true),
            (SOL_SOCKET, SO_RCVTIMEO) => (int(socket.receive_timeout), true),
            (SOL_SOCKET, SO_SNDTIMEO) => (int(socket.send_timeout), true),
            (SOL_SOCKET, SO_LINGER) => ([socket.linger[0].to_le_bytes(), socket.linger[1].to_le_bytes()].concat(), true),
            (SOL_SOCKET, SO_CONNECT_TIME) => {
                (int(if matches!(socket.state, State::Connected { .. }) { 0 } else { u32::MAX }), true)
            }
            (SOL_SOCKET, SO_MAX_MSG_SIZE) => {
                return Err(if room < 4 { WSAEFAULT } else { WSAEOPNOTSUPP });
            }
            (SOL_SOCKET, SO_PROTOCOL_INFOW) => (protocol_info(true), true),
            (SOL_SOCKET, SO_PROTOCOL_INFOA) => (protocol_info(false), true),
            // SO_BROADCAST fails in msafd.dll without zeroing *optlen; all
            // other unsupported options/levels fail in afunix.sys with *optlen = 0.
            (SOL_SOCKET, SO_BROADCAST) => return Err(WSAENOPROTOOPT),
            _ => {
                let _ = memory.write_u32_at(length, 0);
                return Err(WSAENOPROTOOPT);
            }
        }
    };
    if exact && (room as usize) < value.len() {
        return Err(WSAEFAULT);
    }
    memory.write_bytes_at(at, &value).ok_or(WSAEFAULT)?;
    memory.write_u32_at(length, value.len() as u32).ok_or(WSAEFAULT)?;
    Ok(0)
}

fn set_option(ctx: &ApiContext, memory: &mut dyn GuestMemory, s: u32, level: u32, option: u32, at: u64, length: u32) -> Result<u32, u32> {
    let mut shared = ctx.shared.borrow_mut();
    let socket = socket_mut(&mut shared, s)?;
    if level == SOL_SOCKET && option == SO_UPDATE_ACCEPT_CONTEXT {
        return Ok(0);
    }
    if at == 0 && length != 0 {
        return Err(WSAEFAULT);
    }
    let read_u32 = |memory: &mut dyn GuestMemory| -> Result<u32, u32> {
        if at == 0 || length < 4 {
            return Err(WSAEFAULT);
        }
        memory.read_u32_at(at).ok_or(WSAEFAULT)
    };
    match (level, option) {
        (SOL_SOCKET, SO_DEBUG) => socket.debug = read_u32(memory)? != 0,
        (SOL_SOCKET, SO_RCVBUF) => {
            let value = read_u32(memory)?;
            socket.receive_buffer = value;
            if let State::Connected { conn, side, .. } = &socket.state {
                conn::lock(conn).room[*side] = value as usize;
            }
        }
        (SOL_SOCKET, SO_SNDBUF) => socket.send_buffer = read_u32(memory)?,
        (SOL_SOCKET, SO_REUSEADDR) => socket.reuse = read_u32(memory)? != 0,
        (SOL_SOCKET, SO_RCVTIMEO) => socket.receive_timeout = read_u32(memory)?,
        (SOL_SOCKET, SO_SNDTIMEO) => socket.send_timeout = read_u32(memory)?,
        (SOL_SOCKET, SO_LINGER) => {
            let value = read_u32(memory)?;
            socket.linger = [value as u16, (value >> 16) as u16];
        }
        (SOL_SOCKET, SO_DONTLINGER) => socket.linger[0] = u16::from(read_u32(memory)? == 0),
        (SOL_SOCKET, SO_CONDITIONAL_ACCEPT) => socket.conditional_accept = read_u32(memory)? != 0,
        (SOL_SOCKET, SO_EXCLUSIVEADDRUSE) => {
            read_u32(memory)?;
            return Err(WSAEINVAL);
        }
        (SOL_SOCKET, SO_OOBINLINE) => {
            read_u32(memory)?;
            return Err(WSAEOPNOTSUPP);
        }
        _ => return Err(WSAENOPROTOOPT),
    }
    Ok(0)
}

/// ioctlsocket's FIONBIO and FIONREAD (the value's place `at`, `room`
/// bytes of it): the bytes written.
fn ioctl(ctx: &ApiContext, memory: &mut dyn GuestMemory, s: u32, command: u32, at: u64, room: u32) -> Result<u32, u32> {
    if at == 0 || room < 4 {
        return Err(WSAEFAULT);
    }
    let mut shared = ctx.shared.borrow_mut();
    let socket = socket_mut(&mut shared, s)?;
    match command {
        FIONBIO => {
            let on = memory.read_u32_at(at).ok_or(WSAEFAULT)? != 0;
            // (Selected: it stays non-blocking, as a TCP socket does.)
            if !on && notify::selected(socket) {
                return Err(WSAEINVAL);
            }
            socket.nonblocking = on;
            Ok(0)
        }
        FIONREAD => {
            memory.write_u32_at(at, socket.look().bytes as u32).ok_or(WSAEFAULT)?;
            Ok(4)
        }
        _ => Err(WSAEINVAL),
    }
}

/// WSAIoctl(s, code, in, in length, out, out length, &returned,
/// OVERLAPPED, routine).
fn wsa_ioctl(ctx: &ApiContext, memory: &mut dyn GuestMemory, s: u32, w: &[u64]) -> Result<u32, u32> {
    let arg = |index: usize| w.get(index).copied().unwrap_or(0);
    let (code, input, input_length, output, output_length, returned) = (arg(1) as u32, arg(2), arg(3) as u32, arg(4), arg(5) as u32, arg(6));
    let written = match code {
        FIONBIO => ioctl(ctx, memory, s, code, input, input_length)?,
        FIONREAD => ioctl(ctx, memory, s, code, output, output_length)?,
        SIO_AF_UNIX_GETPEERPID => {
            let pid = {
                let mut shared = ctx.shared.borrow_mut();
                match &socket_mut(&mut shared, s)?.state {
                    State::Connected { conn, side, .. } => conn::lock(conn).pids[1 - *side],
                    _ => return Err(WSAEOPNOTSUPP),
                }
            };
            if output == 0 || output_length < 4 {
                return Err(WSAEFAULT);
            }
            memory.write_u32_at(output, pid).ok_or(WSAEFAULT)?;
            // (No bytes said returned: `peerpid-client got=0`.)
            0
        }
        SIO_BASE_HANDLE => {
            let size = memory.ptr_size();
            if output == 0 || output_length < size {
                return Err(WSAEFAULT);
            }
            memory.write_ptr_at(output, u64::from(s)).ok_or(WSAEFAULT)?;
            size
        }
        // (The extension functions, AcceptEx's and the others: not yet.)
        _ => return Err(WSAEOPNOTSUPP),
    };
    if returned != 0 {
        let _ = memory.write_u32_at(returned, written);
    }
    Ok(0)
}

#[cfg(test)]
#[path = "unix_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "unix_high_tests.rs"]
mod high_tests;
