//! Overlapped WSASend and WSARecv of a socket made with overlapped I/O
//! (#1517), and WSAGetOverlappedResult, as `bind1246.c iocp1517` saw them
//! on Windows Server 2025 and 2022, 32-bit and 64-bit alike:
//!
//! - The call sets the OVERLAPPED's Internal to STATUS_PENDING and unsets
//!   its event first. A send, and a receive of data there already, is done
//!   in the call: 0, the byte count written, Internal 0 and InternalHigh
//!   the bytes, the event set. A receive with nothing there pends:
//!   SOCKET_ERROR, WSA_IO_PENDING, the byte count left as it was; it ends
//!   when data comes (the buffers filled in order: scatter), the peer
//!   closes (0 bytes, success), resets (STATUS_CONNECTION_RESET: the port
//!   says ERROR_NETNAME_DELETED, WSAGetOverlappedResult WSAECONNRESET),
//!   the socket is closed (STATUS_CONNECTION_ABORTED: ERROR_CONNECTION_ABORTED)
//!   or CancelIo/CancelIoEx cancels it (STATUS_CANCELLED: ERROR_OPERATION_ABORTED,
//!   WSA_OPERATION_ABORTED). Receives pending together end in the order
//!   they were made. A call that fails at once (a reset connection:
//!   WSAECONNRESET) leaves Internal STATUS_PENDING and posts nothing.
//! - Every call that ends posts a packet of its bytes, the socket's key
//!   and the OVERLAPPED to the port the socket is bound to (or calls
//!   BindIoCompletionCallback's callback with the NTSTATUS), the ones done
//!   in the call too; none for an hEvent with its low bit set, none for one
//!   done in the call with FILE_SKIP_COMPLETION_PORT_ON_SUCCESS. Bound to a
//!   port, with no event, a receive that pended, and one done in the call
//!   that read nothing, keep Internal STATUS_PENDING until the packet
//!   leaves the port (the core's `end_handle_io`).
//! - WSAGetOverlappedResult of one under way: FALSE, WSA_IO_INCOMPLETE, the
//!   count left; of one ended: the bytes, flags 0, TRUE or FALSE with the
//!   WinSock error.
//!
//! The receives under way are tried again in the leaf's poll, which every
//! call and every wait of the process makes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// (A file beside this one: winsock.rs stays as it was.)
#[path = "routines.rs"]
mod routines;

const WSA_OPERATION_ABORTED: u32 = 995;
const WSA_IO_INCOMPLETE: u32 = 996;
const WSA_IO_PENDING: u32 = 997;
const STATUS_PENDING: u64 = 0x103;
const STATUS_CANCELLED: u64 = 0xC000_0120;
const STATUS_CONNECTION_RESET: u64 = 0xC000_020D;
const STATUS_CONNECTION_ABORTED: u64 = 0xC000_0241;
const STATUS_CONNECTION_REFUSED: u64 = 0xC000_0236;
const STATUS_IO_TIMEOUT: u64 = 0xC000_00B5;
const STATUS_BUFFER_OVERFLOW: u64 = 0x8000_0005;
const WSAEMSGSIZE: u32 = 10040;

/// A WSARecv under way.
#[derive(Clone)]
struct Receive {
    socket: u32,
    overlapped: u32,
    /// Its WSABUFs (address, length).
    buffers: Vec<(u32, u32)>,
    /// Its flags (MSG_PEEK).
    flags: u32,
}

/// The process's receives under way, in the order they were made, and
/// the sockets whose connection was reset under one.
#[derive(Default)]
pub(super) struct Receives(VecDeque<Receive>, Vec<u32>);

/// How a receive tried went.
enum Tried {
    /// Done: the bytes, put in its buffers.
    Done(u32),
    /// Nothing there yet.
    Waits,
    /// Failed: the WinSock error.
    Failed(u32),
}

pub(super) fn arg_count(name: &str) -> Option<usize> {
    (name == "WSAGetOverlappedResult").then_some(5).or_else(|| super::ex::arg_count(name)).or_else(|| routines::arg_count(name))
}

/// WSASend and WSARecv with an OVERLAPPED of a socket made with
/// overlapped I/O, and WSAGetOverlappedResult; the extension functions
/// (`ex`, #1531); `None` for the rest (a call without one, of a socket
/// without overlapped I/O, is done at once as before: [`gather_call`]).
pub(super) fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], count: usize) -> Option<ApiOutcome> {
    // With a completion routine, and WinSock's events (#1530).
    if let Some(outcome) = routines::dispatch(ctx, memory, name, args, count) {
        return Some(outcome);
    }
    if let Some(outcome) = super::ex::dispatch(ctx, memory, name, args, count) {
        return Some(outcome);
    }
    match name {
        "WSAGetOverlappedResult" => Some(result(ctx, memory, args, count)),
        "WSASend" | "WSARecv" if args[5] != 0 => {
            let overlapped = ctx.shared.borrow().ext.get::<WinSockState>().sockets.get(&args[0]).is_some_and(|entry| !entry.synchronous);
            overlapped.then(|| call(ctx, memory, name, args, count))
        }
        _ => None,
    }
}

/// The WSABUFs (address, length) of an array of `count`.
pub(super) fn buffers(memory: &mut dyn GuestMemory, array: u32, count: u32) -> Vec<(u32, u32)> {
    let x64 = memory.ptr_size() == 8;
    let stride = if x64 { 16 } else { 8 };
    (0..count.min(64))
        .map(|i| {
            let at = array + i * stride;
            let length = memory.read_u32(at).unwrap_or(0);
            let va = memory.read_ptr(at + if x64 { 8 } else { 4 }).unwrap_or(0) as u32;
            (va, length)
        })
        .collect()
}

/// The bytes of the buffers together.
fn gathered(memory: &mut dyn GuestMemory, buffers: &[(u32, u32)]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for &(va, length) in buffers {
        let length = (length as usize).min((256 << 20) - bytes.len().min(256 << 20));
        bytes.extend(memory.read_bytes(va, length).unwrap_or_default());
    }
    bytes
}

/// `send` of the buffers together (not copied into the process's heap:
/// 32 MB is sent whole, #1620).
fn send_gathered(shared: &mut SharedState, memory: &mut dyn GuestMemory, socket: u32, buffers: &[(u32, u32)], _flags: u32, count: usize) -> ApiOutcome {
    let bytes = gathered(memory, buffers);
    send_given(shared, socket, &bytes, count)
}

/// WSASend/WSARecv(socket, WSABUF[], count, &bytes, flags (WSARecv:
/// &flags), overlapped, routine) done at once, without overlapped I/O:
/// `send` of the buffers together, `recv` into the first.
pub(super) fn gather_call(shared: &mut SharedState, memory: &mut dyn GuestMemory, name: &str, args: &[u32], count: usize) -> ApiOutcome {
    let buffers = buffers(memory, args[1], args[2]);
    let outcome = if name == "WSASend" {
        send_gathered(shared, memory, args[0], &buffers, args[4], count)
    } else {
        let flags = if args[4] != 0 { memory.read_u32(args[4]).unwrap_or(0) } else { 0 };
        let (va, length) = buffers.first().copied().unwrap_or((0, 0));
        let outcome = recv(shared, memory, &[args[0], va, length, flags], count);
        if args[4] != 0 {
            let _ = memory.write_u32(args[4], 0);
        }
        outcome
    };
    if outcome.value == SOCKET_ERROR {
        return ApiOutcome::new(SOCKET_ERROR, count);
    }
    if args[3] != 0 {
        let _ = memory.write_u32(args[3], outcome.value);
    }
    ApiOutcome::new(0, count)
}

fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], count: usize) -> ApiOutcome {
    let (socket, overlapped) = (args[0], args[5]);
    let buffers = buffers(memory, args[1], args[2]);
    crate::win32::kernel32::start_handle_io(ctx, memory, overlapped);
    // A connection reset stays so: each call after fails at once (the
    // host's socket says it once, then that it ended).
    if ctx.shared.borrow().ext.find::<Receives>().is_some_and(|receives| receives.1.contains(&socket)) {
        set_last_error(ctx, WSAECONNRESET);
        return ApiOutcome::new(SOCKET_ERROR, count);
    }
    if name == "WSASend" {
        // Queued behind what the socket's sends took that has not gone
        // (`stream_send`, #1620).
        let bytes = gathered(memory, &buffers);
        let Some(outcome) = super::stream_send::overlapped_send(&mut ctx.shared.borrow_mut(), socket, overlapped, bytes, count) else {
            set_last_error(ctx, WSA_IO_PENDING);
            return ApiOutcome::new(SOCKET_ERROR, count);
        };
        if outcome.value == SOCKET_ERROR {
            return outcome;
        }
        if args[3] != 0 {
            let _ = memory.write_u32(args[3], outcome.value);
        }
        crate::win32::kernel32::end_handle_io(ctx, memory, socket, overlapped, 0, outcome.value, true, false);
        set_last_error(ctx, 0);
        return ApiOutcome::new(0, count);
    }
    let flags = if args[4] != 0 { memory.read_u32(args[4]).unwrap_or(0) } else { 0 };
    if args[4] != 0 {
        let _ = memory.write_u32(args[4], 0);
    }
    let receive = Receive { socket, overlapped, buffers, flags };
    // One made after another under way waits behind it.
    let behind = ctx.shared.borrow().ext.find::<Receives>().is_some_and(|receives| receives.0.iter().any(|r| r.socket == socket));
    if !behind {
        match try_receive(ctx, memory, &receive) {
            Tried::Done(bytes) => {
                if args[3] != 0 {
                    let _ = memory.write_u32(args[3], bytes);
                }
                crate::win32::kernel32::end_handle_io(ctx, memory, socket, overlapped, 0, bytes, true, bytes == 0);
                set_last_error(ctx, 0);
                return ApiOutcome::new(0, count);
            }
            Tried::Failed(error) => {
                set_last_error(ctx, error);
                return ApiOutcome::new(SOCKET_ERROR, count);
            }
            Tried::Waits => {}
        }
    }
    ctx.shared.borrow_mut().ext.get_mut::<Receives>().0.push_back(receive);
    set_last_error(ctx, WSA_IO_PENDING);
    ApiOutcome::new(SOCKET_ERROR, count)
}

/// `recv` of what is there now, without waiting, into the receive's
/// buffers in order. A receive of no bytes ends when there are some to
/// read (or the connection ends).
fn try_receive(ctx: &ApiContext, memory: &mut dyn GuestMemory, receive: &Receive) -> Tried {
    let mut shared = ctx.shared.borrow_mut();
    let Some(entry) = shared.ext.get::<WinSockState>().sockets.get(&receive.socket) else {
        return Tried::Failed(WSAENOTSOCK);
    };
    set_system_nonblocking(entry, true);
    let total: u32 = receive.buffers.iter().map(|&(_, length)| length).fold(0, u32::saturating_add).min(16 * 1024 * 1024);
    let (length, flags) = if total == 0 { (1, receive.flags | 0x02) } else { (total, receive.flags) }; // (MSG_PEEK)
    let temp = shared.heap.alloc(length).unwrap_or(0);
    let outcome = recv(&mut shared, memory, &[receive.socket, temp, length, flags], 0);
    if let Some(entry) = shared.ext.get::<WinSockState>().sockets.get(&receive.socket) {
        set_system_nonblocking(entry, entry.nonblocking);
    }
    let tried = if outcome.value == SOCKET_ERROR {
        match shared.ext.get::<WinSockState>().last_error {
            WSAEWOULDBLOCK => Tried::Waits,
            error => {
                if error == WSAECONNRESET {
                    shared.ext.get_mut::<Receives>().1.push(receive.socket);
                }
                Tried::Failed(error)
            }
        }
    } else if total == 0 {
        Tried::Done(0)
    } else {
        let bytes = memory.read_bytes(temp, outcome.value as usize).unwrap_or_default();
        let mut rest = &bytes[..];
        for &(va, length) in &receive.buffers {
            let (piece, after) = rest.split_at((length as usize).min(rest.len()));
            let _ = memory.write_bytes(va, piece);
            rest = after;
        }
        Tried::Done(outcome.value)
    };
    shared.heap.free(temp);
    tried
}

/// The NTSTATUS of a receive a WinSock error ended.
fn status_of(error: u32) -> u64 {
    if error == WSAECONNRESET {
        STATUS_CONNECTION_RESET
    } else {
        STATUS_CONNECTION_ABORTED
    }
}

/// The receives under way tried again: those that end get their status,
/// bytes, event and packet.
pub(super) fn poll(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    super::ex::poll(ctx, memory);
    if ctx.shared.borrow().ext.find::<Receives>().is_none_or(|receives| receives.0.is_empty()) {
        return;
    }
    let under_way = std::mem::take(&mut ctx.shared.borrow_mut().ext.get_mut::<Receives>().0);
    // (The program's WSAGetLastError stays what its own call left.)
    let last_error = ctx.shared.borrow().ext.get::<WinSockState>().last_error;
    let mut waiting = VecDeque::new();
    for receive in under_way {
        // Behind one of its socket's that waits, it waits too.
        if waiting.iter().any(|r: &Receive| r.socket == receive.socket) {
            waiting.push_back(receive);
            continue;
        }
        match try_receive(ctx, memory, &receive) {
            Tried::Waits => waiting.push_back(receive),
            Tried::Done(bytes) => crate::win32::kernel32::end_handle_io(ctx, memory, receive.socket, receive.overlapped, 0, bytes, false, true),
            Tried::Failed(error) => crate::win32::kernel32::end_handle_io(ctx, memory, receive.socket, receive.overlapped, status_of(error), 0, false, true),
        }
    }
    // (Those made meanwhile, by a callback, after.)
    let mut shared = ctx.shared.borrow_mut();
    shared.ext.get_mut::<WinSockState>().last_error = last_error;
    let receives = &mut shared.ext.get_mut::<Receives>().0;
    waiting.append(receives);
    *receives = waiting;
}

/// Whether receives are under way (the process's waits come back for
/// them).
pub(super) fn busy(ctx: &ApiContext) -> bool {
    ctx.shared.borrow().ext.find::<Receives>().is_some_and(|receives| !receives.0.is_empty()) || super::ex::busy(ctx)
}

/// Whether `socket`'s receive of `overlapped` is under way.
pub(super) fn pending(ctx: &ApiContext, socket: u32, overlapped: u32) -> bool {
    ctx.shared.borrow().ext.find::<Receives>().is_some_and(|receives| receives.0.iter().any(|r| r.socket == socket && r.overlapped == overlapped))
        || super::ex::pending(ctx, socket, overlapped)
        || super::stream_send::pending(ctx, socket, overlapped)
}

/// End `socket`'s receives under way (of `overlapped` only, if given)
/// with `status`: whether there were any.
fn end_receives(ctx: &ApiContext, memory: &mut dyn GuestMemory, socket: u32, overlapped: Option<u32>, status: u64) -> bool {
    let ended: Vec<Receive> = {
        let mut shared = ctx.shared.borrow_mut();
        let receives = &mut shared.ext.get_mut::<Receives>().0;
        let ours = |r: &Receive| r.socket == socket && overlapped.is_none_or(|o| o == r.overlapped);
        let ended = receives.iter().filter(|r| ours(r)).cloned().collect();
        receives.retain(|r| !ours(r));
        ended
    };
    for receive in &ended {
        crate::win32::kernel32::end_handle_io(ctx, memory, socket, receive.overlapped, status, 0, false, true);
    }
    !ended.is_empty()
}

/// CancelIo or CancelIoEx of a socket: its receives end cancelled.
pub(super) fn cancel(ctx: &ApiContext, memory: &mut dyn GuestMemory, socket: u32, overlapped: Option<u32>) -> Option<bool> {
    if !ctx.shared.borrow().ext.get::<WinSockState>().sockets.contains_key(&socket) {
        return None;
    }
    let received = end_receives(ctx, memory, socket, overlapped, STATUS_CANCELLED);
    let sent = super::stream_send::cancel(ctx, memory, socket, overlapped);
    Some(super::ex::cancel(ctx, memory, socket, overlapped) || received || sent)
}

/// closesocket of `socket` (its entry gone): its receives end aborted,
/// then its binding to a port goes, and its value (#1466).
pub(super) fn closed(ctx: &ApiContext, memory: &mut dyn GuestMemory, socket: u32) {
    end_receives(ctx, memory, socket, None, STATUS_CONNECTION_ABORTED);
    super::ex::closed(ctx, memory, socket);
    if let Some(receives) = ctx.shared.borrow_mut().ext.find_mut::<Receives>() {
        receives.1.retain(|&reset| reset != socket);
    }
    crate::win32::kernel32::forget_handle_port(ctx, socket);
    crate::win32::handle_values::closed(ctx, socket);
}

/// The WinSock error of an operation that ended with `status`, as
/// WSAGetOverlappedResult says it (and a completion routine is given it,
/// #1530).
pub(super) fn wsa_error(status: u64) -> u32 {
    match status {
        0 => 0,
        STATUS_CANCELLED => WSA_OPERATION_ABORTED,
        STATUS_CONNECTION_ABORTED => WSAECONNABORTED,
        // ConnectEx's (#1531; a time-out not measured).
        STATUS_CONNECTION_REFUSED => WSAECONNREFUSED,
        STATUS_IO_TIMEOUT => WSAETIMEDOUT,
        STATUS_BUFFER_OVERFLOW => WSAEMSGSIZE,
        _ => WSAECONNRESET,
    }
}

/// WSAGetOverlappedResult(socket, overlapped, &bytes, wait, &flags).
fn result(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], count: usize) -> ApiOutcome {
    if !ctx.shared.borrow().ext.get::<WinSockState>().sockets.contains_key(&args[0]) {
        set_last_error(ctx, WSAENOTSOCK);
        return ApiOutcome::new(0, count);
    }
    let size = memory.ptr_size();
    loop {
        poll(ctx, memory);
        let status = memory.read_ptr(args[1]).unwrap_or(0);
        if status != STATUS_PENDING {
            let bytes = memory.read_ptr(args[1] + size).unwrap_or(0) as u32;
            if args[2] != 0 {
                let _ = memory.write_u32(args[2], bytes);
            }
            // (A datagram longer than the buffers leaves the flags: #1531.)
            if args[4] != 0 && status != STATUS_BUFFER_OVERFLOW {
                let _ = memory.write_u32(args[4], 0);
            }
            let error = wsa_error(status);
            set_last_error(ctx, error);
            return ApiOutcome::new(u32::from(error == 0), count);
        }
        if args[3] == 0 {
            set_last_error(ctx, WSA_IO_INCOMPLETE);
            return ApiOutcome::new(0, count);
        }
        if memory.stopping() {
            set_last_error(ctx, WSAEINTR);
            return ApiOutcome::new(0, count);
        }
        if crate::win32::sync::run_ready_threads(ctx, memory) {
            continue;
        }
        crate::kernel::lock::unlocked(|| std::thread::sleep(Duration::from_millis(1)));
    }
}
