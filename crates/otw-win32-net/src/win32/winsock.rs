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
    win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt, GuestMessage, SharedState},
};
// (A 64-bit program's pointers above 4 GiB taken whole, #1979.)
use crate::win32::x64::{whole_arg, whole_arg_in};

mod names;
mod select;

use self::names::*;
pub(crate) use self::names::{lookup_handed, lookup_host, service_name, service_port, Looked};
use self::select::*;
pub use self::select::select_ready;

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
const WSAEMSGSIZE: u32 = 10040;
const WSAEPROTONOSUPPORT: u32 = 10043;
const WSAEOPNOTSUPP: u32 = 10045;
const WSAEAFNOSUPPORT: u32 = 10047;
const WSAEADDRINUSE: u32 = 10048;
const WSAEADDRNOTAVAIL: u32 = 10049;
const WSAENETDOWN: u32 = 10050;
const WSAENETUNREACH: u32 = 10051;
const WSAECONNABORTED: u32 = 10053;
const WSAECONNRESET: u32 = 10054;
const WSAENOBUFS: u32 = 10055;
const WSAEISCONN: u32 = 10056;
const WSAENOTCONN: u32 = 10057;
const WSAESHUTDOWN: u32 = 10058;
const WSAETIMEDOUT: u32 = 10060;
const WSAECONNREFUSED: u32 = 10061;
const WSAEHOSTUNREACH: u32 = 10065;
const WSAHOST_NOT_FOUND: u32 = 11001;
const WSATRY_AGAIN: u32 = 11002;
const WSATYPE_NOT_FOUND: u32 = 10109;
const WSAVERNOTSUPPORTED: u32 = 10092;
const WSANOTINITIALISED: u32 = 10093;

const FIONBIO: u32 = 0x8004_667E;
const SO_RCVTIMEO: u32 = 0x1006;
const SO_TYPE: u32 = 0x1008;
const FIONREAD: u32 = 0x4004_667F;
/// The most FIONREAD of a stream socket counts (a peek's buffer).
const FIONREAD_PEEK: usize = 256 * 1024;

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
    /// A non-blocking `connect` under way: the socket becomes writable
    /// when it is made.
    connecting: bool,
    /// SO_ERROR: why the last non-blocking connect failed.
    error: u32,
    /// Why the last connect failed (kept, unlike SO_ERROR): WSAPoll and
    /// FD_CONNECT say it (#1594).
    failed: u32,
    /// The connection was reset (the host says so once): it stays so.
    reset: bool,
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
    /// What a stream socket's sends took that its host socket has not yet
    /// (#1620).
    unsent: stream_send::Unsent,
    /// How its connection is to end (SO_LINGER) and how it did (#1649).
    end: stream_end::End,
    /// SO_REUSEADDR or SO_EXCLUSIVEADDRUSE (#1575).
    reuse: binds::Reuse,
    /// Its hold of its port in Windows' table of binds (#1575).
    claim: Option<binds::Claim>,
    /// Bound with the host's checks let through (a port the program chose,
    /// or SO_REUSEADDR): Windows' refusals of its connections are OTW's to
    /// make. A port the host picked has its pairs checked by the host
    /// (#1575).
    host_shared: bool,
    /// SIO_UDP_CONNRESET FALSE (#1546).
    reports_off: bool,
    /// The control messages asked for, IP_PKTINFO and the like (#1550).
    control: cmsg::Asked,
    /// A stream socket that connected without a bind (SO_BSP_STATE, #2265).
    never_bound: bool,
    /// A stream socket connected by connect or ConnectEx (FD_CONNECT is
    /// recorded of it, not of an accepted one, #2667).
    by_connect: bool,
    /// `listen` was called of a bound stream socket (#2265).
    listens_tcp: bool,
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

/// A datagram received (or peeked at): the bytes put in the buffer, how
/// long it was, and its sender.
struct Datagram {
    copied: usize,
    length: usize,
    from: SocketAddr,
}

impl Datagram {
    /// Longer than the buffer: Windows fails the receive with WSAEMSGSIZE
    /// (STATUS_BUFFER_OVERFLOW), the buffer holding its start, the rest
    /// gone (`bind1246.c ms1665`, #1665).
    fn truncated(&self) -> bool {
        self.length > self.copied
    }
}

/// Receive (or peek at) the next datagram the firewall lets in; others
/// are dropped. Those held (`hold_datagrams`) come first. The host's
/// sockets cut a datagram to the buffer without saying so: one shorter
/// than the longest a datagram can be is received whole beside it.
fn receive_allowed(socket: &Host<UdpSocket>, filter: &Filter, program: &str, buffer: &mut [u8], peek: bool) -> io::Result<Datagram> {
    // A datagram that found no one: this receive fails (#1546).
    if socket.reports().take(peek).is_some() {
        return Err(unreachable::error());
    }
    {
        let mut held = socket.held();
        if let Some((data, from)) = held.front() {
            let (copied, from) = (data.len().min(buffer.len()), *from);
            buffer[..copied].copy_from_slice(&data[..copied]);
            let length = data.len();
            if !peek {
                held.pop_front();
            }
            return Ok(Datagram { copied, length, from });
        }
    }
    let mut whole = if buffer.len() < WHOLE { vec![0u8; WHOLE] } else { Vec::new() };
    loop {
        let into: &mut [u8] = if whole.is_empty() { &mut *buffer } else { &mut whole };
        let (length, from) = match if peek { socket.peek_from(into) } else { socket.recv_from(into) } {
            Ok(got) => got,
            // (Dropped with SIO_UDP_CONNRESET FALSE: the next one, #1546.)
            Err(error) if unreachable::is_report(&error) => {
                unreachable::host_said(socket, report_address(filter));
                match socket.reports().take(peek) {
                    Some(_) => return Err(unreachable::error()),
                    None => continue,
                }
            }
            Err(error) => return Err(error),
        };
        if datagram_allowed(program, filter, from) {
            let copied = length.min(buffer.len());
            if !whole.is_empty() {
                buffer[..copied].copy_from_slice(&whole[..copied]);
            }
            return Ok(Datagram { copied, length, from });
        }
        if peek {
            let into: &mut [u8] = if whole.is_empty() { &mut *buffer } else { &mut whole };
            let _ = socket.recv_from(into);
        }
    }
}

/// Room for any datagram (an IPv4 one carries at most 65,507 bytes).
const WHOLE: usize = 65536;

/// Take every datagram the host socket has now (the firewall's: others
/// dropped) and hold it for the program, behind those held already: the
/// host's sockets say only what the first one is, Windows records FD_READ
/// for each that comes and FIONREAD counts them all (#1618). The socket
/// must not wait (non-blocking on the host). The datagrams held, and their
/// bytes.
fn hold_datagrams(socket: &Host<UdpSocket>, filter: &Filter, program: &str) -> (usize, usize) {
    let mut buffer = vec![0u8; WHOLE];
    let mut held = socket.held();
    loop {
        match socket.recv_from(&mut buffer) {
            Ok((size, from)) => {
                if datagram_allowed(program, filter, from) {
                    held.push_back((buffer[..size].to_vec(), from));
                }
            }
            // (Kept for the receive it fails, #1546.)
            Err(error) if unreachable::is_report(&error) => unreachable::host_said(socket, report_address(filter)),
            Err(_) => break,
        }
    }
    (held.len(), held.iter().map(|(data, _)| data.len()).sum())
}

/// Where the datagram went that the host says found no one, where it
/// keeps no queue of its reports (macOS): the peer of a connected socket
/// (the host says no more).
fn report_address(filter: &Filter) -> SocketAddr {
    SocketAddr::V4(filter.remote.unwrap_or(ANY))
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

/// A connection from a bound port. Windows' refusals of the pair are made
/// before (`binds::pair_in_use`, #1575); one the host still has from the
/// port's last connection (closing, the peer's ACK of its end not yet
/// taken, as after DisconnectEx(TF_REUSE_SOCKET) on a loaded host) is
/// waited out a little by the caller, without the process's lock
/// (`retry`, #1736): `closing` says so.
fn connect_bound(from: SocketAddrV4, to: SocketAddrV4, closing: &mut bool) -> io::Result<(TcpStream, bool)> {
    let result = std::bound_tcp::connect(from.into(), to.into(), CONNECT_TIMEOUT);
    *closing = result.as_ref().is_err_and(|error| error.kind() == io::ErrorKind::AddrInUse);
    result
}

/// Where a stream socket bound before its connect connects from: the
/// address bind gave it (#1548: Windows connects from the bound port, the
/// one getsockname said). The host socket that held the port goes first,
/// so the connection's socket can take it; the name stays if the connect
/// fails. None for a socket never bound: the system picks, as before.
fn connect_from(entry: &mut SocketEntry, kind: i32) -> Option<SocketAddrV4> {
    let bound = matches!(entry.kind, GuestSocket::TcpListener { .. } | GuestSocket::Unbound { .. });
    let from = entry.local_addr.filter(|_| kind == SOCK_STREAM && bound)?;
    entry.kind = GuestSocket::Unbound { af: AF_INET as i32, kind: SOCK_STREAM, protocol: 6 };
    Some(from)
}

/// Why Windows refuses a TCP connection to `ip` itself, whatever the
/// network (`bind1246.c ra1575`, #1549): 0.0.0.0, the broadcast address
/// and multicast ones WSAEADDRNOTAVAIL; the rest of 0.0.0.0/8 and
/// 240.0.0.0/4 WSAENETUNREACH. (The host would try some of them: Linux
/// takes 0.0.0.0 for itself.)
fn unroutable(ip: Ipv4Addr) -> Option<u32> {
    if ip.is_unspecified() || ip.is_broadcast() || ip.is_multicast() {
        Some(WSAEADDRNOTAVAIL)
    } else if ip.octets()[0] == 0 || ip.octets()[0] >= 240 {
        Some(WSAENETUNREACH)
    } else {
        None
    }
}

/// A socket connected (its `local_addr` and `remote_addr` set): its port
/// is held in Windows' table of binds, a stream socket's with its peer
/// (#1575). One the system gave a port holds it as one bound to it.
fn note_connected(entry: &mut SocketEntry, udp: bool) {
    let Some(local) = entry.local_addr else { return };
    let reuse = entry.reuse;
    let claim = entry.claim.get_or_insert_with(|| binds::hold(udp, local, reuse));
    if let (false, Some(remote)) = (udp, entry.remote_addr) {
        claim.connected(Some(remote));
    }
}

/// This side ends its TCP connection (sends its FIN): if the peer's has
/// not come, the connection stays in TIME_WAIT here, and a connection from
/// its port to the same peer is refused meanwhile (#1575).
fn fin_sent(entry: &SocketEntry) {
    let GuestSocket::TcpStream(stream) = &entry.kind else { return };
    if entry.end.aborted || stream.shared() || std::tcp_end::peer_closed(stream) {
        return;
    }
    // The peer's end (or a reset) there to read, the system's state not
    // saying so yet: the peer closed first too.
    let mut byte = [0u8; 1];
    let _ = stream.set_nonblocking(true);
    let ended = match stream.peek(&mut byte) {
        Ok(n) => n == 0,
        Err(error) => error.kind() != io::ErrorKind::WouldBlock,
    };
    let _ = stream.set_nonblocking(entry.nonblocking);
    if ended {
        return;
    }
    if let (Some(local), Some(remote)) = (entry.local_addr, entry.remote_addr) {
        binds::closed_first(local, remote);
    }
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
            entry.failed = entry.error;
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
        listener: Host<TcpListener>,
        /// Connections accepted while polling in `select` but not yet returned
        /// to the guest through `accept`.
        pending: VecDeque<(TcpStream, SocketAddr)>,
    },
    TcpStream(Host<TcpStream>),
    Udp(Host<UdpSocket>),
    /// An AF_UNIX socket (#2199): what it is and has is `unix`'s.
    Unix,
}

/// WinSock state attached to [`crate::win32::SharedState`]. Host sockets are not
/// `Debug`, so only the guest-observable counters are reported.
pub struct WinSockState {
    started: bool,
    /// The WSAStartups without their WSACleanup yet: the last one's ends
    /// the sockets, as Microsoft documents (#2265).
    startups: u32,
    version: u16,
    last_error: u32,
    sockets: HashMap<u32, SocketEntry>,
    /// Guest address of the buffer returned by `inet_ntoa`.
    inet_buffer: u32,
    /// `select` calls whose thread came off the CPU, by thread.
    selects: HashMap<u32, PendingSelect>,
    /// The program's path, as the firewall knows it.
    program: String,
    /// The last connect failed because the host still had the bound
    /// port's last connection to the peer (closing): tried again after a
    /// pause without the lock (`retry`, #1736).
    closing: bool,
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
            startups: 0,
            version: 0,
            last_error: 0,
            sockets: HashMap::new(),
            inet_buffer: 0,
            selects: HashMap::new(),
            program: String::new(),
            closing: false,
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
                connecting: false,
                error: 0,
                failed: 0,
                reset: false,
                listens: false,
                peers: Vec::new(),
                receive_timeout: None,
                synchronous: false,
                port_bound: false,
                unsent: stream_send::Unsent::default(),
                end: stream_end::End::default(),
                reuse: binds::Reuse::Default,
                claim: None,
                host_shared: false,
                reports_off: false,
                control: cmsg::Asked::default(),
                never_bound: false,
                by_connect: false,
                listens_tcp: false,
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
        io::ErrorKind::NetworkUnreachable => WSAENETUNREACH,
        io::ErrorKind::HostUnreachable => WSAEHOSTUNREACH,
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

/// The function a WSOCK32 (or 16-bit-era WINSOCK) or WS2_32 export
/// ordinal names; WinINet imports WSOCK32 by ordinal, libcurl WS2_32.
/// Only the ordinals every Windows gives the same function
/// (`ord1967`, Server 2022 and 2025, both widths): WS2_32's others move
/// between versions, so programs import those by name. WS2_32 puts
/// ioctlsocket at 10 and inet_addr, inet_ntoa after it; WSOCK32 has
/// ioctlsocket at 12 (libcurl's FIONBIO went to inet_addr, #1967).
pub fn ordinal_name(dll: &str, ordinal: u16) -> Option<&'static str> {
    let ws2 = dll.eq_ignore_ascii_case("ws2_32.dll");
    if !dll.eq_ignore_ascii_case("wsock32.dll") && !dll.eq_ignore_ascii_case("winsock.dll") && !ws2 {
        return None;
    }
    if ws2 {
        match ordinal {
            10 => return Some("ioctlsocket"),
            11 => return Some("inet_addr"),
            12 => return Some("inet_ntoa"),
            1107 | 1140..=1142 => return None,
            _ => {}
        }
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
        106 => "WSAAsyncGetServByPort",
        107 => "WSAAsyncGetServByName",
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
        1140 => "TransmitFile",
        1141 => "AcceptEx",
        1142 => "GetAcceptExSockaddrs",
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
        "WSADuplicateSocketA" | "WSADuplicateSocketW" => 3,
        "WSASend" | "WSARecv" => 7,
        "listen" | "shutdown" | "getservbyname" | "getservbyport" | "WSAStartup"
        | "gethostname" | "GetHostNameW" | "__WSAFDIsSet" => 2,
        "socket" | "connect" | "bind" | "accept" | "ioctlsocket" | "gethostbyaddr"
        | "getpeername" | "getsockname" => 3,
        "send" | "recv" | "WSARecvEx" | "WSAAsyncSelect" => 4,
        "select" | "setsockopt" | "getsockopt" | "WSAAsyncGetHostByName" => 5,
        "sendto" | "recvfrom" => 6,
        "WSAAsyncGetHostByAddr" | "WSAConnect" => 7,
        // (#2265.)
        "WSASendDisconnect" | "WSARecvDisconnect" => 2,
        "WSAProviderConfigChange" => 3,
        "WSAAccept" => 5,
        "WSAAsyncGetServByName" | "WSAAsyncGetServByPort" => 6,
        "WSAConnectByNameA" => 9,
        _ => return super::ws2::arg_count(name).or_else(|| overlapped::arg_count(name)).or_else(|| events::arg_count(name)),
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
    thread_error::own(ctx, memory, |memory| dispatch_call(ctx, memory, name, args, count))
}

/// `dispatch`'s call, the caller's last error taken in (`thread_error`).
fn dispatch_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &String, args: &[u32], count: usize) -> Option<ApiOutcome> {
    // WSAConnect(socket, name, length, caller data, callee data, QoS, group
    // QoS) (#1884): connect, the connect data and the QoS asked for left
    // aside (a TCP connection has none: the callee's data comes back
    // empty), as Windows answers (`api1884.c` `wsac-*`); a name shorter
    // than an IPv4 address's or none WSAEFAULT.
    if name == "WSAConnect" {
        // (Whole, and connect's as its own: pointers above 4 GiB, #2246.)
        let whole = crate::win32::x64::whole_args(ctx, args);
        if whole[1] == 0 || args[2] < 16 {
            return Some(fail(ctx.shared.borrow_mut().ext.get_mut::<WinSockState>(), WSAEFAULT, count));
        }
        if whole[4] != 0 {
            let _ = memory.write_u32_at(whole[4], 0);
        }
        let outcome = crate::win32::x64::as_call(ctx, &whole[..3], || dispatch(ctx, memory, &ImportName::ByName("connect".into()), &args[..3]))?;
        return Some(ApiOutcome { arg_count: count, ..outcome });
    }
    // AF_UNIX sockets (#2175).
    if let Some(outcome) = unix::dispatch(ctx, memory, name, args, count) {
        return Some(outcome);
    }
    // (The socket as the program named it: a copy's value, #1594.)
    let asked = args.first().copied().unwrap_or(0);
    let own = match file_handle::enter(ctx, memory, name, args, count) { Ok(own) => own, Err(outcome) => return Some(outcome) };
    let args = own.as_deref().unwrap_or(args); // (a copy of a socket is the socket, #1529)
    // An AF_UNIX socket's calls (#2175, #2199).
    if let Some(outcome) = unix::socket_call(ctx, memory, name, args, count) {
        return Some(outcome);
    }
    // WSADuplicateSocket, and WSASocket of a WSAPROTOCOL_INFO (#1551).
    let from_info = match share::dispatch(ctx, memory, name, args, count) {
        Some(Ok(outcome)) => return Some(outcome),
        Some(Err(own)) => Some(own),
        None => None,
    };
    let args = from_info.as_deref().unwrap_or(args);
    // closesocket: the calls blocked in the socket end, or it waits for
    // them (`blocking`, #1715).
    if name == "closesocket" {
        blocking::closing(ctx, memory, args[0]);
    }
    // A socket another process has too: its non-blocking mode is theirs
    // as well (`share1551 inherit-changed`).
    let socket = file_handle::SOCKET_FIRST.contains(&name.as_str()).then(|| args[0]);
    let before = socket.and_then(|socket| share::before_call(ctx, socket));
    // WSAEventSelect, WSAAsyncSelect, WSAEnumNetworkEvents, WSAPoll, and
    // the events a call re-enables (#1594, #1595).
    // (A stream socket's sends: `stream_send`, #1620.)
    let outcome = events::dispatch(ctx, memory, name, args, asked, count)
        .or_else(|| stream_send::around(ctx, memory, name, args, count, dispatch_socket))
        .or_else(|| dispatch_socket(ctx, memory, name, args, count));
    let outcome = events::after_call(ctx, name, args, outcome);
    file_object::after_call(ctx, name, args, outcome.as_ref()); // (#1552)
    if let Some(socket) = socket {
        share::after_call(ctx, socket, before);
    }
    outcome
}

fn dispatch_socket(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &String, args: &[u32], count: usize) -> Option<ApiOutcome> {
    // A name lookup waits for the name servers: asked here, without the
    // process's lock (#90), and the answer handed to the call below, which
    // does not ask again with the lock, kept or not (#1735).
    if let Some(host) = looked_up(ctx, memory, name, args) {
        let looked = names::Looked::ask(ctx, host);
        if name == "WSAConnectByNameA" {
            return Some(by_name::connect_by_name(ctx, memory, args, count, Some(&looked)));
        }
        if super::ws2::arg_count(name).is_some() {
            return super::ws2::dispatch_looked(ctx, memory, name, args, Some(&looked));
        }
        return dispatch_answered(ctx, memory, name, args, count, Some(&looked));
    }
    if name == "select" {
        return Some(select_waiting(ctx, memory, args, count));
    }
    // The rarer calls (#2265).
    if name == "WSAAccept" {
        return condition::wsa_accept(ctx, memory, args, count);
    }
    if name == "WSAConnectByNameA" {
        return Some(by_name::connect_by_name(ctx, memory, args, count, None));
    }
    let rarer = disconnect::dispatch(ctx, memory, name, args, count)
        .or_else(|| async_service::dispatch(ctx, memory, name, args, count))
        .or_else(|| config_change::dispatch(ctx, memory, name, args, count));
    if rarer.is_some() {
        return rarer;
    }
    // Overlapped WSASend and WSARecv (#1517).
    if let Some(outcome) = overlapped::dispatch(ctx, memory, name, args, count) {
        return Some(outcome);
    }
    if super::ws2::arg_count(name).is_some() {
        return super::ws2::dispatch(ctx, memory, name, args);
    }
    if WAITING_CALLS.contains(&name.as_str()) {
        // (Its whole arguments as it was made, after the wait too, #1979.)
        let whole = crate::win32::x64::whole_args(ctx, args);
        let outcome = waiting_call(ctx, memory, name, args, count);
        // (A synchronous socket's WSARecv with an OVERLAPPED, #1681.)
        return Some(crate::win32::x64::as_call(ctx, &whole, || overlapped::synchronous_overflow(ctx, memory, name, args, outcome)));
    }
    if name == "connect" {
        // (Before the machine has an address: waited for without the
        // process's lock, #1706.)
        // (One from a port the host still has closing: tried again without
        // the lock too, #1736.)
        let machine = address_wait::Running::new();
        let clock = retry::Running::new();
        // (Each try with the call's whole arguments, #1979.)
        let whole = crate::win32::x64::whole_args(ctx, args);
        let outcome = address_wait::connect(ctx, memory, args[0], count, &machine, |ctx, memory| {
            retry::connect(ctx, memory, &clock, |ctx, memory| crate::win32::x64::as_call(ctx, &whole, || dispatch_once(ctx, memory, name, args, count)))
        })?;
        let ended = connect_waiting(ctx, memory, args, count, outcome);
        afd::after(ctx, name, args, Some(&ended)); // (#2289)
        return Some(ended);
    }
    let outcome = dispatch_once(ctx, memory, name, args, count);
    afd::after(ctx, name, args, outcome.as_ref()); // (a connect that failed, #2289)
    file_handle::after(ctx, memory, name, args, outcome.as_ref()); // (closesocket's receives, port, value: #1517, #1466)
    outcome
}

/// How long a connect no answer comes for waits: 21 seconds on Windows
/// (`bind1246.c ra1575` `blackhole-connect`, -nonblocking and
/// -connectex: WSAETIMEDOUT after 21.0 s, #1549).
const CONNECT_TIMEOUT: Duration = Duration::from_secs(21);

/// A blocking socket's connect: started (`connect`) without waiting where
/// the platform can, then waited for here, a millisecond at a time without
/// the process's lock, so the program's other threads go on meanwhile
/// (#90).
/// CancelIoEx(socket, NULL) ends it with WSAEINTR (`blocking`, #1579).
fn connect_waiting(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], count: usize, outcome: ApiOutcome) -> ApiOutcome {
    let waits = ctx.shared.borrow().ext.get::<WinSockState>().sockets.get(&args[0]).is_some_and(|entry| !entry.nonblocking && entry.connecting);
    if !waits {
        return outcome;
    }
    blocking::enter(ctx, memory, args[0]);
    let outcome = connect_wait(ctx, memory, args, count, CONNECT_TIMEOUT);
    blocking::leave(ctx, memory);
    outcome
}

/// Wait for the connect under way, at most `limit`.
fn connect_wait(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], count: usize, limit: Duration) -> ApiOutcome {
    let started = Instant::now();
    loop {
        let seen = asleep::seen(); // (Before the look, #2254.)
        // (Closed: its value may be a new socket's by now, #1715.)
        if let Some(end) = blocking::cancelled(ctx, memory) {
            return fail(&mut ctx.shared.borrow_mut().ext.get_mut::<WinSockState>(), blocking::error(end, "connect"), count);
        }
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
                let (local, remote) = (entry.local_addr, entry.remote_addr);
                if let Some(to) = remote {
                    loopback::wait_connected(shared.ext.get_mut::<WinSockState>(), local, to);
                }
                return ok(shared.ext.get_mut::<WinSockState>(), 0, count);
            }
            if started.elapsed() >= limit {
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
        // (What another process asked of this one meanwhile, #1533.)
        if crate::win32::remote::serve(ctx, memory) {
            continue;
        }
        asleep::sleep(ctx, memory, seen, Some(started + limit));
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
        GuestSocket::Unbound { .. } | GuestSocket::Unix => Ok(()),
    };
}

/// A call that may wait (`WAITING_CALLS`): tried without waiting in the
/// system, and while a blocking socket has nothing yet, tried again after
/// a sleep without the process's lock, so the program's other threads
/// (and the desktop) go on meanwhile. SO_RCVTIMEO ends the wait with
/// WSAETIMEDOUT, as on Windows; CancelIoEx(socket, NULL), or
/// CancelSynchronousIo of a socket without overlapped I/O, with WSAEINTR
/// (`blocking`, #1579).
fn waiting_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], count: usize) -> ApiOutcome {
    let outcome = waiting(ctx, memory, name, args, count);
    blocking::leave(ctx, memory);
    outcome
}

fn waiting(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], count: usize) -> ApiOutcome {
    let started = Instant::now();
    // The call's whole arguments, as it was made: each try sees them, not
    // those of a call another thread made while this one slept (#1979).
    let whole = crate::win32::x64::whole_args(ctx, args);
    loop {
        let seen = asleep::seen(); // (Before the look, #2254.)
        // (Before the socket is looked at again: closed, its value may be
        // a new socket's, #1715.)
        if let Some(end) = blocking::cancelled(ctx, memory) {
            return fail(&mut ctx.shared.borrow_mut().ext.get_mut::<WinSockState>(), blocking::error(end, name), count);
        }
        let (blocking, timeout) = match ctx.shared.borrow().ext.get::<WinSockState>().sockets.get(&args[0]) {
            Some(entry) => {
                set_system_nonblocking(entry, true);
                (!entry.nonblocking, entry.receive_timeout)
            }
            None => (false, None),
        };
        let outcome = crate::win32::x64::as_call(ctx, &whole, || dispatch_once(ctx, memory, &name.to_string(), args, count)).unwrap_or_else(|| ApiOutcome::new(SOCKET_ERROR, count));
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
        let accepts = matches!(name, "accept" | "WSAAccept");
        if !accepts && timeout.is_some_and(|timeout| started.elapsed() >= timeout) {
            return fail(&mut ctx.shared.borrow_mut().ext.get_mut::<WinSockState>(), WSAETIMEDOUT, count);
        }
        blocking::enter(ctx, memory, args[0]);
        if memory.stopping() {
            return fail(&mut ctx.shared.borrow_mut().ext.get_mut::<WinSockState>(), WSAEINTR, count);
        }
        if crate::win32::sync::run_ready_threads(ctx, memory) {
            continue;
        }
        // (What another process asked of this one meanwhile: a helper
        // blocked in its recv or accept is read by its parent, #1533.)
        if crate::win32::remote::serve(ctx, memory) {
            continue;
        }
        // (SO_RCVTIMEO's end is a receive's deadline.)
        asleep::sleep(ctx, memory, seen, timeout.filter(|_| !accepts).map(|timeout| started + timeout));
    }
}

fn dispatch_once(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &String, args: &[u32], count: usize) -> Option<ApiOutcome> {
    dispatch_answered(ctx, memory, name, args, count, None)
}

/// `dispatch_once`, a lookup call's name answered already (`looked`).
fn dispatch_answered(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &String, args: &[u32], count: usize, looked: Option<&names::Looked>) -> Option<ApiOutcome> {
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
                let _ = write_wsadata(memory, whole_arg_in(&shared, args, 1), 0, 0x0101);
                shared.ext.get_mut::<WinSockState>().last_error = WSAVERNOTSUPPORTED;
                ApiOutcome::new(WSAVERNOTSUPPORTED, count)
            } else {
                let (version, high) = if major >= 2 {
                    (if (major, minor) >= (2, 2) { 0x0202 } else { requested }, 0x0202)
                } else {
                    (0x0101, 0x0101)
                };
                shared.ext.get_mut::<WinSockState>().started = true;
                shared.ext.get_mut::<WinSockState>().startups += 1;
                shared.ext.get_mut::<WinSockState>().version = version;
                let _ = write_wsadata(memory, whole_arg_in(&shared, args, 1), version, high);
                ok(shared.ext.get_mut::<WinSockState>(), 0, count)
            }
        }
        "WSACleanup" => {
            if !shared.ext.get_mut::<WinSockState>().started {
                fail(shared.ext.get_mut::<WinSockState>(), WSANOTINITIALISED, count)
            } else if shared.ext.get_mut::<WinSockState>().startups > 1 {
                // (Another part of the program still uses its sockets.)
                shared.ext.get_mut::<WinSockState>().startups -= 1;
                ok(shared.ext.get_mut::<WinSockState>(), 0, count)
            } else {
                shared.ext.get_mut::<WinSockState>().started = false;
                shared.ext.get_mut::<WinSockState>().startups = 0;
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
            if let Some(entry) = shared.ext.get_mut::<WinSockState>().entry(args[0]) {
                entry.listens_tcp = matches!(entry.kind, GuestSocket::TcpListener { .. });
            }
            ok(shared.ext.get_mut::<WinSockState>(), 0, count)
        }
        "connect" => connect(&mut shared, memory, args, count),
        "accept" => accept(&mut shared, memory, args, count),
        "WSAAccept" => condition::arrived(&mut shared, args, count), // (#2265)
        "send" => send(&mut shared, memory, args, count),
        // Without overlapped I/O, at once (`overlapped`).
        "WSASend" | "WSARecv" => overlapped::gather_call(&mut shared, memory, name, args, count),
        "recv" | "WSARecvEx" => recv(&mut shared, memory, args, count),
        "getpeername" => peer_name(&mut shared, memory, args, count, true),
        "getsockname" => peer_name(&mut shared, memory, args, count, false),
        "sendto" => sendto(&mut shared, memory, args, count),
        "recvfrom" => recvfrom(&mut shared, memory, args, count),
        "shutdown" => {
            if !shared.ext.get_mut::<WinSockState>().sockets.contains_key(&args[0]) {
                return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAENOTSOCK, count));
            }
            let entry = shared.ext.get_mut::<WinSockState>().sockets.get_mut(&args[0]).unwrap();
            // (Reset under it: shutdown succeeds, `rd-cancel-shutdown`.)
            if entry.end.aborted {
                return Some(if args[1] <= 2 {
                    ok(shared.ext.get_mut::<WinSockState>(), 0, count)
                } else {
                    fail(shared.ext.get_mut::<WinSockState>(), WSAEINVAL, count)
                });
            }
            let tcp_connected = matches!(entry.kind, GuestSocket::TcpStream(_)) && !still_connecting(entry) && entry.failed == 0;
            let udp_connected = matches!(entry.kind, GuestSocket::Udp(_)) && entry.remote_addr.is_some();
            if !tcp_connected && !udp_connected {
                return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAENOTCONN, count));
            }
            if args[1] > 2 {
                return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAEINVAL, count));
            }
            let was_shut_sending = entry.end.shut_sending;
            if matches!(args[1], 1 | 2) {
                if !was_shut_sending {
                    fin_sent(entry);
                }
                entry.end.shut_sending = true;
            }
            // The receive side (#2033): FIONREAD says 0 and a recv fails
            // from now on; the host's read side stays open (what came is
            // told from none by `stream_end::receive_shut`). Windows
            // shuts a connected datagram socket's too.
            if matches!(args[1], 0 | 2) {
                entry.end.shut_receiving = true;
            }
            // After what its sends took and its host socket not yet (#1620).
            // Once shut for sending, the host's write side is not shut again;
            // and a connection the peer ended or reset already may say
            // ENOTCONN on macOS, where Windows' shutdown of a connected
            // socket is 0 (#2639).
            if tcp_connected && matches!(args[1], 1 | 2) && !was_shut_sending {
                if stream_send::shut_after(entry, std::net::Shutdown::Write).is_some() {
                    return Some(ok(shared.ext.get_mut::<WinSockState>(), 0, count));
                }
                if let GuestSocket::TcpStream(stream) = &mut entry.kind {
                    match stream.shutdown(std::net::Shutdown::Write) {
                        Ok(()) => {}
                        Err(error) if error.kind() == io::ErrorKind::NotConnected => {}
                        Err(error) => return Some(io_failure(shared.ext.get_mut::<WinSockState>(), &error, count)),
                    }
                }
            }
            ok(shared.ext.get_mut::<WinSockState>(), 0, count)
        }
        "ioctlsocket" => ioctlsocket(&mut shared, memory, args, count),
        "setsockopt" => {
            // (The value's place whole, #2021.)
            let value_at = whole_arg_in(&shared, args, 3);
            let Some(entry) = shared.ext.get_mut::<WinSockState>().sockets.get_mut(&args[0]) else {
                return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAENOTSOCK, count));
            };
            // SO_LINGER and SO_DONTLINGER (#1649).
            if args[1] == 0xFFFF {
                if let Some(set) = stream_end::set_option(entry, memory, args[2], value_at, args[4]) {
                    return Some(match set {
                        Ok(()) => ok(shared.ext.get_mut::<WinSockState>(), 0, count),
                        Err(code) => fail(shared.ext.get_mut::<WinSockState>(), code, count),
                    });
                }
            }
            // SO_REUSEADDR and SO_EXCLUSIVEADDRUSE (#1575): a value of up
            // to 4 bytes, any but 0 TRUE; none (a length of 0) changes
            // nothing, no buffer is WSAEFAULT.
            if args[1] == 0xFFFF && matches!(args[2], binds::SO_REUSEADDR | binds::SO_EXCLUSIVEADDRUSE) {
                if value_at == 0 && args[4] != 0 {
                    return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count));
                }
                let bytes = memory.read_bytes_at(value_at, args[4].min(4) as usize).unwrap_or_default();
                if bytes.is_empty() {
                    return Some(ok(shared.ext.get_mut::<WinSockState>(), 0, count));
                }
                let on = bytes.iter().any(|&b| b != 0);
                let entry = shared.ext.get_mut::<WinSockState>().entry(args[0]).unwrap();
                return Some(match binds::set_option(entry.reuse, args[2], on) {
                    Ok(reuse) => {
                        entry.reuse = reuse;
                        ok(shared.ext.get_mut::<WinSockState>(), 0, count)
                    }
                    Err(code) => fail(shared.ext.get_mut::<WinSockState>(), code, count),
                });
            }
            // IP_PKTINFO and the other options a datagram's control
            // messages come of (#1550).
            let value = memory.read_bytes_at(value_at, args[4].min(4) as usize).unwrap_or_default();
            let entry = shared.ext.get_mut::<WinSockState>().entry(args[0]).unwrap();
            let udp = matches!(entry.kind, GuestSocket::Udp(_) | GuestSocket::Unbound { kind: SOCK_DGRAM, .. });
            if let Some(set) = cmsg::set_option(&mut entry.control, udp, args[1], args[2], &value) {
                return Some(match set {
                    Ok(()) => ok(shared.ext.get_mut::<WinSockState>(), 0, count),
                    Err(code) => fail(shared.ext.get_mut::<WinSockState>(), code, count),
                });
            }
            // SO_RCVTIMEO (level SOL_SOCKET): milliseconds, 0 for ever.
            // Other options are taken and change nothing.
            if args[1] == 0xFFFF && args[2] == SO_RCVTIMEO && args[4] >= 4 {
                let ms = memory.read_u32_at(value_at).unwrap_or(0);
                entry.receive_timeout = (ms != 0).then(|| Duration::from_millis(u64::from(ms)));
            }
            // SO_SNDTIMEO: how long a blocking stream send waits for room
            // (#1620).
            if args[1] == 0xFFFF && args[2] == 0x1005 && args[4] >= 4 {
                let ms = memory.read_u32_at(value_at).unwrap_or(0);
                entry.unsent.timeout = (ms != 0).then(|| Duration::from_millis(u64::from(ms)));
            }
            ok(shared.ext.get_mut::<WinSockState>(), 0, count)
        }
        "getsockopt" => {
            // (The value's and the length's places whole, #2021.)
            let (value_at, length_at) = (whole_arg_in(&shared, args, 3), whole_arg_in(&shared, args, 4));
            if !shared.ext.get_mut::<WinSockState>().sockets.contains_key(&args[0]) {
                return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAENOTSOCK, count));
            }
            if args[1] == 0xFFFF && args[2] == bsp_state::SO_BSP_STATE {
                return Some(bsp_state::get(&mut shared, memory, args[0], value_at, length_at, count)); // (#2265)
            }
            // SO_ERROR (level SOL_SOCKET): why a non-blocking connect
            // failed; SO_TYPE and SO_RCVTIMEO what they are (a socket
            // another process gave this one: as they were then, #1551);
            // other options read as 0.
            let entry = shared.ext.get_mut::<WinSockState>().sockets.get_mut(&args[0]).unwrap();
            // SO_REUSEADDR and SO_EXCLUSIVEADDRUSE: 0 or 1, in as many of
            // 4 bytes as there is room for, the length that many (#1575).
            if args[1] == 0xFFFF && matches!(args[2], binds::SO_REUSEADDR | binds::SO_EXCLUSIVEADDRUSE) {
                let value = binds::get_option(entry.reuse, args[2]);
                if length_at != 0 {
                    let room = memory.read_u32_at(length_at).unwrap_or(4).min(4);
                    let _ = memory.write_bytes_at(value_at, &value.to_le_bytes()[..room as usize]);
                    let _ = memory.write_u32_at(length_at, room);
                }
                return Some(ok(shared.ext.get_mut::<WinSockState>(), 0, count));
            }
            let value = match (args[1], args[2]) {
                (0xFFFF, 0x1007) => {
                    still_connecting(entry);
                    std::mem::take(&mut entry.error)
                }
                (0xFFFF, SO_TYPE) => match entry.kind {
                    GuestSocket::Unbound { kind, .. } => kind as u32,
                    GuestSocket::Udp(_) => SOCK_DGRAM as u32,
                    _ => SOCK_STREAM as u32,
                },
                (0xFFFF, SO_RCVTIMEO) => entry.receive_timeout.map_or(0, |timeout| timeout.as_millis() as u32),
                (0xFFFF, option) if stream_end::get_option(entry, option).is_some() => stream_end::get_option(entry, option).unwrap_or(0),
                // IP_PKTINFO and the like (#1550): refused of a TCP socket
                // with the length 0.
                (level, option) => {
                    let udp = matches!(entry.kind, GuestSocket::Udp(_) | GuestSocket::Unbound { kind: SOCK_DGRAM, .. });
                    match cmsg::get_option(&entry.control, udp, level, option) {
                        Some(Err(code)) => {
                            if length_at != 0 {
                                let _ = memory.write_u32_at(length_at, 0);
                            }
                            return Some(fail(shared.ext.get_mut::<WinSockState>(), code, count));
                        }
                        Some(Ok(value)) => value,
                        None => 0,
                    }
                }
            };
            if length_at != 0 {
                let _ = memory.write_u32_at(value_at, value);
            }
            ok(shared.ext.get_mut::<WinSockState>(), 0, count)
        }
        // getaddrinfo(node, service, hints, &result), and its UTF-16 twin:
        // one ADDRINFO per IPv4 address; the error is the value.
        "getaddrinfo" | "GetAddrInfoW" => {
            let wide = name == "GetAddrInfoW";
            // (The node, the service, the hints and the result's place
            // whole: a 64-bit program's may be above 4 GiB, #2055.)
            let (node_at, service_at, hints_at, result_at) =
                (whole_arg_in(&shared, args, 0), whole_arg_in(&shared, args, 1), whole_arg_in(&shared, args, 2), whole_arg_in(&shared, args, 3));
            let text = |memory: &mut dyn GuestMemory, va: u64| -> String {
                if va == 0 {
                    String::new()
                } else if wide {
                    String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, va))
                } else {
                    names::ansi_name(memory, va)
                }
            };
            let (node, service) = (text(memory, node_at), text(memory, service_at));
            let hints = (hints_at != 0).then(|| (0..4).map(|i| memory.read_u32_at(hints_at + 4 * i).unwrap_or(0)).collect::<Vec<_>>());
            let (family, socktype, protocol) = hints.map_or((0, 0, 0), |h| (h[1], h[2], h[3]));
            let Some(port) = addrinfo_port(&service) else {
                return Some(ApiOutcome::new(WSATYPE_NOT_FOUND, count));
            };
            if family != 0 && family != AF_INET as u32 {
                return Some(ApiOutcome::new(WSAHOST_NOT_FOUND, count));
            }
            let looked = if node.is_empty() { Ok(vec![Ipv4Addr::LOCALHOST]) } else { names::lookup_handed(looked, &node) };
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
            let _ = memory.write_ptr_at(result_at, u64::from(first));
            ApiOutcome::new(0, count)
        }
        "freeaddrinfo" | "FreeAddrInfoW" => {
            let size = memory.ptr_size();
            let mut info = whole_arg_in(&shared, args, 0);
            for _ in 0..256 {
                // (A block OTW built is below 4 GiB: another is none of its.)
                let Ok(block) = u32::try_from(info) else { break };
                if block == 0 {
                    break;
                }
                let next = memory.read_ptr_at(info + if size == 8 { 40 } else { 28 }).unwrap_or(0);
                shared.heap.free(block);
                info = next;
            }
            ApiOutcome::new(0, count)
        }
        "gethostbyname" => {
            // (The name, the address and the buffers of this family whole:
            // a 64-bit program's may be above 4 GiB, #2055.)
            let name = read_cstr_limited(memory, whole_arg_in(&shared, args, 0), 256);
            let name = String::from_utf8_lossy(&name);
            if name.is_empty() {
                return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count));
            }
            let started = std::time::Instant::now();
            let addresses = resolve_handed(looked, &name);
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
                memory.read_bytes_at(whole_arg_in(&shared, args, 0), 4)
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
        "gethostname" | "GetHostNameW" => {
            // The computer's DNS host name (Settings' Network page).
            // GetHostNameW: the same in UTF-16, its size in characters
            // (`host2046.c`, #2046: libuv's uv_os_gethostname looks it up
            // with GetProcAddress, and VS Code's start ended without it).
            let host = crate::win32::netcfg::host_name();
            let capacity = args[1] as usize;
            let buffer = whole_arg_in(&shared, args, 0);
            if buffer == 0 || capacity <= host.len() {
                return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count));
            }
            if name == "GetHostNameW" {
                let units: Vec<u8> = host.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
                if memory.write_bytes_at(buffer, &units).is_none() {
                    return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count));
                }
                return Some(ok(shared.ext.get_mut::<WinSockState>(), 0, count));
            }
            let bytes = host.as_bytes();
            let length = bytes.len();
            if memory
                .write_bytes_at(buffer, &bytes[..length])
                .and_then(|()| memory.write_bytes_at(buffer.wrapping_add(length as u64), b"\0"))
                .is_none()
            {
                return Some(fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count));
            }
            ok(shared.ext.get_mut::<WinSockState>(), 0, count)
        }
        "getprotobyname" => {
            let name = read_cstr_limited(memory, whole_arg_in(&shared, args, 0), 32);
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
            let name = read_cstr_limited(memory, whole_arg_in(&shared, args, 0), 32);
            let protocol = read_cstr_limited(memory, whole_arg_in(&shared, args, 1), 16);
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
            let protocol = read_cstr_limited(memory, whole_arg_in(&shared, args, 1), 16);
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
            let text = read_cstr_limited(memory, whole_arg_in(&shared, args, 0), 16);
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
        "WSAAsyncGetHostByName" => {
            let name = read_cstr_limited(memory, whole_arg_in(&shared, args, 2), 256);
            let name = String::from_utf8_lossy(&name).into_owned();
            let addresses = resolve_handed(looked, &name);
            let buffer = whole_arg_in(&shared, args, 3);
            match write_hostent_into_buffer(memory, buffer, args[4] as usize, &name, &addresses) {
                Some(()) => {
                    post_async_message(&mut shared, args[0], args[1], 1, 0);
                    ok(shared.ext.get_mut::<WinSockState>(), 1, count)
                }
                None => host_not_found(&mut shared, count),
            }
        }
        "WSAAsyncGetHostByAddr" => {
            let bytes = if args[3] == 4 && args[4] == AF_INET as u32 {
                memory.read_bytes_at(whole_arg_in(&shared, args, 2), 4)
            } else {
                None
            };
            let buffer = whole_arg_in(&shared, args, 5);
            match bytes {
                Some(bytes) if bytes.len() == 4 => {
                    let address = Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]);
                    let name = address.to_string();
                    match write_hostent_into_buffer(
                        memory,
                        buffer,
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
            let set = read_fd_set(memory, whole_arg_in(&shared, args, 1)).unwrap_or_default();
            ApiOutcome::new(u32::from(set.contains(&args[0])), count)
        }
        _ => return None,
    };
    Some(outcome)
}

fn read_cstr_limited(memory: &mut dyn GuestMemory, va: u64, max: usize) -> Vec<u8> {
    if va == 0 {
        return Vec::new();
    }
    let bytes = memory.read_bytes_at(va, max).unwrap_or_default();
    match bytes.iter().position(|byte| *byte == 0) {
        Some(index) => bytes[..index].to_vec(),
        None => bytes,
    }
}

/// The WSADATA at `va` (whole: a 64-bit program's may be above 4 GiB,
/// #2055).
fn write_wsadata(memory: &mut dyn GuestMemory, va: u64, version: u16, high: u16) -> Option<()> {
    if va == 0 {
        return None;
    }
    // WSADATA: wVersion, wHighVersion, szDescription[257],
    // szSystemStatus[129], iMaxSockets, iMaxUdpDg, lpVendorInfo (at 396,
    // aligned): 400 bytes. Writing more overruns callers' stack buffers.
    // In a 64-bit process the Windows SDK has the two counts and the
    // vendor pointer first (iMaxSockets 4, iMaxUdpDg 6, lpVendorInfo 8),
    // then the two texts (szDescription 16, szSystemStatus 273): 408 bytes.
    let x64 = memory.ptr_size() == 8;
    let mut data = vec![0u8; if x64 { 408 } else { 400 }];
    data[0..2].copy_from_slice(&version.to_le_bytes());
    data[2..4].copy_from_slice(&high.to_le_bytes());
    if x64 {
        data[4..6].copy_from_slice(&256u16.to_le_bytes());
        data[6..8].copy_from_slice(&8192u16.to_le_bytes());
        put_cstr(&mut data[16..273], b"WinSock 1.1");
        put_cstr(&mut data[273..402], b"Running");
    } else {
        put_cstr(&mut data[4..261], b"WinSock 1.1");
        put_cstr(&mut data[261..390], b"Running");
        data[390..392].copy_from_slice(&256u16.to_le_bytes());
        data[392..394].copy_from_slice(&8192u16.to_le_bytes());
    }
    memory.write_bytes_at(va, &data)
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
        return fail(shared.ext.get_mut::<WinSockState>(), if remote { WSAENOTCONN } else { WSAEINVAL }, count); // (bind1246.c ex1531)
    };
    // (The name and its length whole: a 64-bit program's may be above
    // 4 GiB, #2021.)
    let (name, length) = (whole_arg_in(shared, args, 1), whole_arg_in(shared, args, 2));
    if name != 0 {
        let _ = write_sockaddr(memory, name, address);
    }
    if length != 0 {
        let _ = memory.write_u32_at(length, 16);
    }
    ok(shared.ext.get_mut::<WinSockState>(), 0, count)
}

/// The SOCKADDR_IN at `va` (whole: a 64-bit program's may be above 4 GiB,
/// #1979).
fn read_sockaddr(memory: &mut dyn GuestMemory, va: impl Into<u64>) -> Option<SocketAddrV4> {
    let bytes = memory.read_bytes_at(va.into(), 16)?;
    if u16::from_le_bytes([bytes[0], bytes[1]]) != AF_INET {
        return None;
    }
    let port = u16::from_be_bytes([bytes[2], bytes[3]]);
    let address = Ipv4Addr::new(bytes[4], bytes[5], bytes[6], bytes[7]);
    Some(SocketAddrV4::new(address, port))
}

fn write_sockaddr(
    memory: &mut dyn GuestMemory,
    va: impl Into<u64>,
    address: SocketAddrV4,
) -> Option<()> {
    let mut bytes = [0u8; 16];
    bytes[0..2].copy_from_slice(&AF_INET.to_le_bytes());
    bytes[2..4].copy_from_slice(&address.port().to_be_bytes());
    bytes[4..8].copy_from_slice(&address.ip().octets());
    memory.write_bytes_at(va.into(), &bytes)
}

fn bind(
    shared: &mut SharedState,
    memory: &mut dyn GuestMemory,
    args: &[u32],
    count: usize,
) -> ApiOutcome {
    // (The name whole, #2021.)
    let Some(address) = read_sockaddr(memory, whole_arg_in(shared, args, 1)) else {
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
    // Windows' table decides whether the port may be had (#1575); the
    // host is only asked to let through what it lets through.
    let reuse = shared.ext.get::<WinSockState>().sockets[&args[0]].reuse;
    if let Err(code) = binds::check(kind == SOCK_DGRAM, address, reuse) {
        return fail(shared.ext.get_mut::<WinSockState>(), code, count);
    }
    let share = binds::host_shares(address, reuse);
    let udp = kind == SOCK_DGRAM;
    let bound = match kind {
        SOCK_STREAM => std::shared_port::tcp_listener(address.into(), share).map(|listener| {
            // Not listening yet: no connection from elsewhere is made.
            guard_listener(&listener, Arc::new(|_| false));
            GuestSocket::TcpListener { listener: Host::new(listener), pending: VecDeque::new() }
        }),
        SOCK_DGRAM => std::shared_port::udp(address.into(), share).map(|socket| GuestSocket::Udp(Host::new(socket))),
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
            entry.claim = Some(binds::hold(udp, actual.unwrap_or(address), reuse));
            entry.host_shared = share;
            unreachable::adopt(entry);
            ok(shared.ext.get_mut::<WinSockState>(), 0, count)
        }
        Err(error) => io_failure(shared.ext.get_mut::<WinSockState>(), &error, count),
    }
}

fn connect(
    shared: &mut SharedState,
    memory: &mut dyn GuestMemory,
    args: &[u32],
    count: usize,
) -> ApiOutcome {
    shared.ext.get_mut::<WinSockState>().closing = false;
    // (The name whole: ConnectEx's may be above 4 GiB, #1979.)
    let Some(address) = read_sockaddr(memory, whole_arg_in(shared, args, 1)) else {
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
        // (An AF_UNIX socket's connect is `unix`'s, before this.)
        GuestSocket::TcpStream(_) | GuestSocket::Unix => return fail(shared.ext.get_mut::<WinSockState>(), WSAEISCONN, count),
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
        // first) but not accepting yet connects from the address it was
        // bound to (#1548: `connect_from`).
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
    if let Some(code) = (kind == SOCK_STREAM).then(|| unroutable(*address.ip())).flatten() {
        return fail(shared.ext.get_mut::<WinSockState>(), code, count);
    }
    let mut connecting = false;
    // A connection from the port to a peer it has one with already (live,
    // or in TIME_WAIT): refused, as on Windows (#1575). Only for a port
    // whose bind got past the host's checks: one the host picked it
    // checks itself, and OTW's record of who closed first is not exact
    // (a reset ends a TIME_WAIT), so it would refuse pairs the host
    // gave out again.
    let entry = &shared.ext.get::<WinSockState>().sockets[&args[0]];
    let bound_from = entry.local_addr.filter(|_| entry.host_shared);
    if let (SOCK_STREAM, Some(from)) = (kind, bound_from) {
        if binds::pair_in_use(from, address) {
            return fail(shared.ext.get_mut::<WinSockState>(), WSAEADDRINUSE, count);
        }
    }
    let from = connect_from(shared.ext.get_mut::<WinSockState>().entry(args[0]).unwrap(), kind);
    let closing = &mut shared.ext.get_mut::<WinSockState>().closing;
    let result = match kind {
        SOCK_STREAM => match from {
            Some(from) => connect_bound(from, address, closing),
            None => start_connect(address.into()),
        }
        .map(|(stream, pending)| {
            connecting = pending;
            let _ = stream.set_nonblocking(nonblocking);
            GuestSocket::TcpStream(Host::new(stream))
        }),
        SOCK_DGRAM => UdpSocket::bind("0.0.0.0:0").and_then(|socket| {
            socket.connect(address)?;
            let _ = socket.set_nonblocking(nonblocking);
            Ok(GuestSocket::Udp(Host::new(socket)))
        }),
        _ => return fail(shared.ext.get_mut::<WinSockState>(), WSAEPROTONOSUPPORT, count),
    };
    match result {
        Ok(kind) => {
            // A non-blocking stream socket's connect never succeeds in the
            // call on Windows, even to a loopback listener there already
            // (`bind1246.c ev1594` `ev-connect`, `nb2045.c`): WSAEWOULDBLOCK,
            // FD_CONNECT and writability after. Chromium's network
            // service CHECKs that it is so (#2045). (A connect the host
            // made in the call: connected, told as a pending one's.)
            if nonblocking && matches!(kind, GuestSocket::TcpStream(_)) {
                connecting = true;
            }
            let entry = shared.ext.get_mut::<WinSockState>().sockets.get_mut(&args[0]).unwrap();
            entry.local_addr = match &kind {
                GuestSocket::TcpStream(stream) => stream.local_addr().ok().and_then(ipv4),
                GuestSocket::Udp(socket) => socket.local_addr().ok().and_then(ipv4),
                _ => None,
            };
            let local_addr = entry.local_addr;
            let stream = matches!(kind, GuestSocket::TcpStream(_));
            entry.remote_addr = Some(address);
            entry.never_bound = from.is_none() && stream;
            entry.by_connect = stream;
            note_connected(entry, matches!(kind, GuestSocket::Udp(_)));
            entry.kind = kind;
            unreachable::adopt(entry);
            entry.connecting = connecting;
            entry.error = 0;
            entry.failed = 0;
            entry.reset = false;
            if connecting {
                return fail(shared.ext.get_mut::<WinSockState>(), WSAEWOULDBLOCK, count);
            }
            if stream {
                loopback::wait_connected(shared.ext.get_mut::<WinSockState>(), local_addr, address);
            }
            ok(shared.ext.get_mut::<WinSockState>(), 0, count)
        }
        Err(error) => io_failure(shared.ext.get_mut::<WinSockState>(), &error, count),
    }
}

fn accept(
    shared: &mut SharedState,
    memory: &mut dyn GuestMemory,
    args: &[u32],
    count: usize,
) -> ApiOutcome {
    if !shared.ext.get_mut::<WinSockState>().sockets.contains_key(&args[0]) {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAENOTSOCK, count);
    }
    let state = shared.ext.get_mut::<WinSockState>();
    shared_listeners::gather(state); // (#2265)
    if shared_listeners::suppressed(state, args[0]) {
        return fail(state, WSAEWOULDBLOCK, count);
    }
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
    match accepted {
        Ok(connection) => self::accepted(shared, memory, args, count, connection),
        Err(error) => io_failure(shared.ext.get_mut::<WinSockState>(), &error, count),
    }
}

/// accept(socket, name, &length) of `connection`, taken from the
/// listener: its socket, its name written.
fn accepted(shared: &mut SharedState, memory: &mut dyn GuestMemory, args: &[u32], count: usize, (stream, address): (TcpStream, SocketAddr)) -> ApiOutcome {
    let nonblocking = shared.ext.get_mut::<WinSockState>().sockets[&args[0]].nonblocking;
    // The listener's overlapped I/O or not (`eof1191.c bind1247`, #1251).
    let synchronous = shared.ext.get_mut::<WinSockState>().sockets[&args[0]].synchronous;
    let listener_addr = match &shared.ext.get_mut::<WinSockState>().sockets[&args[0]].kind {
        GuestSocket::TcpListener { listener, .. } => listener.local_addr().ok().and_then(ipv4),
        _ => None,
    };
    let remote_addr = ipv4(address);
    let _ = stream.set_nonblocking(nonblocking);
    // (The name and its length whole, #2021.)
    let (name, length) = (whole_arg_in(shared, args, 1), whole_arg_in(shared, args, 2));
    if name != 0 {
        if let Some(address) = remote_addr {
            let _ = write_sockaddr(memory, name, address);
        }
        if length != 0 {
            let _ = memory.write_u32_at(length, 16);
        }
    }
    let Some(handle) = shared.pinned_stand_in("socket") else {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAENOBUFS, count);
    };
    shared.ext.get_mut::<WinSockState>().insert(handle, GuestSocket::TcpStream(Host::new(stream)), nonblocking);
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
    let buffer = whole_arg_in(shared, args, 1);
    let Some(entry) = shared.ext.get_mut::<WinSockState>().entry(args[0]) else {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAENOTSOCK, count);
    };
    if still_connecting(entry) {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAEWOULDBLOCK, count);
    }
    let length = stream_send::length(entry, args[2]);
    // (The buffer whole, #2021.)
    let Some(bytes) = memory.read_bytes_at(buffer, length) else {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count);
    };
    send_given(shared, args[0], &bytes, count)
}

/// `send` of `bytes` (read from the program's memory already).
fn send_given(shared: &mut SharedState, socket: u32, bytes: &[u8], count: usize) -> ApiOutcome {
    let Some(entry) = shared.ext.get_mut::<WinSockState>().entry(socket) else {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAENOTSOCK, count);
    };
    if still_connecting(entry) {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAEWOULDBLOCK, count);
    }
    // A connection reset under it, or by the peer (#1649).
    if let Some(code) = stream_end::failed(entry) {
        return fail(shared.ext.get_mut::<WinSockState>(), code, count);
    }
    if entry.end.shut_sending && matches!(entry.kind, GuestSocket::TcpStream(_)) {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAESHUTDOWN, count);
    }
    if let (GuestSocket::Udp(_), Some(remote)) = (&entry.kind, entry.remote_addr) {
        // (Its sending side shut: `ws2265.c sd-udp-send`, #2265.)
        if entry.end.shut_sending {
            return fail(shared.ext.get_mut::<WinSockState>(), WSAESHUTDOWN, count);
        }
        let local = entry.local_addr.unwrap_or(ANY);
        if !firewall::check_outbound(&shared.ext.get_mut::<WinSockState>().program, Transport::Udp, local, remote) {
            return fail(shared.ext.get_mut::<WinSockState>(), WSAEACCES, count);
        }
    }
    let entry = shared.ext.get_mut::<WinSockState>().sockets.get_mut(&socket).unwrap();
    let stream = matches!(entry.kind, GuestSocket::TcpStream(_));
    // A stream's: all or nothing, as on Windows (#1620).
    let result = if stream {
        stream_send::take(entry, bytes)
    } else {
        match &mut entry.kind {
            GuestSocket::Udp(socket) => socket.send(bytes),
            _ => return fail(shared.ext.get_mut::<WinSockState>(), WSAENOTCONN, count),
        }
    };
    match result {
        Ok(length) => {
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
    // (A reset a look at it saw, #1594; one under it, #1649; its receive
    // side shut, #2033.)
    if let Some(code) = stream_end::failed(entry).or_else(|| stream_end::receive_shut(entry)) {
        return fail(shared.ext.get_mut::<WinSockState>(), code, count);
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
            .map(|read| (read, false))
        }
        GuestSocket::Udp(socket) => receive_allowed(socket, &view, &state.program, &mut buffer, peek).map(|got| (got.copied, got.truncated())),
        _ => return fail(shared.ext.get_mut::<WinSockState>(), WSAENOTCONN, count),
    };
    match result {
        Ok((read, truncated)) => {
            // (The buffer whole, #2021.)
            if memory.write_bytes_at(whole_arg_in(shared, args, 1), &buffer[..read]).is_none() {
                return fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count);
            }
            // (The buffer holds the datagram's start, #1665.)
            if truncated {
                return fail(shared.ext.get_mut::<WinSockState>(), WSAEMSGSIZE, count);
            }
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
    // (The buffer and the name whole, #2021.)
    let (buffer, name) = (whole_arg_in(shared, args, 1), whole_arg_in(shared, args, 4));
    let address = if name == 0 {
        None
    } else {
        match read_sockaddr(memory, name) {
            Some(address) => Some(address),
            None => return fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count),
        }
    };
    let bytes = match memory.read_bytes_at(buffer, bounded_length(args[2])) {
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
    if let Some(code) = stream_end::failed(entry) {
        return fail(shared.ext.get_mut::<WinSockState>(), code, count);
    }
    // A datagram socket sending before it is bound gets any local port,
    // as on Windows.
    if matches!(entry.kind, GuestSocket::Unbound { kind: SOCK_DGRAM, .. }) && address.is_some() {
        match UdpSocket::bind("0.0.0.0:0") {
            Ok(socket) => {
                let _ = socket.set_nonblocking(entry.nonblocking);
                entry.local_addr = socket.local_addr().ok().and_then(ipv4);
                entry.claim = entry.local_addr.map(|local| binds::hold(true, local, entry.reuse));
                entry.kind = GuestSocket::Udp(Host::new(socket));
                unreachable::adopt(entry);
            }
            Err(error) => return io_failure(shared.ext.get_mut::<WinSockState>(), &error, count),
        }
    }
    if let (GuestSocket::Udp(_), Some(to)) = (&entry.kind, address) {
        entry.sent_to(to);
    }
    let stream = matches!(entry.kind, GuestSocket::TcpStream(_));
    if stream && entry.end.shut_sending {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAESHUTDOWN, count);
    }
    let result = if stream {
        stream_send::take(entry, &bytes)
    } else {
        let remote = entry.remote_addr;
        match &mut entry.kind {
            GuestSocket::Udp(socket) => {
                let send = |socket: &Host<UdpSocket>| match address {
                    Some(address) => socket.send_to(&bytes, address),
                    None => socket.send(&bytes),
                };
                // The host's report of an earlier datagram that found no
                // one: kept for a receive, the send made (`ra-udp
                // connected`: send=1/0, #1546).
                match send(socket) {
                    Err(error) if unreachable::is_report(&error) => {
                        unreachable::host_said(socket, SocketAddr::V4(remote.unwrap_or(ANY)));
                        send(socket)
                    }
                    other => other,
                }
            }
            _ => return fail(shared.ext.get_mut::<WinSockState>(), WSAEDESTADDRREQ, count),
        }
    };
    // (A datagram to a socket of this process: there once sent, #1645.)
    if let (false, Ok(_), Some(to)) = (stream, &result, address.or(entry.remote_addr)) {
        loopback::wait_delivered(shared.ext.get::<WinSockState>(), args[0], to);
    }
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
    // (The buffer, the sender's name and its length whole, #2021.)
    let (into, from, from_length) = (whole_arg_in(shared, args, 1), whole_arg_in(shared, args, 4), whole_arg_in(shared, args, 5));
    let state = shared.ext.get_mut::<WinSockState>();
    let entry = state.sockets.get_mut(&args[0]).unwrap();
    if let Some(code) = stream_end::failed(entry).or_else(|| stream_end::receive_shut(entry)) {
        return fail(shared.ext.get_mut::<WinSockState>(), code, count);
    }
    let view = entry_view(entry);
    let mut reported = None;
    let result = match &mut entry.kind {
        GuestSocket::Udp(socket) => receive_allowed(socket, &view, &state.program, &mut buffer, peek)
            .map(|got| (got.copied, Some(got.from), got.truncated()))
            .inspect_err(|error| {
                if error.kind() == io::ErrorKind::ConnectionReset {
                    reported = socket.reports().last();
                }
            }),
        GuestSocket::TcpStream(stream) => stream.read(&mut buffer).map(|size| (size, None, false)),
        _ => return fail(shared.ext.get_mut::<WinSockState>(), WSAENOTCONN, count),
    };
    let (read, address, truncated) = match result {
        Ok(value) => value,
        Err(error) => {
            // A datagram that found no one: its address is the sender's
            // (`ra-udp unconnected`: from=nobody/16, #1546).
            if let (Some(SocketAddr::V4(to)), true) = (reported, from != 0 && from_length != 0) {
                let _ = write_sockaddr(memory, from, to);
                let _ = memory.write_u32_at(from_length, 16);
            }
            return io_failure(shared.ext.get_mut::<WinSockState>(), &error, count);
        }
    };
    if memory.write_bytes_at(into, &buffer[..read]).is_none() {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count);
    }
    if let Some(SocketAddr::V4(address)) = address {
        if from != 0 && from_length != 0 {
            let _ = write_sockaddr(memory, from, address);
            let _ = memory.write_u32_at(from_length, 16);
        }
    }
    // (Its start and its sender written, #1665.)
    if truncated {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAEMSGSIZE, count);
    }
    ok(shared.ext.get_mut::<WinSockState>(), read as u32, count)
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
    // (The value's place whole: a 64-bit program's may be above 4 GiB,
    // #1979.)
    let value = whole_arg_in(shared, args, 2);
    match args[1] {
        FIONBIO => {
            let enabled = memory.read_u32_at(value).unwrap_or(0) != 0;
            let result = match &mut shared.ext.get_mut::<WinSockState>().sockets.get_mut(&args[0]).unwrap().kind {
                GuestSocket::TcpListener { listener, .. } => listener.set_nonblocking(enabled),
                GuestSocket::TcpStream(stream) => stream.set_nonblocking(enabled),
                GuestSocket::Udp(socket) => socket.set_nonblocking(enabled),
                GuestSocket::Unbound { .. } | GuestSocket::Unix => Ok(()),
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
            let state = shared.ext.get_mut::<WinSockState>();
            let entry = state.sockets.get_mut(&args[0]).unwrap();
            let (view, nonblocking) = (entry_view(entry), entry.nonblocking);
            let shut = entry.end.shut_receiving;
            let available = match &mut entry.kind {
                // Its receive side shut by the program: 0, the data waiting
                // or not (`fion2022.c sd2033`, #2033).
                _ if shut => 0,
                // Never waits, whatever the socket's mode (`fion2022`): a
                // peek of what is there, as much as the host holds (20000
                // bytes on Windows), and 0 where there is nothing.
                GuestSocket::TcpStream(stream) => {
                    let mut probe = vec![0u8; FIONREAD_PEEK];
                    let _ = stream.set_nonblocking(true);
                    let bytes = stream.peek(&mut probe).unwrap_or(0);
                    let _ = stream.set_nonblocking(nonblocking);
                    bytes
                }
                // Every datagram's bytes (`rd-udp-fionread`: 3 and 4, 7).
                GuestSocket::Udp(socket) => {
                    let _ = socket.set_nonblocking(true);
                    let (held, bytes) = hold_datagrams(socket, &view, &state.program);
                    let _ = socket.set_nonblocking(nonblocking);
                    // A report and no datagram: 1 (`ra-udp unconnected`,
                    // #1546); a lone empty datagram too (`udp-empty-datagram`,
                    // #2022).
                    if bytes == 0 && (held > 0 || socket.reports().pending()) { 1 } else { bytes }
                }
                _ => 0,
            };
            match memory.write_u32_at(value, available as u32) {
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

/// Whether the program called WSAStartup (and not WSACleanup since).
pub fn started(ctx: &ApiContext) -> bool {
    ctx.shared.borrow_mut().ext.get_mut::<WinSockState>().started
}

/// A socket of the program's, and its type.
pub fn socket(ctx: &ApiContext, handle: u32) -> Option<super::ws2::Socket> {
    let shared = ctx.shared.borrow();
    let entry = shared.ext.get::<WinSockState>().sockets.get(&handle)?;
    let kind = match &entry.kind {
        GuestSocket::Unbound { kind, .. } => *kind,
        GuestSocket::TcpListener { .. } | GuestSocket::TcpStream(_) | GuestSocket::Unix => SOCK_STREAM,
        GuestSocket::Udp(_) => SOCK_DGRAM,
    };
    Some(super::ws2::Socket { kind })
}

/// ioctlsocket(socket, command, &value): 0, or the WinSock error.
/// The value's place whole (WSAIoctl's may be above 4 GiB, #1979).
pub fn ioctlsocket_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, command: u32, value: u64) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let whole = [u64::from(handle), u64::from(command), value];
    let outcome = crate::win32::x64::as_call_in(&mut shared, &whole, |shared| ioctlsocket(shared, memory, &[handle, command, value as u32], 3));
    if outcome.value == SOCKET_ERROR { shared.ext.get_mut::<WinSockState>().last_error } else { 0 }
}

/// The machine's own IPv4 address (`netcfg`, which the core's network
/// settings ask too).
pub use crate::win32::netcfg::local_ipv4;

/// The network (#401): WinSock (WSOCK32, WS2_32), and the Windows 7+
/// functions `nt6` serves for WinINet, IP Helper, DNS, WinHTTP and URLMON,
/// registered with the core.
pub struct Network;

/// What `leaves` registers.
pub static DLL: Network = Network;

fn is_winsock(dll: &str) -> bool {
    ["wsock32.dll", "winsock.dll", "ws2_32.dll", "mswsock.dll"].iter().any(|known| dll.eq_ignore_ascii_case(known)) // (mswsock: #1531)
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
        // A socket binds to a completion port, as on Windows (#1247); its
        // overlapped I/O posts there (#1517). One made without overlapped
        // I/O and one bound already are ERROR_INVALID_PARAMETER whatever
        // the port; then a port that is none ERROR_INVALID_HANDLE
        // (`eof1191.c bind1247`, #1251).
        // (Bound by another process that has it too: refused, `share1551
        // iocp-bind`, #1551.) A copy binds its socket (#1553).
        if let Some(answer) = afd::bind_to_port(ctx, handle, port_exists) {
            return Some(answer); // (a handle of `\Device\Afd`, #2289)
        }
        let socket = file_handle::socket_of(ctx, handle);
        let mut shared = ctx.shared.borrow_mut();
        let entry = shared.ext.get_mut::<WinSockState>().entry(socket)?;
        Some(if entry.synchronous || share::port_bound(entry, false) {
            Err(87)
        } else if !port_exists {
            Err(6)
        } else {
            share::port_bound(entry, true);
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

    // (And a blocking WebSocket receive off the CPU, #2249.)
    fn wait_ready(&self, shared: &mut SharedState, thread: u32) -> Option<bool> {
        select_ready(shared, thread).or_else(|| crate::win32::nt6::winhttp_requests::receive_ready(shared, thread))
    }

    fn wait_due(&self, shared: &mut SharedState, thread: u32) -> Option<Option<u64>> {
        select::select_due(shared, thread).or_else(|| crate::win32::nt6::winhttp_requests::receive_due(shared, thread))
    }

    // What socket activity ends (#2254): receives under way, selected
    // sockets, a `select` or WSAPoll off the CPU, a poll of `\Device\Afd`
    // of a host socket (#2313).
    fn socket_waits(&self, ctx: &ApiContext) -> bool {
        overlapped::receiving(ctx)
            || events::busy(ctx)
            || afd::host_polls(ctx)
            || ctx.shared.borrow().ext.find::<WinSockState>().is_some_and(|state| !state.selects.is_empty())
            || crate::win32::nt6::winhttp_requests::receives_waiting(ctx)
    }

    // Overlapped receives under way (#1517).
    fn poll(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        // (Before AcceptEx, the selections and the selects look, #2265.)
        if let Some(state) = ctx.shared.borrow_mut().ext.find_mut::<WinSockState>() {
            shared_listeners::gather(state);
        }
        overlapped::poll(ctx, memory);
        stream_send::poll(ctx, memory); // (what sends took, #1620)
        events::poll(ctx); // (selected sockets, #1594)
        unix::poll(ctx, memory); // (AF_UNIX sockets' selections and sends, #2175, #2199)
        afd::poll(ctx, memory); // (the polls of `\Device\Afd` under way, #2289)
    }

    // What a waiting thread comes back for every few milliseconds. Not
    // the receives under way and the selected sockets, which it did until
    // #2254 (every waiting thread of a program with a selected socket
    // looked 300 times a second): socket activity wakes one thread for
    // them (`socket_waits`), where it is told. Still so: the extension
    // functions' operations, bytes a send's host socket has not taken,
    // and a poll of `\Device\Afd` with a Timeout. (Not for AF_UNIX
    // sockets: a peer's acts wake the process, #2199.)
    fn busy(&self, ctx: &ApiContext) -> bool {
        let told = std::net_watch::told();
        ex::busy(ctx) || stream_send::busy(ctx) || afd::busy(ctx) || (!told && (overlapped::receiving(ctx) || events::busy(ctx)))
    }

    fn open_device(&self, ctx: &ApiContext, native: &str, synchronous: bool) -> Option<Result<u32, u32>> {
        afd::open(ctx, native, synchronous)
    }

    fn io_pending(&self, ctx: &ApiContext, handle: u32, overlapped: u64) -> bool {
        overlapped::pending(ctx, file_handle::socket_of(ctx, handle), overlapped)
    }

    fn cancel_io(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, overlapped: Option<u64>) -> Option<bool> {
        // (The polls made through a handle of `\Device\Afd`, and those
        // made through a socket with its other I/O, #2289.)
        if let Some(cancelled) = afd::cancel_device(ctx, memory, handle, overlapped) {
            return Some(cancelled);
        }
        if let Some(cancelled) = config_change::cancel(ctx, memory, handle, overlapped) {
            return Some(cancelled); // (#2265)
        }
        let socket = file_handle::socket_of(ctx, handle);
        let polls = afd::cancel(ctx, memory, socket, overlapped);
        let cancelled = overlapped::cancel(ctx, memory, socket, overlapped)? | polls;
        // (And its blocking calls, #1579.)
        let blocked = overlapped.is_none() && (blocking::cancel_socket(ctx, socket) | select::cancel(ctx, socket));
        // (An AF_UNIX socket's CancelIoEx with nothing under way says
        // ERROR_NOT_FOUND without an OVERLAPPED too, where a TCP socket's
        // leaves the last error: `afunix2199.c` `rv-cancel-nothing`,
        // `ax-cancel-accept-socket`, #2199. Its CancelIo is TRUE and
        // leaves it, which KERNEL32 sees to: `afunix2290.c`.)
        if !(cancelled | blocked) && overlapped.is_none() && unix::is_unix(&ctx.shared.borrow(), socket) {
            ctx.shared.borrow_mut().last_error = 1168;
        }
        Some(cancelled | blocked)
    }

    fn cancel_thread(&self, ctx: &ApiContext, thread: u32) -> bool {
        blocking::cancel_thread(ctx, thread)
    }

    fn handle_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
        // (A socket used as a file, #1529; its object's name, #1552.)
        // (Its information calls, #1596.)
        // (The poll of `\Device\Afd`, its handles and its cancelling, #2289.)
        afd::call(ctx, memory, name, args)
            .or_else(|| config_change::call(ctx, memory, name, args)) // (#2265)
            .or_else(|| file_object::call(ctx, memory, name, args))
            .or_else(|| file_info::call(ctx, memory, name, args))
            .or_else(|| file_handle::call(ctx, memory, name, args))
    }

    // A socket handed to another process (#1551).
    fn share(&self, ctx: &ApiContext, handle: u32) -> Option<(&'static str, crate::win32::kobj::LeafObject)> {
        share::share(ctx, handle)
    }

    fn inheritable(&self, ctx: &ApiContext) -> Vec<u32> {
        share::inheritable(ctx)
    }

    fn take_in(&self, ctx: &ApiContext, handle: u32, kind: &str, object: &crate::win32::kobj::LeafObject) -> bool {
        share::take_in(ctx, handle, kind, object)
    }

    fn stream_read(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, length: usize) -> Option<Option<Vec<u8>>> {
        file_handle::stream_read(ctx, memory, handle, length)
    }

    fn stream_write(&self, ctx: &ApiContext, handle: u32, bytes: &[u8]) -> Option<Option<usize>> {
        file_handle::stream_write(ctx, handle, bytes)
    }

    fn file_object(&self, ctx: &ApiContext, handle: u32) -> Option<(u32, bool)> {
        // (A wait on a socket, #1552; on a handle of `\Device\Afd`, #2289.)
        afd::file_object(ctx, handle).or_else(|| config_change::file_object(ctx, handle)).or_else(|| file_object::of(ctx, handle))
    }

    fn bound_to_port(&self, ctx: &ApiContext, handle: u32, port: u32, key: u64) {
        share::bound(ctx, handle, port, key);
    }

    fn port_elsewhere(&self, ctx: &ApiContext, handle: u32) -> Option<(u32, u32, u64)> {
        share::bound_elsewhere(ctx, handle)
    }

    fn overlapped_handle(&self, ctx: &ApiContext, handle: u32) -> Option<bool> {
        if let Some(overlapped) = afd::overlapped(ctx, handle) {
            return Some(overlapped);
        }
        let socket = file_handle::socket_of(ctx, handle); // (a copy's, #1553)
        ctx.shared.borrow().ext.get::<WinSockState>().sockets.get(&socket).map(|entry| !entry.synchronous)
    }

    fn dialog_command(&self, ctx: &ApiContext, _memory: &mut dyn GuestMemory, dialog: u32, id: u32, code: u32) -> bool {
        // InternetErrorDlg's credential dialog (#1005).
        crate::win32::nt6::inet::dialog_command(ctx, dialog, id, code)
    }

    fn reset_for_process(&self, shared: &mut SharedState) {
        shared.ext.reset::<WinSockState>();
        shared.ext.reset::<unix::Sockets>(); // (#2175)
        shared.ext.reset::<events::Selections>();
        shared.ext.reset::<overlapped::Receives>();
        shared.ext.reset::<ex::Ex>();
        shared.ext.reset::<file_handle::Handles>();
        shared.ext.reset::<afd::Afd>(); // (#2289)
        condition::reset(shared); // (#2265)
        async_service::reset(shared);
        config_change::reset(shared);
        shared.ext.reset::<file_info::Files>();
        shared.ext.reset::<crate::win32::nt6::net::AddrWaits>();
        shared.ext.reset::<crate::win32::nt6::winhttp_requests::Handles>();
    }

    fn entry_points(&self, entries: &mut Vec<(String, String)>) {
        // The callback thread of WinHTTP's asynchronous handles (#527).
        entries.push(("KERNEL32.dll".to_owned(), crate::win32::nt6::winhttp_requests::CALLBACK_THREAD.to_owned()));
    }
}

mod asleep; // (#2254)
mod blocking; // (#1579)
mod events;
mod selection; // (#2667)
mod file_handle;
mod file_info; // (#1596)
mod file_object;
mod poll;
mod overlapped;
mod share;
mod stream_send; // (#1620)
mod stream_end; // (#1649)
pub(crate) mod thread_error;
mod loopback; // (#1645)
mod binds; // (#1575)
pub(crate) mod unreachable; // (#1546)
mod address_wait; // (#1706)
mod retry; // (#1736)
mod cmsg; // (#1550)
mod bsp_state; // (#2265)
mod shared_listeners; // (#2265)
mod async_service; // (#2265)
mod by_name; // (#2265)
mod condition; // (#2265)
mod config_change; // (#2265)
mod disconnect; // (#2265)
use self::share::Host;
pub(crate) mod ex;
mod afd; // (#2289)

#[cfg(test)]
mod ordinal_tests;
#[cfg(test)]
mod overlapped_tests;
#[cfg(test)]
mod high_tests; // (#1979)
#[cfg(test)]
mod ports_tests;
#[cfg(test)]
mod bound_connect_tests;
#[cfg(test)]
mod nonblocking_connect_tests; // (#2045)
#[cfg(test)]
mod host_name_tests; // (#2046)
#[cfg(test)]
#[path = "winsock/wsaconnect_tests.rs"]
mod wsaconnect_tests;
#[cfg(test)]
#[path = "winsock/msgsize_tests.rs"]
mod msgsize_tests;
#[cfg(test)]
#[path = "winsock/fionread_tests.rs"]
mod fionread_tests; // (#2022)
#[cfg(test)]
#[path = "winsock/ordinals_tests.rs"]
mod ordinals_tests;
#[cfg(test)]
#[path = "winsock/lockless_tests.rs"]
mod lockless_tests; // (#2372)
#[cfg(test)]
mod ws2265_tests;
#[cfg(test)]
mod name_spaces_tests; // (#2265)
#[cfg(test)]
mod startup_tests; // (#2265)

#[cfg(test)]
mod tests;

// AF_UNIX stream sockets (#2175): their calls, and the catalogue's entry
// (`ws2`).
pub(super) mod unix;
