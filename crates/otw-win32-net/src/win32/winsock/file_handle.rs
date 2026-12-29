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
//!   the last error alone when they succeed. A datagram longer than the
//!   buffer (`bind1246.c ms1665`, #1665): of an overlapped socket the read
//!   pends and ends STATUS_BUFFER_OVERFLOW (ERROR_MORE_DATA), as WSARecv's;
//!   of one without overlapped I/O FALSE and ERROR_MORE_DATA at once, the
//!   count the bytes (with an OVERLAPPED the count 0, the OVERLAPPED saying
//!   them).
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
//! it, WSADuplicateSocket) is `share`'s (#1551). A wait on a socket's
//! handle, and its object's name, are `file_object`'s (#1552). A copy is
//! the socket in select's sets (the set keeping the copy's value), in
//! WSAAsyncSelect (whose messages name the value it was asked with) and
//! bound to a completion port: one binding for both, the I/O of either
//! posting there (`dup1553`, #1553).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashSet;

use super::*;

const ERROR_INVALID_FUNCTION: u32 = 1;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_NETNAME_DELETED: u32 = 64;
const ERROR_OPERATION_ABORTED: u32 = 995;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_MORE_DATA: u32 = 234;
const STATUS_BUFFER_OVERFLOW: u64 = 0x8000_0005;
pub(super) const WSA_FLAG_NO_HANDLE_INHERIT: u32 = 0x80;
const FILE_TYPE_PIPE: u64 = 3;
const HANDLE_FLAG_INHERIT: u32 = 1;
const DUPLICATE_CLOSE_SOURCE: u32 = 1;

/// The process's copies of its sockets and what is inherited.
#[derive(Default)]
pub(super) struct Handles {
    /// A copy (DuplicateHandle's) and the socket it names (the value
    /// WinSock keeps it by).
    pub(super) copies: HashMap<u32, u32>,
    /// Sockets whose own value was closed while copies of them stay.
    pub(super) gone: HashSet<u32>,
    /// Sockets and copies not inherited.
    pub(super) private: HashSet<u32>,
    /// Sockets another process gave this one at a handle of `kobj`'s
    /// (DuplicateHandle, WSADuplicateSocket, #1551): closed there too.
    pub(super) kobj: HashSet<u32>,
    /// Sockets CloseHandle closed: closesocket answers 0 once.
    unrecorded: HashSet<u32>,
    /// Sockets without overlapped I/O whose connection was reset under a
    /// ReadFile or WriteFile: each one after fails at once.
    reset: HashSet<u32>,
}

/// WinSock's calls whose first argument is a socket.
pub(super) const SOCKET_FIRST: &[&str] = &[
    "closesocket", "connect", "bind", "accept", "ioctlsocket", "getpeername", "getsockname", "listen", "shutdown", "send", "recv", "WSARecvEx", "WSAAsyncSelect",
    "setsockopt", "getsockopt", "sendto", "recvfrom", "WSASend", "WSARecv", "WSAIoctl", "WSAEventSelect", "WSAEnumNetworkEvents", "WSAGetOverlappedResult",
    "WSASendTo", "WSARecvFrom", "WSAConnect", "WSAAccept", "WSADuplicateSocketA", "WSADuplicateSocketW", "WSASendMsg", "WSARecvMsg", "AcceptEx", "ConnectEx",
    "TransmitFile", "TransmitPackets", "DisconnectEx", "WSASendDisconnect", "WSARecvDisconnect", "WSAConnectByNameA",
];

/// The socket `handle` names: a copy's socket, a socket itself; a socket
/// whose own value was closed none (0).
pub(super) fn socket_of(ctx: &ApiContext, handle: u32) -> u32 {
    own(&ctx.shared.borrow(), handle)
}

/// [`socket_of`] in `shared` (select's sets, #1553).
pub(super) fn own(shared: &SharedState, handle: u32) -> u32 {
    match shared.ext.find::<Handles>() {
        Some(handles) if handles.gone.contains(&handle) => 0,
        Some(handles) => handles.copies.get(&handle).copied().unwrap_or(handle),
        None => handle,
    }
}

/// A WinSock call comes in: its socket argument as WinSock keeps it (a
/// copy's socket), or the call answered here (closesocket of a copy, of a
/// socket with copies, of one CloseHandle closed).
pub(super) fn enter(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], count: usize) -> Result<Option<Vec<u32>>, ApiOutcome> {
    if args.is_empty() || !SOCKET_FIRST.contains(&name) {
        return Ok(None);
    }
    // A socket another process gave this one, taken in on first use (#1551).
    for &arg in &args[..if name == "AcceptEx" { 2 } else { 1 }.min(args.len())] {
        if (crate::win32::kobj::FIRST_HANDLE..crate::win32::kobj::END_HANDLE).contains(&arg) && !ctx.shared.borrow().stand_ins.contains_key(&arg) {
            crate::win32::ipc::adopt_files(ctx, &[u64::from(arg)]);
        }
    }
    if ctx.shared.borrow().ext.find::<Handles>().is_none() {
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
    // (WSAAsyncSelect's messages name the value it was asked with: `events`.)
    let own: Vec<u32> = args.iter().enumerate().map(|(at, &arg)| if at < sockets { socket_of(ctx, arg) } else { arg }).collect();
    Ok((own[..sockets] != args[..sockets]).then_some(own))
}

/// A WinSock call has ended: a socket made without inheritance noted, a
/// socket closed its receives, port and value gone (#1517, #1466).
pub(super) fn after(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], outcome: Option<&ApiOutcome>) {
    match name {
        "closesocket" => {
            let given = ctx.shared.borrow_mut().ext.find_mut::<Handles>().is_some_and(|handles| {
                handles.private.remove(&args[0]);
                handles.unrecorded.remove(&args[0]);
                handles.reset.remove(&args[0]);
                handles.kobj.remove(&args[0])
            });
            // Another process's gift: its handle there goes too (#1551).
            if given && outcome.is_some_and(|outcome| outcome.value == 0) {
                let pid = ctx.shared.borrow().pid;
                crate::win32::kobj::with(|k| k.close(pid, args[0]));
            }
            super::afd::socket_closed(ctx, memory, args[0]); // (the polls that name it, #2289)
            super::condition::closed(ctx, args[0]); // (#2265)
            overlapped::closed(ctx, memory, args[0]);
            if outcome.is_some_and(|outcome| outcome.value == 0) {
                file_object::closed(ctx, args[0]); // (#1552)
            }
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
    crate::win32::kernel32::forget_handle_port(ctx, handle);
    crate::win32::sync::forget_file_handle(ctx, handle);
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
        // (The buffer, the count and the OVERLAPPED whole, #1979.)
        "ReadFile" | "WriteFile" => Some(read_write(ctx, memory, name == "ReadFile", socket, synchronous, [arg(1), arg(2), arg(3), arg(4)])),
        "GetFileType" => ok(FILE_TYPE_PIPE, 1),
        "CloseHandle" => {
            // (Its blocked calls end as CloseHandle's do, `blocking`, #1715.)
            super::blocking::closing_handle(ctx, true);
            if close(ctx, memory, handle).is_none() {
                super::dispatch(ctx, memory, &ImportName::ByName("closesocket".into()), &[handle]);
            }
            super::blocking::closing_handle(ctx, false);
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
                // (The out whole: a 64-bit program's may be above 4 GiB.)
                let _ = memory.write_u32_at(arg(1), u32::from(!private));
            }
            ok(1, 2)
        }
        "SetHandleInformation" => {
            if arg(1) as u32 & HANDLE_FLAG_INHERIT != 0 {
                let mut shared = ctx.shared.borrow_mut();
                let private = &mut shared.ext.get_mut::<Handles>().private;
                let inherit = arg(2) as u32 & HANDLE_FLAG_INHERIT != 0;
                if inherit {
                    private.remove(&handle);
                } else {
                    private.insert(handle);
                }
                // (Another process's gift: `kobj` hands it on, #1551.)
                if shared.ext.get::<Handles>().kobj.contains(&handle) {
                    let pid = shared.pid;
                    crate::win32::kobj::with(|k| k.set_inheritable(pid, handle, inherit));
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
            // (file, distance, &new position, method) in a 64-bit
            // program's call, its pointer whole; the distance two halves
            // in a 32-bit one's (#2094: a 64-bit one's was written at its
            // method).
            let new_at = arg(if memory.ptr_size() == 8 { 2 } else { 3 });
            if new_at != 0 {
                let _ = memory.write_bytes_at(new_at, &[0; 8]);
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
    // The same file object: one completion port binding (#1553).
    crate::win32::kernel32::duplicate_file_port(ctx, socket, copy);
    // (The copy's out whole: a 64-bit program's may be above 4 GiB, #2028.)
    if args[3] != 0 {
        let _ = memory.write_ptr_at(args[3], u64::from(copy));
    }
    if args[6] as u32 & DUPLICATE_CLOSE_SOURCE != 0 {
        let _ = call(ctx, memory, "CloseHandle", &[u64::from(handle)]);
    }
    Some(ApiOutcome::wide(1, 7))
}

/// ReadFile or WriteFile(socket, buffer, length, &count, overlapped).
/// The buffer, the count and the OVERLAPPED are whole: a 64-bit program's
/// may be above 4 GiB (#1979).
fn read_write(ctx: &ApiContext, memory: &mut dyn GuestMemory, read: bool, socket: u32, synchronous: bool, [buffer, length, count, overlapped]: [u64; 4]) -> ApiOutcome {
    let length = length as u32;
    if count != 0 {
        let _ = memory.write_u32_at(count, 0);
    }
    // (An AF_UNIX socket's are done in the call without an OVERLAPPED,
    // overlapped I/O or not: `afunix2199.c` `ov-writefile-none`,
    // `ov-readfile-none`, #2199.)
    let waits = synchronous || (overlapped == 0 && super::unix::is_unix(&ctx.shared.borrow(), socket));
    if !waits && overlapped == 0 {
        return failed(ctx, ERROR_INVALID_PARAMETER, 5);
    }
    let outcome = if waits {
        // A connection reset stays so (the host's socket says it once).
        if ctx.shared.borrow().ext.find::<Handles>().is_some_and(|handles| handles.reset.contains(&socket)) {
            return failed(ctx, ERROR_NETNAME_DELETED, 5);
        }
        // They wait, non-blocking or not (`sync-nb-read`).
        let was = blocking(ctx, socket, false);
        let name = if read { "recv" } else { "send" };
        // (A buffer above 4 GiB through a block of the process's heap.)
        let bounce = u32::try_from(buffer).is_err().then(|| ctx.shared.borrow_mut().heap.alloc(length.max(1))).flatten();
        if let (Some(temp), false) = (bounce, read) {
            let bytes = memory.read_bytes_at(buffer, length as usize).unwrap_or_default();
            let _ = memory.write_bytes(temp, &bytes);
        }
        let at = bounce.unwrap_or(buffer as u32);
        let outcome = super::dispatch(ctx, memory, &ImportName::ByName(name.into()), &[socket, at, length, 0]);
        blocking(ctx, socket, was);
        let bytes = outcome.map(|outcome| outcome.value).unwrap_or(SOCKET_ERROR);
        let error = ctx.shared.borrow().ext.get::<WinSockState>().last_error;
        if let Some(temp) = bounce {
            let got = match bytes {
                SOCKET_ERROR if error == WSAEMSGSIZE => length,
                SOCKET_ERROR => 0,
                got => got.min(length),
            };
            if read && got != 0 {
                let bytes = memory.read_bytes(temp, got as usize).unwrap_or_default();
                let _ = memory.write_bytes_at(buffer, &bytes);
            }
            ctx.shared.borrow_mut().heap.free(temp);
        }
        if bytes == SOCKET_ERROR && error == WSAECONNRESET {
            ctx.shared.borrow_mut().ext.get_mut::<Handles>().reset.insert(socket);
        }
        // A datagram longer than the buffer: ERROR_MORE_DATA, its start
        // there; the count says it, or the OVERLAPPED does (STATUS_BUFFER_OVERFLOW,
        // its event set) and the count stays 0 (`ms1665 sync-readfile`,
        // `sync-readfile-ov`, #1665).
        if read && bytes == SOCKET_ERROR && error == WSAEMSGSIZE {
            if overlapped != 0 {
                crate::win32::kernel32::start_handle_io(ctx, memory, overlapped);
                crate::win32::kernel32::end_handle_io(ctx, memory, socket, overlapped, STATUS_BUFFER_OVERFLOW, length, true, false);
            } else if count != 0 {
                let _ = memory.write_u32_at(count, length);
            }
        }
        if bytes != SOCKET_ERROR {
            if count != 0 {
                let _ = memory.write_u32_at(count, bytes);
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
        let _ = memory.write_ptr(temp + if x64 { 8 } else { 4 }, buffer);
        let _ = memory.write_u32(temp + 16, 0);
        let name = if read { "WSARecv" } else { "WSASend" };
        let flags = if read { temp + 16 } else { 0 };
        let args = [socket, temp, 1, count as u32, flags, overlapped as u32, 0];
        // (And whole: the count and the OVERLAPPED may be above 4 GiB.)
        let whole = [u64::from(socket), u64::from(temp), 1, count, u64::from(flags), overlapped, 0];
        // ReadFile and WriteFile are the I/O manager's: the file object's
        // event unset as they start, set as they end without an hEvent, in
        // the call too (`dup1553 readfile-event`, `readfile-noevent`, #1552;
        // `ms1665 wf-event-done-set`, `wf-noevent-done-unset`, #1597).
        file_object::pended(ctx, socket);
        let call = |memory: &mut dyn GuestMemory| crate::win32::x64::as_call(ctx, &whole, || overlapped::dispatch(ctx, memory, name, &args, 7));
        let outcome = super::thread_error::own(ctx, memory, call).map_or(SOCKET_ERROR, |outcome| outcome.value);
        ctx.shared.borrow_mut().heap.free(temp);
        if outcome == SOCKET_ERROR && ctx.shared.borrow().ext.get::<WinSockState>().last_error == 997 {
            file_object::pended(ctx, socket);
        } else if outcome != SOCKET_ERROR && memory.read_ptr_at(overlapped + 2 * u64::from(memory.ptr_size()) + 8).unwrap_or(1) == 0 {
            file_object::ended(ctx, socket);
        }
        outcome
    };
    if outcome == SOCKET_ERROR {
        let error = ctx.shared.borrow().ext.get::<WinSockState>().last_error;
        return failed(ctx, win32_error(error), 5);
    }
    ApiOutcome::wide(1, 5)
}

/// The C runtime's read of up to `length` bytes of a socket (one a parent
/// gave as a standard handle, #1551): ReadFile's without an OVERLAPPED,
/// failing for an overlapped socket as that does; `None`: no socket.
pub(super) fn stream_read(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, length: usize) -> Option<Option<Vec<u8>>> {
    if !ctx.shared.borrow().stand_ins.contains_key(&handle) {
        return None;
    }
    let socket = socket_of(ctx, handle);
    let synchronous = synchronous(ctx, socket)?;
    let length = length.min(64 << 10) as u32;
    let buffer = ctx.shared.borrow_mut().heap.alloc(length + 4)?;
    let count = buffer + length;
    let done = read_write(ctx, memory, true, socket, synchronous, [buffer, length, count, 0].map(u64::from)).value != 0;
    let read = done.then(|| memory.read_u32(count).and_then(|bytes| memory.read_bytes(buffer, bytes as usize))).flatten();
    ctx.shared.borrow_mut().heap.free(buffer);
    Some(read)
}

/// The C runtime's write of `bytes` to a socket, as [`stream_read`]: how
/// many went.
pub(super) fn stream_write(ctx: &ApiContext, handle: u32, bytes: &[u8]) -> Option<Option<usize>> {
    if !ctx.shared.borrow().stand_ins.contains_key(&handle) {
        return None;
    }
    let socket = socket_of(ctx, handle);
    if !synchronous(ctx, socket)? {
        set_error(ctx, ERROR_INVALID_PARAMETER);
        return Some(None);
    }
    // It waits, non-blocking or not, as WriteFile does.
    // (Without the process's lock while it waits, #1620.)
    let was = blocking(ctx, socket, false);
    let written = super::stream_send::write_waiting(ctx, socket, bytes);
    blocking(ctx, socket, was);
    if written.is_none() {
        set_error(ctx, ERROR_NETNAME_DELETED);
    }
    Some(written)
}

/// `socket`'s non-blocking mode set to `nonblocking`: what it was.
fn blocking(ctx: &ApiContext, socket: u32, nonblocking: bool) -> bool {
    let mut shared = ctx.shared.borrow_mut();
    // (An AF_UNIX socket's mode is its own, #2199.)
    if let Some(was) = super::unix::set_nonblocking(&mut shared, socket, nonblocking) {
        return was;
    }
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
        // (STATUS_BUFFER_OVERFLOW's, #1665.)
        WSAEMSGSIZE => ERROR_MORE_DATA,
        // Cancelled (`bind1246.c cx-readfile-sync-*`, #1579).
        WSAEINTR => ERROR_OPERATION_ABORTED,
        _ => error,
    }
}

#[cfg(test)]
#[path = "file_handle_tests.rs"]
mod tests;
