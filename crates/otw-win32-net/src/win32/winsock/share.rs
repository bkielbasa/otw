//! A socket handed to another process (#1551), as `bind1246.c share1551`
//! (and `sock1529`'s child) saw it on Windows Server 2025 and 2022, 32-bit
//! and 64-bit alike:
//!
//! - A child started with bInheritHandles gets every inheritable socket at
//!   its number (sockets are inheritable unless made with
//!   WSA_FLAG_NO_HANDLE_INHERIT), FILE_TYPE_PIPE, inherited itself; one given
//!   as its standard handles is read and written there (ReadFile, WriteFile,
//!   the C runtime's stdio), an overlapped one's ReadFile and WriteFile
//!   without an OVERLAPPED failing as in its parent (`sock-child`).
//! - DuplicateHandle into another process gives that one a handle to the
//!   same socket; so does WSADuplicateSocketA/W, whose WSAPROTOCOL_INFO is
//!   the provider's with dwProviderReserved that handle, which WSASocket
//!   (FROM_PROTOCOL_INFO) in the target answers (the same value each time;
//!   one never taken in keeps the socket open). Refused: no socket
//!   WSAENOTSOCK, no structure WSAEFAULT, no such process (0 too) WSAEINVAL.
//! - What is one for every process: the connection, the data, the listen
//!   queue (each connection accepted by one of them), the non-blocking mode
//!   (FIONBIO in one is the other's: `inherit-changed`), the completion port
//!   it is bound to (a second binding, in any process, ERROR_INVALID_PARAMETER).
//!   What each process has its own of, as it was at the hand-over:
//!   SO_RCVTIMEO (the parent's later change is not the child's), its
//!   WSAAsyncSelect or WSAEventSelect registration, the overlapped I/O it
//!   starts (with an event in the child, done there).
//! - The socket closes when its last handle in any process does: closesocket
//!   or CloseHandle in one leaves the others working; a process that ends
//!   lets go of its handles.
//!
//! Here the host socket is `Arc`-held ([`Host`]): a process's entry and the
//! object handed out (`kobj`'s [`Object::Leaf`](crate::win32::kobj::Object),
//! which the receiving process's WinSock takes in when it first uses the
//! handle, or as it is made for an inherited one) each hold it, and the host
//! closes it with the last. The process that bound it to a port, the port
//! and the key are kept with the host socket ([`Live`]): another process's
//! overlapped I/O of it ends there (its OVERLAPPED written, its event set)
//! and posts its packet to that port (`share-iocp-packet0`, #1574). Not
//! done: a stream socket handed out before it is bound or connected is
//! each process's own from then on (it has no host socket yet). A shared
//! host socket stays non-blocking on the host (each process's calls wait
//! as they do for every blocking socket), so that one process's wait never
//! holds up another's call.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use super::*;
use crate::win32::kobj::{self, LeafObject};

/// What `kobj` calls a socket's object.
pub(super) const KIND: &str = "socket";

/// What every process with a handle to a host socket sees the same.
#[derive(Default)]
pub(super) struct Live {
    /// FIONBIO.
    nonblocking: AtomicBool,
    /// Bound to a completion port (by any process).
    port_bound: AtomicBool,
    /// The process that bound it, its port and the key (#1574): where
    /// the packets of every process's I/O of it go.
    binding: std::sync::Mutex<Option<(u32, u32, u64)>>,
    /// A UDP socket's datagrams taken off the host socket and not yet read
    /// (`hold_datagrams`, #1618), in order, with where each came from.
    held: std::sync::Mutex<VecDeque<(Vec<u8>, SocketAddr)>>,
    /// A UDP socket's ICMP port unreachable reports (#1546).
    reports: super::unreachable::Reports,
}

impl Host<UdpSocket> {
    /// The datagrams held for the program (every process's hold of the
    /// socket sees the same).
    pub(super) fn held(&self) -> std::sync::MutexGuard<'_, VecDeque<(Vec<u8>, SocketAddr)>> {
        self.inner.live.held.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Its reports of datagrams that found no one (#1546).
    pub(super) fn reports(&self) -> &super::unreachable::Reports {
        &self.inner.live.reports
    }
}

/// A host socket and its shared state.
pub(super) struct Inner<T> {
    socket: T,
    live: Live,
}

/// A process's hold of a host socket: the socket itself while no other
/// process has it, shared once one does.
pub(super) struct Host<T> {
    inner: Arc<Inner<T>>,
    /// The mode the process's calls last asked of the host socket.
    wanted: AtomicBool,
}

/// The host sockets' non-blocking mode.
pub(super) trait Mode {
    fn set_mode(&self, nonblocking: bool) -> io::Result<()>;
    /// Put the socket under the system's watcher, which tells
    /// `kobj::socket_activity` whenever something happens to it: what
    /// wakes the threads waiting for sockets (#2254).
    fn watch(&self);
}

impl Mode for TcpStream {
    fn set_mode(&self, nonblocking: bool) -> io::Result<()> {
        self.set_nonblocking(nonblocking)
    }
    fn watch(&self) {
        crate::platform::net_watch::watch(self, crate::win32::kobj::socket_activity);
    }
}

impl Mode for TcpListener {
    fn set_mode(&self, nonblocking: bool) -> io::Result<()> {
        self.set_nonblocking(nonblocking)
    }
    fn watch(&self) {
        crate::platform::net_watch::watch(self, crate::win32::kobj::socket_activity);
    }
}

impl Mode for UdpSocket {
    fn set_mode(&self, nonblocking: bool) -> io::Result<()> {
        self.set_nonblocking(nonblocking)
    }
    fn watch(&self) {
        crate::platform::net_watch::watch(self, crate::win32::kobj::socket_activity);
    }
}

impl<T: Mode> Host<T> {
    pub(super) fn new(socket: T) -> Self {
        socket.watch();
        Self { inner: Arc::new(Inner { socket, live: Live::default() }), wanted: AtomicBool::new(false) }
    }

    fn of(inner: Arc<Inner<T>>) -> Self {
        let wanted = AtomicBool::new(inner.live.nonblocking.load(Relaxed));
        Self { inner, wanted }
    }

    /// Whether another process (or an object handed out) holds it too.
    pub(super) fn shared(&self) -> bool {
        Arc::strong_count(&self.inner) > 1
    }

    /// The host socket waits (`on` false) or not; a shared one never does
    /// on the host (its calls wait in WinSock's loops, or in [`Self::wait`]).
    pub(super) fn set_nonblocking(&self, on: bool) -> io::Result<()> {
        self.wanted.store(on, Relaxed);
        self.inner.socket.set_mode(on || self.shared())
    }

    /// `op` again while a shared socket asked to wait would block (with
    /// the process's lock, as a host socket that waits would be).
    fn wait<R>(&self, mut op: impl FnMut(&T) -> io::Result<R>) -> io::Result<R> {
        loop {
            match op(&self.inner.socket) {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock && !self.wanted.load(Relaxed) && self.shared() => {
                    std::thread::sleep(Duration::from_millis(1));
                }
                other => return other,
            }
        }
    }
}

impl<T> std::ops::Deref for Host<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.inner.socket
    }
}

impl Read for Host<TcpStream> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.wait(|mut stream| stream.read(buffer))
    }
}

impl Write for Host<TcpStream> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.wait(|mut stream| stream.write(bytes))
    }

    fn flush(&mut self) -> io::Result<()> {
        (&self.inner.socket).flush()
    }
}

impl GuestSocket {
    /// Its state every process shares, and whether another holds it.
    fn live(&self) -> Option<(&Live, bool)> {
        match self {
            GuestSocket::TcpListener { listener, .. } => Some((&listener.inner.live, listener.shared())),
            GuestSocket::TcpStream(stream) => Some((&stream.inner.live, stream.shared())),
            GuestSocket::Udp(socket) => Some((&socket.inner.live, socket.shared())),
            GuestSocket::Unbound { .. } | GuestSocket::Unix => None,
        }
    }
}

/// The host socket of a socket handed out.
enum GivenKind {
    Unbound { af: i32, kind: i32, protocol: i32 },
    Listener(Arc<Inner<TcpListener>>),
    Stream(Arc<Inner<TcpStream>>),
    Udp(Arc<Inner<UdpSocket>>),
}

/// A socket handed to another process: its host socket, and its state as
/// it was then (what is each process's own from then on).
struct Given {
    kind: GivenKind,
    nonblocking: bool,
    local_addr: Option<SocketAddrV4>,
    remote_addr: Option<SocketAddrV4>,
    connecting: bool,
    error: u32,
    listens: bool,
    peers: Vec<SocketAddrV4>,
    receive_timeout: Option<Duration>,
    send_timeout: Option<Duration>,
    synchronous: bool,
    port_bound: bool,
}

/// The object for another process of the socket `handle` names (a copy's
/// too), its host socket shared from now on; `None`: no socket.
pub(super) fn share(ctx: &ApiContext, handle: u32) -> Option<(&'static str, LeafObject)> {
    let socket = file_handle::socket_of(ctx, handle);
    // (The port this process bound it to, before it had a host socket
    // too: the other process's packets go there, #1574.)
    let mine = crate::win32::kernel32::handle_port(ctx, handle).or_else(|| crate::win32::kernel32::handle_port(ctx, socket));
    let mut shared = ctx.shared.borrow_mut();
    let pid = shared.pid;
    if !shared.stand_ins.contains_key(&handle) {
        return None;
    }
    let entry = shared.ext.get_mut::<WinSockState>().entry(socket)?;
    let kind = match &entry.kind {
        &GuestSocket::Unbound { af, kind, protocol } => GivenKind::Unbound { af, kind, protocol },
        GuestSocket::TcpListener { listener, .. } => GivenKind::Listener(listener.inner.clone()),
        GuestSocket::TcpStream(stream) => GivenKind::Stream(stream.inner.clone()),
        GuestSocket::Udp(socket) => GivenKind::Udp(socket.inner.clone()),
        // (An AF_UNIX socket is not handed to another process yet.)
        GuestSocket::Unix => return None,
    };
    if let Some((live, _)) = entry.kind.live() {
        live.nonblocking.store(entry.nonblocking, Relaxed);
        live.port_bound.fetch_or(entry.port_bound, Relaxed);
        if let Some((port, key)) = mine {
            *live.binding.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some((pid, port, key));
        }
    }
    // Shared now: non-blocking on the host.
    set_system_nonblocking(entry, entry.nonblocking);
    let given = Given {
        kind,
        nonblocking: entry.nonblocking,
        local_addr: entry.local_addr,
        remote_addr: entry.remote_addr,
        connecting: entry.connecting,
        error: entry.error,
        listens: entry.listens,
        peers: entry.peers.clone(),
        receive_timeout: entry.receive_timeout,
        send_timeout: entry.unsent.timeout,
        synchronous: entry.synchronous,
        port_bound: entry.port_bound,
    };
    Some((KIND, Arc::new(given)))
}

/// Take in `object` (another process's socket) as this process's socket
/// `handle`: whether it was one.
pub(super) fn take_in(ctx: &ApiContext, handle: u32, kind: &str, object: &LeafObject) -> bool {
    let Some(given) = object.downcast_ref::<Given>().filter(|_| kind == KIND) else {
        return false;
    };
    let socket = match &given.kind {
        &GivenKind::Unbound { af, kind, protocol } => GuestSocket::Unbound { af, kind, protocol },
        GivenKind::Listener(inner) => GuestSocket::TcpListener { listener: Host::of(inner.clone()), pending: VecDeque::new() },
        GivenKind::Stream(inner) => GuestSocket::TcpStream(Host::of(inner.clone())),
        GivenKind::Udp(inner) => GuestSocket::Udp(Host::of(inner.clone())),
    };
    let nonblocking = socket.live().map_or(given.nonblocking, |(live, _)| live.nonblocking.load(Relaxed));
    let pid = {
        let mut shared = ctx.shared.borrow_mut();
        let state = shared.ext.get_mut::<WinSockState>();
        state.insert(handle, socket, nonblocking);
        let entry = state.entry(handle).expect("inserted");
        entry.local_addr = given.local_addr;
        entry.remote_addr = given.remote_addr;
        entry.connecting = given.connecting;
        entry.error = given.error;
        entry.listens = given.listens;
        entry.peers = given.peers.clone();
        entry.receive_timeout = given.receive_timeout;
        entry.unsent.timeout = given.send_timeout;
        entry.synchronous = given.synchronous;
        entry.port_bound = given.port_bound;
        set_system_nonblocking(entry, nonblocking);
        shared.stand_ins.insert(handle, KIND);
        shared.pinned.insert(handle);
        shared.pid
    };
    // A handle of `kobj`'s: closed there with the socket, inherited as it
    // says.
    if (kobj::FIRST_HANDLE..kobj::END_HANDLE).contains(&handle) {
        let inherited = kobj::with(|k| k.inheritable(pid).contains(&handle));
        let mut shared = ctx.shared.borrow_mut();
        let handles = shared.ext.get_mut::<file_handle::Handles>();
        handles.kobj.insert(handle);
        if !inherited {
            handles.private.insert(handle);
        }
    }
    true
}

/// This process's sockets (and copies) a child started with
/// bInheritHandles gets at their numbers: the inheritable ones that are
/// no `kobj` handles (those go as `kobj`'s do).
pub(super) fn inheritable(ctx: &ApiContext) -> Vec<u32> {
    let shared = ctx.shared.borrow();
    let Some(state) = shared.ext.find::<WinSockState>() else {
        return Vec::new();
    };
    let handles = shared.ext.find::<file_handle::Handles>();
    let mut all: Vec<u32> = state.sockets.keys().copied().chain(handles.iter().flat_map(|h| h.copies.keys().copied())).collect();
    all.retain(|h| *h < kobj::FIRST_HANDLE && handles.is_none_or(|handles| !handles.private.contains(h) && !handles.gone.contains(h)));
    all.sort_unstable();
    all
}

/// A WinSock call on `socket` starts: a shared socket's non-blocking mode
/// as another process may have set it. What it is, for [`after_call`].
pub(super) fn before_call(ctx: &ApiContext, socket: u32) -> Option<bool> {
    let mut shared = ctx.shared.borrow_mut();
    let entry = shared.ext.find_mut::<WinSockState>()?.entry(socket)?;
    let (live, true) = entry.kind.live()? else {
        return None;
    };
    entry.nonblocking = live.nonblocking.load(Relaxed);
    Some(entry.nonblocking)
}

/// The call has ended: the mode it set is every process's.
pub(super) fn after_call(ctx: &ApiContext, socket: u32, before: Option<bool>) {
    let Some(before) = before else { return };
    let mut shared = ctx.shared.borrow_mut();
    let Some(entry) = shared.ext.find_mut::<WinSockState>().and_then(|state| state.entry(socket)) else {
        return;
    };
    if entry.nonblocking != before {
        if let Some((live, _)) = entry.kind.live() {
            live.nonblocking.store(entry.nonblocking, Relaxed);
        }
    }
}

/// Whether `entry`'s socket is bound to a completion port, by this
/// process or another; `bind` marks it so.
pub(super) fn port_bound(entry: &mut SocketEntry, bind: bool) -> bool {
    let shared = entry.kind.live().is_some_and(|(live, _)| live.port_bound.load(Relaxed));
    let bound = entry.port_bound || shared;
    if bind && !bound {
        entry.port_bound = true;
        if let Some((live, _)) = entry.kind.live() {
            live.port_bound.store(true, Relaxed);
        }
    }
    bound
}

/// The socket `handle` names (or its copy) is bound to this process's
/// `port` with `key`: every process's I/O of it posts there (#1574).
pub(super) fn bound(ctx: &ApiContext, handle: u32, port: u32, key: u64) {
    let socket = file_handle::socket_of(ctx, handle);
    let mut shared = ctx.shared.borrow_mut();
    let pid = shared.pid;
    let Some((live, _)) = shared.ext.find_mut::<WinSockState>().and_then(|state| state.entry(socket)).and_then(|entry| entry.kind.live()) else {
        return;
    };
    *live.binding.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some((pid, port, key));
}

/// The process, port and key another process bound the socket `handle`
/// names to, if one did (#1574).
pub(super) fn bound_elsewhere(ctx: &ApiContext, handle: u32) -> Option<(u32, u32, u64)> {
    let socket = file_handle::socket_of(ctx, handle);
    let mut shared = ctx.shared.borrow_mut();
    let pid = shared.pid;
    let (live, _) = shared.ext.find_mut::<WinSockState>()?.entry(socket)?.kind.live()?;
    let binding = *live.binding.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    binding.filter(|&(owner, ..)| owner != pid)
}

/// WSADuplicateSocketA/W(socket, pid, &info), and WSASocketA/W taking a
/// socket from a WSAPROTOCOL_INFO: their outcome; `Err` the arguments to
/// go on with (FROM_PROTOCOL_INFO's taken from the structure).
pub(super) fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], count: usize) -> Option<Result<ApiOutcome, Vec<u32>>> {
    match name {
        "WSADuplicateSocketA" | "WSADuplicateSocketW" => Some(Ok(duplicate(ctx, memory, name == "WSADuplicateSocketW", args, count))),
        "WSASocketA" | "WSASocketW" if crate::win32::x64::whole_arg(ctx, args, 3) != 0 => from_info(ctx, memory, args, count),
        _ => None,
    }
}

/// FROM_PROTOCOL_INFO.
const FROM_PROTOCOL_INFO: u32 = u32::MAX;
/// WSAPROTOCOL_INFO's dwProviderReserved, iAddressFamily, iSocketType and
/// iProtocol.
const RESERVED_AT: u32 = 112;
const FAMILY_AT: u32 = 76;
const TYPE_AT: u32 = 88;
const PROTOCOL_AT: u32 = 92;

fn wsa_fail(ctx: &ApiContext, error: u32, count: usize) -> ApiOutcome {
    set_last_error(ctx, error);
    ApiOutcome::new(SOCKET_ERROR, count)
}

fn duplicate(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, args: &[u32], count: usize) -> ApiOutcome {
    // (The WSAPROTOCOL_INFO whole, #2028.)
    let (socket, pid, info) = (args[0], args[1], crate::win32::x64::whole_arg(ctx, args, 2));
    let Some(kind) = socket_kind(ctx, socket) else {
        return wsa_fail(ctx, WSAENOTSOCK, count);
    };
    if info == 0 {
        return wsa_fail(ctx, WSAEFAULT, count);
    }
    let me = ctx.shared.borrow().pid;
    if pid == 0 || (pid != me && !kobj::with(|k| k.processes.get(&pid).is_some_and(|process| process.exit.is_none()))) {
        return wsa_fail(ctx, WSAEINVAL, count);
    }
    let Some((leaf, object)) = share(ctx, socket) else {
        return wsa_fail(ctx, WSAENOTSOCK, count);
    };
    let Some(handle) = kobj::with(|k| {
        let handle = k.create(pid, kobj::Object::Leaf { kind: leaf, object })?;
        k.set_inheritable(pid, handle, true);
        Some(handle)
    }) else {
        return wsa_fail(ctx, WSAENOBUFS, count);
    };
    let provider = super::super::ws2::PROVIDERS.iter().find(|p| p.kind == kind).unwrap_or(&super::super::ws2::PROVIDERS[0]);
    let mut bytes = provider.info(wide);
    bytes[RESERVED_AT as usize..RESERVED_AT as usize + 4].copy_from_slice(&handle.to_le_bytes());
    if memory.write_bytes_at(info, &bytes).is_none() {
        return wsa_fail(ctx, WSAEFAULT, count);
    }
    set_last_error(ctx, 0);
    ApiOutcome::new(0, count)
}

/// SOCK_STREAM or SOCK_DGRAM of `socket`, None if it is none.
fn socket_kind(ctx: &ApiContext, socket: u32) -> Option<i32> {
    super::socket(ctx, socket).map(|socket| socket.kind)
}

/// WSASocket(af, type, protocol, &info, group, flags) with a structure:
/// the socket its dwProviderReserved names (one WSADuplicateSocket gave
/// this process), taken in if it was not yet, the same value each time;
/// else a new socket, FROM_PROTOCOL_INFO's arguments the structure's.
fn from_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], count: usize) -> Option<Result<ApiOutcome, Vec<u32>>> {
    // (WSAPROTOCOL_INFO whole: a 64-bit program's may be above 4 GiB,
    // #2028.)
    let info = crate::win32::x64::whole_arg(ctx, args, 3);
    let reserved = memory.read_u32_at(info + u64::from(RESERVED_AT)).unwrap_or(0);
    let me = ctx.shared.borrow().pid;
    let given = (kobj::FIRST_HANDLE..kobj::END_HANDLE).contains(&reserved).then(|| kobj::with(|k| match k.get(me, reserved) {
        Some(kobj::Object::Leaf { kind, object }) => Some((*kind, object.clone())),
        _ => None,
    }));
    if let Some((kind, object)) = given.flatten() {
        let known = ctx.shared.borrow().ext.find::<WinSockState>().is_some_and(|state| state.sockets.contains_key(&reserved));
        if known || take_in(ctx, reserved, kind, &object) {
            if args[5] & file_handle::WSA_FLAG_NO_HANDLE_INHERIT != 0 {
                ctx.shared.borrow_mut().ext.get_mut::<file_handle::Handles>().private.insert(reserved);
                kobj::with(|k| k.set_inheritable(me, reserved, false));
            }
            set_last_error(ctx, 0);
            return Some(Ok(ApiOutcome::new(reserved, count)));
        }
    }
    let mut own = args.to_vec();
    for (at, place) in [(0, FAMILY_AT), (1, TYPE_AT), (2, PROTOCOL_AT)] {
        if own[at] == FROM_PROTOCOL_INFO {
            own[at] = memory.read_u32_at(info + u64::from(place)).unwrap_or(0);
        }
    }
    (own != args).then_some(Err(own))
}

#[cfg(test)]
#[path = "share_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "share_high_tests.rs"]
mod high_tests;
