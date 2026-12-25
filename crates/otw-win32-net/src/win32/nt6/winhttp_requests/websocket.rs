//! WinHTTP's WebSockets (#640): a request with
//! `WINHTTP_OPTION_UPGRADE_TO_WEB_SOCKET` sends the handshake
//! (`Upgrade: websocket`, a new `Sec-WebSocket-Key`); its 101 answer's
//! connection becomes a WebSocket handle with
//! `WinHttpWebSocketCompleteUpgrade` (its `Sec-WebSocket-Accept` checked),
//! over which `WinHttpWebSocketSend`, `WinHttpWebSocketReceive`,
//! `WinHttpWebSocketClose`, `WinHttpWebSocketShutdown` and
//! `WinHttpWebSocketQueryCloseStatus` work (`inet::websocket`: frames,
//! masking, fragments, ping and pong, close). Firefox's
//! notification-helper.exe keeps one open to Mozilla's push service.
//!
//! These return an error code, not a BOOL. On an asynchronous handle
//! (the request's session had WINHTTP_FLAG_ASYNC) a send, receive, close
//! or shutdown returns at once and ends in its notification:
//! `WRITE_COMPLETE` and `READ_COMPLETE` with a WINHTTP_WEB_SOCKET_STATUS
//! (the count and the buffer type), `CLOSE_COMPLETE`,
//! `SHUTDOWN_COMPLETE`, or `REQUEST_ERROR` with a
//! WINHTTP_WEB_SOCKET_ASYNC_RESULT. Receives go on one callback thread,
//! sends and closes on another (the handle's second lane), so a receive
//! waiting for the server does not hold up a send.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::inet::websocket::{self as ws, Connection, Received};

/// WINHTTP_WEB_SOCKET_BUFFER_TYPE.
pub const BINARY_MESSAGE: u32 = 0;
pub const BINARY_FRAGMENT: u32 = 1;
pub const UTF8_MESSAGE: u32 = 2;
pub const UTF8_FRAGMENT: u32 = 3;
pub const CLOSE_BUFFER: u32 = 4;
/// WINHTTP_WEB_SOCKET_OPERATION.
pub const SEND_OPERATION: u32 = 0;
pub const RECEIVE_OPERATION: u32 = 1;
pub const CLOSE_OPERATION: u32 = 2;
pub const SHUTDOWN_OPERATION: u32 = 3;

const ERROR_INVALID_OPERATION: u32 = 4317;
const ERROR_WINHTTP_INVALID_SERVER_RESPONSE: u32 = 12152;
/// How long a close waits for the server's.
const CLOSE_WAIT: Duration = Duration::from_secs(30);

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "WinHttpWebSocketCompleteUpgrade" => 2,
        "WinHttpWebSocketSend" | "WinHttpWebSocketClose" | "WinHttpWebSocketShutdown" => 4,
        "WinHttpWebSocketReceive" | "WinHttpWebSocketQueryCloseStatus" => 5,
        _ => return None,
    })
}

/// A WebSocket handle.
pub struct Socket {
    /// The request's connection handle (its options are the socket's).
    pub connect: u32,
    pub connection: Connection,
    /// A message sent in fragments: whether it is binary.
    pub sending: Option<bool>,
}

/// The connection of WebSocket `handle`.
fn connection(ctx: &ApiContext, handle: u32) -> Result<Connection, u32> {
    with_handles(ctx, |handles| match handles.get(handle).map(|e| &e.item) {
        Some(Item::WebSocket(socket)) => Ok(socket.connection.clone()),
        Some(_) => Err(ERROR_WINHTTP_INCORRECT_HANDLE_TYPE),
        None => Err(ERROR_INVALID_HANDLE),
    })
}

/// The frame a send of buffer type `kind` makes (FIN, opcode), the
/// socket's fragment state moved on.
fn frame_for(ctx: &ApiContext, handle: u32, kind: u32) -> Result<(bool, u8), u32> {
    with_handles(ctx, |handles| {
        let Some(Item::WebSocket(socket)) = handles.get_mut(handle).map(|e| &mut e.item) else { return Err(ERROR_INVALID_HANDLE) };
        let (binary, last) = match kind {
            BINARY_MESSAGE => (true, true),
            BINARY_FRAGMENT => (true, false),
            UTF8_MESSAGE => (false, true),
            UTF8_FRAGMENT => (false, false),
            _ => return Err(ERROR_INVALID_PARAMETER),
        };
        let opcode = match socket.sending {
            // A message's next part: of its kind.
            Some(started) if started != binary => return Err(ERROR_INVALID_PARAMETER),
            Some(_) => ws::CONTINUATION,
            None if binary => ws::BINARY,
            None => ws::TEXT,
        };
        socket.sending = if last { None } else { Some(binary) };
        Ok((last, opcode))
    })
}

/// A buffer type for what a receive gave.
fn buffer_type(received: &Received) -> u32 {
    match received {
        Received::Data { binary: true, last: true, .. } => BINARY_MESSAGE,
        Received::Data { binary: true, last: false, .. } => BINARY_FRAGMENT,
        Received::Data { binary: false, last: true, .. } => UTF8_MESSAGE,
        Received::Data { binary: false, last: false, .. } => UTF8_FRAGMENT,
        Received::Close => CLOSE_BUFFER,
    }
}

/// How long a check for something to receive waits.
const POLL_WAIT: Duration = Duration::from_millis(2);

/// Whether `op` is a receive that would wait (nothing came yet).
pub(super) fn would_wait(ctx: &ApiContext, key: u32, op: &Op) -> bool {
    if !matches!(op, Op::WsReceive { .. }) || key & LANE != 0 {
        return false;
    }
    match connection(ctx, key) {
        Ok(connection) => !crate::win32::slow::blocking(ctx, move || connection.poll(POLL_WAIT)),
        Err(_) => false,
    }
}

/// The threads off the CPU in a receive with nothing to receive yet, and
/// the connection each waits for (#2249). A thread that came off with no
/// wait filed was ready at every look of the scheduler: its call was made
/// again each time, each call reading the connection for `POLL_WAIT`.
#[derive(Default)]
pub struct Waits(crate::platform::collections::HashMap<u32, Connection>);

/// How long the scheduler's look at a waiting receive reads its
/// connection (it comes when socket activity woke it).
const LOOK: Duration = Duration::from_micros(200);

/// `op`, a receive that would wait, comes off the CPU, if its thread can,
/// until its connection has something to receive (`wait_ready`): true
/// then, and the call is made again when the thread next runs.
pub(super) fn off_cpu(ctx: &ApiContext, memory: &mut dyn GuestMemory, key: u32, op: &Op) -> bool {
    if !would_wait(ctx, key, op) {
        return false;
    }
    let Ok(connection) = connection(ctx, key) else { return false };
    let thread = memory.current_thread();
    if !memory.suspend_thread() {
        return false;
    }
    ctx.shared.borrow_mut().ext.get_mut::<Waits>().0.insert(thread, connection);
    true
}

/// `thread` runs again: it no longer waits for a connection.
pub(super) fn on_cpu(ctx: &ApiContext, thread: u32) {
    if let Some(waits) = ctx.shared.borrow_mut().ext.find_mut::<Waits>() {
        waits.0.remove(&thread);
    }
}

/// Whether `thread`, off the CPU in a receive, has something to receive
/// now (a message, the server's close, the connection's end, its handle
/// closed); None when it does not wait so.
pub fn wait_ready(shared: &crate::win32::SharedState, thread: u32) -> Option<bool> {
    let connection = shared.ext.find::<Waits>()?.0.get(&thread)?.clone();
    Some(connection.poll(LOOK))
}

/// For `thread` waiting so: no time ends its wait (`Some(None)`); None
/// when it does not wait so.
pub fn wait_due(shared: &crate::win32::SharedState, thread: u32) -> Option<Option<u64>> {
    shared.ext.find::<Waits>()?.0.contains_key(&thread).then_some(None)
}

/// Whether a thread of the process waits so (socket activity then wakes
/// the thread that runs it).
pub fn waiting(ctx: &ApiContext) -> bool {
    ctx.shared.borrow().ext.find::<Waits>().is_some_and(|waits| !waits.0.is_empty())
}

/// The send's work.
fn send_work(ctx: &ApiContext, handle: u32, kind: u32, data: Vec<u8>) -> Result<u32, u32> {
    let connection = connection(ctx, handle)?;
    let (fin, opcode) = frame_for(ctx, handle, kind)?;
    let count = data.len() as u32;
    crate::win32::slow::blocking(ctx, move || connection.send_frame(fin, opcode, &data)).map_err(api_error)?;
    Ok(count)
}

/// The receive's work: the bytes and their buffer type.
fn receive_work(ctx: &ApiContext, handle: u32, size: u32) -> Result<(Vec<u8>, u32), u32> {
    let connection = connection(ctx, handle)?;
    let received = crate::win32::slow::blocking(ctx, move || connection.receive(size as usize)).map_err(api_error)?;
    let kind = buffer_type(&received);
    Ok(match received {
        Received::Data { bytes, .. } => (bytes, kind),
        Received::Close => (Vec::new(), kind),
    })
}

/// A close's work: ours sent (unless it went), the server's waited for
/// (`wait`; a shutdown does not).
fn close_work(ctx: &ApiContext, handle: u32, status: u16, reason: Vec<u8>, wait: bool) -> Result<(), u32> {
    let connection = connection(ctx, handle)?;
    crate::win32::slow::blocking(ctx, move || {
        if !connection.close_sent() {
            connection.send_frame(true, ws::CLOSE, &ws::close_payload(status, &reason))?;
        }
        if wait {
            connection.await_close(CLOSE_WAIT)?;
        }
        Ok(())
    })
    .map_err(api_error)
}

/// The connection's error as WinHTTP's.
fn api_error(code: u32) -> u32 {
    match code {
        errors::INCORRECT_HANDLE_STATE => ERROR_INVALID_OPERATION,
        code => winhttp_error(code),
    }
}

/// An asynchronous handle's operation done: its notification.
pub(super) fn perform(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, op: Op) -> (u32, Info) {
    let error = |operation: u32, code: u32| (STATUS_REQUEST_ERROR, Info::WebSocketError(operation, code));
    match op {
        Op::WsSend { kind, data } => match send_work(ctx, handle, kind, data) {
            Ok(count) => (STATUS_WRITE_COMPLETE, Info::WebSocket(count, kind)),
            Err(code) => error(SEND_OPERATION, code),
        },
        Op::WsReceive { buffer, size } => match receive_work(ctx, handle, size) {
            Ok((bytes, kind)) => {
                if !bytes.is_empty() {
                    let _ = memory.write_bytes_at(buffer, &bytes);
                }
                (STATUS_READ_COMPLETE, Info::WebSocket(bytes.len() as u32, kind))
            }
            Err(code) => error(RECEIVE_OPERATION, code),
        },
        Op::WsClose { status, reason } => match close_work(ctx, handle, status, reason, true) {
            Ok(()) => (STATUS_CLOSE_COMPLETE, Info::None),
            Err(code) => error(CLOSE_OPERATION, code),
        },
        Op::WsShutdown { status, reason } => match close_work(ctx, handle, status, reason, false) {
            Ok(()) => (STATUS_SHUTDOWN_COMPLETE, Info::None),
            Err(code) => error(SHUTDOWN_OPERATION, code),
        },
        _ => (STATUS_REQUEST_ERROR, Info::WebSocketError(0, ERROR_INVALID_OPERATION)),
    }
}

/// WinHttpWebSocketCompleteUpgrade: the WebSocket handle of a request
/// answered 101 with the right accept.
fn complete_upgrade(ctx: &ApiContext, request_handle: u32, context: u64) -> Result<u32, u32> {
    with_handles(ctx, |handles| {
        let request = handles.request_mut(request_handle)?;
        let Some(key) = request.upgrade.clone().filter(|k| !k.is_empty()) else { return Err(ERROR_WINHTTP_INCORRECT_HANDLE_STATE) };
        let answer = match &request.stage {
            Stage::Answered(answer) => answer,
            _ => return Err(ERROR_WINHTTP_INCORRECT_HANDLE_STATE),
        };
        let accepted = answer.head.headers.get("Sec-WebSocket-Accept").is_some_and(|value| value.trim() == ws::accept_for(&key));
        let upgraded = answer.head.status == 101 && answer.head.headers.get("Upgrade").is_some_and(|u| u.trim().eq_ignore_ascii_case("websocket"));
        if !upgraded || !accepted {
            return Err(ERROR_WINHTTP_INVALID_SERVER_RESPONSE);
        }
        let Stage::Answered(answer) = core::mem::replace(&mut request.stage, Stage::Opened) else { unreachable!() };
        let (wire, rest) = answer.body.upgraded().ok_or(ERROR_WINHTTP_INVALID_SERVER_RESPONSE)?;
        let connect = request.connect;
        let socket = Socket { connect, connection: Connection::new(wire, rest), sending: None };
        let handle = handles.add(Item::WebSocket(socket), Some(request_handle));
        if let Some(entry) = handles.entries.get_mut(&handle) {
            entry.context = context;
        }
        Ok(handle)
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    // (Values, `p`; the buffers and outs whole, `w`: a 64-bit program's
    // may be above 4 GiB; the handles whole too, `h`: one above 4 GiB is
    // none of OTW's, `handle_arg`, #2028.)
    let p = |i: usize| a[i] as u32;
    let w = |i: usize| a[i];
    let h = |i: usize| super::handle_arg(a[i]);
    // These return an error code.
    let code = |r: Result<(), u32>| u64::from(r.err().unwrap_or(0));
    Some(match name {
        // (request, context): the WebSocket handle.
        "WinHttpWebSocketCompleteUpgrade" => match complete_upgrade(ctx, h(0), a[1]) {
            Ok(handle) => u64::from(handle),
            Err(code) => fail(ctx, code),
        },
        // (socket, buffer type, buffer, length)
        "WinHttpWebSocketSend" => {
            let (handle, kind) = (h(0), p(1));
            if let Err(error) = connection(ctx, handle) {
                return Some(u64::from(error));
            }
            if kind == CLOSE_BUFFER || kind > CLOSE_BUFFER || (w(2) == 0 && p(3) != 0) {
                return Some(u64::from(ERROR_INVALID_PARAMETER));
            }
            let data = if p(3) == 0 { Vec::new() } else { memory.read_bytes_at(w(2), p(3).min(64 << 20) as usize).unwrap_or_default() };
            if asynchronous(ctx, handle) {
                queue(ctx, memory, handle, Op::WsSend { kind, data });
                0
            } else {
                code(send_work(ctx, handle, kind, data).map(|_| ()))
            }
        }
        // (socket, buffer, length, &read, &buffer type)
        "WinHttpWebSocketReceive" => {
            let handle = h(0);
            on_cpu(ctx, memory.current_thread()); // (Made again, #2249.)
            if let Err(error) = connection(ctx, handle) {
                return Some(u64::from(error));
            }
            if w(1) == 0 || p(2) == 0 {
                return Some(u64::from(ERROR_INVALID_PARAMETER));
            }
            if asynchronous(ctx, handle) {
                queue(ctx, memory, handle, Op::WsReceive { buffer: a[1], size: p(2) });
                return Some(0);
            }
            if w(3) == 0 || w(4) == 0 {
                return Some(u64::from(ERROR_INVALID_PARAMETER));
            }
            // Nothing yet: off the CPU until something comes, the call made
            // again then (the runner's threads share one); where it
            // cannot, it waits here, in the receive.
            if off_cpu(ctx, memory, handle, &Op::WsReceive { buffer: a[1], size: p(2) }) {
                return Some(0);
            }
            code(receive_work(ctx, handle, p(2)).map(|(bytes, kind)| {
                if !bytes.is_empty() {
                    let _ = memory.write_bytes_at(w(1), &bytes);
                }
                let _ = memory.write_u32_at(w(3), bytes.len() as u32);
                let _ = memory.write_u32_at(w(4), kind);
            }))
        }
        // (socket, status, reason, its length in bytes)
        "WinHttpWebSocketClose" | "WinHttpWebSocketShutdown" => {
            let handle = h(0);
            if let Err(error) = connection(ctx, handle) {
                return Some(u64::from(error));
            }
            let status = a[1] as u16;
            if p(3) > 123 || (w(2) == 0 && p(3) != 0) {
                return Some(u64::from(ERROR_INVALID_PARAMETER));
            }
            let reason = if p(3) == 0 { Vec::new() } else { memory.read_bytes_at(w(2), p(3) as usize).unwrap_or_default() };
            let wait = name == "WinHttpWebSocketClose";
            if asynchronous(ctx, handle) {
                queue(ctx, memory, handle, if wait { Op::WsClose { status, reason } } else { Op::WsShutdown { status, reason } });
                0
            } else {
                code(close_work(ctx, handle, status, reason, wait))
            }
        }
        // (socket, &status, reason buffer, its length, &length used)
        "WinHttpWebSocketQueryCloseStatus" => {
            let connection = match connection(ctx, h(0)) {
                Ok(connection) => connection,
                Err(error) => return Some(u64::from(error)),
            };
            if w(1) == 0 || w(4) == 0 {
                return Some(u64::from(ERROR_INVALID_PARAMETER));
            }
            let Some((status, reason)) = connection.close_status() else {
                return Some(u64::from(ERROR_INVALID_OPERATION));
            };
            let _ = memory.write_bytes_at(w(1), &status.to_le_bytes());
            let _ = memory.write_u32_at(w(4), reason.len() as u32);
            if (reason.len() as u32) > p(3) || (w(2) == 0 && !reason.is_empty()) {
                return Some(u64::from(ERROR_INSUFFICIENT_BUFFER));
            }
            if !reason.is_empty() {
                let _ = memory.write_bytes_at(w(2), &reason);
            }
            0
        }
        _ => return None,
    })
}
