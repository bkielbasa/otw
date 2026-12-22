//! WinSock 1.1 guest API backed by the host networking stack.
//!
//! Genuine Win95 network clients (WININET.DLL used by Internet Explorer 3,
//! WSOCK32.DLL users, and the Winsock tools from the era) call these stdcall
//! imports. Sockets are real host sockets, so a guest can talk to a local
//! server or the internet without reimplementing TCP/IP in the VM. The guest
//! still sees WinSock handles, error codes and structure layouts.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    collections::{HashMap, VecDeque},
    fmt,
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream, UdpSocket},
    sync::Arc,
    time::{Duration, Instant},
};

use crate::{
    kernel::pe::ImportName,
    win32::firewall::{self, Transport},
    win32::{ApiContext, ApiOutcome, GuestMemory, GuestMessage, SharedState},
};

/// `INVALID_SOCKET` and `SOCKET_ERROR` are both `(SOCKET)-1` in WinSock 1.1.
const INVALID_SOCKET: u32 = u32::MAX;
const SOCKET_ERROR: u32 = u32::MAX;

const AF_INET: u16 = 2;
const SOCK_STREAM: i32 = 1;
const SOCK_DGRAM: i32 = 2;
/// WSASocket's flag for a socket of overlapped I/O.
const WSA_FLAG_OVERLAPPED: u32 = 0x01;

const WSAEINTR: u32 = 10004;
const WSAEACCES: u32 = 10013;
const WSAEFAULT: u32 = 10014;
const WSAEINVAL: u32 = 10022;
const WSAEWOULDBLOCK: u32 = 10035;
const WSAENOTSOCK: u32 = 10038;
const WSAEDESTADDRREQ: u32 = 10039;
const WSAEPROTONOSUPPORT: u32 = 10043;
const WSAEOPNOTSUPP: u32 = 10045;
const WSAEAFNOSUPPORT: u32 = 10047;
const WSAEADDRINUSE: u32 = 10048;
const WSAEADDRNOTAVAIL: u32 = 10049;
const WSAENETDOWN: u32 = 10050;
const WSAECONNABORTED: u32 = 10053;
const WSAECONNRESET: u32 = 10054;
const WSAENOBUFS: u32 = 10055;
const WSAEISCONN: u32 = 10056;
const WSAENOTCONN: u32 = 10056;
const WSAESHUTDOWN: u32 = 10057;
const WSAETIMEDOUT: u32 = 10060;
const WSAECONNREFUSED: u32 = 10061;
const WSAHOST_NOT_FOUND: u32 = 11001;
const WSATRY_AGAIN: u32 = 11002;
const WSATYPE_NOT_FOUND: u32 = 10109;
const WSAVERNOTSUPPORTED: u32 = 10092;
const WSANOTINITIALISED: u32 = 10093;

const FIONBIO: u32 = 0x8004_667E;
const SO_RCVTIMEO: u32 = 0x1006;
const FIONREAD: u32 = 0x4004_667F;

const FD_SETSIZE: usize = 64;
const FD_READ: u16 = 0x0001;
const FD_WRITE: u16 = 0x0002;
const FD_ACCEPT: u16 = 0x0008;
const FD_CONNECT: u16 = 0x0010;
const FD_CLOSE: u16 = 0x0020;

/// A host socket plus the bookkeeping a guest can observe.
struct SocketEntry {
    kind: GuestSocket,
    nonblocking: bool,
    local_addr: Option<SocketAddrV4>,
    remote_addr: Option<SocketAddrV4>,
    /// `WSAAsyncSelect` registration; zero disables notifications.
    async_hwnd: u32,
    async_msg: u32,
    async_events: u32,
    /// A non-blocking `connect` under way: the socket becomes writable
    /// when it is made.
    connecting: bool,
    /// SO_ERROR: why the last non-blocking connect failed.
    error: u32,
    /// A UDP socket bound to a port of the program's choosing.
    listens: bool,
    /// Where the socket sent datagrams: what comes back from them are
    /// replies, which the firewall lets in.
    peers: Vec<SocketAddrV4>,
    /// SO_RCVTIMEO: how long a blocking receive waits (None: for ever).
    receive_timeout: Option<Duration>,
    /// Made without overlapped I/O: by WSASocket without
    /// WSA_FLAG_OVERLAPPED, or accepted on such a listener (`socket` makes
    /// overlapped ones). CreateIoCompletionPort refuses it (#1251).
    synchronous: bool,
    /// Bound to a completion port: a second binding is refused (#1251).
    port_bound: bool,
}

/// How many peers a socket remembers.
const PEERS: usize = 32;

impl SocketEntry {
    fn sent_to(&mut self, peer: SocketAddrV4) {
        if !self.peers.contains(&peer) {
            if self.peers.len() == PEERS {
                self.peers.remove(0);
            }
            self.peers.push(peer);
        }
    }

    /// Whether the socket waits for others to start talking: a TCP
    /// listener, or UDP bound to a port of its own choosing.
    fn listening(&self) -> bool {
        match self.kind {
            GuestSocket::TcpListener { .. } => true,
            GuestSocket::Udp(_) => self.listens,
            _ => false,
        }
    }
}

/// What the firewall needs to know of a socket to let datagrams in.
struct Filter {
    local: SocketAddrV4,
    remote: Option<SocketAddrV4>,
    peers: Vec<SocketAddrV4>,
    listening: bool,
}

impl Filter {
    /// Whether a datagram from `from` answers one the socket sent.
    fn is_reply(&self, from: SocketAddrV4) -> bool {
        self.remote == Some(from) || self.peers.contains(&from)
    }
}

fn entry_view(entry: &SocketEntry) -> Filter {
    Filter {
        local: entry.local_addr.unwrap_or(ANY),
        remote: entry.remote_addr,
        peers: entry.peers.clone(),
        listening: entry.listening(),
    }
}

const ANY: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0);

/// Whether a datagram from `from` gets to the program: replies to what
/// it sent do; others as the firewall says (asking the user only for
/// sockets that listen).
fn datagram_allowed(program: &str, filter: &Filter, from: SocketAddr) -> bool {
    let Some(from) = ipv4(from) else {
        return true;
    };
    // An unknown sender (the platform does not say for a connected
    // socket) is the peer.
    if from == ANY || filter.is_reply(from) {
        return true;
    }
    if filter.listening {
        firewall::check_inbound(program, Transport::Udp, filter.local, from)
    } else {
        firewall::check_unsolicited(program, Transport::Udp, filter.local, from)
    }
}

/// Whether a connection a listener got from `from` may stay.
fn connection_allowed(program: &str, local: Option<SocketAddrV4>, from: SocketAddr) -> bool {
    match ipv4(from) {
        Some(from) => firewall::check_inbound(program, Transport::Tcp, local.unwrap_or(ANY), from),
        None => true,
    }
}

/// Have the system ask `filter` before it makes a connection from another
/// computer to `listener` (a connection the firewall refuses is then never
/// made: the other computer gets no answer, as from Windows). With `std`
/// the host's system makes connections first; `accept_allowed` closes
/// those the firewall refuses.
fn guard_listener(listener: &TcpListener, filter: firewall::InboundFilter) {
    #[cfg(not(feature = "std"))]
    let _ = listener.set_filter(Some(filter));
    #[cfg(feature = "std")]
    let _ = (listener, filter);
}

/// Accept the next connection the firewall lets in: others are closed.
fn accept_allowed(listener: &TcpListener, program: &str) -> io::Result<(TcpStream, SocketAddr)> {
    // What the system's filter uses stays the policy in force.
    firewall::keep_current();
    let local = listener.local_addr().ok().and_then(ipv4);
    loop {
        let (stream, from) = listener.accept()?;
        if connection_allowed(program, local, from) {
            return Ok((stream, from));
        }
        drop(stream);
    }
}

/// Receive (or peek at) the next datagram the firewall lets in; others
/// are dropped.
fn receive_allowed(socket: &UdpSocket, filter: &Filter, program: &str, buffer: &mut [u8], peek: bool) -> io::Result<(usize, SocketAddr)> {
    loop {
        let (size, from) = if peek { socket.peek_from(buffer)? } else { socket.recv_from(buffer)? };
        if datagram_allowed(program, filter, from) {
            return Ok((size, from));
        }
        if peek {
            let _ = socket.recv_from(buffer);
        }
    }
}

/// Start a TCP connection: at once where the platform can (the second
/// value: still being made; a blocking socket's is waited for by
/// `connect_waiting`, without the process's lock), else made before it
/// returns.
fn start_connect(address: SocketAddr) -> io::Result<(TcpStream, bool)> {
    #[cfg(not(feature = "std"))]
    return TcpStream::connect_started(&address).map(|stream| (stream, true));
    #[cfg(feature = "std")]
    TcpStream::connect_timeout(&address, CONNECT_TIMEOUT).map(|stream| (stream, false))
}

/// Whether a socket's non-blocking connect is still under way (noting it
/// when it finished, or failed).
fn still_connecting(entry: &mut SocketEntry) -> bool {
    if !entry.connecting {
        return false;
    }
    let GuestSocket::TcpStream(stream) = &entry.kind else {
        entry.connecting = false;
        return false;
    };
    #[cfg(not(feature = "std"))]
    let state = stream.connected();
    #[cfg(feature = "std")]
    let state: io::Result<bool> = { let _ = stream; Ok(true) };
    match state {
        Ok(false) => true,
        Ok(true) => {
            entry.connecting = false;
            if let GuestSocket::TcpStream(stream) = &entry.kind {
                entry.local_addr = stream.local_addr().ok().and_then(ipv4);
            }
            false
        }
        Err(error) => {
            entry.connecting = false;
            entry.error = io_error_code(&error);
            false
        }
    }
}

enum GuestSocket {
    /// `socket()` has been called but not yet bound or connected.
    Unbound {
        af: i32,
        kind: i32,
        protocol: i32,
    },
    TcpListener {
        listener: TcpListener,
        /// Connections accepted while polling in `select` but not yet returned
        /// to the guest through `accept`.
        pending: VecDeque<(TcpStream, SocketAddr)>,
    },
    TcpStream(TcpStream),
    Udp(UdpSocket),
}

/// WinSock state attached to [`crate::win32::SharedState`]. Host sockets are not
/// `Debug`, so only the guest-observable counters are reported.
pub struct WinSockState {
    started: bool,
    version: u16,
    last_error: u32,
    sockets: HashMap<u32, SocketEntry>,
    /// Guest address of the buffer returned by `inet_ntoa`.
    inet_buffer: u32,
    /// `select` calls whose thread came off the CPU, by thread.
    selects: HashMap<u32, PendingSelect>,
    /// The program's path, as the firewall knows it.
    program: String,
}

impl fmt::Debug for WinSockState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WinSockState")
            .field("started", &self.started)
            .field("version", &format_args!("{:#06x}", self.version))
            .field("last_error", &self.last_error)
            .field("sockets", &self.sockets.len())
            .finish_non_exhaustive()
    }
}

impl Default for WinSockState {
    fn default() -> Self {
        Self {
            started: false,
            version: 0,
            last_error: 0,
            sockets: HashMap::new(),
            inet_buffer: 0,
            selects: HashMap::new(),
            program: String::new(),
        }
    }
}

impl WinSockState {
    /// A new socket as `handle`, a kernel handle of the process's
    /// (`SharedState::stand_in`): a multiple of 4, as Windows' sockets are.
    fn insert(&mut self, handle: u32, kind: GuestSocket, nonblocking: bool) {
        self.sockets.insert(
            handle,
            SocketEntry {
                kind,
                nonblocking,
                local_addr: None,
                remote_addr: None,
                async_hwnd: 0,
                async_msg: 0,
                async_events: 0,
                connecting: false,
                error: 0,
                listens: false,
                peers: Vec::new(),
                receive_timeout: None,
                synchronous: false,
                port_bound: false,
            },
        );
    }

    fn entry(&mut self, handle: u32) -> Option<&mut SocketEntry> {
        self.sockets.get_mut(&handle)
    }
}

fn ok(state: &mut WinSockState, value: u32, count: usize) -> ApiOutcome {
    state.last_error = 0;
    ApiOutcome::new(value, count)
}

fn fail(state: &mut WinSockState, code: u32, count: usize) -> ApiOutcome {
    state.last_error = code;
    ApiOutcome::new(SOCKET_ERROR, count)
}

fn io_error_code(error: &io::Error) -> u32 {
    match error.kind() {
        io::ErrorKind::ConnectionRefused => WSAECONNREFUSED,
        io::ErrorKind::ConnectionAborted => WSAECONNABORTED,
        io::ErrorKind::ConnectionReset => WSAECONNRESET,
        io::ErrorKind::TimedOut => WSAETIMEDOUT,
        io::ErrorKind::AddrInUse => WSAEADDRINUSE,
        io::ErrorKind::AddrNotAvailable => WSAEADDRNOTAVAIL,
        io::ErrorKind::WouldBlock => WSAEWOULDBLOCK,
        io::ErrorKind::PermissionDenied => WSAEACCES,
        io::ErrorKind::InvalidInput => WSAEINVAL,
        io::ErrorKind::UnexpectedEof => WSAECONNRESET,
        io::ErrorKind::Interrupted => WSAEINTR,
        io::ErrorKind::OutOfMemory => WSAENOBUFS,
        io::ErrorKind::NotConnected => WSAENOTCONN,
        io::ErrorKind::BrokenPipe => WSAESHUTDOWN,
        _ => WSAENETDOWN,
    }
}

fn io_failure(state: &mut WinSockState, error: &io::Error, count: usize) -> ApiOutcome {
    if std::env::var_os("OTW_TRACE_NET").is_some() {
        eprintln!("[net] failed: {error}");
    }
    fail(state, io_error_code(error), count)
}

fn ipv4(address: SocketAddr) -> Option<SocketAddrV4> {
    match address {
        SocketAddr::V4(address) => Some(address),
        SocketAddr::V6(_) => None,
    }
}

/// The running program's image path (its name when the path is not
/// known): who the firewall's rules are about.
fn program_identity(ctx: &ApiContext, shared: &SharedState) -> String {
    if !shared.program_path.is_empty() {
        return crate::win32::unicode::ansi_to_string(&shared.program_path);
    }
    ctx.modules.borrow().first().map(|m| m.name.clone()).unwrap_or_default()
}

/// Deliver a `WSAAsyncSelect` notification through the guest message queue.
fn post_async(shared: &mut SharedState, handle: u32, event: u16) {
    let (hwnd, message) = match shared.ext.get_mut::<WinSockState>().sockets.get(&handle) {
        Some(entry) if entry.async_hwnd != 0 && entry.async_events & event as u32 != 0 => {
            (entry.async_hwnd, entry.async_msg)
        }
        _ => return,
    };
    shared.gui.posted.push_back(GuestMessage {
        hwnd,
        message,
        wparam: handle,
        // Low word: network event. High word: error code (success here).
        lparam: event as u32,
    });
}

/// The function a WSOCK32 (or 16-bit-era WINSOCK) export ordinal names;
/// WinINet imports WSOCK32 by ordinal.
pub fn ordinal_name(dll: &str, ordinal: u16) -> Option<&'static str> {
    if !dll.eq_ignore_ascii_case("wsock32.dll") && !dll.eq_ignore_ascii_case("winsock.dll") && !dll.eq_ignore_ascii_case("ws2_32.dll") {
        return None;
    }
    Some(match ordinal {
        1 => "accept",
        2 => "bind",
        3 => "closesocket",
        4 => "connect",
        5 => "getpeername",
        6 => "getsockname",
        7 => "getsockopt",
        8 => "htonl",
        9 => "htons",
        10 => "inet_addr",
        11 => "inet_ntoa",
        12 => "ioctlsocket",
        13 => "listen",
        14 => "ntohl",
        15 => "ntohs",
        16 => "recv",
        17 => "recvfrom",
        18 => "select",
        19 => "send",
        20 => "sendto",
        21 => "setsockopt",
        22 => "shutdown",
        23 => "socket",
        51 => "gethostbyaddr",
        52 => "gethostbyname",
        53 => "getprotobyname",
        54 => "getprotobynumber",
        55 => "getservbyname",
        56 => "getservbyport",
        57 => "gethostname",
        101 => "WSAAsyncSelect",
        102 => "WSAAsyncGetHostByAddr",
        103 => "WSAAsyncGetHostByName",
        108 => "WSACancelAsyncRequest",
        109 => "WSASetBlockingHook",
        110 => "WSAUnhookBlockingHook",
        111 => "WSAGetLastError",
        112 => "WSASetLastError",
        113 => "WSACancelBlockingCall",
        114 => "WSAIsBlocking",
        115 => "WSAStartup",
        116 => "WSACleanup",
        151 => "__WSAFDIsSet",
        1107 => "WSARecvEx",
        _ => return None,
    })
}

/// Number of dwords the guest pushes for each stdcall import.
pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "WSACleanup"
        | "WSAGetLastError"
        | "WSAIsBlocking"
        | "WSACancelBlockingCall"
        | "WSAUnhookBlockingHook" => 0,
        "WSASetLastError"
        | "closesocket"
        | "gethostbyname"
        | "inet_addr"
        | "inet_ntoa"
        | "htonl"
        | "ntohl"
        | "htons"
        | "ntohs"
        | "getprotobyname"
        | "getprotobynumber"
        | "WSACancelAsyncRequest"
        | "WSASetBlockingHook" => 1,
        "freeaddrinfo" | "FreeAddrInfoW" => 1,
        "getaddrinfo" | "GetAddrInfoW" => 4,
        "WSASocketW" | "WSASocketA" => 6,
        "WSASend" | "WSARecv" => 7,
        "listen" | "shutdown" | "getservbyname" | "getservbyport" | "WSAStartup"
        | "gethostname" | "__WSAFDIsSet" => 2,
        "socket" | "connect" | "bind" | "accept" | "ioctlsocket" | "gethostbyaddr"
        | "getpeername" | "getsockname" => 3,
        "send" | "recv" | "WSARecvEx" | "WSAAsyncSelect" => 4,
        "select" | "setsockopt" | "getsockopt" | "WSAAsyncGetHostByName" => 5,
        "sendto" | "recvfrom" => 6,
        "WSAAsyncGetHostByAddr" => 7,
        _ => return super::ws2::arg_count(name),
    })
}

pub fn dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &ImportName,
    args: &[u32],
) -> Option<ApiOutcome> {
    let ImportName::ByName(name) = name else {
        return None;
    };
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    // A name lookup waits for the name servers: asked here, without the
    // process's lock (#90), and the call below finds the answer kept.
    if let Some(host) = looked_up(memory, name, args) {
        crate::win32::slow::blocking(ctx, || {
            resolve_host(&host);
        });
    }
    if name == "select" {
        return Some(select_waiting(ctx, memory, args, count));
    }
    if super::ws2::arg_count(name).is_some() {
        return super::ws2::dispatch(ctx, memory, name, args);
    }
    if WAITING_CALLS.contains(&name.as_str()) {
        return Some(waiting_call(ctx, memory, name, args, count));
    }
    if name == "connect" {
        let outcome = dispatch_once(ctx, memory, name, args, count)?;
        return Some(connect_waiting(ctx, memory, args, count, outcome));
    }
    let outcome = dispatch_once(ctx, memory, name, args, count);
    (name == "closesocket").then(|| crate::win32::handle_values::closed(ctx, args[0])); // (its value, #1466)
    outcome
}

/// How long a blocking socket's connect waits at most.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

/// A blocking socket's connect: started (`connect`) without waiting where
/// the platform can, then waited for here, a millisecond at a time without
/// the process's lock, so the program's other threads go on meanwhile
/// (#90).
fn connect_waiting(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], count: usize, outcome: ApiOutcome) -> ApiOutcome {
    let waits = ctx.shared.borrow().ext.get::<WinSockState>().sockets.get(&args[0]).is_some_and(|entry| !entry.nonblocking && entry.connecting);
    if !waits {
        return outcome;
    }
    let started = Instant::now();
    loop {
        {
            let mut shared = ctx.shared.borrow_mut();
            let Some(entry) = shared.ext.get_mut::<WinSockState>().sockets.get_mut(&args[0]) else {
                return fail(shared.ext.get_mut::<WinSockState>(), WSAENOTSOCK, count);
            };
            if !still_connecting(entry) {
                let error = entry.error;
                if error != 0 {
                    return fail(shared.ext.get_mut::<WinSockState>(), error, count);
                }
                post_async(&mut shared, args[0], FD_CONNECT);
                post_async(&mut shared, args[0], FD_WRITE);
                return ok(shared.ext.get_mut::<WinSockState>(), 0, count);
            }
            if started.elapsed() >= CONNECT_TIMEOUT {
                entry.connecting = false;
                entry.error = WSAETIMEDOUT;
                return fail(shared.ext.get_mut::<WinSockState>(), WSAETIMEDOUT, count);
            }
        }
        if memory.stopping() {
            return fail(&mut ctx.shared.borrow_mut().ext.get_mut::<WinSockState>(), WSAEINTR, count);
        }
        if crate::win32::sync::run_ready_threads(ctx, memory) {
            continue;
        }
        crate::win32::slow::blocking(ctx, || std::thread::sleep(Duration::from_millis(1)));
    }
}

/// Calls that wait on a blocking socket (for data, or a connection).
const WAITING_CALLS: [&str; 5] = ["recv", "recvfrom", "accept", "WSARecv", "WSARecvEx"];

/// The system's socket under a guest socket waits (`on` false) or not.
fn set_system_nonblocking(entry: &SocketEntry, on: bool) {
    let _ = match &entry.kind {
        GuestSocket::TcpListener { listener, .. } => listener.set_nonblocking(on),
        GuestSocket::TcpStream(stream) => stream.set_nonblocking(on),
        GuestSocket::Udp(socket) => socket.set_nonblocking(on),
        GuestSocket::Unbound { .. } => Ok(()),
    };
}

/// A call that may wait (`WAITING_CALLS`): tried without waiting in the
/// system, and while a blocking socket has nothing yet, tried again after
/// a sleep without the process's lock, so the program's other threads
/// (and the desktop) go on meanwhile. SO_RCVTIMEO ends the wait with
/// WSAETIMEDOUT, as on Windows.
fn waiting_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], count: usize) -> ApiOutcome {
    let started = Instant::now();
    loop {
        let (blocking, timeout) = match ctx.shared.borrow().ext.get::<WinSockState>().sockets.get(&args[0]) {
            Some(entry) => {
                set_system_nonblocking(entry, true);
                (!entry.nonblocking, entry.receive_timeout)
            }
            None => (false, None),
        };
        let outcome = dispatch_once(ctx, memory, &name.to_string(), args, count).unwrap_or_else(|| ApiOutcome::new(SOCKET_ERROR, count));
        let shared = ctx.shared.borrow();
        if let Some(entry) = shared.ext.get::<WinSockState>().sockets.get(&args[0]) {
            set_system_nonblocking(entry, entry.nonblocking);
        }
        let would_block = outcome.value == SOCKET_ERROR && shared.ext.get::<WinSockState>().last_error == WSAEWOULDBLOCK;
        drop(shared);
        if !(blocking && would_block) {
            return outcome;
        }
        // SO_RCVTIMEO is for receiving: accept waits for ever, as on
        // Windows.
        if name != "accept" && timeout.is_some_and(|timeout| started.elapsed() >= timeout) {
            return fail(&mut ctx.shared.borrow_mut().ext.get_mut::<WinSockState>(), WSAETIMEDOUT, count);
        }
        if memory.stopping() {
            return fail(&mut ctx.shared.borrow_mut().ext.get_mut::<WinSockState>(), WSAEINTR, count);
        }
        if crate::win32::sync::run_ready_threads(ctx, memory) {
            continue;
        }
        crate::kernel::lock::unlocked(|| std::thread::sleep(Duration::from_millis(1)));
    }
}

fn dispatch_once(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &String, args: &[u32], count: usize) -> Option<ApiOutcome> {
    // One borrow for the whole call: helpers receive `&mut SharedState` so no
    // nested `RefCell::borrow_mut` can panic.
    let mut shared = ctx.shared.borrow_mut();
    if shared.ext.get_mut::<WinSockState>().program.is_empty() {
        shared.ext.get_mut::<WinSockState>().program = program_identity(ctx, &shared);
    }

    let outcome = match name.as_str() {
        "WSAStartup" => {
            // A version (low byte major, high byte minor) of 1.1 is Windows
            // 95's Winsock; one of 2 or more gets 2.2 at most, as Windows
            // does. The error comes back as the value, not SOCKET_ERROR.
            let requested = (args[0] & 0xffff) as u16;
            let (major, minor) = (requested & 0xff, requested >> 8);
            if major == 0 {
                let _ = write_wsadata(memory, args[1], 0, 0x0101);
                shared.ext.get_mut::<WinSockState>().last_error = WSAVERNOTSUPPORTED;
                ApiOutcome::new(WSAVERNOTSUPPORTED, count)
            } else {
                let (version, high) = if major >= 2 {
                    (if (major, minor) >= (2, 2) { 0x0202 } else { requested }, 0x0202)
                } else {
                    (0x0101, 0x0101)
                };
                shared.ext.get_mut::<WinSockState>().started = true;
                shared.ext.get_mut::<WinSockState>().version = version;
                let _ = write_wsadata(memory, args[1], version, high);
                ok(shared.ext.get_mut::<WinSockState>(), 0, count)
            }
        }
        "WSACleanup" => {
            if !shared.ext.get_mut::<WinSockState>().started {
                fail(shared.ext.get_mut::<WinSockState>(), WSANOTINITIALISED, count)
            } else {
                shared.ext.get_mut::<WinSockState>().started = false;
                shared.ext.get_mut::<WinSockState>().sockets.clear();
                ok(shared.ext.get_mut::<WinSockState>(), 0, count)
            }
        }
        "WSAGetLastError" => ApiOutcome::new(shared.ext.get_mut::<WinSockState>().last_error, count),
        "WSASetLastError" => {
            shared.ext.get_mut::<WinSockState>().last_error = args[0];
            ApiOutcome::new(0, count)
        }
        "WSAIsBlocking" | "WSACancelBlockingCall" | "WSAUnhookBlockingHook" => {
            ApiOutcome::new(0, count)
        }
        "WSASetBlockingHook" => {
            // Return a non-null sentinel for the previous hook. The guest does
            // not actually run blocking hooks inside the VM.
            ApiOutcome::new(1, count)
        }
        "WSACancelAsyncRequest" => ApiOutcome::new(0, count),

        // WSASocketA/W(af, type, protocol, protocol info, group, flags): a
        // socket as `socket` makes; without WSA_FLAG_OVERLAPPED one no
        // completion port takes (#1251; `socket`'s are overlapped). The
        // inheritance flag does not matter here.
        "socket" | "WSASocketW" | "WSASocketA" => {
            if !shared.ext.get_mut::<WinSockState>().started {
                return Some(fail(shared.ext.get_mut::<WinSockState>(), WSANOTINITIALISED, count));
            }
            let (af, kind, protocol) = (args[0] as i32, args[1] as i32, args[2] as i32);
            if af != AF_INET as i32 {
                return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAEAFNOSUPPORT, count));
            }
            if kind != SOCK_STREAM && kind != SOCK_DGRAM {
                return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAEPROTONOSUPPORT, count));
            }
            if protocol != 0
                && !(kind == SOCK_STREAM && protocol == 6)
                && !(kind == SOCK_DGRAM && protocol == 17)
            {
                return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAEPROTONOSUPPORT, count));
            }
            // A socket is a handle too (#1383: a wait, SetHandleInformation),
            // numbered with the process's kernel handles (#1451).
            let Some(handle) = shared.pinned_stand_in("socket") else {
                return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAENOBUFS, count));
            };
            shared.ext.get_mut::<WinSockState>().insert(handle, GuestSocket::Unbound { af, kind, protocol }, false);
            if name != "socket" && args.get(5).copied().unwrap_or(WSA_FLAG_OVERLAPPED) & WSA_FLAG_OVERLAPPED == 0 {
                if let Some(entry) = shared.ext.get_mut::<WinSockState>().entry(handle) {
                    entry.synchronous = true;
                }
            }
            ok(shared.ext.get_mut::<WinSockState>(), handle, count)
        }
        "closesocket" => {
            if shared.ext.get_mut::<WinSockState>().sockets.contains_key(&args[0]) {
                post_async(&mut shared, args[0], FD_CLOSE);
                shared.ext.get_mut::<WinSockState>().sockets.remove(&args[0]);
                shared.stand_ins.remove(&args[0]);
                shared.pinned.remove(&args[0]);
                ok(shared.ext.get_mut::<WinSockState>(), 0, count)
            } else {
                fail(shared.ext.get_mut::<WinSockState>(), WSAENOTSOCK, count)
            }
        }
        "bind" => bind(&mut shared, memory, args, count),
        "listen" => {
            if !shared.ext.get_mut::<WinSockState>().sockets.contains_key(&args[0]) {
                return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAENOTSOCK, count));
            }
            let supported = matches!(
                shared.ext.get_mut::<WinSockState>().sockets[&args[0]].kind,
                GuestSocket::Unbound {
                    kind: SOCK_STREAM,
                    ..
                } | GuestSocket::TcpListener { .. }
            );
            if !supported {
                return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAEOPNOTSUPP, count));
            }
            // The firewall does not refuse listening (Windows' does not
            // either): it asks the user about a program with no rule, and
            // from now on decides each connection from another computer
            // before it is made.
            let local = shared.ext.get_mut::<WinSockState>().sockets[&args[0]].local_addr.unwrap_or(ANY);
            firewall::check_listen(&shared.ext.get_mut::<WinSockState>().program, Transport::Tcp, local);
            let filter = firewall::inbound_filter(&shared.ext.get_mut::<WinSockState>().program, Transport::Tcp, local);
            if let GuestSocket::TcpListener { listener, .. } = &shared.ext.get_mut::<WinSockState>().sockets[&args[0]].kind {
                guard_listener(listener, filter);
            }
            ok(shared.ext.get_mut::<WinSockState>(), 0, count)
        }
        "connect" => connect(&mut shared, memory, args, count),
        "accept" => accept(&mut shared, memory, args, count),
        "send" => send(&mut shared, memory, args, count),
        // WSASend/WSARecv(socket, WSABUF[], count, &bytes, flags (WSARecv:
        // &flags), overlapped, routine): `send` of the buffers together,
        // `recv` into the first, at once (no overlapped I/O).
        "WSASend" | "WSARecv" => {
            let x64 = memory.ptr_size() == 8;
            let stride = if x64 { 16 } else { 8 };
            let buffers: Vec<(u32, u32)> = (0..args[2].min(64))
                .map(|i| {
                    let at = args[1] + i * stride;
                    let length = memory.read_u32(at).unwrap_or(0);
                    let va = memory.read_ptr(at + if x64 { 8 } else { 4 }).unwrap_or(0) as u32;
                    (va, length)
                })
                .collect();
            let outcome = if name == "WSASend" {
                let mut bytes = Vec::new();
                for &(va, length) in &buffers {
                    bytes.extend(memory.read_bytes(va, length as usize).unwrap_or_default());
                }
                let temp = shared.heap.alloc(bytes.len().max(1) as u32).unwrap_or(0);
                let _ = memory.write_bytes(temp, &bytes);
                let outcome = send(&mut shared, memory, &[args[0], temp, bytes.len() as u32, args[4]], count);
                shared.heap.free(temp);
                outcome
            } else {
                let flags = if args[4] != 0 { memory.read_u32(args[4]).unwrap_or(0) } else { 0 };
                let (va, length) = buffers.first().copied().unwrap_or((0, 0));
                let outcome = recv(&mut shared, memory, &[args[0], va, length, flags], count);
                if args[4] != 0 {
                    let _ = memory.write_u32(args[4], 0);
                }
                outcome
            };
            if outcome.value == SOCKET_ERROR {
                return Some(ApiOutcome::new(SOCKET_ERROR, count));
            }
            if args[3] != 0 {
                let _ = memory.write_u32(args[3], outcome.value);
            }
            ApiOutcome::new(0, count)
        }
        "recv" | "WSARecvEx" => recv(&mut shared, memory, args, count),
        "getpeername" => peer_name(&mut shared, memory, args, count, true),
        "getsockname" => peer_name(&mut shared, memory, args, count, false),
        "sendto" => sendto(&mut shared, memory, args, count),
        "recvfrom" => recvfrom(&mut shared, memory, args, count),
        "shutdown" => {
            if !shared.ext.get_mut::<WinSockState>().sockets.contains_key(&args[0]) {
                return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAENOTSOCK, count));
            }
            let result = match &mut shared.ext.get_mut::<WinSockState>().sockets.get_mut(&args[0]).unwrap().kind {
                GuestSocket::TcpStream(stream) => match args[1] {
                    0 => stream.shutdown(std::net::Shutdown::Read),
                    1 => stream.shutdown(std::net::Shutdown::Write),
                    2 => stream.shutdown(std::net::Shutdown::Both),
                    _ => return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAEINVAL, count)),
                },
                _ => Err(io::Error::from(io::ErrorKind::NotConnected)),
            };
            match result {
                Ok(()) => ok(shared.ext.get_mut::<WinSockState>(), 0, count),
                Err(error) => io_failure(shared.ext.get_mut::<WinSockState>(), &error, count),
            }
        }
        "ioctlsocket" => ioctlsocket(&mut shared, memory, args, count),
        "setsockopt" => {
            let Some(entry) = shared.ext.get_mut::<WinSockState>().sockets.get_mut(&args[0]) else {
                return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAENOTSOCK, count));
            };
            // SO_RCVTIMEO (level SOL_SOCKET): milliseconds, 0 for ever.
            // Other options are taken and change nothing.
            if args[1] == 0xFFFF && args[2] == SO_RCVTIMEO && args[4] >= 4 {
                let ms = memory.read_u32(args[3]).unwrap_or(0);
                entry.receive_timeout = (ms != 0).then(|| Duration::from_millis(u64::from(ms)));
            }
            ok(shared.ext.get_mut::<WinSockState>(), 0, count)
        }
        "getsockopt" => {
            if !shared.ext.get_mut::<WinSockState>().sockets.contains_key(&args[0]) {
                return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAENOTSOCK, count));
            }
            // SO_ERROR (level SOL_SOCKET): why a non-blocking connect
            // failed; other options read as 0.
            let value = if args[1] == 0xFFFF && args[2] == 0x1007 {
                let entry = shared.ext.get_mut::<WinSockState>().sockets.get_mut(&args[0]).unwrap();
                still_connecting(entry);
                std::mem::take(&mut entry.error)
            } else {
                0
            };
            if args[4] != 0 {
                let _ = memory.write_u32(args[3], value);
            }
            ok(shared.ext.get_mut::<WinSockState>(), 0, count)
        }
        // getaddrinfo(node, service, hints, &result), and its UTF-16 twin:
        // one ADDRINFO per IPv4 address; the error is the value.
        "getaddrinfo" | "GetAddrInfoW" => {
            let wide = name == "GetAddrInfoW";
            let text = |memory: &mut dyn GuestMemory, va: u32| -> String {
                if va == 0 {
                    String::new()
                } else if wide {
                    String::from_utf16_lossy(&crate::win32::unicode::read_wstr(memory, va))
                } else {
                    String::from_utf8_lossy(&read_cstr_limited(memory, va, 256)).into_owned()
                }
            };
            let (node, service) = (text(memory, args[0]), text(memory, args[1]));
            let hints = (args[2] != 0).then(|| (0..4).map(|i| memory.read_u32(args[2] + 4 * i).unwrap_or(0)).collect::<Vec<_>>());
            let (family, socktype, protocol) = hints.map_or((0, 0, 0), |h| (h[1], h[2], h[3]));
            let Some(port) = addrinfo_port(&service) else {
                return Some(ApiOutcome::new(WSATYPE_NOT_FOUND, count));
            };
            if family != 0 && family != AF_INET as u32 {
                return Some(ApiOutcome::new(WSAHOST_NOT_FOUND, count));
            }
            let looked = if node.is_empty() { Ok(vec![Ipv4Addr::LOCALHOST]) } else { lookup_host(&node) };
            if std::env::var_os("OTW_TRACE_NET").is_some() {
                eprintln!("[net] {name} {node} {service}: {looked:?}");
            }
            // DNS over HTTPS required and not reached (#526): measured,
            // WSATRY_AGAIN, not "no such host".
            let Ok(addresses) = looked else {
                shared.ext.get_mut::<WinSockState>().last_error = WSATRY_AGAIN;
                return Some(ApiOutcome::new(WSATRY_AGAIN, count));
            };
            if addresses.is_empty() {
                shared.ext.get_mut::<WinSockState>().last_error = WSAHOST_NOT_FOUND;
                return Some(ApiOutcome::new(WSAHOST_NOT_FOUND, count));
            }
            let first = build_addrinfo(&mut shared, memory, &addresses, port, socktype, protocol);
            let _ = memory.write_ptr(args[3], u64::from(first));
            ApiOutcome::new(0, count)
        }
        "freeaddrinfo" | "FreeAddrInfoW" => {
            let size = memory.ptr_size();
            let mut info = args[0];
            for _ in 0..256 {
                if info == 0 {
                    break;
                }
                let next = memory.read_ptr(info + if size == 8 { 40 } else { 28 }).unwrap_or(0) as u32;
                shared.heap.free(info);
                info = next;
            }
            ApiOutcome::new(0, count)
        }
        "gethostbyname" => {
            let name = read_cstr_limited(memory, args[0], 256);
            let name = String::from_utf8_lossy(&name);
            if name.is_empty() {
                return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count));
            }
            let started = std::time::Instant::now();
            let addresses = resolve_host(&name);
            if std::env::var_os("OTW_TRACE_NET").is_some() {
                eprintln!("[net] gethostbyname {name}: {addresses:?} in {:.0?}", started.elapsed());
            }
            match build_hostent(&mut shared, memory, &name, &addresses) {
                Some(va) => ok(shared.ext.get_mut::<WinSockState>(), va, count),
                None => {
                    shared.ext.get_mut::<WinSockState>().last_error = WSAHOST_NOT_FOUND;
                    ApiOutcome::new(0, count)
                }
            }
        }
        "gethostbyaddr" => {
            let bytes = if args[1] == 4 && args[2] == AF_INET as u32 {
                memory.read_bytes(args[0], 4)
            } else {
                None
            };
            let Some(bytes) = bytes else {
                return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAEINVAL, count));
            };
            let address = Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]);
            let name = address.to_string();
            match build_hostent(&mut shared, memory, &name, &[address]) {
                Some(va) => ok(shared.ext.get_mut::<WinSockState>(), va, count),
                None => {
                    shared.ext.get_mut::<WinSockState>().last_error = WSAHOST_NOT_FOUND;
                    ApiOutcome::new(0, count)
                }
            }
        }
        "gethostname" => {
            // The computer's DNS host name (Settings' Network page).
            let name = crate::win32::netcfg::host_name();
            let capacity = args[1] as usize;
            if args[0] == 0 || capacity <= name.len() {
                return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count));
            }
            let bytes = name.as_bytes();
            let length = bytes.len();
            if memory
                .write_bytes(args[0], &bytes[..length])
                .and_then(|()| memory.write_bytes(args[0].wrapping_add(length as u32), b"\0"))
                .is_none()
            {
                return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count));
            }
            ok(shared.ext.get_mut::<WinSockState>(), 0, count)
        }
        "getprotobyname" => {
            let name = read_cstr_limited(memory, args[0], 32);
            let text = String::from_utf8_lossy(&name);
            match protocol_number(&name) {
                Some(number) => match write_protoent(&mut shared, memory, &text, number) {
                    Some(va) => ok(shared.ext.get_mut::<WinSockState>(), va, count),
                    None => fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count),
                },
                None => host_not_found(&mut shared, count),
            }
        }
        "getprotobynumber" => {
            let number = args[0] as u16;
            let name = protocol_name(number).unwrap_or("");
            if name.is_empty() {
                host_not_found(&mut shared, count)
            } else {
                match write_protoent(&mut shared, memory, name, number) {
                    Some(va) => ok(shared.ext.get_mut::<WinSockState>(), va, count),
                    None => fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count),
                }
            }
        }
        "getservbyname" => {
            let name = read_cstr_limited(memory, args[0], 32);
            let protocol = read_cstr_limited(memory, args[1], 16);
            let text = String::from_utf8_lossy(&name);
            match service_port(&name, &protocol) {
                Some((port, proto)) => {
                    match write_servent(&mut shared, memory, &text, port, proto) {
                        Some(va) => ok(shared.ext.get_mut::<WinSockState>(), va, count),
                        None => fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count),
                    }
                }
                None => host_not_found(&mut shared, count),
            }
        }
        "getservbyport" => {
            let port = (args[0] as u16).swap_bytes();
            let protocol = read_cstr_limited(memory, args[1], 16);
            match service_name(port, &protocol) {
                Some((name, proto)) => {
                    match write_servent(&mut shared, memory, name, port, proto) {
                        Some(va) => ok(shared.ext.get_mut::<WinSockState>(), va, count),
                        None => fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count),
                    }
                }
                None => host_not_found(&mut shared, count),
            }
        }
        "inet_addr" => {
            let text = read_cstr_limited(memory, args[0], 16);
            match parse_ipv4(&text) {
                // An in_addr: the octets in network order in memory.
                Some(address) => ok(
                    shared.ext.get_mut::<WinSockState>(),
                    u32::from_le_bytes(address.octets()),
                    count,
                ),
                None => ok(shared.ext.get_mut::<WinSockState>(), INVALID_SOCKET, count),
            }
        }
        "inet_ntoa" => {
            let address = Ipv4Addr::from(args[0].to_le_bytes());
            let text = address.to_string();
            let buffer = if shared.ext.get::<WinSockState>().inet_buffer == 0 {
                let va = shared.bump_alloc(16);
                shared.ext.get_mut::<WinSockState>().inet_buffer = va;
                va
            } else {
                shared.ext.get::<WinSockState>().inet_buffer
            };
            match memory.write_bytes(buffer, format!("{text}\0").as_bytes()) {
                Some(()) => ok(shared.ext.get_mut::<WinSockState>(), buffer, count),
                None => fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count),
            }
        }
        "htonl" | "ntohl" => ApiOutcome::new(args[0].swap_bytes(), count),
        "htons" | "ntohs" => {
            ApiOutcome::new(((args[0] & 0xffff) as u16).swap_bytes() as u32, count)
        }
        "WSAAsyncSelect" => {
            let Some(entry) = shared.ext.get_mut::<WinSockState>().entry(args[0]) else {
                return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAENOTSOCK, count));
            };
            entry.async_hwnd = if args[3] == 0 { 0 } else { args[1] };
            entry.async_msg = args[2];
            entry.async_events = args[3];
            ok(shared.ext.get_mut::<WinSockState>(), 0, count)
        }
        "WSAAsyncGetHostByName" => {
            let name = read_cstr_limited(memory, args[2], 256);
            let name = String::from_utf8_lossy(&name).into_owned();
            let addresses = resolve_host(&name);
            match write_hostent_into_buffer(memory, args[3], args[4] as usize, &name, &addresses) {
                Some(()) => {
                    post_async_message(&mut shared, args[0], args[1], 1, 0);
                    ok(shared.ext.get_mut::<WinSockState>(), 1, count)
                }
                None => host_not_found(&mut shared, count),
            }
        }
        "WSAAsyncGetHostByAddr" => {
            let bytes = if args[3] == 4 && args[4] == AF_INET as u32 {
                memory.read_bytes(args[2], 4)
            } else {
                None
            };
            match bytes {
                Some(bytes) if bytes.len() == 4 => {
                    let address = Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]);
                    let name = address.to_string();
                    match write_hostent_into_buffer(
                        memory,
                        args[5],
                        args[6] as usize,
                        &name,
                        &[address],
                    ) {
                        Some(()) => {
                            post_async_message(&mut shared, args[0], args[1], 1, 0);
                            ok(shared.ext.get_mut::<WinSockState>(), 1, count)
                        }
                        None => host_not_found(&mut shared, count),
                    }
                }
                _ => fail(shared.ext.get_mut::<WinSockState>(), WSAEINVAL, count),
            }
        }
        "__WSAFDIsSet" => {
            let set = read_fd_set(memory, args[1]).unwrap_or_default();
            ApiOutcome::new(u32::from(set.contains(&args[0])), count)
        }
        _ => return None,
    };
    Some(outcome)
}

fn read_cstr_limited(memory: &mut dyn GuestMemory, va: u32, max: usize) -> Vec<u8> {
    if va == 0 {
        return Vec::new();
    }
    let bytes = memory.read_bytes(va, max).unwrap_or_default();
    match bytes.iter().position(|byte| *byte == 0) {
        Some(index) => bytes[..index].to_vec(),
        None => bytes,
    }
}

fn write_wsadata(memory: &mut dyn GuestMemory, va: u32, version: u16, high: u16) -> Option<()> {
    if va == 0 {
        return None;
    }
    // WSADATA: wVersion, wHighVersion, szDescription[257],
    // szSystemStatus[129], iMaxSockets, iMaxUdpDg, lpVendorInfo (at 396,
    // aligned): 400 bytes. Writing more overruns callers' stack buffers.
    let mut data = vec![0u8; 400];
    data[0..2].copy_from_slice(&version.to_le_bytes());
    data[2..4].copy_from_slice(&high.to_le_bytes());
    put_cstr(&mut data[4..261], b"WinSock 1.1");
    put_cstr(&mut data[261..390], b"Running");
    data[390..392].copy_from_slice(&256u16.to_le_bytes());
    data[392..394].copy_from_slice(&8192u16.to_le_bytes());
    memory.write_bytes(va, &data)
}

fn put_cstr(target: &mut [u8], text: &[u8]) {
    let length = text.len().min(target.len().saturating_sub(1));
    target[..length].copy_from_slice(&text[..length]);
}

fn host_not_found(shared: &mut SharedState, count: usize) -> ApiOutcome {
    shared.ext.get_mut::<WinSockState>().last_error = WSAHOST_NOT_FOUND;
    ApiOutcome::new(0, count)
}

fn post_async_message(shared: &mut SharedState, hwnd: u32, message: u32, wparam: u32, error: u32) {
    if hwnd == 0 {
        return;
    }
    shared.gui.posted.push_back(GuestMessage {
        hwnd,
        message,
        wparam,
        // Low word: result size, high word: error code.
        lparam: error << 16,
    });
}

fn protocol_number(name: &[u8]) -> Option<u16> {
    let name = std::str::from_utf8(name).ok()?;
    Some(match name.to_ascii_lowercase().as_str() {
        "ip" => 0,
        "icmp" => 1,
        "tcp" => 6,
        "udp" => 17,
        "ipv6" => 41,
        _ => return None,
    })
}

fn protocol_name(number: u16) -> Option<&'static str> {
    Some(match number {
        0 => "ip",
        1 => "icmp",
        6 => "tcp",
        17 => "udp",
        41 => "ipv6",
        _ => return None,
    })
}

fn service_port(name: &[u8], protocol: &[u8]) -> Option<(u16, &'static str)> {
    let name = std::str::from_utf8(name).ok()?.to_ascii_lowercase();
    let protocol = std::str::from_utf8(protocol).ok()?.to_ascii_lowercase();
    let (port, canonical) = match name.as_str() {
        "http" | "www" => (80, "tcp"),
        "https" => (443, "tcp"),
        "ftp" => (21, "tcp"),
        "telnet" => (23, "tcp"),
        "smtp" => (25, "tcp"),
        "domain" => (53, "udp"),
        "gopher" => (70, "tcp"),
        "pop3" => (110, "tcp"),
        "nntp" => (119, "tcp"),
        _ => return None,
    };
    if !protocol.is_empty() && protocol != canonical {
        return None;
    }
    Some((port, canonical))
}

pub(crate) fn service_name(port: u16, protocol: &[u8]) -> Option<(&'static str, &'static str)> {
    let protocol = std::str::from_utf8(protocol).ok()?.to_ascii_lowercase();
    let (name, canonical) = match port {
        21 => ("ftp", "tcp"),
        23 => ("telnet", "tcp"),
        25 => ("smtp", "tcp"),
        53 => ("domain", "udp"),
        70 => ("gopher", "tcp"),
        80 => ("http", "tcp"),
        110 => ("pop3", "tcp"),
        119 => ("nntp", "tcp"),
        443 => ("https", "tcp"),
        _ => return None,
    };
    if !protocol.is_empty() && protocol != canonical {
        return None;
    }
    Some((name, canonical))
}

fn write_protoent(
    shared: &mut SharedState,
    memory: &mut dyn GuestMemory,
    name: &str,
    number: u16,
) -> Option<u32> {
    let size = memory.ptr_size();
    let name_va = shared.bump_alloc((name.len() + 1) as u32);
    let aliases_va = shared.bump_alloc(size);
    let entry_va = shared.bump_alloc(3 * size);
    memory.write_bytes(name_va, format!("{name}\0").as_bytes())?;
    memory.write_ptr(aliases_va, 0)?;
    memory.write_ptr(entry_va, name_va as u64)?;
    memory.write_ptr(entry_va.wrapping_add(size), aliases_va as u64)?;
    memory.write_bytes(entry_va.wrapping_add(2 * size), &number.to_le_bytes())?;
    Some(entry_va)
}

fn write_servent(
    shared: &mut SharedState,
    memory: &mut dyn GuestMemory,
    name: &str,
    port: u16,
    protocol: &str,
) -> Option<u32> {
    let size = memory.ptr_size();
    let name_va = shared.bump_alloc((name.len() + 1) as u32);
    let aliases_va = shared.bump_alloc(size);
    let protocol_va = shared.bump_alloc((protocol.len() + 1) as u32);
    let entry_va = shared.bump_alloc(4 * size);
    memory.write_bytes(name_va, format!("{name}\0").as_bytes())?;
    memory.write_ptr(aliases_va, 0)?;
    memory.write_bytes(protocol_va, format!("{protocol}\0").as_bytes())?;
    memory.write_ptr(entry_va, name_va as u64)?;
    memory.write_ptr(entry_va.wrapping_add(size), aliases_va as u64)?;
    // s_port in network byte order; in a 64-bit process s_proto comes
    // before it.
    if size == 8 {
        memory.write_ptr(entry_va + 16, protocol_va as u64)?;
        memory.write_bytes(entry_va + 24, &port.to_be_bytes())?;
    } else {
        memory.write_bytes(entry_va.wrapping_add(8), &port.to_be_bytes())?;
        memory.write_u32(entry_va.wrapping_add(12), protocol_va)?;
    }
    Some(entry_va)
}

fn write_hostent_into_buffer(
    memory: &mut dyn GuestMemory,
    buffer: u32,
    capacity: usize,
    name: &str,
    addresses: &[Ipv4Addr],
) -> Option<()> {
    if buffer == 0 || addresses.is_empty() {
        return None;
    }
    let align4 = |value: usize| (value + 3) & !3;
    let name_off = 16;
    let aliases_off = align4(name_off + name.len() + 1);
    let address_list_off = aliases_off + 4;
    let address_data_off = address_list_off + (addresses.len() + 1) * 4;
    let total = address_data_off + addresses.len() * 4;
    if total > capacity {
        return None;
    }

    let hostent = buffer;
    memory.write_u32(hostent, buffer.wrapping_add(name_off as u32))?;
    memory.write_u32(
        hostent.wrapping_add(4),
        buffer.wrapping_add(aliases_off as u32),
    )?;
    memory.write_bytes(hostent.wrapping_add(8), &AF_INET.to_le_bytes())?;
    memory.write_bytes(hostent.wrapping_add(10), &4u16.to_le_bytes())?;
    memory.write_u32(
        hostent.wrapping_add(12),
        buffer.wrapping_add(address_list_off as u32),
    )?;

    memory.write_bytes(
        buffer.wrapping_add(name_off as u32),
        format!("{name}\0").as_bytes(),
    )?;
    memory.write_u32(buffer.wrapping_add(aliases_off as u32), 0)?;
    for (index, address) in addresses.iter().enumerate() {
        let entry_va = buffer.wrapping_add((address_data_off + index * 4) as u32);
        memory.write_bytes(entry_va, &address.octets())?;
        memory.write_u32(
            buffer.wrapping_add((address_list_off + index * 4) as u32),
            entry_va,
        )?;
    }
    memory.write_u32(
        buffer.wrapping_add((address_list_off + addresses.len() * 4) as u32),
        0,
    )?;
    Some(())
}

fn peer_name(
    shared: &mut SharedState,
    memory: &mut dyn GuestMemory,
    args: &[u32],
    count: usize,
    remote: bool,
) -> ApiOutcome {
    let Some(entry) = shared.ext.get_mut::<WinSockState>().entry(args[0]) else {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAENOTSOCK, count);
    };
    let address = if remote {
        entry.remote_addr
    } else {
        entry.local_addr
    };
    let Some(address) = address else {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAENOTCONN, count);
    };
    if args[1] != 0 {
        let _ = write_sockaddr(memory, args[1], address);
    }
    if args[2] != 0 {
        let _ = memory.write_u32(args[2], 16);
    }
    ok(shared.ext.get_mut::<WinSockState>(), 0, count)
}

fn read_sockaddr(memory: &mut dyn GuestMemory, va: u32) -> Option<SocketAddrV4> {
    let bytes = memory.read_bytes(va, 16)?;
    if u16::from_le_bytes([bytes[0], bytes[1]]) != AF_INET {
        return None;
    }
    let port = u16::from_be_bytes([bytes[2], bytes[3]]);
    let address = Ipv4Addr::new(bytes[4], bytes[5], bytes[6], bytes[7]);
    Some(SocketAddrV4::new(address, port))
}

fn write_sockaddr(
    memory: &mut dyn GuestMemory,
    va: u32,
    address: SocketAddrV4,
) -> Option<()> {
    let mut bytes = [0u8; 16];
    bytes[0..2].copy_from_slice(&AF_INET.to_le_bytes());
    bytes[2..4].copy_from_slice(&address.port().to_be_bytes());
    bytes[4..8].copy_from_slice(&address.ip().octets());
    memory.write_bytes(va, &bytes)
}

fn bind(
    shared: &mut SharedState,
    memory: &mut dyn GuestMemory,
    args: &[u32],
    count: usize,
) -> ApiOutcome {
    let Some(address) = read_sockaddr(memory, args[1]) else {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count);
    };
    if !shared.ext.get_mut::<WinSockState>().sockets.contains_key(&args[0]) {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAENOTSOCK, count);
    }
    let (af, kind, nonblocking) = match &shared.ext.get_mut::<WinSockState>().sockets[&args[0]] {
        SocketEntry {
            kind: GuestSocket::Unbound { af, kind, .. },
            nonblocking,
            ..
        } => (*af, *kind, *nonblocking),
        _ => return fail(shared.ext.get_mut::<WinSockState>(), WSAEINVAL, count),
    };
    if af != AF_INET as i32 {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAEAFNOSUPPORT, count);
    }
    // A datagram socket bound to a port of its own waits for others: the
    // firewall asks the user about a program with no rule (a stream socket
    // is asked about at listen). Binding is not refused, as on Windows;
    // datagrams the firewall blocks are dropped when they come.
    let listens = kind == SOCK_DGRAM && address.port() != 0;
    if listens {
        firewall::check_listen(&shared.ext.get_mut::<WinSockState>().program, Transport::Udp, address);
    }
    let bound = match kind {
        SOCK_STREAM => TcpListener::bind(address).map(|listener| {
            // Not listening yet: no connection from elsewhere is made.
            guard_listener(&listener, Arc::new(|_| false));
            GuestSocket::TcpListener { listener, pending: VecDeque::new() }
        }),
        SOCK_DGRAM => UdpSocket::bind(address).map(GuestSocket::Udp),
        _ => return fail(shared.ext.get_mut::<WinSockState>(), WSAEPROTONOSUPPORT, count),
    };
    match bound {
        Ok(kind) => {
            // The address the host gave (port 0 asks for any free port).
            let actual = match &kind {
                GuestSocket::TcpListener { listener, .. } => listener.local_addr().ok().and_then(ipv4),
                GuestSocket::Udp(socket) => socket.local_addr().ok().and_then(ipv4),
                _ => None,
            };
            let entry = shared.ext.get_mut::<WinSockState>().sockets.get_mut(&args[0]).unwrap();
            entry.kind = kind;
            entry.nonblocking = nonblocking;
            entry.local_addr = Some(actual.unwrap_or(address));
            entry.listens = listens;
            ok(shared.ext.get_mut::<WinSockState>(), 0, count)
        }
        Err(error) => io_failure(shared.ext.get_mut::<WinSockState>(), &error, count),
    }
}

fn connect(
    mut shared: &mut SharedState,
    memory: &mut dyn GuestMemory,
    args: &[u32],
    count: usize,
) -> ApiOutcome {
    let Some(address) = read_sockaddr(memory, args[1]) else {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count);
    };
    if !shared.ext.get_mut::<WinSockState>().sockets.contains_key(&args[0]) {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAENOTSOCK, count);
    }
    let entry = &shared.ext.get::<WinSockState>().sockets[&args[0]];
    let transport = match entry.kind {
        GuestSocket::Udp(_) | GuestSocket::Unbound { kind: SOCK_DGRAM, .. } => Transport::Udp,
        _ => Transport::Tcp,
    };
    if !firewall::check_outbound(&shared.ext.get::<WinSockState>().program, transport, entry.local_addr.unwrap_or(ANY), address) {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAEACCES, count);
    }
    let (af, kind, protocol, nonblocking) = match &shared.ext.get_mut::<WinSockState>().sockets[&args[0]].kind {
        GuestSocket::Unbound { af, kind, protocol } => (
            *af,
            *kind,
            *protocol,
            shared.ext.get_mut::<WinSockState>().sockets[&args[0]].nonblocking,
        ),
        GuestSocket::TcpStream(_) => return fail(shared.ext.get_mut::<WinSockState>(), WSAEISCONN, count),
        GuestSocket::Udp(socket) => {
            // A bound datagram socket gets a default peer.
            let result = socket.connect(address);
            return match result {
                Ok(()) => {
                    shared.ext.get_mut::<WinSockState>().sockets.get_mut(&args[0]).unwrap().remote_addr = Some(address);
                    ok(shared.ext.get_mut::<WinSockState>(), 0, count)
                }
                Err(error) => io_failure(shared.ext.get_mut::<WinSockState>(), &error, count),
            };
        }
        // A stream socket bound (WinINet binds to any address and port 0
        // first) but not accepting yet connects like a fresh one; the host
        // picks its local address.
        GuestSocket::TcpListener { pending, .. } if pending.is_empty() => {
            (AF_INET as i32, SOCK_STREAM, 0, shared.ext.get_mut::<WinSockState>().sockets[&args[0]].nonblocking)
        }
        GuestSocket::TcpListener { .. } => return fail(shared.ext.get_mut::<WinSockState>(), WSAEOPNOTSUPP, count),
    };
    if af != AF_INET as i32 {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAEAFNOSUPPORT, count);
    }
    if protocol != 0
        && !(kind == SOCK_STREAM && protocol == 6)
        && !(kind == SOCK_DGRAM && protocol == 17)
    {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAEPROTONOSUPPORT, count);
    }
    if std::env::var_os("OTW_TRACE_NET").is_some() {
        eprintln!("[net] connect socket {} to {address}", args[0]);
    }
    // A non-blocking connect returns at once (WSAEWOULDBLOCK), the socket
    // writable once connected: the process (all of whose threads wait for
    // its lock meanwhile) is not held up for the network's round trip.
    let mut connecting = false;
    let result = match kind {
        SOCK_STREAM => start_connect(address.into()).map(|(stream, pending)| {
            connecting = pending;
            let _ = stream.set_nonblocking(nonblocking);
            GuestSocket::TcpStream(stream)
        }),
        SOCK_DGRAM => UdpSocket::bind("0.0.0.0:0").and_then(|socket| {
            socket.connect(address)?;
            let _ = socket.set_nonblocking(nonblocking);
            Ok(GuestSocket::Udp(socket))
        }),
        _ => return fail(shared.ext.get_mut::<WinSockState>(), WSAEPROTONOSUPPORT, count),
    };
    match result {
        Ok(kind) => {
            let entry = shared.ext.get_mut::<WinSockState>().sockets.get_mut(&args[0]).unwrap();
            entry.local_addr = match &kind {
                GuestSocket::TcpStream(stream) => stream.local_addr().ok().and_then(ipv4),
                GuestSocket::Udp(socket) => socket.local_addr().ok().and_then(ipv4),
                _ => None,
            };
            entry.remote_addr = Some(address);
            entry.kind = kind;
            entry.connecting = connecting;
            entry.error = 0;
            if connecting {
                return fail(shared.ext.get_mut::<WinSockState>(), WSAEWOULDBLOCK, count);
            }
            post_async(&mut shared, args[0], FD_CONNECT);
            post_async(&mut shared, args[0], FD_WRITE);
            ok(shared.ext.get_mut::<WinSockState>(), 0, count)
        }
        Err(error) => io_failure(shared.ext.get_mut::<WinSockState>(), &error, count),
    }
}

fn accept(
    mut shared: &mut SharedState,
    memory: &mut dyn GuestMemory,
    args: &[u32],
    count: usize,
) -> ApiOutcome {
    if !shared.ext.get_mut::<WinSockState>().sockets.contains_key(&args[0]) {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAENOTSOCK, count);
    }
    let state = shared.ext.get_mut::<WinSockState>();
    let accepted = match &mut state.sockets.get_mut(&args[0]).unwrap().kind {
        GuestSocket::TcpListener { listener, pending } => {
            if let Some(accepted) = pending.pop_front() {
                Ok(accepted)
            } else {
                let _ = listener.set_nonblocking(true);
                accept_allowed(listener, &state.program)
            }
        }
        _ => return fail(shared.ext.get_mut::<WinSockState>(), WSAEOPNOTSUPP, count),
    };
    let (stream, address) = match accepted {
        Ok(value) => value,
        Err(error) => return io_failure(shared.ext.get_mut::<WinSockState>(), &error, count),
    };
    let nonblocking = shared.ext.get_mut::<WinSockState>().sockets[&args[0]].nonblocking;
    // The listener's overlapped I/O or not (`eof1191.c bind1247`, #1251).
    let synchronous = shared.ext.get_mut::<WinSockState>().sockets[&args[0]].synchronous;
    let listener_addr = match &shared.ext.get_mut::<WinSockState>().sockets[&args[0]].kind {
        GuestSocket::TcpListener { listener, .. } => listener.local_addr().ok().and_then(ipv4),
        _ => None,
    };
    let remote_addr = ipv4(address);
    let _ = stream.set_nonblocking(nonblocking);
    if args[1] != 0 {
        if let Some(address) = remote_addr {
            let _ = write_sockaddr(memory, args[1], address);
        }
        if args[2] != 0 {
            let _ = memory.write_u32(args[2], 16);
        }
    }
    post_async(&mut shared, args[0], FD_ACCEPT);
    let Some(handle) = shared.pinned_stand_in("socket") else {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAENOBUFS, count);
    };
    shared.ext.get_mut::<WinSockState>().insert(handle, GuestSocket::TcpStream(stream), nonblocking);
    let entry = shared.ext.get_mut::<WinSockState>().entry(handle).unwrap();
    entry.local_addr = listener_addr;
    entry.remote_addr = remote_addr;
    entry.synchronous = synchronous;
    ok(shared.ext.get_mut::<WinSockState>(), handle, count)
}

fn send(
    shared: &mut SharedState,
    memory: &mut dyn GuestMemory,
    args: &[u32],
    count: usize,
) -> ApiOutcome {
    let Some(entry) = shared.ext.get_mut::<WinSockState>().entry(args[0]) else {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAENOTSOCK, count);
    };
    if still_connecting(entry) {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAEWOULDBLOCK, count);
    }
    let Some(bytes) = memory.read_bytes(args[1], bounded_length(args[2])) else {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count);
    };
    if let (GuestSocket::Udp(_), Some(remote)) = (&entry.kind, entry.remote_addr) {
        let local = entry.local_addr.unwrap_or(ANY);
        if !firewall::check_outbound(&shared.ext.get_mut::<WinSockState>().program, Transport::Udp, local, remote) {
            return fail(shared.ext.get_mut::<WinSockState>(), WSAEACCES, count);
        }
    }
    let entry = shared.ext.get_mut::<WinSockState>().sockets.get_mut(&args[0]).unwrap();
    let result = match &mut entry.kind {
        GuestSocket::TcpStream(stream) => stream.write_all(&bytes).map(|()| bytes.len()),
        GuestSocket::Udp(socket) => socket.send(&bytes),
        _ => return fail(shared.ext.get_mut::<WinSockState>(), WSAENOTCONN, count),
    };
    match result {
        Ok(length) => {
            post_async(shared, args[0], FD_WRITE);
            ok(shared.ext.get_mut::<WinSockState>(), length as u32, count)
        }
        Err(error) => io_failure(shared.ext.get_mut::<WinSockState>(), &error, count),
    }
}

fn recv(
    shared: &mut SharedState,
    memory: &mut dyn GuestMemory,
    args: &[u32],
    count: usize,
) -> ApiOutcome {
    let state = shared.ext.get_mut::<WinSockState>();
    let Some(entry) = state.sockets.get_mut(&args[0]) else {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAENOTSOCK, count);
    };
    if still_connecting(entry) {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAEWOULDBLOCK, count);
    }
    let mut buffer = vec![0u8; bounded_length(args[2])];
    let peek = args[3] & 0x02 != 0; // MSG_PEEK
    let view = entry_view(entry);
    let result = match &mut entry.kind {
        GuestSocket::TcpStream(stream) => {
            if peek {
                stream.peek(&mut buffer)
            } else {
                stream.read(&mut buffer)
            }
        }
        GuestSocket::Udp(socket) => receive_allowed(socket, &view, &state.program, &mut buffer, peek).map(|(size, _)| size),
        _ => return fail(shared.ext.get_mut::<WinSockState>(), WSAENOTCONN, count),
    };
    match result {
        Ok(read) => {
            if memory.write_bytes(args[1], &buffer[..read]).is_none() {
                return fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count);
            }
            post_async(shared, args[0], FD_READ);
            ok(shared.ext.get_mut::<WinSockState>(), read as u32, count)
        }
        Err(error) => io_failure(shared.ext.get_mut::<WinSockState>(), &error, count),
    }
}

fn sendto(
    shared: &mut SharedState,
    memory: &mut dyn GuestMemory,
    args: &[u32],
    count: usize,
) -> ApiOutcome {
    let address = if args[4] == 0 {
        None
    } else {
        match read_sockaddr(memory, args[4]) {
            Some(address) => Some(address),
            None => return fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count),
        }
    };
    let bytes = match memory.read_bytes(args[1], bounded_length(args[2])) {
        Some(bytes) => bytes,
        None => return fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count),
    };
    if !shared.ext.get_mut::<WinSockState>().sockets.contains_key(&args[0]) {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAENOTSOCK, count);
    }
    let entry = &shared.ext.get::<WinSockState>().sockets[&args[0]];
    let datagram = matches!(entry.kind, GuestSocket::Udp(_) | GuestSocket::Unbound { kind: SOCK_DGRAM, .. });
    if let (true, Some(to)) = (datagram, address.or(entry.remote_addr)) {
        if !firewall::check_outbound(&shared.ext.get::<WinSockState>().program, Transport::Udp, entry.local_addr.unwrap_or(ANY), to) {
            return fail(shared.ext.get_mut::<WinSockState>(), WSAEACCES, count);
        }
    }
    let entry = shared.ext.get_mut::<WinSockState>().sockets.get_mut(&args[0]).unwrap();
    // A datagram socket sending before it is bound gets any local port,
    // as on Windows.
    if matches!(entry.kind, GuestSocket::Unbound { kind: SOCK_DGRAM, .. }) && address.is_some() {
        match UdpSocket::bind("0.0.0.0:0") {
            Ok(socket) => {
                let _ = socket.set_nonblocking(entry.nonblocking);
                entry.local_addr = socket.local_addr().ok().and_then(ipv4);
                entry.kind = GuestSocket::Udp(socket);
            }
            Err(error) => return io_failure(shared.ext.get_mut::<WinSockState>(), &error, count),
        }
    }
    if let (GuestSocket::Udp(_), Some(to)) = (&entry.kind, address) {
        entry.sent_to(to);
    }
    let result = match &mut entry.kind {
        GuestSocket::Udp(socket) => match address {
            Some(address) => socket.send_to(&bytes, address),
            None => socket.send(&bytes),
        },
        GuestSocket::TcpStream(stream) => stream.write_all(&bytes).map(|()| bytes.len()),
        _ => return fail(shared.ext.get_mut::<WinSockState>(), WSAEDESTADDRREQ, count),
    };
    match result {
        Ok(length) => ok(shared.ext.get_mut::<WinSockState>(), length as u32, count),
        Err(error) => io_failure(shared.ext.get_mut::<WinSockState>(), &error, count),
    }
}

fn recvfrom(
    shared: &mut SharedState,
    memory: &mut dyn GuestMemory,
    args: &[u32],
    count: usize,
) -> ApiOutcome {
    if !shared.ext.get_mut::<WinSockState>().sockets.contains_key(&args[0]) {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAENOTSOCK, count);
    }
    let mut buffer = vec![0u8; bounded_length(args[2])];
    let peek = args[3] & 0x02 != 0; // MSG_PEEK
    let state = shared.ext.get_mut::<WinSockState>();
    let entry = state.sockets.get_mut(&args[0]).unwrap();
    let view = entry_view(entry);
    let result = match &mut entry.kind {
        GuestSocket::Udp(socket) => receive_allowed(socket, &view, &state.program, &mut buffer, peek)
            .map(|(size, address)| (size, Some(address))),
        GuestSocket::TcpStream(stream) => stream.read(&mut buffer).map(|size| (size, None)),
        _ => return fail(shared.ext.get_mut::<WinSockState>(), WSAENOTCONN, count),
    };
    let (read, address) = match result {
        Ok(value) => value,
        Err(error) => return io_failure(shared.ext.get_mut::<WinSockState>(), &error, count),
    };
    if memory.write_bytes(args[1], &buffer[..read]).is_none() {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count);
    }
    if let Some(SocketAddr::V4(address)) = address {
        if args[4] != 0 && args[5] != 0 {
            let _ = write_sockaddr(memory, args[4], address);
            let _ = memory.write_u32(args[5], 16);
        }
    }
    ok(shared.ext.get_mut::<WinSockState>(), read as u32, count)
}

fn read_fd_set(memory: &mut dyn GuestMemory, va: u32) -> Option<Vec<u32>> {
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

fn write_fd_set(memory: &mut dyn GuestMemory, va: u32, sockets: &[u32]) -> Option<()> {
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

fn is_readable(entry: &mut SocketEntry, program: &str) -> bool {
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
struct PendingSelect {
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
    let program = state.program.clone();
    let writable = write.iter().any(|h| state.sockets.get_mut(h).is_some_and(|e| !matches!(e.kind, GuestSocket::Unbound { .. } | GuestSocket::TcpListener { .. }) && !still_connecting(e)));
    Some(writable || read.iter().any(|h| state.entry(*h).is_some_and(|e| !still_connecting(e) && is_readable(e, &program))))
}

/// `select`: sockets are polled; while none is ready and the timeout has
/// not passed, a thread that can come off the CPU does (the call is made
/// again when it next runs), so the program's other threads keep running.
fn select_waiting(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], count: usize) -> ApiOutcome {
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
        crate::kernel::lock::unlocked(|| std::thread::sleep(Duration::from_millis(2)));
    }
}

/// One look at the sockets of a `select`: the result when some are ready
/// or the time is up.
fn select_poll(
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
    for handle in read.iter().chain(&write).chain(&except) {
        if !shared.ext.get_mut::<WinSockState>().sockets.contains_key(handle) {
            return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAENOTSOCK, count));
        }
    }
    let mut ready_read = Vec::new();
    let state = shared.ext.get_mut::<WinSockState>();
    for handle in &read {
        if let Some(entry) = state.sockets.get_mut(handle) {
            if !still_connecting(entry) && is_readable(entry, &state.program) {
                ready_read.push(*handle);
            }
        }
    }
    let ready_write: Vec<u32> = write
        .iter()
        .copied()
        .filter(|handle| shared.ext.get_mut::<WinSockState>().sockets.get_mut(handle).is_some_and(|e| !matches!(e.kind, GuestSocket::Unbound { .. } | GuestSocket::TcpListener { .. }) && !still_connecting(e)))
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

fn ioctlsocket(
    shared: &mut SharedState,
    memory: &mut dyn GuestMemory,
    args: &[u32],
    count: usize,
) -> ApiOutcome {
    if !shared.ext.get_mut::<WinSockState>().sockets.contains_key(&args[0]) {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAENOTSOCK, count);
    }
    match args[1] {
        FIONBIO => {
            let enabled = memory.read_u32(args[2]).unwrap_or(0) != 0;
            let result = match &mut shared.ext.get_mut::<WinSockState>().sockets.get_mut(&args[0]).unwrap().kind {
                GuestSocket::TcpListener { listener, .. } => listener.set_nonblocking(enabled),
                GuestSocket::TcpStream(stream) => stream.set_nonblocking(enabled),
                GuestSocket::Udp(socket) => socket.set_nonblocking(enabled),
                GuestSocket::Unbound { .. } => Ok(()),
            };
            shared
                .ext
                .get_mut::<WinSockState>()
                .sockets
                .get_mut(&args[0])
                .unwrap()
                .nonblocking = enabled;
            match result {
                Ok(()) => ok(shared.ext.get_mut::<WinSockState>(), 0, count),
                Err(error) => io_failure(shared.ext.get_mut::<WinSockState>(), &error, count),
            }
        }
        FIONREAD => {
            let mut probe = [0u8; 4096];
            let available = match &mut shared.ext.get_mut::<WinSockState>().sockets.get_mut(&args[0]).unwrap().kind {
                GuestSocket::TcpStream(stream) => stream.peek(&mut probe).unwrap_or(0),
                GuestSocket::Udp(socket) => socket.peek(&mut probe).unwrap_or(0),
                _ => 0,
            };
            match memory.write_u32(args[2], available as u32) {
                Some(()) => ok(shared.ext.get_mut::<WinSockState>(), 0, count),
                None => fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count),
            }
        }
        _ => fail(shared.ext.get_mut::<WinSockState>(), WSAEINVAL, count),
    }
}

/// WSAGetLastError's value from now.
pub fn set_last_error(ctx: &ApiContext, code: u32) {
    ctx.shared.borrow_mut().ext.get_mut::<WinSockState>().last_error = code;
}

/// A socket of the program's, and its type.
pub fn socket(ctx: &ApiContext, handle: u32) -> Option<super::ws2::Socket> {
    let shared = ctx.shared.borrow();
    let entry = shared.ext.get::<WinSockState>().sockets.get(&handle)?;
    let kind = match &entry.kind {
        GuestSocket::Unbound { kind, .. } => *kind,
        GuestSocket::TcpListener { .. } | GuestSocket::TcpStream(_) => SOCK_STREAM,
        GuestSocket::Udp(_) => SOCK_DGRAM,
    };
    Some(super::ws2::Socket { kind })
}

/// ioctlsocket(socket, command, &value): 0, or the WinSock error.
pub fn ioctlsocket_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, command: u32, value: u32) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let outcome = ioctlsocket(&mut shared, memory, &[handle, command, value], 3);
    if outcome.value == SOCKET_ERROR { shared.ext.get_mut::<WinSockState>().last_error } else { 0 }
}

/// The machine's own IPv4 address (`netcfg`, which the core's network
/// settings ask too).
pub use crate::win32::netcfg::local_ipv4;

/// The host name a lookup call asks for (None: not a lookup, or none).
fn looked_up(memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<String> {
    let host = match name {
        "gethostbyname" => String::from_utf8_lossy(&read_cstr_limited(memory, args[0], 256)).into_owned(),
        "getaddrinfo" if args[0] != 0 => String::from_utf8_lossy(&read_cstr_limited(memory, args[0], 256)).into_owned(),
        "GetAddrInfoW" if args[0] != 0 => String::from_utf16_lossy(&crate::win32::unicode::read_wstr(memory, args[0])),
        "WSAAsyncGetHostByName" => String::from_utf8_lossy(&read_cstr_limited(memory, args[2], 256)).into_owned(),
        _ => return None,
    };
    (!host.is_empty()).then_some(host)
}

/// A name's addresses: the hosts file, the DNS cache, the name servers.
pub(crate) fn resolve_host(name: &str) -> Vec<Ipv4Addr> {
    crate::win32::netcfg::resolver::resolve(name)
}

/// `resolve_host`, a failure to ask the name servers told apart.
pub(crate) fn lookup_host(name: &str) -> Result<Vec<Ipv4Addr>, crate::win32::netcfg::resolver::ServerFailure> {
    crate::win32::netcfg::resolver::lookup(name)
}

/// A getaddrinfo service as a port: none, a number, or a service name.
fn addrinfo_port(service: &str) -> Option<u16> {
    if service.is_empty() {
        return Some(0);
    }
    service.parse().ok().or_else(|| service_port(service.as_bytes(), b"tcp").map(|(port, _)| port))
}

/// A chain of ADDRINFO, one for each address, each with its sockaddr_in
/// in the same block (ai_flags, family, socktype, protocol, addrlen,
/// canonname, addr, next: 32 bytes, 48 in a 64-bit process).
fn build_addrinfo(
    shared: &mut SharedState,
    memory: &mut dyn GuestMemory,
    addresses: &[Ipv4Addr],
    port: u16,
    socktype: u32,
    protocol: u32,
) -> u32 {
    let x64 = memory.ptr_size() == 8;
    let (info_size, addrlen_at, addr_at, next_at) = if x64 { (48, 16, 32, 40) } else { (32, 16, 24, 28) };
    let mut next = 0u32;
    for address in addresses.iter().rev() {
        let Some(block) = shared.heap.alloc(info_size + 16) else { break };
        let mut info = vec![0u8; (info_size + 16) as usize];
        info[4..8].copy_from_slice(&(AF_INET as u32).to_le_bytes());
        info[8..12].copy_from_slice(&socktype.to_le_bytes());
        info[12..16].copy_from_slice(&protocol.to_le_bytes());
        info[addrlen_at..addrlen_at + 4].copy_from_slice(&16u32.to_le_bytes());
        let sockaddr = block + info_size;
        info[addr_at..addr_at + 4].copy_from_slice(&sockaddr.to_le_bytes());
        info[next_at..next_at + 4].copy_from_slice(&next.to_le_bytes());
        let at = info_size as usize;
        info[at..at + 2].copy_from_slice(&(AF_INET as u16).to_le_bytes());
        info[at + 2..at + 4].copy_from_slice(&port.to_be_bytes());
        info[at + 4..at + 8].copy_from_slice(&address.octets());
        let _ = memory.write_bytes(block, &info);
        next = block;
    }
    next
}

fn build_hostent(
    shared: &mut SharedState,
    memory: &mut dyn GuestMemory,
    name: &str,
    addresses: &[Ipv4Addr],
) -> Option<u32> {
    if addresses.is_empty() {
        return None;
    }
    // hostent: name, aliases, address type and length, address list —
    // pointers of the process's size (the list after 8 bytes of padding in
    // a 64-bit one).
    let size = memory.ptr_size();
    let (name_va, list_va, address_va, hostent_va, aliases_va) = (
        shared.bump_alloc((name.len() + 1) as u32),
        shared.bump_alloc((addresses.len() as u32 + 1) * size),
        shared.bump_alloc((addresses.len() * 4) as u32),
        shared.bump_alloc(4 * size),
        shared.bump_alloc(size),
    );
    memory.write_bytes(name_va, format!("{name}\0").as_bytes())?;
    // No aliases: an empty list, never a null pointer (WinINet walks it).
    memory.write_ptr(aliases_va, 0)?;
    for (index, address) in addresses.iter().enumerate() {
        let entry = address_va.wrapping_add(index as u32 * 4);
        memory.write_bytes(entry, &address.octets())?;
        memory.write_ptr(list_va.wrapping_add(index as u32 * size), entry as u64)?;
    }
    memory.write_ptr(list_va.wrapping_add(addresses.len() as u32 * size), 0)?;
    memory.write_ptr(hostent_va, name_va as u64)?;
    memory.write_ptr(hostent_va + size, aliases_va as u64)?;
    memory.write_bytes(hostent_va + 2 * size, &AF_INET.to_le_bytes())?;
    memory.write_bytes(hostent_va + 2 * size + 2, &4u16.to_le_bytes())?;
    memory.write_ptr(hostent_va + if size == 8 { 24 } else { 12 }, list_va as u64)?;
    Some(hostent_va)
}

fn parse_ipv4(text: &[u8]) -> Option<Ipv4Addr> {
    let text = std::str::from_utf8(text).ok()?;
    let parts: Vec<&str> = text.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    let mut octets = [0u8; 4];
    for (index, part) in parts.iter().enumerate() {
        octets[index] = part.parse().ok()?;
    }
    Some(Ipv4Addr::from(octets))
}

fn bounded_length(length: u32) -> usize {
    (length as usize).min(16 * 1024 * 1024)
}

/// The network (#401): WinSock (WSOCK32, WS2_32), and the Windows 7+
/// functions `nt6` serves for WinINet, IP Helper, DNS, WinHTTP and URLMON,
/// registered with the core.
pub struct Network;

/// What `leaves` registers.
pub static DLL: Network = Network;

fn is_winsock(dll: &str) -> bool {
    dll.eq_ignore_ascii_case("wsock32.dll") || dll.eq_ignore_ascii_case("winsock.dll") || dll.eq_ignore_ascii_case("ws2_32.dll")
}

impl crate::win32::dlls::Dll for Network {
    fn name(&self) -> &'static str {
        "net"
    }

    fn order(&self) -> u8 {
        70
    }

    fn ordinal_arg_count(&self, dll: &str, ordinal: u16) -> crate::win32::dlls::Answer<usize> {
        ordinal_name(dll, ordinal).map(arg_count)
    }

    fn ordinal_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, ordinal: u16, args: &[u32]) -> crate::win32::dlls::Answer<ApiOutcome> {
        ordinal_name(dll, ordinal).map(|named| dispatch(ctx, memory, &ImportName::ByName(named.into()), args))
    }

    fn fallback32_arg_count(&self, dll: &str, name: &str) -> crate::win32::dlls::Answer<usize> {
        is_winsock(dll).then(|| arg_count(name))
    }

    fn fallback32_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32], _caller: u32) -> crate::win32::dlls::Answer<ApiOutcome> {
        is_winsock(dll).then(|| dispatch(ctx, memory, &ImportName::ByName(name.into()), args))
    }

    fn nt6_arg_count(&self, name: &str) -> Option<usize> {
        use crate::win32::nt6::{dhcpcsvc, inet, iphlp, net, urlmon, winhttp, winhttp_requests};
        inet::arg_count(name)
            .or_else(|| net::arg_count(name))
            .or_else(|| crate::win32::smb::wnet::arg_count(name))
            .or_else(|| iphlp::arg_count(name))
            .or_else(|| dhcpcsvc::arg_count(name))
            .or_else(|| winhttp::arg_count(name))
            .or_else(|| winhttp_requests::arg_count(name))
            .or_else(|| urlmon::arg_count(name))
    }

    fn nt6_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
        use crate::win32::nt6::{dhcpcsvc, inet, iphlp, net, urlmon, winhttp, winhttp_requests};
        inet::call(ctx, memory, name, a)
            .or_else(|| net::call(ctx, memory, name, a))
            .or_else(|| crate::win32::smb::wnet::call(ctx, memory, name, a))
            .or_else(|| iphlp::call(ctx, memory, name, a))
            .or_else(|| dhcpcsvc::call(ctx, memory, name, a))
            .or_else(|| winhttp::call(ctx, memory, name, a))
            .or_else(|| winhttp_requests::call(ctx, memory, name, a))
            .or_else(|| urlmon::call(ctx, memory, name, a))
    }

    fn bind_to_port(&self, ctx: &ApiContext, handle: u32, port_exists: bool) -> Option<Result<(), u32>> {
        // A socket binds to a completion port, as on Windows (#1247); it
        // has no overlapped I/O to post there. One made without overlapped
        // I/O and one bound already are ERROR_INVALID_PARAMETER whatever
        // the port; then a port that is none ERROR_INVALID_HANDLE
        // (`eof1191.c bind1247`, #1251).
        let mut shared = ctx.shared.borrow_mut();
        let entry = shared.ext.get_mut::<WinSockState>().entry(handle)?;
        Some(if entry.synchronous || entry.port_bound {
            Err(87)
        } else if !port_exists {
            Err(6)
        } else {
            entry.port_bound = true;
            Ok(())
        })
    }

    fn nt6_for_32_bit(&self, name: &str) -> bool {
        // WinINet's, and IP Helper, DNS, DHCP's client and WinHTTP's
        // proxy functions: they write their results in the process's
        // layout (`GuestMemory::ptr_size`).
        use crate::win32::nt6::{dhcpcsvc, inet, iphlp, net, winhttp, winhttp_requests};
        inet::FUNCTIONS.contains(&name)
            || net::arg_count(name).is_some()
            || crate::win32::smb::wnet::arg_count(name).is_some()
            || iphlp::arg_count(name).is_some()
            || dhcpcsvc::arg_count(name).is_some()
            || winhttp::arg_count(name).is_some()
            || winhttp_requests::arg_count(name).is_some()
    }

    fn redirector(&self) -> Option<&'static dyn crate::win32::netfs::Redirector> {
        // Network shares (#479).
        Some(&crate::win32::smb::redirector::REDIRECTOR)
    }

    fn doh_transport(&self) -> Option<&'static dyn crate::win32::netcfg::doh::Transport> {
        // DNS over HTTPS (#526).
        Some(&crate::win32::inet::doh::TRANSPORT)
    }

    fn wait_ready(&self, shared: &mut SharedState, thread: u32) -> Option<bool> {
        select_ready(shared, thread)
    }

    fn dialog_command(&self, ctx: &ApiContext, _memory: &mut dyn GuestMemory, dialog: u32, id: u32, code: u32) -> bool {
        // InternetErrorDlg's credential dialog (#1005).
        crate::win32::nt6::inet::dialog_command(ctx, dialog, id, code)
    }

    fn reset_for_process(&self, shared: &mut SharedState) {
        shared.ext.reset::<WinSockState>();
        shared.ext.reset::<crate::win32::nt6::net::AddrWaits>();
        shared.ext.reset::<crate::win32::nt6::winhttp_requests::Handles>();
    }

    fn entry_points(&self, entries: &mut Vec<(String, String)>) {
        // The callback thread of WinHTTP's asynchronous handles (#527).
        entries.push(("KERNEL32.dll".to_owned(), crate::win32::nt6::winhttp_requests::CALLBACK_THREAD.to_owned()));
    }
}

#[cfg(test)]
mod ports_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use std::{net::TcpListener, thread};

    use super::*;

    #[test]
    fn a_name_is_looked_up_without_the_lock() {
        // gethostbyname waited for the name servers with the lock held:
        // Firefox's threads waited up to 400 ms behind it (#90). (From
        // the core's `slow`, whose test it was until WinSock left the
        // core, #405.)
        let ctx = ApiContext::default();
        const PATH: u32 = 0x1000;
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        memory.write_bytes(PATH, b"192.0.2.7\0");
        let (_hold, _scope) = crate::win32::slow::testing::enter(&ctx, "gethostbyname");
        let hostent = dispatch(&ctx, &mut memory, &ImportName::ByName("gethostbyname".into()), &[PATH]).unwrap().value;
        assert_eq!(crate::win32::slow::take_released(), [true]);
        assert_ne!(hostent, 0);
        // hostent: name, aliases, type 2 (AF_INET) and length 4, list.
        assert_eq!(memory.read_u32(hostent + 8), Some(0x0004_0002));
        let list = memory.read_u32(hostent + 12).unwrap();
        let first = memory.read_u32(list).unwrap();
        assert_eq!(memory.read_bytes(first, 4).unwrap(), [192, 0, 2, 7]);
        // Not a lookup: nothing done without the lock.
        dispatch(&ctx, &mut memory, &ImportName::ByName("WSAGetLastError".into()), &[]);
        assert!(crate::win32::slow::take_released().is_empty());
    }

    /// A socket binds to a completion port, to a new one too, and not to
    /// what is no port, as `eof1191.c bind1247` saw on Windows (#1247):
    /// the core refuses the handles no one owns, and asks this leaf.
    #[test]
    fn a_socket_binds_to_a_completion_port_as_on_windows() {
        use crate::win32::nt6::testing::{call32, x86};
        const WINDOWS: &str = include_str!("../../../otw-win32-core/src/win32/testdata/eof1191-bind-windows.txt");
        let windows = |what: &str| {
            let line = WINDOWS.lines().filter_map(|line| line.strip_prefix("bind  ")).find(|line| line.get(..44).map(str::trim_end) == Some(what)).unwrap();
            line[44..].trim().to_string()
        };
        let (ctx, mut m) = x86();
        assert_eq!(call32(&ctx, &mut m, "ws2_32.dll", "WSAStartup", &[0x0202, 0x500]), 0);
        let port = call32(&ctx, &mut m, "KERNEL32.dll", "CreateIoCompletionPort", &[u32::MAX, 0, 0, 1]) as u32;
        let event = call32(&ctx, &mut m, "KERNEL32.dll", "CreateEventA", &[0, 1, 0, 0]) as u32;
        let mut bind = |what: &str, kind: u32, to: u32| {
            let s = call32(&ctx, &mut m, "ws2_32.dll", "socket", &[2, kind, 0]) as u32;
            assert_ne!(s, INVALID_SOCKET);
            let got = call32(&ctx, &mut m, "KERNEL32.dll", "CreateIoCompletionPort", &[s, to, 0x1238, 0]) as u32;
            let ours = match got {
                0 => format!("err {}", ctx.shared.borrow().last_error),
                _ if to == 0 => "ok, a new port".into(),
                _ if got == to => "ok, the port".into(),
                _ => "ok, another handle".into(),
            };
            assert_eq!(ours, windows(what), "{what}");
            call32(&ctx, &mut m, "ws2_32.dll", "closesocket", &[s]);
        };
        bind("a socket (socket())", 1, port);
        bind("a UDP socket (WSA_FLAG_OVERLAPPED)", 2, port);
        bind("a socket, to an event", 1, event);
        bind("a socket, no port", 1, 0);
    }

    #[test]
    fn the_network_reaches_it_through_the_dll_registry() {
        // WinSock and the network functions register with the core
        // (#401): WSOCK32 by name and by ordinal (served last, as before),
        // `nt6`'s WinINet, WinHTTP, IP Helper and URLMON functions for
        // 32-bit programs; the sockets in the leaf's state, gone with the
        // program.
        use crate::win32::nt6::testing::{call32, x86};
        let (ctx, mut m) = x86();
        assert_eq!(crate::win32::arg_count("WSOCK32.dll", &ImportName::Ordinal(115)), Some(2));
        assert_eq!(crate::win32::arg_count("ws2_32.dll", &ImportName::ByName("WSAGetLastError".into())), Some(0));
        assert_eq!(call32(&ctx, &mut m, "WSOCK32.dll", "WSAStartup", &[0x0101, 0x500]), 0);
        assert_ne!(call32(&ctx, &mut m, "WSOCK32.dll", "socket", &[2, 1, 0]) as u32, INVALID_SOCKET, "a socket's handle");
        assert_eq!(ctx.shared.borrow().ext.find::<WinSockState>().map(|state| state.sockets.len()), Some(1));
        ctx.shared.borrow_mut().reset_for_process();
        assert_eq!(ctx.shared.borrow().ext.find::<WinSockState>().map(|state| state.sockets.len()), Some(0));
        // A thread in no `select`: not the leaf's.
        assert_eq!(crate::win32::dlls::registry::wait_ready(&mut ctx.shared.borrow_mut(), 1), None);
        for name in ["InternetOpenW", "WinHttpGetIEProxyConfigForCurrentUser", "CoInternetSetFeatureEnabled"] {
            assert!(crate::win32::dlls::registry::nt6_arg_count(name).is_some(), "{name}");
        }
        assert!(crate::win32::dlls::registry::nt6_for_32_bit("InternetOpenW"));
        assert!(!crate::win32::dlls::registry::nt6_for_32_bit("GetTickCount"));
        // FEATURE_ZONE_ELEVATION, on the process: kept in the leaf's state.
        assert_eq!(call32(&ctx, &mut m, "urlmon.dll", "CoInternetSetFeatureEnabled", &[1, 2, 1]), 0);
        assert_eq!(call32(&ctx, &mut m, "urlmon.dll", "CoInternetIsFeatureEnabled", &[1, 2]), 0);
    }

    #[derive(Default)]
    pub(super) struct TestMemory(HashMap<u32, u8>);

    impl GuestMemory for TestMemory {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some(
                (0..len)
                    .map(|offset| {
                        self.0
                            .get(&va.wrapping_add(offset as u32))
                            .copied()
                            .unwrap_or(0)
                    })
                    .collect(),
            )
        }

        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (offset, byte) in bytes.iter().enumerate() {
                self.0.insert(va.wrapping_add(offset as u32), *byte);
            }
            Some(())
        }

        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
    }

    pub(super) fn invoke(ctx: &ApiContext, memory: &mut TestMemory, name: &str, args: &[u32]) -> ApiOutcome {
        dispatch(ctx, memory, &ImportName::ByName(name.to_owned()), args)
            .expect("winsock import should be handled")
    }

    fn call(name: &str, args: &[u32], memory: &mut TestMemory) -> (ApiOutcome, u32) {
        let ctx = ApiContext::default();
        let outcome = dispatch(&ctx, memory, &ImportName::ByName(name.to_owned()), args)
            .expect("winsock import should be handled");
        let error = ctx.shared.borrow().ext.get::<WinSockState>().last_error;
        (outcome, error)
    }

    fn cstr(memory: &mut TestMemory, va: u32) -> String {
        let bytes = read_cstr_limited(memory, va, 64);
        String::from_utf8(bytes).expect("guest string must be ASCII")
    }

    /// Whether the host environment permits outbound loopback sockets (macOS
    /// Seatbelt with network access disabled denies `connect`/`send_to` with
    /// `PermissionDenied` even on `127.0.0.1`, which would leave blocking
    /// `accept` tests waiting forever).
    pub(super) fn outbound_sockets_permitted() -> bool {
        let Ok(listener) = TcpListener::bind("127.0.0.1:0") else {
            return false;
        };
        let Ok(addr) = listener.local_addr() else {
            return false;
        };
        !matches!(std::net::TcpStream::connect(addr), Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied)
    }

    #[test]
    fn getaddrinfo_gives_ipv4_addresses() {
        let ctx = ApiContext::default();
        let mut memory = TestMemory::default();
        let _ = memory.write_bytes(0x1000, b"127.0.0.1\0");
        let _ = memory.write_bytes(0x1100, b"https\0");
        // hints: flags, AF_INET, SOCK_STREAM, IPPROTO_TCP.
        for (i, value) in [0u32, 2, 1, 6].into_iter().enumerate() {
            let _ = memory.write_u32(0x1200 + 4 * i as u32, value);
        }
        let outcome = dispatch(&ctx, &mut memory, &ImportName::ByName("getaddrinfo".into()), &[0x1000, 0x1100, 0x1200, 0x1300]).unwrap();
        assert_eq!(outcome.value, 0);
        let info = memory.read_u32(0x1300).unwrap();
        assert_ne!(info, 0);
        assert_eq!(memory.read_u32(info + 4), Some(2)); // AF_INET
        assert_eq!(memory.read_u32(info + 8), Some(1)); // SOCK_STREAM
        assert_eq!(memory.read_u32(info + 16), Some(16)); // ai_addrlen
        assert_eq!(memory.read_u32(info + 28), Some(0)); // the only one
        let addr = memory.read_u32(info + 24).unwrap();
        assert_eq!(memory.read_bytes(addr, 8), Some(vec![2, 0, 1, 187, 127, 0, 0, 1]));
        let freed = dispatch(&ctx, &mut memory, &ImportName::ByName("freeaddrinfo".into()), &[info]).unwrap();
        assert_eq!(freed.value, 0);
        // Sockets as Rust's std makes them.
        dispatch(&ctx, &mut memory, &ImportName::ByName("WSAStartup".into()), &[0x0202, 0x1400]).unwrap();
        let socket = dispatch(&ctx, &mut memory, &ImportName::ByName("WSASocketW".into()), &[2, 1, 0, 0, 0, 0x81]).unwrap();
        assert!(ctx.shared.borrow().ext.get::<WinSockState>().sockets.contains_key(&socket.value));
        // An unknown service.
        let _ = memory.write_bytes(0x1100, b"no-such-service\0");
        let outcome = dispatch(&ctx, &mut memory, &ImportName::ByName("getaddrinfo".into()), &[0x1000, 0x1100, 0x1200, 0x1300]).unwrap();
        assert_eq!(outcome.value, WSATYPE_NOT_FOUND);
    }

    #[test]
    fn select_without_sockets_fails_at_once() {
        // (nfds, read, write, except, timeout): no sets, then empty ones,
        // with a timeout of a minute or none.
        let mut memory = TestMemory::default();
        memory.write_u32(0x1000, 0).unwrap();
        memory.write_u32(0x1100, 0).unwrap();
        memory.write_u32(0x1200, 60).unwrap();
        for args in [[0, 0, 0, 0, 0x1200], [0, 0x1000, 0, 0x1100, 0x1200], [0, 0x1000, 0x1100, 0, 0]] {
            let (outcome, error) = call("select", &args, &mut memory);
            assert_eq!((outcome.value, error), (SOCKET_ERROR, WSAEINVAL), "{args:x?}");
        }
    }

    #[test]
    fn startup_writes_wsadata_and_byteswap_helpers_work() {
        let mut memory = TestMemory::default();
        let (outcome, error) = call("WSAStartup", &[0x0101, 0x1000], &mut memory);
        assert_eq!(outcome.value, 0);
        assert_eq!(error, 0);
        assert_eq!(memory.read_bytes(0x1000, 2), Some(vec![1, 1]));
        assert_eq!(memory.read_bytes(0x1002, 2), Some(vec![1, 1]));

        // Winsock 2 asked for (as Rust's std asks): 2.2.
        let (outcome, _) = call("WSAStartup", &[0x0202, 0x1000], &mut memory);
        assert_eq!(outcome.value, 0);
        assert_eq!(memory.read_bytes(0x1000, 4), Some(vec![2, 2, 2, 2]));
        let (outcome, _) = call("WSAStartup", &[0x0303, 0x1000], &mut memory);
        assert_eq!(outcome.value, 0);
        assert_eq!(memory.read_bytes(0x1000, 2), Some(vec![2, 2]));
        let (outcome, _) = call("WSAStartup", &[0, 0x1000], &mut memory);
        assert_eq!(outcome.value, WSAVERNOTSUPPORTED);

        let (outcome, _) = call("htonl", &[0x0102_0304], &mut memory);
        assert_eq!(outcome.value, 0x0403_0201);
        let (outcome, _) = call("htons", &[0x0102], &mut memory);
        assert_eq!(outcome.value, 0x0201);
    }

    #[test]
    fn wsasend_and_wsarecv_move_buffers() {
        if !outbound_sockets_permitted() {
            return;
        }
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 16];
            let mut got = 0;
            while got < 8 {
                got += stream.read(&mut buffer[got..]).unwrap();
            }
            stream.write_all(&buffer[..got]).unwrap();
        });
        let ctx = ApiContext::default();
        let mut memory = TestMemory::default();
        invoke(&ctx, &mut memory, "WSAStartup", &[0x0202, 0x1000]);
        let address = [2, 0, (port >> 8) as u8, port as u8, 127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0];
        memory.write_bytes(0x2000, &address);
        let socket = invoke(&ctx, &mut memory, "WSASocketW", &[2, 1, 0, 0, 0, 0x81]).value;
        assert_eq!(invoke(&ctx, &mut memory, "connect", &[socket, 0x2000, 16]).value, 0);
        // Two WSABUFs (32-bit layout: length, pointer).
        memory.write_bytes(0x3000, b"pingpong");
        for (at, value) in [(0x4000, 4), (0x4004, 0x3000), (0x4008, 4), (0x400C, 0x3004)] {
            memory.write_u32(at, value);
        }
        assert_eq!(invoke(&ctx, &mut memory, "WSASend", &[socket, 0x4000, 2, 0x4100, 0, 0, 0]).value, 0);
        assert_eq!(memory.read_u32(0x4100), Some(8));
        memory.write_u32(0x4200, 16);
        memory.write_u32(0x4204, 0x5000);
        let mut got = Vec::new();
        while got.len() < 8 {
            assert_eq!(invoke(&ctx, &mut memory, "WSARecv", &[socket, 0x4200, 1, 0x4300, 0x4304, 0, 0]).value, 0);
            let n = memory.read_u32(0x4300).unwrap() as usize;
            assert!(n > 0);
            got.extend(memory.read_bytes(0x5000, n).unwrap());
        }
        assert_eq!(got, b"pingpong");
        server.join().unwrap();
    }

    #[test]
    fn loopback_connect_send_recv_round_trip() {
        if !outbound_sockets_permitted() {
            return;
        }
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 16];
            let length = stream.read(&mut buffer).unwrap();
            stream.write_all(&buffer[..length]).unwrap();
        });

        let ctx = ApiContext::default();
        let mut memory = TestMemory::default();
        assert_eq!(
            invoke(&ctx, &mut memory, "WSAStartup", &[0x0101, 0x1000]).value,
            0
        );

        // sockaddr_in for 127.0.0.1:<port>
        memory.write_bytes(
            0x2000,
            &[
                2,
                0,
                (port >> 8) as u8,
                port as u8,
                127,
                0,
                0,
                1,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        );
        let socket = invoke(&ctx, &mut memory, "socket", &[2, 1, 0]).value;
        assert_ne!(socket, INVALID_SOCKET);
        assert_eq!(
            invoke(&ctx, &mut memory, "connect", &[socket, 0x2000, 16]).value,
            0
        );
        memory.write_bytes(0x3000, b"ping");
        assert_eq!(
            invoke(&ctx, &mut memory, "send", &[socket, 0x3000, 4, 0]).value,
            4
        );
        assert_eq!(
            invoke(&ctx, &mut memory, "recv", &[socket, 0x4000, 16, 0]).value,
            4
        );
        assert_eq!(memory.read_bytes(0x4000, 4), Some(b"ping".to_vec()));

        assert_eq!(
            invoke(&ctx, &mut memory, "getpeername", &[socket, 0x5000, 0x5010]).value,
            0
        );
        let length = memory.read_u32(0x5010).unwrap();
        assert_eq!(length, 16);
        assert_eq!(memory.read_bytes(0x5004, 4), Some(vec![127, 0, 0, 1]));
        assert_eq!(
            invoke(&ctx, &mut memory, "getsockname", &[socket, 0x5100, 0x5110]).value,
            0
        );
        assert_eq!(memory.read_u32(0x5110), Some(16));

        assert_eq!(invoke(&ctx, &mut memory, "closesocket", &[socket]).value, 0);
        server.join().unwrap();
    }

    #[test]
    fn protocol_and_service_lookups_return_guest_structures() {
        let ctx = ApiContext::default();
        let mut memory = TestMemory::default();
        memory.write_bytes(0x1000, b"tcp\0");
        memory.write_bytes(0x1010, b"http\0");
        memory.write_bytes(0x1020, b"tcp\0");

        let protoent = invoke(&ctx, &mut memory, "getprotobyname", &[0x1000]).value;
        assert_ne!(protoent, 0);
        let name = memory.read_u32(protoent).unwrap();
        assert_eq!(cstr(&mut memory, name), "tcp");
        assert_eq!(
            memory.read_bytes(protoent.wrapping_add(8), 2),
            Some(6u16.to_le_bytes().to_vec())
        );

        let servent = invoke(&ctx, &mut memory, "getservbyname", &[0x1010, 0x1020]).value;
        assert_ne!(servent, 0);
        let name = memory.read_u32(servent).unwrap();
        assert_eq!(cstr(&mut memory, name), "http");
        assert_eq!(
            memory.read_bytes(servent.wrapping_add(8), 2),
            Some(80u16.to_be_bytes().to_vec())
        );
        let protocol = memory.read_u32(servent.wrapping_add(12)).unwrap();
        assert_eq!(cstr(&mut memory, protocol), "tcp");
    }

    #[test]
    fn async_select_posts_connect_and_write_notifications() {
        if !outbound_sockets_permitted() {
            return;
        }
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (_stream, _) = listener.accept().unwrap();
            crate::kernel::lock::unlocked(|| std::thread::sleep(Duration::from_millis(20)));
        });

        let ctx = ApiContext::default();
        let mut memory = TestMemory::default();
        invoke(&ctx, &mut memory, "WSAStartup", &[0x0101, 0x1000]);
        memory.write_bytes(
            0x2000,
            &[
                2,
                0,
                (port >> 8) as u8,
                port as u8,
                127,
                0,
                0,
                1,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        );
        let socket = invoke(&ctx, &mut memory, "socket", &[2, 1, 0]).value;
        assert_eq!(
            invoke(
                &ctx,
                &mut memory,
                "WSAAsyncSelect",
                &[socket, 0x3000, 0x0400, FD_CONNECT as u32 | FD_WRITE as u32],
            )
            .value,
            0
        );
        assert_eq!(
            invoke(&ctx, &mut memory, "connect", &[socket, 0x2000, 16]).value,
            0
        );

        let messages: Vec<_> = ctx.shared.borrow().gui.posted.iter().copied().collect();
        assert!(messages.iter().any(|message| {
            message.message == 0x0400
                && message.wparam == socket
                && message.lparam & 0xffff == FD_CONNECT as u32
        }));
        assert!(messages.iter().any(|message| {
            message.message == 0x0400
                && message.wparam == socket
                && message.lparam & 0xffff == FD_WRITE as u32
        }));
        server.join().unwrap();
    }

    #[test]
    fn async_get_host_by_name_fills_the_guest_buffer() {
        let ctx = ApiContext::default();
        let mut memory = TestMemory::default();
        memory.write_bytes(0x1000, b"127.0.0.1\0");

        assert_eq!(
            invoke(
                &ctx,
                &mut memory,
                "WSAAsyncGetHostByName",
                &[0x3000, 0x0400, 0x1000, 0x4000, 256],
            )
            .value,
            1
        );
        assert_eq!(ctx.shared.borrow().gui.posted.len(), 1);

        let name = memory.read_u32(0x4000).unwrap();
        assert_eq!(cstr(&mut memory, name), "127.0.0.1");
        assert_eq!(
            memory.read_bytes(0x4000 + 10, 2),
            Some(4u16.to_le_bytes().to_vec())
        );
        let list = memory.read_u32(0x4000 + 12).unwrap();
        let address = memory.read_u32(list).unwrap();
        assert_eq!(memory.read_bytes(address, 4), Some(vec![127, 0, 0, 1]));
    }

    #[test]
    fn uninitialised_calls_report_expected_error() {
        let mut memory = TestMemory::default();
        let (outcome, error) = call("socket", &[2, 1, 0], &mut memory);
        assert_eq!(outcome.value, SOCKET_ERROR);
        assert_eq!(error, WSANOTINITIALISED);
    }

    /// A sockaddr_in at `va`.
    pub(super) fn put_sockaddr(memory: &mut TestMemory, va: u32, address: &str) {
        let address: SocketAddrV4 = address.parse().unwrap();
        let mut bytes = vec![2, 0];
        bytes.extend(address.port().to_be_bytes());
        bytes.extend(address.ip().octets());
        bytes.extend([0; 8]);
        memory.write_bytes(va, &bytes);
    }

    pub(super) fn started() -> (ApiContext, TestMemory) {
        let ctx = ApiContext::default();
        let mut memory = TestMemory::default();
        assert_eq!(invoke(&ctx, &mut memory, "WSAStartup", &[0x0101, 0x1000]).value, 0);
        (ctx, memory)
    }

    pub(super) fn last_error(ctx: &ApiContext) -> u32 {
        ctx.shared.borrow().ext.get::<WinSockState>().last_error
    }

    fn rule(program: Option<&str>, direction: firewall::Direction, action: firewall::Action) -> firewall::Rule {
        let mut rule = firewall::Rule::for_program("{T}", "test", program.unwrap_or(""), direction, action);
        rule.program = program.map(String::from);
        rule
    }

    fn with_rules(rules: Vec<firewall::Rule>) {
        firewall::set_test_policy(Some(firewall::Policy { settings: firewall::Settings::default(), rules }));
    }

    #[test]
    fn the_firewall_refuses_blocked_connections_with_wsaeacces() {
        let mut blocked = rule(None, firewall::Direction::Out, firewall::Action::Block);
        blocked.remote_addresses = vec![firewall::Addresses::Subnet("192.0.2.0".parse().unwrap(), 24)];
        with_rules(vec![blocked]);
        let (ctx, mut memory) = started();
        put_sockaddr(&mut memory, 0x2000, "192.0.2.1:80");
        let socket = invoke(&ctx, &mut memory, "socket", &[2, 1, 0]).value;
        assert_eq!(invoke(&ctx, &mut memory, "connect", &[socket, 0x2000, 16]).value, SOCKET_ERROR);
        assert_eq!(last_error(&ctx), WSAEACCES);
        // Datagrams there are refused too, by sendto and by connect + send.
        let udp = invoke(&ctx, &mut memory, "socket", &[2, 2, 0]).value;
        memory.write_bytes(0x3000, b"ping");
        assert_eq!(invoke(&ctx, &mut memory, "sendto", &[udp, 0x3000, 4, 0, 0x2000, 16]).value, SOCKET_ERROR);
        assert_eq!(last_error(&ctx), WSAEACCES);
        assert_eq!(invoke(&ctx, &mut memory, "connect", &[udp, 0x2000, 16]).value, SOCKET_ERROR);
        assert_eq!(last_error(&ctx), WSAEACCES);
        // Loopback is never stopped.
        if outbound_sockets_permitted() {
            let local = UdpSocket::bind("127.0.0.1:0").unwrap();
            put_sockaddr(&mut memory, 0x2100, &local.local_addr().unwrap().to_string());
            assert_eq!(invoke(&ctx, &mut memory, "sendto", &[udp, 0x3000, 4, 0, 0x2100, 16]).value, 4);
        }
        firewall::set_test_policy(None);
    }

    #[test]
    fn rules_are_about_the_running_program() {
        with_rules(vec![rule(Some("C:\\Games\\Cheat.exe"), firewall::Direction::Out, firewall::Action::Block)]);
        let (ctx, mut memory) = started();
        ctx.shared.borrow_mut().program_path = b"C:\\GAMES\\CHEAT.EXE".to_vec();
        put_sockaddr(&mut memory, 0x2000, "192.0.2.1:80");
        memory.write_bytes(0x3000, b"ping");
        let udp = invoke(&ctx, &mut memory, "socket", &[2, 2, 0]).value;
        assert_eq!(invoke(&ctx, &mut memory, "sendto", &[udp, 0x3000, 4, 0, 0x2000, 16]).value, SOCKET_ERROR);
        assert_eq!(last_error(&ctx), WSAEACCES);
        assert_eq!(ctx.shared.borrow().ext.get::<WinSockState>().program, "C:\\GAMES\\CHEAT.EXE");
        // Another program's datagram is let out (it may not arrive: TEST-NET).
        if outbound_sockets_permitted() {
            let (other, mut memory) = started();
            other.shared.borrow_mut().program_path = b"C:\\WINDOWS\\NOTEPAD.EXE".to_vec();
            put_sockaddr(&mut memory, 0x2000, "192.0.2.1:80");
            memory.write_bytes(0x3000, b"ping");
            let udp = invoke(&other, &mut memory, "socket", &[2, 2, 0]).value;
            invoke(&other, &mut memory, "sendto", &[udp, 0x3000, 4, 0, 0x2000, 16]);
            assert_ne!(last_error(&other), WSAEACCES);
        }
        firewall::set_test_policy(None);
    }

    #[test]
    fn blocked_programs_listen_but_nothing_gets_in() {
        // As on Windows: a program blocked by a rule (or by a port rule)
        // still listens (a server does not fail to start), and connections
        // and datagrams from other computers are dropped when they come.
        with_rules(vec![rule(None, firewall::Direction::In, firewall::Action::Block)]);
        let (ctx, mut memory) = started();
        put_sockaddr(&mut memory, 0x2000, "0.0.0.0:0");
        let tcp = invoke(&ctx, &mut memory, "socket", &[2, 1, 0]).value;
        assert_eq!(invoke(&ctx, &mut memory, "bind", &[tcp, 0x2000, 16]).value, 0);
        assert_eq!(invoke(&ctx, &mut memory, "listen", &[tcp, 5]).value, 0);
        let port = UdpSocket::bind("0.0.0.0:0").unwrap().local_addr().unwrap().port();
        put_sockaddr(&mut memory, 0x2100, &format!("0.0.0.0:{port}"));
        let udp = invoke(&ctx, &mut memory, "socket", &[2, 2, 0]).value;
        assert_eq!(invoke(&ctx, &mut memory, "bind", &[udp, 0x2100, 16]).value, 0);
        let from = SocketAddr::V4("10.0.0.9:9".parse().unwrap());
        assert!(!connection_allowed("C:\\APP.EXE", None, from));
        let filter = firewall::inbound_filter("C:\\APP.EXE", Transport::Tcp, "0.0.0.0:80".parse().unwrap());
        assert!(!filter(from));
        // On loopback only, listening is fine.
        put_sockaddr(&mut memory, 0x2200, "127.0.0.1:0");
        let local = invoke(&ctx, &mut memory, "socket", &[2, 1, 0]).value;
        assert_eq!(invoke(&ctx, &mut memory, "bind", &[local, 0x2200, 16]).value, 0);
        assert_eq!(invoke(&ctx, &mut memory, "listen", &[local, 5]).value, 0);
        firewall::set_test_policy(None);
    }

    #[test]
    fn programs_with_no_rule_listen_and_loopback_connections_get_through() {
        if !outbound_sockets_permitted() {
            return;
        }
        with_rules(Vec::new());
        let (ctx, mut memory) = started();
        put_sockaddr(&mut memory, 0x2000, "0.0.0.0:0");
        let tcp = invoke(&ctx, &mut memory, "socket", &[2, 1, 0]).value;
        assert_eq!(invoke(&ctx, &mut memory, "bind", &[tcp, 0x2000, 16]).value, 0);
        assert_eq!(invoke(&ctx, &mut memory, "listen", &[tcp, 5]).value, 0);
        let port = ctx.shared.borrow().ext.get::<WinSockState>().sockets[&tcp].local_addr.unwrap().port();
        let client = thread::spawn(move || std::net::TcpStream::connect(("127.0.0.1", port)).unwrap());
        let stream = client.join().unwrap();
        let mut accepted = SOCKET_ERROR;
        for _ in 0..200 {
            accepted = invoke(&ctx, &mut memory, "accept", &[tcp, 0, 0]).value;
            if accepted != SOCKET_ERROR {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert_ne!(accepted, SOCKET_ERROR, "a connection from this computer is accepted");
        drop(stream);
        firewall::set_test_policy(None);
    }

    #[test]
    fn datagrams_from_other_computers_get_in_only_as_replies_or_by_rule() {
        let program = "C:\\APP.EXE";
        let filter = Filter {
            local: "0.0.0.0:5000".parse().unwrap(),
            remote: None,
            peers: vec!["8.8.8.8:53".parse().unwrap()],
            listening: true,
        };
        let from = |text: &str| SocketAddr::V4(text.parse().unwrap());
        with_rules(Vec::new());
        assert!(datagram_allowed(program, &filter, from("8.8.8.8:53")), "a reply");
        assert!(datagram_allowed(program, &filter, from("127.0.0.1:9")), "loopback");
        assert!(datagram_allowed(program, &filter, from("0.0.0.0:0")), "the platform's unknown peer");
        assert!(!datagram_allowed(program, &filter, from("8.8.8.8:54")));
        assert!(!datagram_allowed(program, &Filter { listening: false, ..filter }, from("10.0.0.9:9")));
        let filter = Filter { local: "0.0.0.0:5000".parse().unwrap(), remote: Some("1.1.1.1:53".parse().unwrap()), peers: Vec::new(), listening: false };
        assert!(datagram_allowed(program, &filter, from("1.1.1.1:53")), "the connected peer");
        with_rules(vec![rule(Some(program), firewall::Direction::In, firewall::Action::Allow)]);
        assert!(datagram_allowed(program, &filter, from("10.0.0.9:9")));
        assert!(connection_allowed(program, None, from("10.0.0.9:9")));
        with_rules(vec![rule(Some(program), firewall::Direction::In, firewall::Action::Block)]);
        assert!(!connection_allowed(program, None, from("10.0.0.9:9")));
        assert!(connection_allowed(program, None, from("127.0.0.1:9")));
        firewall::set_test_policy(None);
    }

    #[test]
    fn blocking_accept_and_recv_wait_for_the_other_end() {
        if !outbound_sockets_permitted() {
            return;
        }
        // A blocking accept waited for nothing before: it failed at once
        // with WSAEWOULDBLOCK. Now both wait (off the process's lock).
        let (ctx, mut memory) = started();
        put_sockaddr(&mut memory, 0x2000, "127.0.0.1:0");
        let server = invoke(&ctx, &mut memory, "socket", &[2, 1, 0]).value;
        assert_eq!(invoke(&ctx, &mut memory, "bind", &[server, 0x2000, 16]).value, 0);
        assert_eq!(invoke(&ctx, &mut memory, "listen", &[server, 5]).value, 0);
        let port = ctx.shared.borrow().ext.get::<WinSockState>().sockets[&server].local_addr.unwrap().port();
        let client = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            thread::sleep(Duration::from_millis(100));
            stream.write_all(b"late").unwrap();
            stream
        });
        let accepted = invoke(&ctx, &mut memory, "accept", &[server, 0, 0]).value;
        assert_ne!(accepted, SOCKET_ERROR, "error {}", last_error(&ctx));
        assert_eq!(invoke(&ctx, &mut memory, "recv", &[accepted, 0x3000, 16, 0]).value, 4);
        assert_eq!(memory.read_bytes(0x3000, 4).unwrap(), b"late");
        drop(client.join().unwrap());
        // A non-blocking socket still does not wait.
        memory.write_bytes(0x2100, &1u32.to_le_bytes());
        assert_eq!(invoke(&ctx, &mut memory, "ioctlsocket", &[server, FIONBIO, 0x2100]).value, 0);
        assert_eq!(invoke(&ctx, &mut memory, "accept", &[server, 0, 0]).value, SOCKET_ERROR);
        assert_eq!(last_error(&ctx), WSAEWOULDBLOCK);
    }

    #[test]
    fn a_receive_timeout_ends_the_wait_with_wsaetimedout() {
        let (ctx, mut memory) = started();
        put_sockaddr(&mut memory, 0x2000, "127.0.0.1:0");
        let udp = invoke(&ctx, &mut memory, "socket", &[2, 2, 0]).value;
        assert_eq!(invoke(&ctx, &mut memory, "bind", &[udp, 0x2000, 16]).value, 0);
        memory.write_bytes(0x2100, &150u32.to_le_bytes());
        assert_eq!(invoke(&ctx, &mut memory, "setsockopt", &[udp, 0xFFFF, SO_RCVTIMEO, 0x2100, 4]).value, 0);
        let start = Instant::now();
        assert_eq!(invoke(&ctx, &mut memory, "recvfrom", &[udp, 0x3000, 64, 0, 0, 0]).value, SOCKET_ERROR);
        assert_eq!(last_error(&ctx), WSAETIMEDOUT);
        assert!(start.elapsed() >= Duration::from_millis(150));
        // What comes within the time is received.
        if outbound_sockets_permitted() {
            let port = ctx.shared.borrow().ext.get::<WinSockState>().sockets[&udp].local_addr.unwrap().port();
            let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
            sender.send_to(b"ping", ("127.0.0.1", port)).unwrap();
            assert_eq!(invoke(&ctx, &mut memory, "recvfrom", &[udp, 0x3000, 64, 0, 0, 0]).value, 4);
        }
    }

    #[test]
    fn a_receive_timeout_does_not_end_accept() {
        if !outbound_sockets_permitted() {
            return;
        }
        // On Windows SO_RCVTIMEO is for receiving only: accept waits for
        // ever.
        let (ctx, mut memory) = started();
        put_sockaddr(&mut memory, 0x2000, "127.0.0.1:0");
        let server = invoke(&ctx, &mut memory, "socket", &[2, 1, 0]).value;
        assert_eq!(invoke(&ctx, &mut memory, "bind", &[server, 0x2000, 16]).value, 0);
        assert_eq!(invoke(&ctx, &mut memory, "listen", &[server, 5]).value, 0);
        memory.write_bytes(0x2100, &50u32.to_le_bytes());
        assert_eq!(invoke(&ctx, &mut memory, "setsockopt", &[server, 0xFFFF, SO_RCVTIMEO, 0x2100, 4]).value, 0);
        let port = ctx.shared.borrow().ext.get::<WinSockState>().sockets[&server].local_addr.unwrap().port();
        let client = thread::spawn(move || {
            thread::sleep(Duration::from_millis(200));
            std::net::TcpStream::connect(("127.0.0.1", port)).unwrap()
        });
        let accepted = invoke(&ctx, &mut memory, "accept", &[server, 0, 0]).value;
        assert_ne!(accepted, SOCKET_ERROR, "error {}", last_error(&ctx));
        drop(client.join().unwrap());
    }

    #[test]
    fn sockets_remember_where_they_sent() {
        let (ctx, mut memory) = started();
        let udp = invoke(&ctx, &mut memory, "socket", &[2, 2, 0]).value;
        let mut shared = ctx.shared.borrow_mut();
        let entry = shared.ext.get_mut::<WinSockState>().entry(udp).unwrap();
        for port in 0..40u16 {
            entry.sent_to(SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 1), port));
        }
        entry.sent_to(SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 1), 39));
        assert_eq!(entry.peers.len(), PEERS);
        let filter = entry_view(entry);
        assert!(filter.is_reply("10.0.0.1:39".parse().unwrap()));
        assert!(!filter.is_reply("10.0.0.1:0".parse().unwrap()), "the oldest are forgotten");
    }
}
