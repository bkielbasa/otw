//! TransmitFile and TransmitPackets (#1547), as `bind1246.c tf1547` saw
//! them on Windows Server 2025 and 2022, 32-bit and 64-bit alike:
//!
//! - TransmitFile sends the head buffer, `count` bytes of the file (0: to
//!   its end) and the tail; TransmitPackets its elements in order, a
//!   memory element of no bytes nothing. The file is read from the
//!   OVERLAPPED's Offset (TransmitPackets: the element's nFileOffset), 0
//!   meaning where the file's position is; a negative nFileOffset is
//!   ERROR_INVALID_PARAMETER. The position stays where it was, but after
//!   the first read of a handle (64 KB at most) and after a TF_WRITE_BEHIND
//!   call's first read it is past what that read took (`read_piece`). A
//!   file opened for overlapped I/O is read the same way.
//! - TransmitPackets of a connected UDP socket sends the elements up to
//!   each TP_ELEMENT_EOP as one datagram.
//! - Without an OVERLAPPED the call returns TRUE once all is sent; with one
//!   it pends (FALSE, WSA_IO_PENDING, Internal STATUS_PENDING) and the
//!   packet's bytes are all that was sent, head and tail too.
//! - Refused in the call, nothing sent (an OVERLAPPED's Internal set
//!   STATUS_PENDING all the same, and no packet): flags it does not know,
//!   more bytes than the file has after the offset (WSAEINVAL; an
//!   overlapped TransmitFile instead pends and ends STATUS_END_OF_FILE,
//!   ERROR_HANDLE_EOF), a file handle that is not one
//!   (ERROR_INVALID_HANDLE), a file not opened for reading
//!   (ERROR_ACCESS_DENIED), no elements or an element neither memory nor
//!   file or both (WSAEINVAL), a socket not connected (WSAENOTCONN: TCP
//!   not connected, or UDP for TransmitFile), a socket TF_DISCONNECT shut
//!   (WSAEINVAL).
//! - TF_DISCONNECT (TP_DISCONNECT) shuts the sending side once all is
//!   sent: sends after are WSAESHUTDOWN. TF_REUSE_SOCKET, with
//!   TF_DISCONNECT or alone, disconnects too, then waits for the peer to
//!   close its side: meanwhile and after the socket is not connected
//!   (WSAENOTCONN) and keeps its peer's name; it has no name of its own
//!   (getsockname WSAEINVAL) until the call ends, then its bound one, and
//!   ConnectEx may connect it again. A synchronous call of it returns once
//!   the peer closed.
//! - TF_WRITE_BEHIND, TF_USE_SYSTEM_THREAD and TF_USE_KERNEL_APC change
//!   nothing a program sees; neither does the size per send.
//!
//! The file is read through the process's file handles (`crt`), a piece
//! at a time as the connection takes it; an overlapped call sends from the
//! leaf's poll, as overlapped WSASend does, and ends as ConnectEx does.
//! A socket shared with another process (#1551) sends the same way, its
//! host socket left non-blocking (a blocking call waits in [`Host`]'s
//! loop). TF_REUSE_SOCKET of one shuts the connection's sending side for
//! every process, waits for the peer to close as for any socket, then lets
//! go of this process's hold only: here the socket is unconnected and may
//! connect anew, there it is the connection both ends closed (recv 0, send
//! an error), where Windows has the one socket unconnected in all of them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::VecDeque;

use super::*;

const TF_DISCONNECT: u32 = 0x01;
const TF_REUSE_SOCKET: u32 = 0x02;
const TF_WRITE_BEHIND: u32 = 0x04;
const TF_USE_SYSTEM_THREAD: u32 = 0x10;
const TF_USE_KERNEL_APC: u32 = 0x20;
/// The flags TransmitFile and TransmitPackets take (TP_* are TF_*'s).
const FLAGS: u32 = TF_DISCONNECT | TF_REUSE_SOCKET | TF_WRITE_BEHIND | TF_USE_SYSTEM_THREAD | TF_USE_KERNEL_APC;
const TP_ELEMENT_MEMORY: u32 = 1;
const TP_ELEMENT_FILE: u32 = 2;
const TP_ELEMENT_EOP: u32 = 4;
/// How much of a file is read at a time.
const CHUNK: usize = 64 * 1024;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_PARAMETER: u32 = 87;
const STATUS_INVALID_HANDLE: u64 = 0xC000_0008;
const STATUS_END_OF_FILE: u64 = 0xC000_0011;

/// What is sent, in order.
enum Piece {
    Bytes(Vec<u8>),
    /// `left` bytes of the file `handle` from `at`.
    File { handle: u32, at: u64, left: u64 },
    /// TP_ELEMENT_EOP: a datagram socket's datagram ends here.
    End,
}

/// A TransmitFile or TransmitPackets under way.
pub(in super::super) struct Transmit {
    pieces: VecDeque<Piece>,
    /// Read and not sent yet.
    chunk: Vec<u8>,
    flags: u32,
    sent: u32,
    /// Ends with this status, nothing sent (past the file's end).
    ends: Option<u64>,
    /// TF_REUSE_SOCKET: the process's hold of the connection, taken from
    /// the socket once all was sent, until the peer closes; and the
    /// socket's name, given back then.
    closing: Option<(Host<TcpStream>, Option<SocketAddrV4>)>,
    /// A datagram socket's: the elements up to each TP_ELEMENT_EOP are one
    /// datagram.
    datagrams: bool,
    /// The call's first read of a file has not been made yet.
    first: bool,
    /// All is sent.
    done: bool,
}

/// What the process's calls remember.
#[derive(Default)]
struct Shut {
    /// Sockets TF_DISCONNECT shut: another TransmitFile is WSAEINVAL.
    shut: Vec<u32>,
    /// File handles a TransmitFile or TransmitPackets has read.
    read: Vec<u32>,
}

enum Pumped {
    Done,
    Waits,
    Failed(u64, u32),
}

/// Why the call is refused at once: the flags, the socket (`packets`:
/// TransmitPackets, which takes a connected UDP socket).
fn refused(ctx: &ApiContext, socket: u32, flags: u32, packets: bool) -> Option<u32> {
    let shared = ctx.shared.borrow();
    let entry = shared.ext.get::<WinSockState>().sockets.get(&socket)?;
    if flags & !FLAGS != 0 || shared.ext.find::<Shut>().is_some_and(|shut| shut.shut.contains(&socket)) {
        return Some(WSAEINVAL);
    }
    match entry.kind {
        GuestSocket::TcpStream(_) => None,
        GuestSocket::Udp(_) if packets && entry.remote_addr.is_some() => None,
        _ => Some(WSAENOTCONN),
    }
}

/// Refused with `code`; an OVERLAPPED stays STATUS_PENDING, no packet.
fn refuse(ctx: &ApiContext, code: u32, count: usize) -> ApiOutcome {
    error(ctx, code, 0, count)
}

/// The call's start: WSAENOTSOCK, or its OVERLAPPED marked pending.
fn begin(ctx: &ApiContext, memory: &mut dyn GuestMemory, socket: u32, overlapped: u32) -> bool {
    if !ctx.shared.borrow().ext.get::<WinSockState>().sockets.contains_key(&socket) {
        return false;
    }
    if overlapped != 0 {
        crate::win32::kernel32::start_handle_io(ctx, memory, overlapped);
    }
    true
}

/// The piece of `handle` from `at` (0: its position), `count` bytes (0: to
/// its end): Err(true) past its end; a handle that is not a file's
/// ERROR_INVALID_HANDLE, one not for reading ERROR_ACCESS_DENIED.
fn file_piece(ctx: &ApiContext, handle: u32, at: u64, count: u32) -> Result<Result<Piece, u32>, ()> {
    let Some(size) = crate::win32::crt::file_size(ctx, handle) else {
        return Ok(Err(ERROR_INVALID_HANDLE));
    };
    if crate::win32::sync::access::file_denies(ctx, handle, crate::win32::sync::access::FILE_READ_DATA) {
        return Ok(Err(ERROR_ACCESS_DENIED));
    }
    let at = match at {
        0 => crate::win32::crt::seek_file(ctx, handle, 0, 1).unwrap_or(0),
        at => at,
    };
    let left = match count {
        0 => size.saturating_sub(at),
        count if at + u64::from(count) > size => return Err(()),
        count => u64::from(count),
    };
    Ok(Ok(Piece::File { handle, at, left }))
}

/// TransmitFile(socket, file, bytes to write, bytes per send, overlapped,
/// buffers, flags): TRUE, or FALSE (WSA_IO_PENDING for one that pends).
pub(super) fn transmit_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], count: usize) -> ApiOutcome {
    let (socket, file, bytes, overlapped, buffers, flags) = (args[0], args[1], args[2], args[4], args[5], args[6]);
    if !begin(ctx, memory, socket, overlapped) {
        return refuse(ctx, WSAENOTSOCK, count);
    }
    if let Some(code) = refused(ctx, socket, flags, false) {
        return refuse(ctx, code, count);
    }
    let size = memory.ptr_size();
    // TRANSMIT_FILE_BUFFERS: Head, HeadLength, Tail, TailLength (pointer
    // aligned).
    let buffer = |memory: &mut dyn GuestMemory, at: u32| {
        let pointer = memory.read_ptr(at).unwrap_or(0) as u32;
        let length = memory.read_u32(at + size).unwrap_or(0);
        if buffers == 0 || pointer == 0 { Vec::new() } else { memory.read_bytes(pointer, length as usize).unwrap_or_default() }
    };
    let (head, tail) = (buffer(memory, buffers), buffer(memory, buffers + 2 * size));
    let mut pieces = VecDeque::from([Piece::Bytes(head)]);
    let mut ends = None;
    if file != 0 {
        let at = if overlapped == 0 {
            0
        } else {
            u64::from(memory.read_u32(overlapped + 2 * size + 4).unwrap_or(0)) << 32 | u64::from(memory.read_u32(overlapped + 2 * size).unwrap_or(0))
        };
        match file_piece(ctx, file, at, bytes) {
            Ok(Ok(piece)) => pieces.push_back(piece),
            Ok(Err(code)) => return refuse(ctx, code, count),
            Err(()) if overlapped == 0 => return refuse(ctx, WSAEINVAL, count),
            Err(()) => ends = Some(STATUS_END_OF_FILE),
        }
    }
    pieces.push_back(Piece::Bytes(tail));
    start(ctx, memory, socket, overlapped, Transmit { pieces, chunk: Vec::new(), flags, sent: 0, ends, closing: None, datagrams: false, first: true, done: false }, count)
}

/// TransmitPackets(socket, elements, their count, bytes per send,
/// overlapped, flags).
pub(super) fn transmit_packets(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], count: usize) -> ApiOutcome {
    let (socket, elements, n, overlapped, flags) = (args[0], args[1], args[2], args[4], args[5]);
    if !begin(ctx, memory, socket, overlapped) {
        return refuse(ctx, WSAENOTSOCK, count);
    }
    if let Some(code) = refused(ctx, socket, flags, true) {
        return refuse(ctx, code, count);
    }
    if n == 0 || elements == 0 {
        return refuse(ctx, WSAEINVAL, count);
    }
    let (mut pieces, mut ends) = (VecDeque::new(), None);
    for i in 0..n {
        // TRANSMIT_PACKETS_ELEMENT: flags, length, then (8-aligned) the
        // offset and the file, or the buffer: 24 bytes in either size.
        let at = elements + i * 24;
        let kind = memory.read_u32(at).unwrap_or(0);
        let length = memory.read_u32(at + 4).unwrap_or(0);
        match kind & !TP_ELEMENT_EOP {
            TP_ELEMENT_MEMORY => {
                let buffer = memory.read_ptr(at + 8).unwrap_or(0) as u32;
                pieces.push_back(Piece::Bytes(memory.read_bytes(buffer, length as usize).unwrap_or_default()));
            }
            TP_ELEMENT_FILE => {
                let offset = u64::from(memory.read_u32(at + 8).unwrap_or(0)) | u64::from(memory.read_u32(at + 12).unwrap_or(0)) << 32;
                if (offset as i64) < 0 {
                    return refuse(ctx, ERROR_INVALID_PARAMETER, count);
                }
                let handle = memory.read_ptr(at + 16).unwrap_or(0) as u32;
                match file_piece(ctx, handle, offset, length) {
                    Ok(Ok(piece)) => pieces.push_back(piece),
                    Ok(Err(code)) => return refuse(ctx, code, count),
                    Err(()) if overlapped == 0 => return refuse(ctx, WSAEINVAL, count),
                    Err(()) => ends = Some(STATUS_END_OF_FILE),
                }
            }
            _ => return refuse(ctx, WSAEINVAL, count),
        }
        if kind & TP_ELEMENT_EOP != 0 {
            pieces.push_back(Piece::End);
        }
    }
    let datagrams = matches!(ctx.shared.borrow().ext.get::<WinSockState>().sockets[&socket].kind, GuestSocket::Udp(_));
    start(ctx, memory, socket, overlapped, Transmit { pieces, chunk: Vec::new(), flags, sent: 0, ends, closing: None, datagrams, first: true, done: false }, count)
}

/// Send it all in the call (no OVERLAPPED), or pend.
fn start(ctx: &ApiContext, memory: &mut dyn GuestMemory, socket: u32, overlapped: u32, mut transmit: Transmit, count: usize) -> ApiOutcome {
    if overlapped != 0 {
        // (What the connection takes now is sent in the call; it ends in
        // the poll all the same, as on Windows, where it always pends.)
        if transmit.ends.is_none() {
            match pump(ctx, memory, socket, &mut transmit, false) {
                Pumped::Done => transmit.done = true,
                Pumped::Waits => {}
                Pumped::Failed(status, _) => transmit.ends = Some(status),
            }
        }
        return pends(ctx, Op { socket, overlapped, kind: Kind::Transmit(transmit) }, 0, count);
    }
    match pump(ctx, memory, socket, &mut transmit, true) {
        Pumped::Failed(_, code) => return refuse(ctx, code, count),
        Pumped::Done | Pumped::Waits => {}
    }
    // TF_REUSE_SOCKET: back once the peer closed, without the process's
    // lock meanwhile.
    // (A shared host socket stays non-blocking: Host's read waits.)
    if let Some((mut stream, name)) = transmit.closing.take() {
        let stream = crate::win32::slow::blocking(ctx, move || {
            let _ = stream.set_nonblocking(false);
            let mut buffer = [0; 4096];
            while matches!(stream.read(&mut buffer), Ok(n) if n > 0) {}
            stream
        });
        reused(ctx, socket, stream, name);
    }
    error(ctx, 0, 1, count)
}

/// One under way tried again: sent as far as the connection takes.
pub(super) fn step(ctx: &ApiContext, memory: &mut dyn GuestMemory, socket: u32, transmit: &mut Transmit) -> Step {
    if let Some(status) = transmit.ends {
        return Step::Ends(status, transmit.sent);
    }
    if !transmit.done {
        match pump(ctx, memory, socket, transmit, false) {
            Pumped::Done => transmit.done = true,
            Pumped::Waits => return Step::Waits,
            Pumped::Failed(status, _) => return Step::Ends(status, transmit.sent),
        }
    }
    if let Some((stream, _)) = &mut transmit.closing {
        let _ = stream.set_nonblocking(true);
        let mut buffer = [0; 4096];
        loop {
            match stream.read(&mut buffer) {
                Ok(n) if n > 0 => continue,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Step::Waits,
                _ => break,
            }
        }
        let (stream, name) = transmit.closing.take().unwrap();
        reused(ctx, socket, stream, name);
    }
    Step::Ends(0, transmit.sent)
}

/// A TF_REUSE_SOCKET's peer closed: the connection goes, the socket has
/// its name again and may connect anew.
fn reused(ctx: &ApiContext, socket: u32, stream: Host<TcpStream>, name: Option<SocketAddrV4>) {
    drop(stream);
    let mut shared = ctx.shared.borrow_mut();
    if let Some(entry) = shared.ext.get_mut::<WinSockState>().entry(socket) {
        entry.local_addr = name;
    }
    let ex = shared.ext.get_mut::<Ex>();
    ex.unupdated.retain(|&(s, _)| s != socket);
    ex.connected_at.remove(&socket);
}

/// closesocket of `socket`: what it remembers goes.
pub(super) fn closed(ctx: &ApiContext, socket: u32) {
    if let Some(shut) = ctx.shared.borrow_mut().ext.find_mut::<Shut>() {
        shut.shut.retain(|&s| s != socket);
    }
}

/// Up to CHUNK bytes of a file piece from where it is (empty: it is
/// done). The file's position stays, but for the call's first read when
/// no TransmitFile read the handle before, or with TF_WRITE_BEHIND: then
/// it is after what was read, as on Windows (whose first read of a file
/// object goes through the file system, later ones through its cache).
fn read_piece(ctx: &ApiContext, memory: &mut dyn GuestMemory, transmit: &mut Transmit) -> Option<Vec<u8>> {
    let Some(Piece::File { handle, at, left }) = transmit.pieces.front_mut() else {
        return Some(Vec::new());
    };
    let (handle, want) = (*handle, (*left).min(CHUNK as u64) as usize);
    if want == 0 {
        return Some(Vec::new());
    }
    let back = crate::win32::crt::seek_file(ctx, handle, 0, 1)?;
    crate::win32::crt::seek_file(ctx, handle, *at as i64, 0)?;
    let bytes = crate::win32::crt::read_file(ctx, memory, handle, want);
    // (A file opened for overlapped I/O has no position to move.)
    let overlapped = crate::win32::kernel32::is_overlapped_file(ctx, handle);
    let moves = std::mem::take(&mut transmit.first) && {
        let mut shared = ctx.shared.borrow_mut();
        let read = &mut shared.ext.get_mut::<Shut>().read;
        let first = !read.contains(&handle);
        if first {
            read.push(handle);
        }
        (first || transmit.flags & TF_WRITE_BEHIND != 0) && !overlapped
    };
    if !moves || bytes.is_none() {
        crate::win32::crt::seek_file(ctx, handle, back as i64, 0);
    }
    let bytes = bytes?;
    *at += bytes.len() as u64;
    // (A file that got shorter meanwhile ends here.)
    *left = if bytes.is_empty() { 0 } else { *left - bytes.len() as u64 };
    Some(bytes)
}

/// The next bytes to send (None: all is sent): a piece, or for a datagram
/// socket a datagram.
fn next_chunk(ctx: &ApiContext, memory: &mut dyn GuestMemory, transmit: &mut Transmit) -> Option<Result<(), ()>> {
    let mut datagram = Vec::new();
    while transmit.chunk.is_empty() {
        match transmit.pieces.front_mut() {
            None if datagram.is_empty() => return None,
            None => break,
            Some(Piece::End) => {
                transmit.pieces.pop_front();
                if !datagram.is_empty() {
                    break;
                }
            }
            Some(Piece::Bytes(bytes)) => {
                let bytes = std::mem::take(bytes);
                transmit.pieces.pop_front();
                if transmit.datagrams {
                    datagram.extend(bytes);
                } else {
                    transmit.chunk = bytes;
                }
            }
            Some(Piece::File { .. }) => {
                let Some(bytes) = read_piece(ctx, memory, transmit) else {
                    return Some(Err(()));
                };
                if bytes.is_empty() {
                    transmit.pieces.pop_front();
                } else if transmit.datagrams {
                    datagram.extend(bytes);
                } else {
                    transmit.chunk = bytes;
                }
            }
        }
    }
    if transmit.chunk.is_empty() {
        transmit.chunk = datagram;
    }
    Some(Ok(()))
}

/// Send what is left, waiting for the connection (`blocking`) or not.
fn pump(ctx: &ApiContext, memory: &mut dyn GuestMemory, socket: u32, transmit: &mut Transmit, blocking: bool) -> Pumped {
    loop {
        match next_chunk(ctx, memory, transmit) {
            None => break,
            Some(Err(())) => return Pumped::Failed(STATUS_INVALID_HANDLE, ERROR_INVALID_HANDLE),
            Some(Ok(())) => {}
        }
        let mut shared = ctx.shared.borrow_mut();
        let Some(entry) = shared.ext.get_mut::<WinSockState>().entry(socket) else {
            return Pumped::Failed(STATUS_CANCELLED, WSAENOTSOCK);
        };
        // After what the socket's sends took that its host socket has not
        // yet (#1620).
        if !super::super::stream_send::flush(entry) {
            if !blocking {
                return Pumped::Waits;
            }
            drop(shared);
            crate::kernel::lock::unlocked(|| std::thread::sleep(Duration::from_millis(1)));
            continue;
        }
        // (Host's mode: a shared host socket stays non-blocking for the
        // other processes, and its blocking write waits in Host's loop.)
        let written = match &mut entry.kind {
            GuestSocket::TcpStream(stream) => {
                let _ = stream.set_nonblocking(!blocking);
                let written = stream.write(&transmit.chunk);
                let _ = stream.set_nonblocking(entry.nonblocking);
                written
            }
            GuestSocket::Udp(udp) => {
                let _ = udp.set_nonblocking(!blocking);
                let written = udp.send(&transmit.chunk);
                let _ = udp.set_nonblocking(entry.nonblocking);
                written.map(|_| transmit.chunk.len())
            }
            _ => return Pumped::Failed(STATUS_CONNECTION_ABORTED, WSAENOTCONN),
        };
        match written {
            Ok(n) => {
                transmit.chunk.drain(..n);
                transmit.sent += n as u32;
            }
            // (A shared UDP socket, non-blocking on the host, waits here.)
            Err(error) if error.kind() == io::ErrorKind::WouldBlock && blocking => {
                drop(shared);
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Pumped::Waits,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => {
                let code = io_error_code(&error);
                return Pumped::Failed(status_of(code), code);
            }
        }
    }
    if transmit.flags & (TF_DISCONNECT | TF_REUSE_SOCKET) != 0 {
        disconnect(ctx, socket, transmit);
    }
    Pumped::Done
}

/// All sent with TF_DISCONNECT or TF_REUSE_SOCKET: the sending side shut;
/// to reuse the socket, the connection taken off it until the peer closes.
fn disconnect(ctx: &ApiContext, socket: u32, transmit: &mut Transmit) {
    let mut shared = ctx.shared.borrow_mut();
    let Some(entry) = shared.ext.get_mut::<WinSockState>().entry(socket) else {
        return;
    };
    let GuestSocket::TcpStream(stream) = &entry.kind else {
        return;
    };
    let _ = stream.shutdown(std::net::Shutdown::Write);
    if transmit.flags & TF_REUSE_SOCKET == 0 {
        shared.ext.get_mut::<Shut>().shut.push(socket);
        return;
    }
    let GuestSocket::TcpStream(stream) = std::mem::replace(&mut entry.kind, GuestSocket::Unbound { af: AF_INET as i32, kind: SOCK_STREAM, protocol: 6 }) else {
        unreachable!()
    };
    entry.connecting = false;
    transmit.closing = Some((stream, entry.local_addr.take()));
}
