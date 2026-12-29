//! The poll of `\Device\Afd` (#2289): IOCTL_AFD_POLL through
//! NtDeviceIoControlFile, which mio (tokio), wepoll and libuv wait for
//! sockets with instead of `select`, as `afdpoll2289.c` saw it on Windows
//! Server 2025 and 2022 (x64 and x86 alike but for the sizes; AF_UNIX
//! sockets' events are `afunix2199.c`'s `afd-*`):
//!
//! - NtCreateFile and NtOpenFile of `\Device\Afd`, with any name after it
//!   and in any case (`\Device\Afd\Mio`, `\Device\Afd\Wepoll`), with any
//!   disposition, open the device: status 0, the block's Information 0;
//!   GetFileType 3, no handle flags. One opened without
//!   FILE_SYNCHRONOUS_IO_* binds to a completion port once (again:
//!   ERROR_INVALID_PARAMETER) and takes SetFileCompletionNotificationModes;
//!   one opened with it refuses both (87).
//! - The request is AFD_POLL_INFO in and out (METHOD_BUFFERED: what comes
//!   back is the input changed): Timeout (8 bytes), NumberOfHandles,
//!   Exclusive, then for each socket its handle (pointer-sized), the
//!   events asked and a status: 16 + 16 a socket in a 64-bit process,
//!   16 + 12 in a 32-bit one. No sockets, or either buffer shorter than
//!   that: STATUS_INVALID_PARAMETER, the block untouched. A handle that is
//!   none STATUS_INVALID_HANDLE, one of another kind
//!   STATUS_OBJECT_TYPE_MISMATCH.
//! - What a socket has, of the events asked: a listener with a connection
//!   waiting AFD_POLL_ACCEPT 0x80; a connected stream AFD_POLL_CONNECT 0x40
//!   and AFD_POLL_SEND 0x04 (0x40 alone while its sends would block), with
//!   data AFD_POLL_RECEIVE 0x01 more, after its peer's FIN
//!   AFD_POLL_DISCONNECT 0x08 (which stays, read or not; RECEIVE is not
//!   said for it), reset AFD_POLL_ABORT 0x10 (0x54 with SEND and CONNECT);
//!   a connect that failed AFD_POLL_CONNECT_FAIL 0x100 alone, with the
//!   status STATUS_CONNECTION_REFUSED beside it; a UDP socket 0x04, 0x05
//!   with a datagram, 0x40 more once connected. A fresh, a bound and a
//!   connecting stream socket, and an idle listener, have nothing.
//! - A poll with something to say ends in the call: status 0, Information
//!   16 and each socket that has something, in the order given, with its
//!   events and status (the others left out). With nothing to say and a
//!   Timeout of 0 it ends at once too, with no sockets. Otherwise it
//!   waits: through a handle opened with FILE_SYNCHRONOUS_IO_* in the
//!   call; else the call answers STATUS_PENDING, the block untouched, and
//!   it ends when a socket has an event asked for, when its Timeout runs
//!   out (STATUS_TIMEOUT 0x102 in the block, Information 16, no sockets),
//!   when it is cancelled (STATUS_CANCELLED, Information 16, the buffer as
//!   given) or when a socket it names is closed (AFD_POLL_LOCAL_CLOSE
//!   0x20, asked for or not).
//! - How it ends: the block written, the event given set (unset as a poll
//!   that pends starts), the routine given queued to the thread as an APC
//!   (ApcContext, the block, 0; one done in the call too), and a packet of
//!   the Information, the handle's key and the ApcContext to the port the
//!   handle is bound to, one done in the call too (none without an
//!   ApcContext, none for one done in the call with
//!   FILE_SKIP_COMPLETION_PORT_ON_SUCCESS). With a packet the block is
//!   written when the packet leaves the port. A routine on a handle bound
//!   to a port is STATUS_INVALID_PARAMETER.
//! - NtCancelIoFileEx(handle, block or NULL, its own block) ends the
//!   polls made through the handle (the one with that block; all, the
//!   newest first): 0 and {0, 0}, or STATUS_NOT_FOUND in both. CancelIoEx
//!   and CancelIo do the same (ERROR_NOT_FOUND). Closing the handle
//!   cancels its polls.
//! - Exclusive: a poll with it ends every other exclusive poll under way
//!   that names one of its sockets, through whatever handle (status 0,
//!   Information 16, no sockets: libuv's two requests); polls without it
//!   are left. Through a handle opened with FILE_SYNCHRONOUS_IO_* it is
//!   STATUS_INVALID_PARAMETER.
//! - Several polls of one socket under way without it (`t-*`, `o-*`): an
//!   event ends the oldest only, with the event if the newest one's mask
//!   has it, and the others then wait for nothing but their cancelling.
//! - A socket is a device too (libuv polls through a socket of its own
//!   bound to the port, the OVERLAPPED's first two fields the block): the
//!   same, the packets with that socket's key.
//!
//! Not as on Windows: a Timeout that is a time of day (positive) is no
//! timeout (the programs give INT64_MAX); AFD_POLL_RECEIVE_EXPEDITED is
//! never said; a packet whose ApcContext is not the block says success
//! whatever the poll's status (`p-ctx-other-cancel-packet`; the block has
//! it); a status other than refused beside AFD_POLL_CONNECT_FAIL is OTW's
//! choice. A poll that ends with no event of its own sets the handle's
//! (a wait on the handle ends, `e-plain`).
//!
//! The polls under way are looked at in the leaf's poll, which every call
//! and every wait of the process makes. An AF_UNIX socket's peer wakes
//! the process (`unix::afd_watch`); for a host socket, socket activity
//! wakes one waiting thread of it (`host_polls`, #2254), as for a TCP
//! socket's overlapped I/O; for a Timeout a wait comes back (`busy`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const IOCTL_AFD_POLL: u32 = 0x0001_2024;
const STATUS_TIMEOUT: u32 = 0x102;
const STATUS_PENDING: u32 = 0x103;
const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;
const STATUS_INVALID_DEVICE_REQUEST: u32 = 0xC000_0010;
const STATUS_OBJECT_TYPE_MISMATCH: u32 = 0xC000_0024;
const STATUS_INSUFFICIENT_RESOURCES: u32 = 0xC000_009A;
const STATUS_IO_TIMEOUT: u32 = 0xC000_00B5;
const STATUS_CANCELLED: u32 = 0xC000_0120;
const STATUS_NOT_FOUND: u32 = 0xC000_0225;
const STATUS_CONNECTION_REFUSED: u32 = 0xC000_0236;
const STATUS_NETWORK_UNREACHABLE: u32 = 0xC000_023C;
const STATUS_HOST_UNREACHABLE: u32 = 0xC000_023D;

const AFD_POLL_RECEIVE: u32 = 0x01;
const AFD_POLL_SEND: u32 = 0x04;
const AFD_POLL_DISCONNECT: u32 = 0x08;
const AFD_POLL_ABORT: u32 = 0x10;
const AFD_POLL_LOCAL_CLOSE: u32 = 0x20;
const AFD_POLL_CONNECT: u32 = 0x40;
const AFD_POLL_ACCEPT: u32 = 0x80;
const AFD_POLL_CONNECT_FAIL: u32 = 0x100;

/// AFD_POLL_INFO before its sockets.
const HEADER: u32 = 16;
/// The sockets one poll may name here.
const MOST: u32 = 4096;
const FILE_TYPE_PIPE: u64 = 3;
const INFINITE: u32 = u32::MAX;

/// An open handle of the device.
struct Device {
    /// Opened with FILE_SYNCHRONOUS_IO_ALERT or _NONALERT: its polls wait
    /// in the call.
    synchronous: bool,
    /// Bound to a completion port.
    bound: bool,
}

/// A socket a poll names.
#[derive(Clone)]
struct Named {
    /// The handle as given (what comes back).
    handle: u64,
    /// Its socket (a copy's); 0: a handle of the device itself, which has
    /// nothing to say (`bad-afd-handle`).
    socket: u32,
    /// The events asked.
    mask: u32,
    /// An older poll of the socket was ended by an event: this one waits
    /// for it no more.
    dead: bool,
}

/// A poll under way.
#[derive(Clone)]
struct Poll {
    id: u64,
    /// The handle it was made through: the device's, or a socket.
    device: u32,
    thread: u32,
    block: u64,
    event: u32,
    routine: u64,
    context: u64,
    output: u64,
    /// AFD_POLL_INFO's first 16 bytes as given.
    header: [u8; 16],
    named: Vec<Named>,
    exclusive: bool,
    deadline: Option<Instant>,
    /// Its thread waits in the call for `event`, OTW's own.
    waited: bool,
}

/// A thread waiting in a poll made through a handle that waits.
struct Wait {
    id: u64,
    event: u32,
    deadline: Option<Instant>,
    /// How it ended, once it has.
    ended: Option<u32>,
}

/// How a poll ends.
enum End {
    /// With these of its sockets (their place in it), events and statuses.
    Events(Vec<(usize, u32, u32)>),
    /// With no socket: its Timeout ran out (STATUS_TIMEOUT), it was 0, or
    /// another exclusive poll took its place (0).
    Nothing(u32),
    Cancelled,
}

/// The process's handles of the device and its polls under way, in the
/// order made.
#[derive(Default)]
pub(super) struct Afd {
    devices: HashMap<u32, Device>,
    polls: Vec<Poll>,
    waits: HashMap<u32, Wait>,
    /// The sockets whose last connect failed in the call, and why (a
    /// selected socket's is its entry's `failed`).
    failed: HashMap<u32, u32>,
    next: u64,
}

/// A WinSock call has ended: a connect that failed in the call is kept
/// (a poll says AFD_POLL_CONNECT_FAIL of its socket from then on,
/// `tcp-connect-failed`), until the socket's next connect or its close.
pub(super) fn after(ctx: &ApiContext, name: &str, args: &[u32], outcome: Option<&ApiOutcome>) {
    let (Some(&socket), Some(outcome)) = (args.first(), outcome) else { return };
    if !matches!(name, "connect" | "WSAConnect" | "closesocket") {
        return;
    }
    let mut shared = ctx.shared.borrow_mut();
    let error = shared.ext.get::<WinSockState>().last_error;
    let refused = name != "closesocket" && outcome.value == u32::MAX && matches!(error, WSAECONNREFUSED | WSAETIMEDOUT | WSAENETDOWN | WSAENETUNREACH | WSAEHOSTUNREACH);
    if refused {
        shared.ext.get_mut::<Afd>().failed.insert(socket, error);
    } else if let Some(afd) = shared.ext.find_mut::<Afd>() {
        // (A connect under way, WSAEWOULDBLOCK, is none that failed.)
        afd.failed.remove(&socket);
    }
}

fn win32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
}

/// Whether `handle` is one of the device's.
fn is_device(ctx: &ApiContext, handle: u32) -> bool {
    ctx.shared.borrow().ext.find::<Afd>().is_some_and(|afd| afd.devices.contains_key(&handle))
}

/// Whether `handle` is a socket of the process (its own value, or a copy).
fn is_socket(ctx: &ApiContext, handle: u32) -> bool {
    let socket = file_handle::socket_of(ctx, handle);
    socket != 0 && ctx.shared.borrow().ext.find::<WinSockState>().is_some_and(|state| state.sockets.contains_key(&socket))
}

/// NtCreateFile or NtOpenFile of `native`: the device's new handle if it
/// names the device (`\Device\Afd`, alone or with anything after it, in
/// any case: `open-*`).
pub(super) fn open(ctx: &ApiContext, native: &str, synchronous: bool) -> Option<Result<u32, u32>> {
    const DEVICE: &str = "\\Device\\Afd";
    let start = native.get(..DEVICE.len())?;
    if !start.eq_ignore_ascii_case(DEVICE) {
        return None;
    }
    // (`\Device\Afdx` is no device: STATUS_OBJECT_NAME_NOT_FOUND, `open-other`.)
    if !matches!(native.as_bytes().get(DEVICE.len()), None | Some(b'\\')) {
        return Some(Err(0xC000_0034));
    }
    let mut shared = ctx.shared.borrow_mut();
    let Some(handle) = shared.pinned_stand_in("afd") else {
        return Some(Err(STATUS_INSUFFICIENT_RESOURCES));
    };
    shared.ext.get_mut::<Afd>().devices.insert(handle, Device { synchronous, bound: false });
    Some(Ok(handle))
}

/// CreateIoCompletionPort of a handle of the device (`bind-*`): once, and
/// not one that waits.
pub(super) fn bind_to_port(ctx: &ApiContext, handle: u32, port_exists: bool) -> Option<Result<(), u32>> {
    let mut shared = ctx.shared.borrow_mut();
    let device = shared.ext.find_mut::<Afd>()?.devices.get_mut(&handle)?;
    Some(if device.synchronous || device.bound {
        Err(87)
    } else if !port_exists {
        Err(6)
    } else {
        device.bound = true;
        Ok(())
    })
}

/// Whether a handle of the device does overlapped I/O (`modes-*`).
pub(super) fn overlapped(ctx: &ApiContext, handle: u32) -> Option<bool> {
    ctx.shared.borrow().ext.find::<Afd>()?.devices.get(&handle).map(|device| !device.synchronous)
}

/// The file object a wait on a handle of the device waits for: the handle
/// itself, its event unset until a poll made through it with no event of
/// its own ends (`e-plain`).
pub(super) fn file_object(ctx: &ApiContext, handle: u32) -> Option<(u32, bool)> {
    is_device(ctx, handle).then_some((handle, false))
}

/// NTDLL's and KERNEL32's calls of a handle of the device, and the poll
/// and its cancelling through a socket; `None`: not this module's.
pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let handle = u32::try_from(arg(0)).ok()?;
    let device = is_device(ctx, handle);
    match name {
        // (handle, event, routine, context, block, code, in, its length,
        // out, its length)
        "NtDeviceIoControlFile" if device || is_socket(ctx, handle) => {
            if arg(5) as u32 != IOCTL_AFD_POLL {
                // (A socket's other requests are as they were.)
                return device.then(|| ApiOutcome::wide(u64::from(STATUS_INVALID_DEVICE_REQUEST), 10));
            }
            let through = if device { handle } else { file_handle::socket_of(ctx, handle) };
            Some(ApiOutcome::wide(u64::from(poll_call(ctx, memory, through, a)), 10))
        }
        // (handle, the block of the request to cancel or NULL, its own block)
        "NtCancelIoFileEx" if device || is_socket(ctx, handle) => {
            let which = (arg(1) != 0).then(|| arg(1));
            let through = if device { handle } else { file_handle::socket_of(ctx, handle) };
            let mut any = cancel(ctx, memory, through, which);
            if !device {
                any |= overlapped::cancel(ctx, memory, through, which).unwrap_or(false);
            }
            let status = if any { 0 } else { STATUS_NOT_FOUND };
            if arg(2) != 0 {
                let _ = memory.write_ptr_at(arg(2), u64::from(status));
                let _ = memory.write_ptr_at(arg(2) + u64::from(memory.ptr_size()), 0);
            }
            Some(ApiOutcome::wide(u64::from(status), 3))
        }
        "CloseHandle" if device => {
            cancel(ctx, memory, handle, None);
            {
                let mut shared = ctx.shared.borrow_mut();
                shared.ext.get_mut::<Afd>().devices.remove(&handle);
                shared.stand_ins.remove(&handle);
                shared.pinned.remove(&handle);
            }
            crate::win32::kernel32::forget_handle_port(ctx, handle);
            crate::win32::sync::forget_file_handle(ctx, handle);
            crate::win32::handle_values::closed(ctx, handle);
            Some(ApiOutcome::wide(1, 1))
        }
        "GetFileType" if device => Some(ApiOutcome::wide(FILE_TYPE_PIPE, 1)),
        "GetHandleInformation" if device => {
            if arg(1) != 0 {
                let _ = memory.write_u32_at(arg(1), 0);
            }
            Some(ApiOutcome::wide(1, 2))
        }
        _ => None,
    }
}

/// The NTSTATUS beside AFD_POLL_CONNECT_FAIL for a connect that failed
/// with WinSock's `error` (refused: `tcp-connect-failed`).
fn connect_status(error: u32) -> u32 {
    match error {
        WSAETIMEDOUT => STATUS_IO_TIMEOUT,
        WSAENETUNREACH => STATUS_NETWORK_UNREACHABLE,
        WSAEHOSTUNREACH => STATUS_HOST_UNREACHABLE,
        _ => STATUS_CONNECTION_REFUSED,
    }
}

/// What `socket` has now: its events, and the status beside them.
fn state_of(shared: &mut SharedState, socket: u32) -> (u32, u32) {
    if socket == 0 {
        return (0, 0);
    }
    if let Some(found) = unix::afd_events(shared, socket) {
        return found;
    }
    let refused = shared.ext.find::<Afd>().and_then(|afd| afd.failed.get(&socket).copied()).unwrap_or(0);
    let state = shared.ext.get_mut::<WinSockState>();
    // (The look first: a connect under way may fail as it is looked at.)
    let Some(ready) = events::ready_of(state, socket, false) else {
        return (0, 0);
    };
    let Some(entry) = state.sockets.get_mut(&socket) else {
        return (0, 0);
    };
    let failed = if entry.failed != 0 { entry.failed } else { refused };
    if failed != 0 && !matches!(entry.kind, GuestSocket::TcpListener { .. } | GuestSocket::Udp(_)) {
        return (AFD_POLL_CONNECT_FAIL, connect_status(failed));
    }
    let flag = |on: bool, bit: u32| if on { bit } else { 0 };
    let events = match &entry.kind {
        GuestSocket::TcpListener { .. } => flag(ready.read, AFD_POLL_ACCEPT),
        GuestSocket::TcpStream(_) if entry.connecting => 0,
        GuestSocket::TcpStream(_) => {
            let end = if ready.error { AFD_POLL_ABORT } else { flag(ready.hup, AFD_POLL_DISCONNECT) };
            AFD_POLL_CONNECT | flag(ready.write, AFD_POLL_SEND) | flag(ready.read, AFD_POLL_RECEIVE) | end
        }
        GuestSocket::Udp(_) => AFD_POLL_SEND | flag(ready.read, AFD_POLL_RECEIVE) | flag(entry.remote_addr.is_some(), AFD_POLL_CONNECT),
        GuestSocket::Unbound { kind, .. } => flag(*kind == SOCK_DGRAM, AFD_POLL_SEND),
        GuestSocket::Unix => 0,
    };
    (events, 0)
}

/// The timeout of AFD_POLL_INFO as a deadline: a negative one counts
/// 100 ns from now; INT64_MAX (and any time of day) is none.
fn deadline_of(timeout: i64) -> Option<Instant> {
    (timeout < 0).then(|| Instant::now() + Duration::from_nanos(timeout.unsigned_abs().saturating_mul(100)))
}

/// NtDeviceIoControlFile(handle, event, routine, context, block,
/// IOCTL_AFD_POLL, in, its length, out, its length) through `device` (the
/// device's handle, or a socket): its NTSTATUS. Every pointer is whole: a
/// 64-bit program's may be above 4 GiB.
fn poll_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, device: u32, a: &[u64]) -> u32 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let thread = memory.current_thread();
    // (Made again, its thread back on the CPU: it waits on.)
    if ctx.shared.borrow().ext.find::<Afd>().is_some_and(|afd| afd.waits.contains_key(&thread)) {
        return wait(ctx, memory, thread);
    }
    let (event, routine, context, block) = (arg(1) as u32, arg(2), arg(3), arg(4));
    let (input, input_length, output, output_length) = (arg(6), arg(7) as u32, arg(8), arg(9) as u32);
    let entry = 8 + memory.ptr_size();
    let Some(header) = (input != 0 && input_length >= HEADER).then(|| memory.read_bytes_at(input, HEADER as usize)).flatten() else {
        return STATUS_INVALID_PARAMETER;
    };
    let header: [u8; 16] = header.try_into().unwrap_or([0; 16]);
    let timeout = i64::from_le_bytes(header[..8].try_into().unwrap_or([0; 8]));
    let count = u32::from_le_bytes(header[8..12].try_into().unwrap_or([0; 4]));
    let exclusive = u32::from_le_bytes(header[12..].try_into().unwrap_or([0; 4])) != 0;
    if count == 0 || count > MOST || input_length < HEADER + count * entry || output == 0 || output_length < HEADER + count * entry {
        return STATUS_INVALID_PARAMETER;
    }
    let (synchronous, bound) = {
        let shared = ctx.shared.borrow();
        let device_of = shared.ext.find::<Afd>().and_then(|afd| afd.devices.get(&device));
        (device_of.is_some_and(|d| d.synchronous), device_of.is_some_and(|d| d.bound))
    };
    let bound = bound || crate::win32::kernel32::handle_port_bound(ctx, device);
    // (`exclusive-sync`, `t-apc-port`.)
    if (synchronous && exclusive) || (routine != 0 && bound) {
        return STATUS_INVALID_PARAMETER;
    }
    let mut named = Vec::new();
    for i in 0..u64::from(count) {
        let at = input + u64::from(HEADER) + i * u64::from(entry);
        let handle = memory.read_ptr_at(at).unwrap_or(0);
        let mask = memory.read_u32_at(at + u64::from(memory.ptr_size())).unwrap_or(0);
        let low = u32::try_from(handle).unwrap_or(0);
        let socket = if low != 0 && is_socket(ctx, low) {
            file_handle::socket_of(ctx, low)
        } else if low != 0 && is_device(ctx, low) {
            0
        } else if low != 0 && (ctx.shared.borrow().sync.names(low) || ctx.shared.borrow().stand_ins.contains_key(&low)) {
            return STATUS_OBJECT_TYPE_MISMATCH;
        } else {
            return STATUS_INVALID_HANDLE;
        };
        named.push(Named { handle, socket, mask, dead: false });
    }
    if block == 0 {
        return 0xC000_0005; // STATUS_ACCESS_VIOLATION
    }
    let id = {
        let mut shared = ctx.shared.borrow_mut();
        let afd = shared.ext.get_mut::<Afd>();
        afd.next += 1;
        afd.next
    };
    let mut poll = Poll { id, device, thread, block, event, routine, context, output, header, named, exclusive, deadline: deadline_of(timeout), waited: false };
    if exclusive {
        displace(ctx, memory, &poll);
    }
    // What its sockets have now, of what it asks itself.
    let ready: Vec<(usize, u32, u32)> = {
        let mut shared = ctx.shared.borrow_mut();
        let found = poll.named.iter().enumerate().map(|(i, n)| (i, state_of(&mut shared, n.socket), n.mask));
        found.filter(|&(_, (events, _), mask)| events & mask != 0).map(|(i, (events, status), mask)| (i, events & mask, status)).collect()
    };
    if !ready.is_empty() || timeout == 0 {
        let end = if ready.is_empty() { End::Nothing(0) } else { End::Events(ready) };
        finish(ctx, memory, &poll, end, true);
        return 0;
    }
    {
        let shared = ctx.shared.borrow();
        for n in &poll.named {
            unix::afd_watch(&shared, n.socket);
        }
    }
    if synchronous {
        // It waits in the call, for an event of OTW's own that its end sets.
        poll.event = win32(ctx, memory, "CreateEventW", &[0, 1, 0, 0]);
        poll.waited = true;
        let mut shared = ctx.shared.borrow_mut();
        let afd = shared.ext.get_mut::<Afd>();
        afd.waits.insert(thread, Wait { id, event: poll.event, deadline: poll.deadline, ended: None });
        afd.polls.push(poll);
        drop(shared);
        return wait(ctx, memory, thread);
    }
    // (Its event unset as it starts: `e-event-reset`; with none, the
    // handle's own: `e-plain-before`.)
    if event != 0 {
        crate::win32::sync::reset_event(&mut ctx.shared.borrow_mut().sync, event);
    } else {
        crate::win32::sync::set_file_signalled(ctx, device, false);
    }
    ctx.shared.borrow_mut().ext.get_mut::<Afd>().polls.push(poll);
    crate::win32::sync::idle::watch_sockets(ctx);
    STATUS_PENDING
}

/// `thread` waits for its poll made through a handle that waits: the
/// poll's status once it has ended or its Timeout has run out. (A thread
/// that came off the CPU makes the call again, and waits on here.)
fn wait(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32) -> u32 {
    let Some((id, event, deadline)) = ctx.shared.borrow().ext.find::<Afd>().and_then(|afd| afd.waits.get(&thread).map(|w| (w.id, w.event, w.deadline))) else {
        return STATUS_INVALID_PARAMETER;
    };
    let left = match deadline {
        None => INFINITE,
        Some(deadline) => {
            let left = deadline.saturating_duration_since(Instant::now());
            (left.as_millis() as u32).saturating_add(u32::from(left.subsec_nanos() % 1_000_000 != 0)).min(INFINITE - 1)
        }
    };
    win32(ctx, memory, "WaitForSingleObject", &[event, left]);
    if ctx.shared.borrow().sync.waits_for_thread(thread) {
        // Off the CPU: made again when the event is set or the time is up.
        return STATUS_PENDING;
    }
    // Still under way: its Timeout ran out.
    let poll = {
        let mut shared = ctx.shared.borrow_mut();
        let polls = &mut shared.ext.get_mut::<Afd>().polls;
        polls.iter().position(|p| p.id == id).map(|at| polls.remove(at))
    };
    if let Some(poll) = poll {
        finish(ctx, memory, &poll, End::Nothing(STATUS_TIMEOUT), false);
    }
    let ended = ctx.shared.borrow_mut().ext.get_mut::<Afd>().waits.remove(&thread).and_then(|w| w.ended);
    win32(ctx, memory, "CloseHandle", &[event]);
    ended.unwrap_or(STATUS_TIMEOUT)
}

/// `poll` ends: its buffer, its block, its event, its routine and its
/// packet, as the module's notes say.
fn finish(ctx: &ApiContext, memory: &mut dyn GuestMemory, poll: &Poll, end: End, done_in_call: bool) {
    let ptr = u64::from(memory.ptr_size());
    let mut header = poll.header;
    let (status, sockets) = match end {
        End::Events(ready) => (0, Some(ready)),
        End::Nothing(status) => (status, Some(Vec::new())),
        End::Cancelled => (STATUS_CANCELLED, None),
    };
    let mut information = HEADER;
    if let Some(ready) = &sockets {
        header[8..12].copy_from_slice(&(ready.len() as u32).to_le_bytes());
        for (k, &(i, events, status)) in ready.iter().enumerate() {
            let at = poll.output + u64::from(HEADER) + k as u64 * (8 + ptr);
            let _ = memory.write_ptr_at(at, poll.named[i].handle);
            let _ = memory.write_u32_at(at + ptr, events);
            let _ = memory.write_u32_at(at + ptr + 4, status);
        }
        information += ready.len() as u32 * (8 + ptr as u32);
    }
    let _ = memory.write_bytes_at(poll.output, &header);
    if poll.waited {
        let _ = memory.write_ptr_at(poll.block, u64::from(status));
        let _ = memory.write_ptr_at(poll.block + ptr, u64::from(information));
        let mut shared = ctx.shared.borrow_mut();
        if let Some(wait) = shared.ext.get_mut::<Afd>().waits.get_mut(&poll.thread) {
            wait.ended = Some(status);
        }
        drop(shared);
        crate::win32::sync::signal(ctx, poll.event);
        return;
    }
    crate::win32::kernel32::end_handle_request(ctx, memory, poll.device, poll.block, poll.context, u64::from(status), information, done_in_call, poll.event == 0);
    if poll.event != 0 {
        crate::win32::sync::signal(ctx, poll.event);
    } else if !done_in_call {
        // (A wait on the handle itself ends: `e-plain-after`.)
        crate::win32::sync::set_file_signalled(ctx, poll.device, true);
    }
    if poll.routine != 0 {
        ctx.shared.borrow_mut().sync.apcs.queue_routine(poll.thread, poll.routine, &[poll.context, poll.block, 0]);
        crate::win32::sync::wake_key(ctx, crate::win32::kobj::KEY_APC | u64::from(poll.thread));
    }
}

/// The polls under way that `takes` picks leave the list, in the order
/// made.
fn take(ctx: &ApiContext, takes: impl Fn(&Poll) -> bool) -> Vec<Poll> {
    let mut shared = ctx.shared.borrow_mut();
    let Some(afd) = shared.ext.find_mut::<Afd>() else {
        return Vec::new();
    };
    let (taken, left) = std::mem::take(&mut afd.polls).into_iter().partition(|p| takes(p));
    afd.polls = left;
    taken
}

/// An exclusive poll starts: the exclusive polls under way that name one
/// of its sockets end with nothing (`p-excl-*`, `s-excl-*`).
fn displace(ctx: &ApiContext, memory: &mut dyn GuestMemory, new: &Poll) {
    let shares = |p: &Poll| p.exclusive && p.named.iter().any(|n| n.socket != 0 && new.named.iter().any(|m| m.socket == n.socket));
    for poll in take(ctx, shares) {
        finish(ctx, memory, &poll, End::Nothing(0), false);
    }
}

/// NtCancelIoFileEx, CancelIoEx or CancelIo of `device`: its polls under
/// way (the one whose block is `block`, if given) end cancelled, the
/// newest first (`p-cancel-all-*`); whether there were any.
pub(super) fn cancel(ctx: &ApiContext, memory: &mut dyn GuestMemory, device: u32, block: Option<u64>) -> bool {
    let cancelled = take(ctx, |p| p.device == device && block.is_none_or(|b| b == p.block));
    for poll in cancelled.iter().rev() {
        finish(ctx, memory, poll, End::Cancelled, false);
    }
    !cancelled.is_empty()
}

/// CancelIoEx or CancelIo of a handle of the device: `None` for any other
/// handle (a socket's polls are cancelled with its other I/O).
pub(super) fn cancel_device(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, block: Option<u64>) -> Option<bool> {
    is_device(ctx, handle).then(|| cancel(ctx, memory, handle, block))
}

/// closesocket of `socket` (gone by now): the polls that name it end with
/// AFD_POLL_LOCAL_CLOSE for it (`p-close-socket`, `s-target-closed`), and
/// those made through it are cancelled.
pub(super) fn socket_closed(ctx: &ApiContext, memory: &mut dyn GuestMemory, socket: u32) {
    if socket == 0 || ctx.shared.borrow().ext.find::<Afd>().is_none_or(|afd| afd.polls.is_empty()) || is_socket(ctx, socket) {
        return;
    }
    for poll in take(ctx, |p| p.named.iter().any(|n| n.socket == socket)) {
        let closed = poll.named.iter().enumerate().filter(|(_, n)| n.socket == socket).map(|(i, _)| (i, AFD_POLL_LOCAL_CLOSE, 0)).collect();
        finish(ctx, memory, &poll, End::Events(closed), false);
    }
    cancel(ctx, memory, socket, None);
}

/// The leaf's poll: the polls under way looked at. Of the polls that name
/// a socket only the oldest that still waits for it is ended by what the
/// socket has, with the mask of the newest; the others of that socket
/// wait for it no more.
pub(super) fn poll(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    if ctx.shared.borrow().ext.find::<Afd>().is_none_or(|afd| afd.polls.is_empty()) {
        return;
    }
    // One pass over them, taken out while their sockets are looked at:
    // which end, and with what.
    let ended: Vec<(u64, Vec<(usize, u32, u32)>)> = {
        let mut shared = ctx.shared.borrow_mut();
        // (The program's WSAGetLastError stays what its own call left.)
        let last_error = shared.ext.get::<WinSockState>().last_error;
        let mut polls = std::mem::take(&mut shared.ext.get_mut::<Afd>().polls);
        // Each socket's oldest poll that still waits for it, and the mask
        // of its newest.
        let mut oldest: HashMap<u32, u64> = HashMap::new();
        let mut newest: HashMap<u32, u32> = HashMap::new();
        for poll in &polls {
            for n in poll.named.iter().filter(|n| n.socket != 0) {
                if !n.dead {
                    oldest.entry(n.socket).or_insert(poll.id);
                }
                newest.insert(n.socket, n.mask);
            }
        }
        let mut has: HashMap<u32, (u32, u32)> = HashMap::new();
        let mut ended = Vec::new();
        let now = polls.iter().any(|p| p.deadline.is_some()).then(Instant::now);
        for poll in &polls {
            let mut ready = Vec::new();
            for (i, n) in poll.named.iter().enumerate() {
                if n.dead || oldest.get(&n.socket) != Some(&poll.id) {
                    continue;
                }
                let (events, status) = *has.entry(n.socket).or_insert_with(|| {
                    unix::afd_watch(&shared, n.socket);
                    state_of(&mut shared, n.socket)
                });
                let said = events & newest.get(&n.socket).copied().unwrap_or(n.mask);
                if said != 0 {
                    ready.push((i, said, status));
                }
            }
            if !ready.is_empty() || poll.deadline.is_some_and(|deadline| now.is_some_and(|now| now >= deadline)) {
                ended.push((poll.id, ready));
            }
        }
        // The other polls of a socket that ended one wait for it no more.
        let gone: Vec<u32> = ended.iter().flat_map(|(id, ready)| {
            let poll = polls.iter().find(|p| p.id == *id);
            ready.iter().filter_map(move |&(i, ..)| poll.map(|p| p.named[i].socket))
        }).collect();
        if !gone.is_empty() {
            for n in polls.iter_mut().flat_map(|p| p.named.iter_mut()) {
                n.dead |= gone.contains(&n.socket);
            }
        }
        shared.ext.get_mut::<Afd>().polls = polls;
        shared.ext.get_mut::<WinSockState>().last_error = last_error;
        ended
    };
    for (id, ready) in ended {
        let Some(poll) = take(ctx, |p| p.id == id).pop() else { continue };
        let end = if ready.is_empty() { End::Nothing(STATUS_TIMEOUT) } else { End::Events(ready) };
        finish(ctx, memory, &poll, end, false);
    }
}

/// Whether a wait of the process must come back for the polls under way:
/// for one with a Timeout, and, where socket activity is not told, for
/// one of a host socket. Not for AF_UNIX sockets: their peers wake it.
pub(super) fn busy(ctx: &ApiContext) -> bool {
    let timed = ctx.shared.borrow().ext.find::<Afd>().is_some_and(|afd| afd.polls.iter().any(|p| p.deadline.is_some()));
    timed || (!std::net_watch::told() && host_polls(ctx))
}

/// Whether a poll of a host socket is under way: socket activity wakes a
/// waiting thread of the process for it (`Dll::socket_waits`, #2254),
/// which looked every few milliseconds (#2313).
pub(super) fn host_polls(ctx: &ApiContext) -> bool {
    let shared = ctx.shared.borrow();
    let Some(afd) = shared.ext.find::<Afd>() else { return false };
    afd.polls.iter().any(|p| p.named.iter().any(|n| !n.dead && n.socket != 0 && !unix::is_unix(&shared, n.socket)))
}

#[cfg(test)]
#[path = "afd_tests.rs"]
mod tests;
