//! WSARecvFrom, WSASendTo, WSARecvMsg and WSASendMsg (#1531), as
//! `bind1246.c ex1531` saw them for a UDP socket:
//!
//! - A receive of a datagram there already is done in the call: 0, the
//!   bytes, Internal 0, the sender and its length (16) written, a packet
//!   posted (Internal not held back for it). With nothing there it pends
//!   (the length of the sender left as it was) and ends when one comes,
//!   Internal held STATUS_PENDING until the packet is taken. A datagram
//!   longer than the buffers pends even when it is there and ends with the
//!   buffers filled, STATUS_BUFFER_OVERFLOW (ERROR_MORE_DATA;
//!   WSAGetOverlappedResult WSAEMSGSIZE, the flags left).
//! - Room for the sender short of 16 bytes, or a destination shorter than
//!   16, is WSAEFAULT, Internal untouched.
//! - Cancelled, or the socket closed under it: STATUS_CANCELLED.
//! - WSARecvMsg writes the sender's length and the flags (0; MSG_TRUNC of
//!   a datagram longer than the buffers, `ms1665`, #1665) into the WSAMSG,
//!   and the control messages the socket asked for (`cmsg`, #1550), with
//!   none Control.len 0 (`cm1785`, #1785); a NULL control
//!   buffer with a length, or one of length 0, is WSAEFAULT. Of a TCP
//!   socket it is WSAEINVAL. Without an OVERLAPPED a datagram
//!   longer than the buffer fails with WSAEMSGSIZE, its start there and
//!   the count said.
//!
//! Without an OVERLAPPED (or of a socket without overlapped I/O) they are
//! recvfrom and sendto, a blocking receive waiting as recvfrom does; of a
//! TCP socket WSARecvFrom and WSASendTo are WSARecv and WSASend.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const STATUS_BUFFER_OVERFLOW: u64 = 0x8000_0005;
/// What an ICMP port unreachable ends a receive with (`udp-reset-pending`;
/// the host does not say so for an unconnected socket: #1546).
const STATUS_PORT_UNREACHABLE: u64 = 0xC000_023F;
const MSG_PEEK: u32 = 0x02;
const MSG_TRUNC: u32 = 0x0100;
const MSG_CTRUNC: u32 = 0x0200;

/// A datagram receive under way. Its places are whole: a 64-bit program's
/// may be above 4 GiB (#1979).
pub(in super::super) struct Receive {
    buffers: Vec<(u64, u32)>,
    flags: u32,
    /// Where the sender goes, and its length (0: not asked for).
    from: u64,
    from_length: u64,
    /// WSARecvMsg's WSAMSG (0: WSARecvFrom).
    message: u64,
    /// Ended in the call with a datagram longer than the buffers (the
    /// bytes put in them): it ends so at the next poll (#1665).
    overflow: Option<u32>,
}

/// What a call was given: the socket, the buffers, the flags (WSARecvFrom:
/// their address), the address and where its length is (WSASendTo: the
/// length), `&bytes`, the OVERLAPPED and WSARecvMsg's WSAMSG; the places
/// whole (#1979).
struct Call {
    socket: u32,
    buffers: Vec<(u64, u32)>,
    flags: u32,
    flags_at: u64,
    address: u64,
    address_length: u64,
    bytes: u64,
    overlapped: u64,
    message: u64,
}

/// A WSAMSG's fields: the name, where its length is, the WSABUFs and their
/// count, and where the flags are.
fn message(memory: &mut dyn GuestMemory, at: u64) -> (u64, u64, u64, u32, u64) {
    if memory.ptr_size() == 8 {
        let name = memory.read_ptr_at(at).unwrap_or(0);
        let buffers = memory.read_ptr_at(at + 16).unwrap_or(0);
        (name, at + 8, buffers, memory.read_u32_at(at + 24).unwrap_or(0), at + 48)
    } else {
        let read = |memory: &mut dyn GuestMemory, va: u64| memory.read_u32_at(va).unwrap_or(0);
        (u64::from(read(memory, at)), at + 4, u64::from(read(memory, at + 8)), read(memory, at + 12), at + 24)
    }
}

/// A WSAMSG's Control: where its length is, the length, the buffer.
fn control(memory: &mut dyn GuestMemory, at: u64) -> (u64, u32, u64) {
    let (length_at, buffer) = if memory.ptr_size() == 8 { (at + 32, memory.read_ptr_at(at + 40).unwrap_or(0)) } else { (at + 16, u64::from(memory.read_u32_at(at + 20).unwrap_or(0))) };
    (length_at, memory.read_u32_at(length_at).unwrap_or(0), buffer)
}

/// Whether WSARecvMsg refuses a WSAMSG's Control with WSAEFAULT: a NULL
/// buffer with a length, or a buffer of length 0 (`bind1246 cm1785`:
/// `-null`, `-zero`; none and 0 is no control data asked for).
pub(super) fn control_refused(length: u32, buffer: u64) -> bool {
    (buffer == 0) != (length == 0)
}

/// A datagram from `from` taken by WSARecvMsg of `socket`: the control
/// messages it asked for (IP_PKTINFO and the like, `cmsg`, #1550) into
/// the WSAMSG's Control and Control.len their length; whether they fit
/// (else MSG_CTRUNC). Without those options Control.len is 0 and the
/// buffer left as it was (`bind1246 cm1785`: `-none`): Firefox's QUIC
/// code walks the control data by each header's length, and Control.len
/// left as the program passed it, over bytes never written, was a header
/// of length 0 it walked for good, one processor spinning and its socket
/// thread stuck (#1785).
fn control_data(ctx: &ApiContext, memory: &mut dyn GuestMemory, message: u64, socket: u32, from: Option<SocketAddrV4>) -> bool {
    let (length_at, room, buffer) = control(memory, message);
    let (asked, local) = ctx.shared.borrow().ext.find::<WinSockState>().and_then(|state| state.sockets.get(&socket)).map_or_else(Default::default, |entry| (entry.control, entry.local_addr));
    let messages = if asked.any() {
        let from = from.unwrap_or(SocketAddrV4::new(std::net::Ipv4Addr::LOCALHOST, 0));
        let (to, interface) = super::super::cmsg::destination(&crate::win32::nt6::net::adapters(), local, from);
        super::super::cmsg::messages(&asked, memory.ptr_size() == 8, to, interface)
    } else {
        Vec::new()
    };
    let (written, fits) = super::super::cmsg::fitted(&messages, room, memory.ptr_size() == 8);
    if buffer != 0 && !written.is_empty() {
        let _ = memory.write_bytes_at(buffer, written);
    }
    let _ = memory.write_u32_at(length_at, messages.len() as u32);
    fits
}

/// The sender a receive wrote at `from` (0: none asked for).
fn sender(memory: &mut dyn GuestMemory, from: u64) -> Option<SocketAddrV4> {
    if from == 0 {
        None
    } else {
        read_sockaddr(memory, from)
    }
}

fn read_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Call {
    let read = |memory: &mut dyn GuestMemory, va: u64| if va == 0 { 0 } else { memory.read_u32_at(va).unwrap_or(0) };
    let w = |i: usize| whole_arg(ctx, args, i);
    match name {
        // (socket, WSABUF[], count, &bytes, &flags, from, &from length, overlapped, routine)
        "WSARecvFrom" => Call {
            socket: args[0],
            buffers: super::super::overlapped::buffers(memory, w(1), args[2]),
            flags: read(memory, w(4)),
            flags_at: w(4),
            address: w(5),
            address_length: w(6),
            bytes: w(3),
            overlapped: w(7),
            message: 0,
        },
        // (socket, WSABUF[], count, &bytes, flags, to, to length, overlapped, routine)
        "WSASendTo" => Call {
            socket: args[0],
            buffers: super::super::overlapped::buffers(memory, w(1), args[2]),
            flags: args[4],
            flags_at: 0,
            address: w(5),
            address_length: u64::from(args[6]),
            bytes: w(3),
            overlapped: w(7),
            message: 0,
        },
        // (socket, WSAMSG, &bytes, overlapped, routine) and (socket,
        // WSAMSG, flags, &bytes, overlapped, routine)
        _ => {
            let receive = name == "WSARecvMsg";
            let (name_at, length_at, array, count, flags_at) = message(memory, w(1));
            let buffers = super::super::overlapped::buffers(memory, array, count);
            Call {
                socket: args[0],
                buffers,
                flags: if receive { read(memory, flags_at) } else { args[2] },
                flags_at: if receive { flags_at } else { 0 },
                address: name_at,
                address_length: if receive { length_at } else { u64::from(read(memory, length_at)) },
                bytes: if receive { w(2) } else { w(3) },
                overlapped: if receive { w(3) } else { w(4) },
                message: if receive { w(1) } else { 0 },
            }
        }
    }
}

/// One of the four called.
pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], count: usize) -> ApiOutcome {
    let receive = name.starts_with("WSARecv");
    let (kind, synchronous) = match ctx.shared.borrow().ext.get::<WinSockState>().sockets.get(&args[0]) {
        None => (None, false),
        Some(entry) => (
            Some(match entry.kind {
                GuestSocket::Unbound { kind, .. } => kind,
                GuestSocket::Udp(_) => SOCK_DGRAM,
                _ => SOCK_STREAM,
            }),
            entry.synchronous,
        ),
    };
    let Some(kind) = kind else {
        return error(ctx, WSAENOTSOCK, SOCKET_ERROR, count);
    };
    // No WSAMSG at all: not in valid memory, WSAEFAULT as documented (not
    // measured), where a blocking socket's receive waited for ever for a
    // datagram to nowhere (#2265).
    if matches!(name, "WSARecvMsg" | "WSASendMsg") && whole_arg(ctx, args, 1) == 0 {
        return error(ctx, WSAEFAULT, SOCKET_ERROR, count);
    }
    let call = read_call(ctx, memory, name, args);
    // A TCP socket's WSARecvFrom and WSASendTo are WSARecv and WSASend
    // (their whole arguments too, #1979).
    if kind == SOCK_STREAM && matches!(name, "WSARecvFrom" | "WSASendTo") {
        let picked = [0, 1, 2, 3, 4, 7, 8];
        let as_stream = picked.map(|i| args[i]);
        let whole = picked.map(|i| whole_arg(ctx, args, i));
        let name = if receive { "WSARecv" } else { "WSASend" };
        return crate::win32::x64::as_call(ctx, &whole, || {
            super::super::overlapped::dispatch(ctx, memory, name, &as_stream, count)
                .unwrap_or_else(|| super::super::overlapped::gather_call(&mut ctx.shared.borrow_mut(), memory, name, &as_stream, count))
        });
    }
    if receive {
        if call.address != 0 && call.address_length != 0 && memory.read_u32_at(call.address_length).unwrap_or(0) < 16 {
            return error(ctx, WSAEFAULT, SOCKET_ERROR, count);
        }
        if call.message != 0 && kind == SOCK_DGRAM {
            let (_, length, buffer) = control(memory, call.message);
            if control_refused(length, buffer) {
                return error(ctx, WSAEFAULT, SOCKET_ERROR, count);
            }
        }
    } else if call.address != 0 && call.address_length < 16 {
        return error(ctx, WSAEFAULT, SOCKET_ERROR, count);
    }
    if call.overlapped == 0 || synchronous {
        return if receive { receive_now(ctx, memory, &call, count) } else { send(ctx, memory, &call, count, false) };
    }
    crate::win32::kernel32::start_handle_io(ctx, memory, call.overlapped);
    if kind == SOCK_STREAM {
        return error(ctx, WSAEINVAL, SOCKET_ERROR, count);
    }
    if !receive {
        return send(ctx, memory, &call, count, true);
    }
    if call.flags_at != 0 && call.message == 0 {
        let _ = memory.write_u32_at(call.flags_at, 0);
    }
    let receive = Receive {
        buffers: call.buffers,
        flags: call.flags,
        from: call.address,
        from_length: if call.address != 0 { call.address_length } else { 0 },
        message: call.message,
        overflow: None,
    };
    let behind = ctx.shared.borrow().ext.find::<Ex>().is_some_and(|ex| ex.ops.iter().any(|op| op.socket == args[0] && matches!(op.kind, Kind::Receive(_))));
    if !behind {
        match try_receive(ctx, memory, args[0], &receive) {
            Tried::Waits => {}
            Tried::Failed(code) => return error(ctx, code, SOCKET_ERROR, count),
            Tried::Done(bytes, false) => {
                if call.bytes != 0 {
                    let _ = memory.write_u32_at(call.bytes, bytes);
                }
                crate::win32::kernel32::end_handle_io(ctx, memory, args[0], call.overlapped, 0, bytes, true, false);
                return error(ctx, 0, 0, count);
            }
            // Longer than the buffers: it pends all the same, and ends
            // at the next poll (after the call has unset the socket's
            // file object, which an end without an hEvent sets, #1665).
            Tried::Done(bytes, true) => {
                let receive = Receive { overflow: Some(bytes), ..receive };
                return pends(ctx, Op { socket: args[0], overlapped: call.overlapped, kind: Kind::Receive(receive) }, SOCKET_ERROR, count);
            }
        }
    }
    pends(ctx, Op { socket: args[0], overlapped: call.overlapped, kind: Kind::Receive(receive) }, SOCKET_ERROR, count)
}

/// How a receive tried went.
enum Tried {
    Waits,
    /// The bytes put in the buffers; whether the datagram was longer.
    Done(u32, bool),
    Failed(u32),
}

/// The next datagram, if one is there, into the receive's buffers, and its
/// sender where it asked for it.
fn try_receive(ctx: &ApiContext, memory: &mut dyn GuestMemory, socket: u32, receive: &Receive) -> Tried {
    let mut buffer = vec![0u8; 65536];
    let result = {
        let mut shared = ctx.shared.borrow_mut();
        let state = shared.ext.get_mut::<WinSockState>();
        let program = &state.program;
        let Some(entry) = state.sockets.get_mut(&socket) else {
            return Tried::Failed(WSAENOTSOCK);
        };
        let view = entry_view(entry);
        let GuestSocket::Udp(udp) = &entry.kind else {
            return Tried::Failed(WSAEINVAL);
        };
        let _ = udp.set_nonblocking(true);
        let result = receive_allowed(udp, &view, program, &mut buffer, receive.flags & MSG_PEEK != 0);
        let _ = udp.set_nonblocking(entry.nonblocking);
        result
    };
    let (size, from) = match result {
        Ok(got) => (got.length, got.from),
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Tried::Waits,
        Err(error) => return Tried::Failed(io_error_code(&error)),
    };
    let mut rest = &buffer[..size];
    let mut bytes = 0;
    for &(va, length) in &receive.buffers {
        let (piece, after) = rest.split_at((length as usize).min(rest.len()));
        let _ = memory.write_bytes_at(va, piece);
        bytes += piece.len() as u32;
        rest = after;
    }
    if receive.from != 0 {
        if let Some(from) = ipv4(from) {
            let _ = write_sockaddr(memory, receive.from, from);
        }
        if receive.from_length != 0 {
            let _ = memory.write_u32_at(receive.from_length, 16);
        }
    }
    // (WSARecvMsg's flags say MSG_TRUNC of a datagram cut, #1665, and
    // MSG_CTRUNC of control messages cut, which ends it as a datagram cut
    // does: `pk-ov-room-8`, #1550.)
    let mut cut = !rest.is_empty();
    if receive.message != 0 {
        let fits = control_data(ctx, memory, receive.message, socket, ipv4(from));
        let (.., flags_at) = message(memory, receive.message);
        let _ = memory.write_u32_at(flags_at,if rest.is_empty() { 0 } else { MSG_TRUNC } | if fits { 0 } else { MSG_CTRUNC });
        cut |= !fits;
    }
    Tried::Done(bytes, cut)
}

/// A receive under way tried.
pub(super) fn step(ctx: &ApiContext, memory: &mut dyn GuestMemory, socket: u32, receive: &mut Receive) -> Step {
    if let Some(bytes) = receive.overflow {
        return Step::Ends(STATUS_BUFFER_OVERFLOW, bytes);
    }
    match try_receive(ctx, memory, socket, receive) {
        Tried::Waits => Step::Waits,
        Tried::Done(bytes, longer) => Step::Ends(if longer { STATUS_BUFFER_OVERFLOW } else { 0 }, bytes),
        Tried::Failed(WSAECONNRESET) => Step::Ends(STATUS_PORT_UNREACHABLE, 0),
        Tried::Failed(code) => Step::Ends(status_of(code), 0),
    }
}

/// A receive without an OVERLAPPED: recvfrom into the first buffer,
/// waiting as it does.
fn receive_now(ctx: &ApiContext, memory: &mut dyn GuestMemory, call: &Call, count: usize) -> ApiOutcome {
    let (va, length) = call.buffers.first().copied().unwrap_or((0, 0));
    let asked = call.address != 0 && call.address_length != 0;
    // recvfrom into a block of the process's heap, then what it wrote
    // copied to the program's places: a 64-bit program's buffer, sender
    // and its length may be above 4 GiB (#1979). (The sender, for the
    // control messages, even when the program asked for no name: #1550.)
    let length = length.min(16 * 1024 * 1024);
    let room = (length + 3) & !3;
    let Some(temp) = ctx.shared.borrow_mut().heap.alloc(room + 20) else {
        return error(ctx, WSAENOBUFS, SOCKET_ERROR, count);
    };
    let (at, from_at) = (temp + room, temp + room + 16);
    let before = if asked {
        let mut bytes = memory.read_bytes_at(call.address, 16).unwrap_or_else(|| vec![0; 16]);
        bytes.extend(memory.read_u32_at(call.address_length).unwrap_or(0).to_le_bytes());
        bytes
    } else {
        [[0; 16].as_slice(), &16u32.to_le_bytes()].concat()
    };
    let _ = memory.write_bytes(at, &before);
    let (from, from_length) = if asked || call.message != 0 { (at, from_at) } else { (0, 0) };
    let buffer = if va == 0 { 0 } else { temp };
    let outcome = waiting_call(ctx, memory, "recvfrom", &[call.socket, buffer, length, call.flags, from, from_length], 6);
    let code = ctx.shared.borrow().ext.get::<WinSockState>().last_error;
    let got = match outcome.value {
        SOCKET_ERROR if code == WSAEMSGSIZE => length,
        SOCKET_ERROR => 0,
        got => got.min(length),
    };
    if buffer != 0 && got != 0 {
        let bytes = memory.read_bytes(temp, got as usize).unwrap_or_default();
        let _ = memory.write_bytes_at(va, &bytes);
    }
    let after = memory.read_bytes(at, 20).unwrap_or_default();
    if asked && after != before {
        let _ = memory.write_bytes_at(call.address, &after[..16]);
        let _ = memory.write_bytes_at(call.address_length, &after[16..]);
    }
    let sent_by = if from == 0 { None } else { sender(memory, u64::from(at)) };
    ctx.shared.borrow_mut().heap.free(temp);
    if outcome.value == SOCKET_ERROR {
        // A datagram longer than the buffer: its start there and its bytes
        // said; WSARecvMsg's flags MSG_TRUNC, WSARecvFrom's 0 (`ms1665
        // wsarecvfrom`, `wsarecvmsg`, #1665), its control messages given
        // (`rm-trunc-pktinfo`).
        if code == WSAEMSGSIZE {
            let fits = call.message == 0 || control_data(ctx, memory, call.message, call.socket, sent_by);
            if call.flags_at != 0 {
                let _ = memory.write_u32_at(call.flags_at, if call.message != 0 { MSG_TRUNC } else { 0 } | if fits { 0 } else { MSG_CTRUNC });
            }
            if call.bytes != 0 {
                let _ = memory.write_u32_at(call.bytes, length);
            }
        }
        return error(ctx, code, SOCKET_ERROR, count);
    }
    // Control messages short of room: WSAEMSGSIZE, MSG_CTRUNC, the
    // datagram taken and its bytes said (`pk-room-first`, #1550).
    let fits = call.message == 0 || control_data(ctx, memory, call.message, call.socket, sent_by);
    if call.flags_at != 0 {
        let _ = memory.write_u32_at(call.flags_at, if fits { 0 } else { MSG_CTRUNC });
    }
    if call.bytes != 0 {
        let _ = memory.write_u32_at(call.bytes, outcome.value);
    }
    if !fits {
        return error(ctx, WSAEMSGSIZE, SOCKET_ERROR, count);
    }
    error(ctx, 0, 0, count)
}

/// A send of the buffers together to the address (or the socket's peer),
/// done in the call; `overlapped`: its packet posted.
fn send(ctx: &ApiContext, memory: &mut dyn GuestMemory, call: &Call, count: usize, overlapped: bool) -> ApiOutcome {
    let bytes = super::super::overlapped::gathered(memory, &call.buffers);
    let outcome = {
        // (The bytes and the destination copied to the process's heap for
        // sendto: a 64-bit program's may be above 4 GiB, #1979.)
        let mut shared = ctx.shared.borrow_mut();
        let room = (bytes.len() as u32 + 3) & !3;
        let address_length = call.address_length.min(128) as u32;
        let temp = shared.heap.alloc(room + address_length.max(1)).unwrap_or(0);
        let _ = memory.write_bytes(temp, &bytes);
        let address = match (call.address, memory.read_bytes_at(call.address, address_length as usize)) {
            (0, _) => 0,
            (_, Some(to)) => {
                let _ = memory.write_bytes(temp + room, &to);
                temp + room
            }
            // (One that cannot be read, as sendto finds it.)
            (_, None) => call.address as u32,
        };
        let outcome = sendto(&mut shared, memory, &[call.socket, temp, bytes.len() as u32, call.flags, address, call.address_length as u32], 6);
        shared.heap.free(temp);
        outcome
    };
    if outcome.value == SOCKET_ERROR {
        let code = ctx.shared.borrow().ext.get::<WinSockState>().last_error;
        return error(ctx, code, SOCKET_ERROR, count);
    }
    if call.bytes != 0 {
        let _ = memory.write_u32_at(call.bytes, outcome.value);
    }
    if overlapped {
        crate::win32::kernel32::end_handle_io(ctx, memory, call.socket, call.overlapped, 0, outcome.value, true, false);
    }
    error(ctx, 0, 0, count)
}

#[cfg(test)]
#[path = "control_tests.rs"]
mod control_tests;
