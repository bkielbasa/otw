//! A socket is a file handle (#1529): KERNEL32's handle calls of it, and
//! the copies DuplicateHandle makes of it in the process, as
//! `bind1246.c sock1529` saw them on Windows Server 2025 and 2022, 32-bit
//! and 64-bit alike:
//!
//! - ReadFile and WriteFile of a socket made with overlapped I/O (by
//!   `socket`, `accept`, WSASocket with WSA_FLAG_OVERLAPPED) need an
//!   OVERLAPPED: without one they fail at once with ERROR_INVALID_PARAMETER,
//!   the count 0, whether data is there or not, blocking or not. With one
//!   they are WSARecv and WSASend of one buffer (`overlapped`): a read
//!   done in the call TRUE and the count, one with nothing there FALSE and
//!   ERROR_IO_PENDING (the count 0), a write done in the call TRUE.
//! - Of a socket made without overlapped I/O they wait, OVERLAPPED or not,
//!   and non-blocking (FIONBIO) or not, as a blocking `recv` and `send`
//!   do: TRUE and the count (0 at the peer's shutdown), the OVERLAPPED's
//!   Internal 0 and InternalHigh the bytes, its event set. A reset
//!   connection fails with ERROR_NETNAME_DELETED, then every call after.
//! - Either way ReadFile and WriteFile write the count 0 first and leave
//!   the last error alone when they succeed.
//! - GetFileType is FILE_TYPE_PIPE, the last error left alone.
//!   FlushFileBuffers, GetFileSize(Ex) fail with ERROR_INVALID_FUNCTION
//!   (the outputs untouched), so does SetFilePointer of an overlapped
//!   socket; of one without overlapped I/O it answers 0.
//! - A socket is inherited unless made with WSA_FLAG_NO_HANDLE_INHERIT;
//!   Get/SetHandleInformation read and set it.
//! - DuplicateHandle in the process gives another handle to the same
//!   socket, WinSock's calls work on it, inherited as its bInheritHandle
//!   says. Closing either (closesocket or CloseHandle) leaves the other
//!   working; the value closed is no socket (WSAENOTSOCK), CloseHandle of
//!   it ERROR_INVALID_HANDLE.
//! - CloseHandle of a socket closes it (TRUE); closesocket of that value
//!   after it answers 0 once (WinSock's own record of it goes).
//!
//! Handing a socket to another process (inheritance, DuplicateHandle into
//! it) needs the socket shared between processes, which OTW's sockets
//! (each process's own) are not; nor is a wait on a socket's handle its
//! file object's signal. Neither is done here.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashSet;

use super::*;

const ERROR_INVALID_FUNCTION: u32 = 1;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_NETNAME_DELETED: u32 = 64;
const ERROR_INVALID_PARAMETER: u32 = 87;
const WSA_FLAG_NO_HANDLE_INHERIT: u32 = 0x80;
const FILE_TYPE_PIPE: u64 = 3;
const HANDLE_FLAG_INHERIT: u32 = 1;
const DUPLICATE_CLOSE_SOURCE: u32 = 1;

/// The process's copies of its sockets and what is inherited.
#[derive(Default)]
pub(super) struct Handles {
    /// A copy (DuplicateHandle's) and the socket it names (the value
    /// WinSock keeps it by).
    copies: HashMap<u32, u32>,
    /// Sockets whose own value was closed while copies of them stay.
    gone: HashSet<u32>,
    /// Sockets and copies not inherited.
    private: HashSet<u32>,
    /// Sockets CloseHandle closed: closesocket answers 0 once.
    unrecorded: HashSet<u32>,
    /// Sockets without overlapped I/O whose connection was reset under a
    /// ReadFile or WriteFile: each one after fails at once.
    reset: HashSet<u32>,
}

/// WinSock's calls whose first argument is a socket.
const SOCKET_FIRST: &[&str] = &[
    "closesocket", "connect", "bind", "accept", "ioctlsocket", "getpeername", "getsockname", "listen", "shutdown", "send", "recv", "WSARecvEx", "WSAAsyncSelect",
    "setsockopt", "getsockopt", "sendto", "recvfrom", "WSASend", "WSARecv", "WSAIoctl", "WSAEventSelect", "WSAEnumNetworkEvents", "WSAGetOverlappedResult",
    "WSASendTo", "WSARecvFrom", "WSAConnect", "WSAAccept", "WSADuplicateSocketA", "WSADuplicateSocketW", "WSASendMsg", "WSARecvMsg", "AcceptEx", "ConnectEx",
    "TransmitFile", "DisconnectEx",
];

/// The socket `handle` names: a copy's socket, a socket itself; a socket
/// whose own value was closed none (0).
pub(super) fn socket_of(ctx: &ApiContext, handle: u32) -> u32 {
    match ctx.shared.borrow().ext.find::<Handles>() {
        Some(handles) if handles.gone.contains(&handle) => 0,
        Some(handles) => handles.copies.get(&handle).copied().unwrap_or(handle),
        None => handle,
    }
}

/// A WinSock call comes in: its socket argument as WinSock keeps it (a
/// copy's socket), or the call answered here (closesocket of a copy, of a
/// socket with copies, of one CloseHandle closed).
pub(super) fn enter(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], count: usize) -> Result<Option<Vec<u32>>, ApiOutcome> {
    if ctx.shared.borrow().ext.find::<Handles>().is_none() || args.is_empty() || !SOCKET_FIRST.contains(&name) {
        return Ok(None);
    }
    if name == "closesocket" {
        return match close(ctx, memory, args[0]) {
            Some(Ok(())) => Err(ApiOutcome::new(0, count)),
            Some(Err(_)) => {
                set_last_error(ctx, WSAENOTSOCK);
                Err(ApiOutcome::new(SOCKET_ERROR, count))
            }
            None => Ok(None),
        };
    }
    // AcceptEx's second argument is a socket too: the one it connects.
    let sockets = if name == "AcceptEx" { 2 } else { 1 }.min(args.len());
    let own: Vec<u32> = args.iter().enumerate().map(|(at, &arg)| if at < sockets { socket_of(ctx, arg) } else { arg }).collect();
    Ok((own[..sockets] != args[..sockets]).then_some(own))
}

/// A WinSock call has ended: a socket made without inheritance noted, a
/// socket closed its receives, port and value gone (#1517, #1466).
pub(super) fn after(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], outcome: Option<&ApiOutcome>) {
    match name {
        "closesocket" => {
            if let Some(handles) = ctx.shared.borrow_mut().ext.find_mut::<Handles>() {
                handles.private.remove(&args[0]);
                handles.unrecorded.remove(&args[0]);
                handles.reset.remove(&args[0]);
            }
            overlapped::closed(ctx, memory, args[0]);
        }
        "WSASocketA" | "WSASocketW" if args[5] & WSA_FLAG_NO_HANDLE_INHERIT != 0 => {
            if let Some(socket) = outcome.map(|outcome| outcome.value).filter(|&value| value != INVALID_SOCKET) {
                ctx.shared.borrow_mut().ext.get_mut::<Handles>().private.insert(socket);
            }
        }
        _ => {}
    }
}

/// A copy's value goes back.
fn release(ctx: &ApiContext, handle: u32) {
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.stand_ins.remove(&handle);
        shared.pinned.remove(&handle);
    }
    crate::win32::handle_values::closed(ctx, handle);
}

/// closesocket or CloseHandle of `handle` where copies are concerned:
/// `Some(Ok)` closed here, `Some(Err)` no socket (its value closed);
/// `None` for WinSock's own closesocket.
fn close(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) -> Option<Result<(), ()>> {
    let last = {
        let mut shared = ctx.shared.borrow_mut();
        let known = shared.ext.get::<WinSockState>().sockets.contains_key(&handle);
        let handles = shared.ext.get_mut::<Handles>();
        if let Some(socket) = handles.copies.remove(&handle) {
            handles.private.remove(&handle);
            let left = handles.copies.values().any(|&s| s == socket) || !handles.gone.contains(&socket);
            if !left {
                handles.gone.remove(&socket);
            }
            Some(Some(socket).filter(|_| !left))
        } else if handles.gone.contains(&handle) {
            return Some(Err(()));
        } else if known && handles.copies.values().any(|&s| s == handle) {
            handles.gone.insert(handle);
            Some(None)
        } else if !known && handles.unrecorded.remove(&handle) {
            return Some(Ok(()));
        } else {
            None
        }
    }?;
    if !ctx.shared.borrow().ext.get::<WinSockState>().sockets.contains_key(&handle) {
        release(ctx, handle);
    }
    // The last handle of the socket closed: it is.
    if let Some(socket) = last {
        super::dispatch(ctx, memory, &ImportName::ByName("closesocket".into()), &[socket]);
    }
    Some(Ok(()))
}

/// Whether `socket` is one made without overlapped I/O.
fn synchronous(ctx: &ApiContext, socket: u32) -> Option<bool> {
    ctx.shared.borrow().ext.get::<WinSockState>().sockets.get(&socket).map(|entry| entry.synchronous)
}

fn set_error(ctx: &ApiContext, error: u32) {
    ctx.shared.borrow_mut().last_error = error;
}

fn failed(ctx: &ApiContext, error: u32, count: usize) -> ApiOutcome {
    set_error(ctx, error);
    ApiOutcome::wide(0, count)
}

/// KERNEL32's `name` of a socket or a copy of one (`registry::handle_call`);
/// `None` for any other handle.
pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    let handle = arg(if name == "DuplicateHandle" { 1 } else { 0 }) as u32;
    let socket = socket_of(ctx, handle);
    let gone = socket == 0 && ctx.shared.borrow().ext.find::<Handles>().is_some_and(|handles| handles.gone.contains(&handle));
    let Some(synchronous) = synchronous(ctx, socket) else {
        // A socket's value closed while copies of it stay: no handle.
        let count = match name {
            "ReadFile" | "WriteFile" | "SetFilePointerEx" => 5,
            "SetFilePointer" => 4,
            "SetHandleInformation" => 3,
            "GetFileSize" | "GetFileSizeEx" | "GetHandleInformation" => 2,
            "DuplicateHandle" => 7,
            _ => 1,
        };
        return gone.then(|| failed(ctx, ERROR_INVALID_HANDLE, count));
    };
    let ok = |value: u64, count: usize| Some(ApiOutcome::wide(value, count));
    match name {
        "ReadFile" | "WriteFile" => Some(read_write(ctx, memory, name == "ReadFile", socket, synchronous, [arg(1), arg(2), arg(3), arg(4)].map(|a| a as u32))),
        "GetFileType" => ok(FILE_TYPE_PIPE, 1),
        "CloseHandle" => {
            if close(ctx, memory, handle).is_none() {
                super::dispatch(ctx, memory, &ImportName::ByName("closesocket".into()), &[handle]);
            }
            // Its value closed: WinSock's record of it stays, so that
            // closesocket of it answers 0 once (`sync-closesocket-after`).
            if !ctx.shared.borrow().stand_ins.contains_key(&handle) {
                ctx.shared.borrow_mut().ext.get_mut::<Handles>().unrecorded.insert(handle);
            }
            ok(1, 1)
        }
        "DuplicateHandle" => duplicate(ctx, memory, handle, socket, args),
        "GetHandleInformation" => {
            let private = ctx.shared.borrow().ext.find::<Handles>().is_some_and(|handles| handles.private.contains(&handle));
            if arg(1) != 0 {
                let _ = memory.write_u32(arg(1) as u32, u32::from(!private));
            }
            ok(1, 2)
        }
        "SetHandleInformation" => {
            if arg(1) as u32 & HANDLE_FLAG_INHERIT != 0 {
                let mut shared = ctx.shared.borrow_mut();
                let private = &mut shared.ext.get_mut::<Handles>().private;
                if arg(2) as u32 & HANDLE_FLAG_INHERIT != 0 {
                    private.remove(&handle);
                } else {
                    private.insert(handle);
                }
            }
            ok(1, 3)
        }
        "FlushFileBuffers" => Some(failed(ctx, ERROR_INVALID_FUNCTION, 1)),
        "GetFileSize" => {
            set_error(ctx, ERROR_INVALID_FUNCTION);
            ok(u64::from(u32::MAX), 2)
        }
        "GetFileSizeEx" => Some(failed(ctx, ERROR_INVALID_FUNCTION, 2)),
        // Of a socket without overlapped I/O, its position: 0.
        "SetFilePointer" if synchronous => ok(0, 4),
        "SetFilePointer" => {
            set_error(ctx, ERROR_INVALID_FUNCTION);
            ok(u64::from(u32::MAX), 4)
        }
        "SetFilePointerEx" if synchronous => {
            if arg(3) != 0 {
                let _ = memory.write_bytes(arg(3) as u32, &[0; 8]);
            }
            ok(1, 5)
        }
        "SetFilePointerEx" => Some(failed(ctx, ERROR_INVALID_FUNCTION, 5)),
        _ => None,
    }
}

/// DuplicateHandle(this process, socket, this process, &copy, access,
/// inherit, options): a copy naming the same socket. Into another process
/// it is none of this module's (`None`).
fn duplicate(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, socket: u32, args: &[u64]) -> Option<ApiOutcome> {
    if args.get(2).is_none_or(|&target| target as u32 != u32::MAX) {
        return None;
    }
    let Some(copy) = ctx.shared.borrow_mut().pinned_stand_in("socket") else {
        return Some(failed(ctx, 4, 7)); // ERROR_TOO_MANY_OPEN_FILES
    };
    {
        let mut shared = ctx.shared.borrow_mut();
        let handles = shared.ext.get_mut::<Handles>();
        handles.copies.insert(copy, socket);
        if args[5] as u32 == 0 {
            handles.private.insert(copy);
        }
    }
    if args[3] != 0 {
        let _ = memory.write_ptr(args[3] as u32, u64::from(copy));
    }
    if args[6] as u32 & DUPLICATE_CLOSE_SOURCE != 0 {
        let _ = call(ctx, memory, "CloseHandle", &[u64::from(handle)]);
    }
    Some(ApiOutcome::wide(1, 7))
}

/// ReadFile or WriteFile(socket, buffer, length, &count, overlapped).
fn read_write(ctx: &ApiContext, memory: &mut dyn GuestMemory, read: bool, socket: u32, synchronous: bool, [buffer, length, count, overlapped]: [u32; 4]) -> ApiOutcome {
    if count != 0 {
        let _ = memory.write_u32(count, 0);
    }
    if !synchronous && overlapped == 0 {
        return failed(ctx, ERROR_INVALID_PARAMETER, 5);
    }
    let outcome = if synchronous {
        // A connection reset stays so (the host's socket says it once).
        if ctx.shared.borrow().ext.find::<Handles>().is_some_and(|handles| handles.reset.contains(&socket)) {
            return failed(ctx, ERROR_NETNAME_DELETED, 5);
        }
        // They wait, non-blocking or not (`sync-nb-read`).
        let was = blocking(ctx, socket, false);
        let name = if read { "recv" } else { "send" };
        let outcome = super::dispatch(ctx, memory, &ImportName::ByName(name.into()), &[socket, buffer, length, 0]);
        blocking(ctx, socket, was);
        let bytes = outcome.map(|outcome| outcome.value).unwrap_or(SOCKET_ERROR);
        if bytes == SOCKET_ERROR && ctx.shared.borrow().ext.get::<WinSockState>().last_error == WSAECONNRESET {
            ctx.shared.borrow_mut().ext.get_mut::<Handles>().reset.insert(socket);
        }
        if bytes != SOCKET_ERROR {
            if count != 0 {
                let _ = memory.write_u32(count, bytes);
            }
            // Its OVERLAPPED says how it ended, its event set.
            if overlapped != 0 {
                crate::win32::kernel32::start_handle_io(ctx, memory, overlapped);
                crate::win32::kernel32::end_handle_io(ctx, memory, socket, overlapped, 0, bytes, true, false);
            }
        }
        bytes
    } else {
        // A WSARecv or WSASend of one buffer.
        let x64 = memory.ptr_size() == 8;
        let temp = ctx.shared.borrow_mut().heap.alloc(24).unwrap_or(0);
        let _ = memory.write_u32(temp, length);
        let _ = memory.write_ptr(temp + if x64 { 8 } else { 4 }, u64::from(buffer));
        let _ = memory.write_u32(temp + 16, 0);
        let name = if read { "WSARecv" } else { "WSASend" };
        let flags = if read { temp + 16 } else { 0 };
        let args = [socket, temp, 1, count, flags, overlapped, 0];
        let outcome = overlapped::dispatch(ctx, memory, name, &args, 7).map_or(SOCKET_ERROR, |outcome| outcome.value);
        ctx.shared.borrow_mut().heap.free(temp);
        outcome
    };
    if outcome == SOCKET_ERROR {
        let error = ctx.shared.borrow().ext.get::<WinSockState>().last_error;
        return failed(ctx, win32_error(error), 5);
    }
    ApiOutcome::wide(1, 5)
}

/// `socket`'s non-blocking mode set to `nonblocking`: what it was.
fn blocking(ctx: &ApiContext, socket: u32, nonblocking: bool) -> bool {
    let mut shared = ctx.shared.borrow_mut();
    let Some(entry) = shared.ext.get_mut::<WinSockState>().entry(socket) else {
        return nonblocking;
    };
    let was = std::mem::replace(&mut entry.nonblocking, nonblocking);
    set_system_nonblocking(entry, nonblocking);
    was
}

/// The Win32 error ReadFile and WriteFile of a socket fail with for
/// WinSock's `error`: a reset connection ERROR_NETNAME_DELETED, as its
/// STATUS_CONNECTION_RESET is (`sync-read-reset`).
fn win32_error(error: u32) -> u32 {
    match error {
        WSAECONNRESET => ERROR_NETNAME_DELETED,
        _ => error,
    }
}

#[cfg(test)]
#[path = "file_handle_tests.rs"]
mod tests;
