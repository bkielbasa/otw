//! The Microsoft extension functions of a socket (#1531): AcceptEx and
//! GetAcceptExSockaddrs, ConnectEx, DisconnectEx, overlapped WSARecvFrom
//! and WSASendTo, WSARecvMsg and WSASendMsg, and the pointers to them
//! WSAIoctl(SIO_GET_EXTENSION_FUNCTION_POINTER) hands out, as
//! `bind1246.c ex1531` saw them on Windows Server 2025 and 2022 (32-bit
//! and 64-bit alike but for the layout of AcceptEx's addresses):
//!
//! - The lookup gives each of the eight functions for a TCP or a UDP
//!   socket, the bytes returned the pointer's size; a GUID it does not know
//!   is WSAEINVAL, no GUID or room short of a pointer WSAEFAULT, the count
//!   returned left as it was. mswsock.dll exports AcceptEx,
//!   GetAcceptExSockaddrs and TransmitFile by name, not ConnectEx,
//!   DisconnectEx or WSARecvMsg.
//! - AcceptEx, ConnectEx and DisconnectEx always pend (FALSE,
//!   WSA_IO_PENDING, the count left), even with a connection waiting; the
//!   packet goes to the port of the socket the call was made on (AcceptEx's
//!   listener) and, bound to a port with no event, Internal stays
//!   STATUS_PENDING until it is taken. A datagram receive pends when there
//!   is nothing there (or the datagram is longer than the buffers); one
//!   done in the call, and every send, is done in the call.
//! - Cancelled (CancelIoEx of the socket the call was made on, CancelIo),
//!   or the socket closed under it (the listener or the accept socket for
//!   AcceptEx): STATUS_CANCELLED, ERROR_OPERATION_ABORTED.
//! - A socket AcceptEx or ConnectEx connected has no peer (WSAENOTCONN) for
//!   getpeername until SO_UPDATE_ACCEPT_CONTEXT or SO_UPDATE_CONNECT_CONTEXT
//!   is set, and an accepted one no name either (WSAEINVAL); it sends and
//!   receives all the same. SO_CONNECT_TIME is the seconds it has been
//!   connected, 0xFFFFFFFF when it is not.
//!
//! What is under way is tried again in the leaf's poll, as overlapped
//! WSARecv is (`overlapped`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

mod accept;
mod connect;
mod datagrams;
mod transmit;
#[cfg(test)]
mod transmit_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod accept_tests;
#[cfg(test)]
mod connect_tests;
#[cfg(test)]
mod datagram_tests;

const WSA_IO_PENDING: u32 = 997;
const STATUS_CANCELLED: u64 = 0xC000_0120;
const STATUS_CONNECTION_RESET: u64 = 0xC000_020D;
const STATUS_CONNECTION_ABORTED: u64 = 0xC000_0241;
const SOL_SOCKET: u32 = 0xFFFF;
const SO_UPDATE_ACCEPT_CONTEXT: u32 = 0x700B;
const SO_CONNECT_TIME: u32 = 0x700C;
const SO_UPDATE_CONNECT_CONTEXT: u32 = 0x7010;

/// What SIO_GET_EXTENSION_FUNCTION_POINTER hands out: each GUID (its 16
/// bytes as the SDK's header has them, printed by `bind1246.c ex1531`)
/// and the function its pointer calls, in that DLL.
const FUNCTIONS: [([u8; 16], &str, &str); 8] = [
    (guid(0xb536_7df1, 0xcbac, 0x11cf, [0x95, 0xca, 0x00, 0x80, 0x5f, 0x48, 0xa1, 0x92]), "mswsock.dll", "AcceptEx"),
    (guid(0x25a2_07b9, 0xddf3, 0x4660, [0x8e, 0xe9, 0x76, 0xe5, 0x8c, 0x74, 0x06, 0x3e]), "mswsock.dll", "ConnectEx"),
    (guid(0xb536_7df2, 0xcbac, 0x11cf, [0x95, 0xca, 0x00, 0x80, 0x5f, 0x48, 0xa1, 0x92]), "mswsock.dll", "GetAcceptExSockaddrs"),
    (guid(0x7fda_2e11, 0x8630, 0x436f, [0xa0, 0x31, 0xf5, 0x36, 0xa6, 0xee, 0xc1, 0x57]), "mswsock.dll", "DisconnectEx"),
    (guid(0xb536_7df0, 0xcbac, 0x11cf, [0x95, 0xca, 0x00, 0x80, 0x5f, 0x48, 0xa1, 0x92]), "mswsock.dll", "TransmitFile"),
    (guid(0xd968_9da0, 0x1f90, 0x11d3, [0x99, 0x71, 0x00, 0xc0, 0x4f, 0x68, 0xc8, 0x76]), "mswsock.dll", "TransmitPackets"),
    (guid(0xf689_d7c8, 0x6f1f, 0x436b, [0x8a, 0x53, 0xe5, 0x4f, 0xe3, 0x51, 0xc3, 0x22]), "mswsock.dll", "WSARecvMsg"),
    (guid(0xa441_e712, 0x754f, 0x43ca, [0x84, 0xa7, 0x0d, 0xee, 0x44, 0xcf, 0x60, 0x6d]), "ws2_32.dll", "WSASendMsg"),
];

/// A GUID's bytes in memory.
const fn guid(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> [u8; 16] {
    let (a, b, c) = (data1.to_le_bytes(), data2.to_le_bytes(), data3.to_le_bytes());
    [a[0], a[1], a[2], a[3], b[0], b[1], c[0], c[1], data4[0], data4[1], data4[2], data4[3], data4[4], data4[5], data4[6], data4[7]]
}

/// The process's extension I/O under way, and what its sockets remember.
#[derive(Default)]
pub(crate) struct Ex {
    /// Under way, in the order made.
    ops: Vec<Op>,
    /// The TCP sockets `listen` was called on.
    listening: Vec<u32>,
    /// Sockets AcceptEx (true) or ConnectEx (false) connected whose
    /// SO_UPDATE_*_CONTEXT is not set yet.
    unupdated: Vec<(u32, bool)>,
    /// When each socket's connection was made (SO_CONNECT_TIME).
    connected_at: HashMap<u32, Instant>,
}

/// An operation under way: of `socket` (AcceptEx's listener), whose port
/// gets its packet.
struct Op {
    socket: u32,
    /// Whole: a 64-bit program's may be above 4 GiB (#1979).
    overlapped: u64,
    kind: Kind,
}

enum Kind {
    Accept(accept::Accept),
    Connect(connect::Connect),
    /// DisconnectEx (TF_REUSE_SOCKET: the socket can connect again).
    Disconnect(bool),
    Receive(datagrams::Receive),
    /// TransmitFile and TransmitPackets (#1547).
    Transmit(transmit::Transmit),
}

/// How an operation tried went.
enum Step {
    Waits,
    /// Ended: its status and bytes.
    Ends(u64, u32),
}

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "AcceptEx" | "GetAcceptExSockaddrs" => 8,
        "ConnectEx" => 7,
        "DisconnectEx" => 4,
        "WSARecvFrom" | "WSASendTo" => 9,
        "WSARecvMsg" => 5,
        "WSASendMsg" => 6,
        "TransmitFile" => 7,
        "TransmitPackets" => 6,
        _ => return None,
    })
}

/// The extension functions, and what of the others they change: `listen`
/// (AcceptEx needs it), SO_CONNECT_TIME, SO_UPDATE_ACCEPT_CONTEXT and
/// SO_UPDATE_CONNECT_CONTEXT, getpeername and getsockname of a socket not
/// updated yet; `None` for the rest.
pub(super) fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], count: usize) -> Option<ApiOutcome> {
    match name {
        "AcceptEx" => Some(accept::accept_ex(ctx, memory, args, count)),
        "GetAcceptExSockaddrs" => Some(accept::sockaddrs(ctx, memory, args, count)),
        "ConnectEx" => Some(connect::connect_ex(ctx, memory, args, count)),
        "DisconnectEx" => Some(connect::disconnect_ex(ctx, memory, args, count)),
        "WSARecvFrom" | "WSASendTo" | "WSARecvMsg" | "WSASendMsg" => Some(datagrams::call(ctx, memory, name, args, count)),
        "TransmitFile" => Some(transmit::transmit_file(ctx, memory, args, count)),
        "TransmitPackets" => Some(transmit::transmit_packets(ctx, memory, args, count)),
        "listen" => {
            let outcome = dispatch_once(ctx, memory, &name.to_owned(), args, count)?;
            if outcome.value == 0 {
                let mut shared = ctx.shared.borrow_mut();
                let listening = &mut shared.ext.get_mut::<Ex>().listening;
                if !listening.contains(&args[0]) {
                    listening.push(args[0]);
                }
            }
            Some(outcome)
        }
        "getsockopt" if args[1] == SOL_SOCKET && args[2] == SO_CONNECT_TIME => Some(connect_time(ctx, memory, args, count)),
        "setsockopt" if args[1] == SOL_SOCKET && matches!(args[2], SO_UPDATE_ACCEPT_CONTEXT | SO_UPDATE_CONNECT_CONTEXT) => Some(update(ctx, args, count)),
        "getpeername" | "getsockname" => {
            let accepted = ctx.shared.borrow().ext.find::<Ex>()?.unupdated.iter().find(|&&(s, _)| s == args[0])?.1;
            match name {
                "getpeername" => Some(error(ctx, WSAENOTCONN, SOCKET_ERROR, count)),
                _ if accepted => Some(error(ctx, WSAEINVAL, SOCKET_ERROR, count)),
                _ => None,
            }
        }
        _ => None,
    }
}

/// The call fails with `code` (WSAGetLastError's and GetLastError's).
fn error(ctx: &ApiContext, code: u32, value: u32, count: usize) -> ApiOutcome {
    set_last_error(ctx, code);
    ctx.shared.borrow_mut().last_error = code;
    ApiOutcome::new(value, count)
}

/// The call pends: FALSE (or SOCKET_ERROR) and WSA_IO_PENDING.
fn pends(ctx: &ApiContext, op: Op, value: u32, count: usize) -> ApiOutcome {
    ctx.shared.borrow_mut().ext.get_mut::<Ex>().ops.push(op);
    error(ctx, WSA_IO_PENDING, value, count)
}

/// WSAIoctl(socket, SIO_GET_EXTENSION_FUNCTION_POINTER, &guid, its size,
/// &pointer, its size, &returned, overlapped, routine).
pub(crate) fn lookup(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> ApiOutcome {
    let size = memory.ptr_size();
    // (The GUID, the pointer's place and the count whole, #1979.)
    let (input, input_length, output, output_length) = (whole_arg(ctx, args, 2), args[3], whole_arg(ctx, args, 4), args[5]);
    let returned = whole_arg(ctx, args, 6);
    if input == 0 || input_length < 16 || output == 0 || output_length < size {
        return error(ctx, WSAEFAULT, SOCKET_ERROR, 9);
    }
    let wanted = memory.read_bytes_at(input, 16).unwrap_or_default();
    let Some(&(_, dll, function)) = FUNCTIONS.iter().find(|(id, ..)| id[..] == wanted[..]) else {
        return error(ctx, WSAEINVAL, SOCKET_ERROR, 9);
    };
    let Some(thunk) = crate::win32::kernel32::dynamic_thunk(ctx, dll, function) else {
        return error(ctx, WSAEINVAL, SOCKET_ERROR, 9);
    };
    let _ = memory.write_ptr_at(output, u64::from(thunk));
    if returned != 0 {
        let _ = memory.write_u32_at(returned, size);
    }
    error(ctx, 0, 0, 9)
}

/// getsockopt(socket, SOL_SOCKET, SO_CONNECT_TIME, &seconds, &length).
fn connect_time(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], count: usize) -> ApiOutcome {
    let mut shared = ctx.shared.borrow_mut();
    let connected = match shared.ext.get_mut::<WinSockState>().sockets.get_mut(&args[0]) {
        None => {
            drop(shared);
            return error(ctx, WSAENOTSOCK, SOCKET_ERROR, count);
        }
        Some(entry) => matches!(entry.kind, GuestSocket::TcpStream(_)) && !still_connecting(entry),
    };
    let ex = shared.ext.get_mut::<Ex>();
    let seconds = if connected {
        // (One `connect` or `accept` made: from when it was first asked.)
        ex.connected_at.entry(args[0]).or_insert_with(Instant::now).elapsed().as_secs().min(u64::from(u32::MAX - 1)) as u32
    } else {
        u32::MAX
    };
    drop(shared);
    // (The value and its length whole: a 64-bit program's may be above
    // 4 GiB, #2375.)
    let (value, length) = (whole_arg(ctx, args, 3), whole_arg(ctx, args, 4));
    let Some(room) = (value != 0 && length != 0).then(|| memory.read_u32_at(length)).flatten() else {
        return error(ctx, WSAEFAULT, SOCKET_ERROR, count);
    };
    if (room as i32) < 4 || memory.write_u32_at(value, seconds).is_none() || memory.write_u32_at(length, 4).is_none() {
        return error(ctx, WSAEFAULT, SOCKET_ERROR, count);
    }
    error(ctx, 0, 0, count)
}

/// setsockopt(socket, SOL_SOCKET, SO_UPDATE_ACCEPT_CONTEXT (&listener,
/// its size) or SO_UPDATE_CONNECT_CONTEXT (NULL, 0)): the socket has its
/// names from now.
fn update(ctx: &ApiContext, args: &[u32], count: usize) -> ApiOutcome {
    if !ctx.shared.borrow().ext.get::<WinSockState>().sockets.contains_key(&args[0]) {
        return error(ctx, WSAENOTSOCK, SOCKET_ERROR, count);
    }
    let pointer = if ctx.shared.borrow().x64 { 8 } else { 4 };
    if args[2] == SO_UPDATE_ACCEPT_CONTEXT && args[4] < pointer {
        return error(ctx, WSAEFAULT, SOCKET_ERROR, count);
    }
    ctx.shared.borrow_mut().ext.get_mut::<Ex>().unupdated.retain(|&(s, _)| s != args[0]);
    error(ctx, 0, 0, count)
}

/// A socket AcceptEx or ConnectEx (or WSAConnectByName) connected
/// (`accepted`: AcceptEx).
pub(super) fn connected(ctx: &ApiContext, socket: u32, accepted: bool) {
    let mut shared = ctx.shared.borrow_mut();
    let ex = shared.ext.get_mut::<Ex>();
    ex.unupdated.retain(|&(s, _)| s != socket);
    ex.unupdated.push((socket, accepted));
    ex.connected_at.insert(socket, Instant::now());
}

/// The NTSTATUS an operation a WinSock error ended has.
fn status_of(error: u32) -> u64 {
    match error {
        WSAECONNRESET => STATUS_CONNECTION_RESET,
        _ => STATUS_CONNECTION_ABORTED,
    }
}

/// The operations under way tried again: those that end get their status,
/// bytes, event and packet.
pub(super) fn poll(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    if ctx.shared.borrow().ext.find::<Ex>().is_none_or(|ex| ex.ops.is_empty()) {
        return;
    }
    let mut under_way = std::mem::take(&mut ctx.shared.borrow_mut().ext.get_mut::<Ex>().ops);
    accept::newest_first(&ctx.shared.borrow(), &mut under_way);
    // (The program's WSAGetLastError stays what its own call left.)
    let last_error = ctx.shared.borrow().ext.get::<WinSockState>().last_error;
    let mut waiting: Vec<Op> = Vec::new();
    for mut op in under_way {
        // A datagram receive behind one of its socket's that waits, waits.
        let behind = matches!(op.kind, Kind::Receive(_)) && waiting.iter().any(|w| w.socket == op.socket && matches!(w.kind, Kind::Receive(_)));
        let step = if behind {
            Step::Waits
        } else {
            match &mut op.kind {
                Kind::Accept(accept) => accept::step(ctx, memory, op.socket, accept),
                Kind::Connect(connect) => connect::step(ctx, memory, op.socket, connect),
                Kind::Disconnect(reuse) => connect::disconnected(ctx, op.socket, *reuse),
                Kind::Receive(receive) => datagrams::step(ctx, memory, op.socket, receive),
                Kind::Transmit(transmit) => transmit::step(ctx, memory, op.socket, transmit),
            }
        };
        match step {
            Step::Waits => waiting.push(op),
            Step::Ends(status, bytes) => crate::win32::kernel32::end_handle_io(ctx, memory, op.socket, op.overlapped, status, bytes, false, true),
        }
    }
    // (Those made meanwhile, by a callback, after.)
    accept::newest_first(&ctx.shared.borrow(), &mut waiting);
    let mut shared = ctx.shared.borrow_mut();
    shared.ext.get_mut::<WinSockState>().last_error = last_error;
    let ops = &mut shared.ext.get_mut::<Ex>().ops;
    waiting.append(ops);
    *ops = waiting;
}

/// Whether anything is under way (the process's waits come back for it).
/// Not an AF_UNIX socket's: what its peer does wakes the process (#2199).
pub(super) fn busy(ctx: &ApiContext) -> bool {
    let shared = ctx.shared.borrow();
    shared.ext.find::<Ex>().is_some_and(|ex| ex.ops.iter().any(|op| !unix::is_unix(&shared, op.socket)))
}

/// Whether `overlapped`'s operation of `socket` (or with it as AcceptEx's
/// accept socket) is under way.
pub(super) fn pending(ctx: &ApiContext, socket: u32, overlapped: u64) -> bool {
    ctx.shared.borrow().ext.find::<Ex>().is_some_and(|ex| ex.ops.iter().any(|op| op.overlapped == overlapped && (op.socket == socket || accept::of(&op.kind) == Some(socket))))
}

/// End the operations `ours` picks with STATUS_CANCELLED: whether there
/// were any.
fn cancel_where(ctx: &ApiContext, memory: &mut dyn GuestMemory, ours: impl Fn(&Op) -> bool) -> bool {
    let ended: Vec<Op> = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(ex) = shared.ext.find_mut::<Ex>() else {
            return false;
        };
        let (ended, kept) = std::mem::take(&mut ex.ops).into_iter().partition(|op| ours(op));
        ex.ops = kept;
        ended
    };
    for op in &ended {
        crate::win32::kernel32::end_handle_io(ctx, memory, op.socket, op.overlapped, STATUS_CANCELLED, 0, false, true);
    }
    !ended.is_empty()
}

/// CancelIo or CancelIoEx of `socket`: its operations (AcceptEx's are its
/// listener's, not its accept socket's) end cancelled.
pub(super) fn cancel(ctx: &ApiContext, memory: &mut dyn GuestMemory, socket: u32, overlapped: Option<u64>) -> bool {
    // (A synchronous TransmitFile's or TransmitPackets' too, #1646.)
    let synchronous = overlapped.is_none() && transmit::cancel_synchronous(ctx, socket);
    synchronous | cancel_where(ctx, memory, |op| op.socket == socket && overlapped.is_none_or(|o| o == op.overlapped))
}

/// closesocket of `socket`: its operations, and the AcceptEx it is the
/// accept socket of, end cancelled (before its port binding goes); what it
/// remembers goes.
pub(super) fn closed(ctx: &ApiContext, memory: &mut dyn GuestMemory, socket: u32) {
    cancel_where(ctx, memory, |op| op.socket == socket || accept::of(&op.kind) == Some(socket));
    transmit::closed(ctx, socket);
    if let Some(ex) = ctx.shared.borrow_mut().ext.find_mut::<Ex>() {
        ex.listening.retain(|&s| s != socket);
        ex.unupdated.retain(|&(s, _)| s != socket);
        ex.connected_at.remove(&socket);
    }
}
