//! FILE_FLAG_OVERLAPPED files bound to an I/O completion port (#1238), as
//! `eof1191.c port1238` saw them on Windows Server 2025 and 2022, 32-bit
//! and 64-bit alike:
//!
//! - CreateIoCompletionPort binds the open file, not the handle: a
//!   duplicate posts to the same port with the same key (after the first
//!   handle is closed too), another CreateFile of the file posts nothing.
//!   Binding it again (to any port, through any of its handles) and
//!   binding a handle opened without FILE_FLAG_OVERLAPPED fail with
//!   ERROR_INVALID_PARAMETER; a port that is no port with
//!   ERROR_INVALID_HANDLE.
//! - Every ReadFile and WriteFile with an OVERLAPPED that ends (a read
//!   always pends, a write is done in the call) posts a packet of the
//!   bytes moved, its key and the OVERLAPPED: a read at or past the end
//!   and one a lock refuses too (GetQueuedCompletionStatus then fails
//!   with ERROR_HANDLE_EOF or ERROR_LOCK_VIOLATION, the packet still
//!   taken). A write a lock refuses at once and a call without an
//!   OVERLAPPED (ERROR_INVALID_PARAMETER) post none, nor does any call
//!   whose hEvent has its low bit set, nor one after the port is closed.
//! - With FILE_SKIP_COMPLETION_PORT_ON_SUCCESS (set before or after the
//!   binding, and not cleared by modes 0) a write done in the call posts
//!   none; a read still pends and posts.
//! - A read whose OVERLAPPED has no event leaves Internal STATUS_PENDING
//!   and InternalHigh as they were until its packet leaves the port
//!   (GetOverlappedResult without waiting: ERROR_IO_INCOMPLETE, a
//!   Sleep(100) later too); with an event, or on a file bound to no port,
//!   they are written in the call.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use std::collections::{HashMap, HashSet, VecDeque};

const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_PARAMETER: u32 = 87;
/// FILE_SKIP_COMPLETION_PORT_ON_SUCCESS.
const SKIP_PORT_ON_SUCCESS: u32 = 1;
/// The modes SetFileCompletionNotificationModes knows (with
/// FILE_SKIP_SET_EVENT_ON_HANDLE).
const KNOWN_MODES: u32 = 3;

/// The process's open files bound to ports.
#[derive(Default)]
pub struct FilePorts {
    next: u32,
    /// The open file each handle is (a handle and its duplicates share it).
    opened: HashMap<u32, u32>,
    /// The port and key of each open file bound to one.
    bound: HashMap<u32, (u32, u64)>,
    /// Open files with FILE_SKIP_COMPLETION_PORT_ON_SUCCESS.
    skip: HashSet<u32>,
    /// The notification modes each open file was given, all it was ever
    /// given (FileIoCompletionNotificationInformation: modes are added,
    /// never taken away, #1596).
    modes: HashMap<u32, u32>,
    /// An operation's deferred `(status, bytes)` between finishing and
    /// posting its packet.
    deferred: HashMap<u64, (u64, u32)>,
    /// Per OVERLAPPED, the file, socket and pipe packets in ports (in
    /// order), each with the `(status, bytes)` its OVERLAPPED still waits
    /// for.
    queued: HashMap<u64, VecDeque<Option<(u64, u32)>>>,
}

impl FilePorts {
    fn open_file(&mut self, handle: u32) -> u32 {
        if let Some(&file) = self.opened.get(&handle) {
            return file;
        }
        self.next += 1;
        self.opened.insert(handle, self.next);
        self.next
    }
}

/// Whether a file handle's open file or a port an open file is bound to
/// has the value `handle` (#1466: `handle_values`; a closed port's value
/// is not handed out again while a file is bound to it).
pub(crate) fn port_names_handle(shared: &crate::win32::SharedState, handle: u32) -> bool {
    shared.ext.find::<FilePorts>().is_some_and(|ports| ports.opened.contains_key(&handle) || ports.bound.values().any(|&(port, _)| port == handle))
}

/// The port and key `handle`'s open file is bound to, while the port is
/// open.
fn port_of(ctx: &ApiContext, handle: u32) -> Option<(u32, u64)> {
    let bound = {
        let shared = ctx.shared.borrow();
        let ports = shared.ext.get::<FilePorts>();
        ports.opened.get(&handle).and_then(|file| ports.bound.get(file)).copied()
    };
    bound.filter(|&(port, _)| !crate::win32::sync::was_closed(ctx, port))
}

/// CreateIoCompletionPort of a file handle (`handle`) to `port`, which
/// exists: the error it fails with.
pub(crate) fn bind_file_port(ctx: &ApiContext, handle: u32, port: u32, key: u64) -> Result<(), u32> {
    if !is_overlapped_file(ctx, handle) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    if !ctx.shared.borrow().nt.ports.contains_key(&port) {
        return Err(ERROR_INVALID_HANDLE);
    }
    let mut shared = ctx.shared.borrow_mut();
    let ports = shared.ext.get_mut::<FilePorts>();
    let file = ports.open_file(handle);
    if ports.bound.contains_key(&file) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    ports.bound.insert(file, (port, key));
    Ok(())
}

/// SetFileCompletionNotificationModes of a file handle: the error it
/// fails with.
pub(crate) fn set_file_notification_modes(ctx: &ApiContext, handle: u32, modes: u32) -> Result<(), u32> {
    if modes & !KNOWN_MODES != 0 || !is_overlapped_file(ctx, handle) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    if modes & SKIP_PORT_ON_SUCCESS != 0 {
        let mut shared = ctx.shared.borrow_mut();
        let ports = shared.ext.get_mut::<FilePorts>();
        let file = ports.open_file(handle);
        ports.skip.insert(file);
    }
    Ok(())
}

/// `to` is a duplicate of `from`: the same open file (a socket's copy
/// too, #1553: bound once for both, its I/O's packets to that port).
pub fn duplicate_file_port(ctx: &ApiContext, from: u32, to: u32) {
    let mut shared = ctx.shared.borrow_mut();
    let ports = shared.ext.get_mut::<FilePorts>();
    let file = ports.open_file(from);
    ports.opened.insert(to, file);
}

/// `handle` is closed: its open file is forgotten with its last handle,
/// and the port it was bound to with it if that was closed and nothing
/// else holds it (#1490).
pub(crate) fn forget_file_port(ctx: &ApiContext, handle: u32) {
    let unbound = {
        let mut shared = ctx.shared.borrow_mut();
        let ports = shared.ext.get_mut::<FilePorts>();
        let Some(file) = ports.opened.remove(&handle) else {
            return;
        };
        if ports.opened.values().any(|&other| other == file) {
            return;
        }
        ports.skip.remove(&file);
        ports.modes.remove(&file);
        ports.bound.remove(&file)
    };
    if let Some((port, _)) = unbound {
        let_go_port(ctx, port);
    }
}

/// CloseHandle of this process's completion port `port` (#1490), the
/// handle closed already (`sync::close`). As on Windows its packets are
/// dropped, and a GetQueuedCompletionStatus under way on it wakes to fail
/// with ERROR_ABANDONED_WAIT_0 (Microsoft's GetQueuedCompletionStatus
/// page, Remarks; `nt`). Its queue, empty, stays while anything still
/// posts to it or waits on it, which keeps its value from being handed
/// out again; [`let_go_port`] forgets it once nothing does.
pub(crate) fn close_port(ctx: &ApiContext, port: u32) {
    let dropped = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(queue) = shared.nt.ports.get_mut(&port) else {
            return;
        };
        std::mem::take(queue)
    };
    // The OVERLAPPEDs of packets dropped wait for them no more.
    if !dropped.is_empty() {
        let mut shared = ctx.shared.borrow_mut();
        let ports = shared.ext.get_mut::<FilePorts>();
        for &(_, _, overlapped, _, posted) in &dropped {
            if !posted {
                if let Some(entries) = ports.queued.get_mut(&overlapped) {
                    entries.pop_front();
                    if entries.is_empty() {
                        ports.queued.remove(&overlapped);
                    }
                }
            }
        }
    }
    crate::win32::sync::signal(ctx, port);
}

/// GetQueuedCompletionStatus's wait, up to `timeout` ms, for a packet in
/// `port`: None once there is one, its time is out or the thread came off
/// the CPU (the call is made again); else the error of a closed port,
/// ERROR_INVALID_HANDLE of one closed before the call and
/// ERROR_ABANDONED_WAIT_0 of one closed while it waited (Microsoft's page
/// of the function, Remarks; #1490). Woken for a packet another thread
/// took, it waits on for what is left of its time (#2631).
pub(crate) fn await_packet(ctx: &ApiContext, memory: &mut dyn GuestMemory, port: u32, timeout: u32) -> Option<u32> {
    use crate::win32::sync;
    let args = [u64::from(port), u64::from(timeout)];
    sync::limits::limited(ctx, memory, "GetQueuedCompletionStatus", &args, |_| timeout, |memory, limit| {
        let mut waited = limit.again();
        loop {
            if sync::was_closed(ctx, port) {
                return Some(if waited { crate::win32::nt::ERROR_ABANDONED_WAIT_0 } else { ERROR_INVALID_HANDLE });
            }
            if ctx.shared.borrow().nt.ports.get(&port).is_some_and(|queue| !queue.is_empty()) {
                return None;
            }
            let mut call = |name: &'static str, args: &[u32]| crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", crate::kernel::pe::ImportName::named(name), args, 0).map(|o| o.value);
            call("ResetEvent", &[port]);
            let woken = call("WaitForSingleObject", &[port, limit.ms()]) == Some(0);
            if memory.stopping() || ctx.shared.borrow().sync.waits_for_thread(memory.current_thread()) {
                return None;
            }
            // (A handle that is no port, a file's or a process's, may be
            // signalled for good: no packet will come.)
            let waits_on = woken && ctx.shared.borrow().nt.ports.contains_key(&port);
            if !waits_on && !sync::was_closed(ctx, port) {
                return None;
            }
            waited = true;
            limit.go_on();
        }
    })
}

/// Forget this process's closed completion port `port` once nothing
/// posts to it (an open file, pipe end or file of another process's bound
/// to it, a job told to it) and no wait is under way on it (#1490); then
/// its value goes back (`handle_values`). Nothing happens to an open port
/// or to a value that is no port.
pub(crate) fn let_go_port(ctx: &ApiContext, port: u32) {
    if forget_port(ctx, port) {
        crate::win32::handle_values::closed(ctx, port);
    }
}

/// [`let_go_port`] without giving the value back: whether the port was
/// forgotten (`sync`'s sweep gives the value back itself).
pub(crate) fn forget_port(ctx: &ApiContext, port: u32) -> bool {
    if !ctx.shared.borrow().nt.ports.contains_key(&port) || !crate::win32::sync::was_closed(ctx, port) {
        return false;
    }
    let pid = {
        let shared = ctx.shared.borrow();
        let bound = shared.ext.find::<FilePorts>().is_some_and(|ports| ports.bound.values().any(|&(bound, _)| bound == port));
        if bound || shared.sync.names(port) {
            return false;
        }
        shared.pid
    };
    if !crate::win32::kobj::with(|k| k.let_go_port(pid, port)) {
        return false;
    }
    ctx.shared.borrow_mut().nt.ports.remove(&port);
    true
}

/// Forget every closed completion port of this process nothing holds any
/// more ([`let_go_port`]): what let go of one without saying so (a pipe
/// end or job closed in another process) does not keep it for good.
pub(crate) fn let_go_closed_ports(ctx: &ApiContext) {
    let closed: Vec<u32> = {
        let shared = ctx.shared.borrow();
        shared.nt.ports.keys().copied().filter(|&port| crate::win32::sync::closed_in(&shared.sync, port)).collect()
    };
    for port in closed {
        let_go_port(ctx, port);
    }
}

/// The event an OVERLAPPED names (its low bit included).
fn event_of(memory: &mut dyn GuestMemory, overlapped: impl Into<u64>) -> u64 {
    // (Whole: a 64-bit program's OVERLAPPED may be above 4 GiB, #1961.)
    let at = overlapped.into() + 2 * u64::from(memory.ptr_size()) + 8;
    memory.read_ptr_at(at).unwrap_or(0)
}

/// A read of a FILE_FLAG_OVERLAPPED `handle` has ended with `status` and
/// `bytes`: its OVERLAPPED says so now, or (bound to a port, no event)
/// once its packet leaves the port.
pub(super) fn finish_pending_read(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, overlapped: u64, status: u64, bytes: u32) {
    if event_of(memory, overlapped) == 0 && port_of(ctx, handle).is_some() {
        let _ = memory.write_ptr_at(overlapped, STATUS_PENDING);
        ctx.shared.borrow_mut().ext.get_mut::<FilePorts>().deferred.insert(overlapped, (status, bytes));
    } else {
        finish_overlapped_as(ctx, memory, overlapped, status, bytes);
    }
}

/// Overlapped I/O of `handle` has ended (`done_in_call`: a write, not a
/// pending read): the packet for its open file's port.
pub(super) fn post_file_packet(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, overlapped: u64, bytes: u32, done_in_call: bool) {
    let Some((port, key)) = port_of(ctx, handle) else {
        return;
    };
    // An event handle with its low bit set asks for no packet.
    if event_of(memory, overlapped) & 1 != 0 {
        return;
    }
    if done_in_call {
        let shared = ctx.shared.borrow();
        let ports = shared.ext.get::<FilePorts>();
        if ports.opened.get(&handle).is_some_and(|file| ports.skip.contains(file)) {
            return;
        }
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        let ports = shared.ext.get_mut::<FilePorts>();
        let deferred = ports.deferred.remove(&overlapped);
        ports.queued.entry(overlapped).or_default().push_back(deferred);
    }
    crate::win32::ipc::post(ctx, memory, port, bytes, key, overlapped);
}

/// Whether `port` is an open completion port of this process.
pub(crate) fn is_open_port(ctx: &ApiContext, port: u32) -> bool {
    !crate::win32::sync::was_closed(ctx, port) && ctx.shared.borrow().nt.ports.contains_key(&port)
}

/// Queue a pipe's completion packet on `port` of this process (`deferred`:
/// `Some((status, bytes))` when its OVERLAPPED waits for the packet, #2611).
pub(crate) fn post_pipe_packet(ctx: &ApiContext, memory: &mut dyn GuestMemory, port: u32, bytes: u32, key: u64, overlapped: u64, deferred: Option<(u64, u32)>) {
    if !is_open_port(ctx, port) {
        return;
    }
    ctx.shared.borrow_mut().ext.get_mut::<FilePorts>().queued.entry(overlapped).or_default().push_back(deferred);
    crate::win32::ipc::post(ctx, memory, port, bytes, key, overlapped);
}

/// A leaf's overlapped handle (a socket, #1517) bound to `port` with
/// `key` by CreateIoCompletionPort or BindIoCompletionCallback (the leaf
/// checked it may be: [`crate::win32::dlls::Dll::bind_to_port`]).
pub fn bind_handle_port(ctx: &ApiContext, handle: u32, port: u32, key: u64) {
    {
        let mut shared = ctx.shared.borrow_mut();
        let ports = shared.ext.get_mut::<FilePorts>();
        let file = ports.open_file(handle);
        ports.bound.insert(file, (port, key));
    }
    // (A process it shares the socket with posts there too, #1574.)
    crate::win32::dlls::bound_to_port(ctx, handle, port, key);
}

/// The port and key a leaf's `handle` (a socket) is bound to in this
/// process, while the port is open (#1574: what a socket handed to
/// another process takes along).
pub fn handle_port(ctx: &ApiContext, handle: u32) -> Option<(u32, u64)> {
    port_of(ctx, handle)
}

/// SetFileCompletionNotificationModes of a leaf's overlapped handle (a
/// socket, #1517): as of a file's, the error it fails with. The modes
/// are added to those it had (0 takes none away, `ntfile1599.c sock1596`).
pub fn set_handle_notification_modes(ctx: &ApiContext, handle: u32, modes: u32) -> Result<(), u32> {
    if modes & !KNOWN_MODES != 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let mut shared = ctx.shared.borrow_mut();
    let ports = shared.ext.get_mut::<FilePorts>();
    let file = ports.open_file(handle);
    if modes & SKIP_PORT_ON_SUCCESS != 0 {
        ports.skip.insert(file);
    }
    *ports.modes.entry(file).or_default() |= modes;
    Ok(())
}

/// The notification modes a leaf's handle (a socket, or a copy) has been
/// given (FileIoCompletionNotificationInformation, #1596).
pub fn handle_notification_modes(ctx: &ApiContext, handle: u32) -> u32 {
    let shared = ctx.shared.borrow();
    shared.ext.find::<FilePorts>().and_then(|ports| ports.opened.get(&handle).and_then(|file| ports.modes.get(file))).copied().unwrap_or(0)
}

/// Whether a leaf's handle (a socket) is bound to an open port or the
/// pool (its I/O with a completion routine is refused, #1530).
pub fn handle_port_bound(ctx: &ApiContext, handle: u32) -> bool {
    port_of(ctx, handle).is_some()
}

/// A leaf's handle is closed (closesocket): its binding goes with it.
pub fn forget_handle_port(ctx: &ApiContext, handle: u32) {
    forget_file_port(ctx, handle);
}

/// The OVERLAPPEDs of this process's operations with a completion
/// routine under way (a WinSock call's, #1584): their hEvent is the
/// program's, neither unset at the start nor set at the end (`bind1246.c
/// cx-apc-*`: 0x3330 throughout).
#[derive(Default)]
pub struct QuietEvents(std::collections::HashSet<u64>);

/// `overlapped`'s operation has a completion routine (`on`), or is over.
/// The OVERLAPPEDs here are whole: a 64-bit program's may be above 4 GiB
/// (#1979).
pub fn quiet_event(ctx: &ApiContext, overlapped: impl Into<u64>, on: bool) {
    let overlapped = overlapped.into();
    let mut shared = ctx.shared.borrow_mut();
    let quiet = &mut shared.ext.get_mut::<QuietEvents>().0;
    if on {
        quiet.insert(overlapped);
    } else {
        quiet.remove(&overlapped);
    }
}

fn is_quiet(ctx: &ApiContext, overlapped: u64) -> bool {
    ctx.shared.borrow().ext.find::<QuietEvents>().is_some_and(|quiet| quiet.0.contains(&overlapped))
}

/// An overlapped call of a leaf's handle starts (a socket's WSARecv,
/// #1517): its OVERLAPPED's Internal is STATUS_PENDING and its event
/// (the low bit aside) unset, as Windows does before it looks at the
/// socket.
pub fn start_handle_io(ctx: &ApiContext, memory: &mut dyn GuestMemory, overlapped: impl Into<u64>) {
    let overlapped = overlapped.into();
    let _ = memory.write_ptr_at(overlapped, STATUS_PENDING);
    if is_quiet(ctx, overlapped) {
        return;
    }
    let event = event_of(memory, overlapped) as u32 & !1;
    if event != 0 {
        crate::win32::sync::reset_event(&mut ctx.shared.borrow_mut().sync, event);
    }
}

/// Overlapped I/O of a leaf's `handle` (a socket, #1517) has ended with
/// `status` and `bytes`, in the call (`done_in_call`) or after it
/// pended: its OVERLAPPED says so and its event is set, and the packet
/// goes to the port the handle is bound to (or the pool's callback is
/// called): none for an hEvent with its low bit set, nor for one done in
/// the call with FILE_SKIP_COMPLETION_PORT_ON_SUCCESS. Bound to a port,
/// with no event, an OVERLAPPED that `may_defer` keeps STATUS_PENDING
/// until its packet leaves the port, as Windows does for a receive that
/// pended and one done in the call that read nothing (`bind1246.c
/// iocp1517`).
#[allow(clippy::too_many_arguments)]
pub fn end_handle_io(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, overlapped: impl Into<u64>, status: u64, bytes: u32, done_in_call: bool, may_defer: bool) {
    let overlapped = overlapped.into();
    // (One with a completion routine: its hEvent is not OTW's to set.)
    let quiet = is_quiet(ctx, overlapped);
    let event = if quiet { 0 } else { event_of(memory, overlapped) };
    let skipped = done_in_call && {
        let shared = ctx.shared.borrow();
        let ports = shared.ext.get::<FilePorts>();
        ports.opened.get(&handle).is_some_and(|file| ports.skip.contains(file))
    };
    // One that pended and has no event sets the file object's own (a
    // wait on the handle ends, `bind1246.c dup1553`, #1552).
    if !done_in_call && event == 0 {
        crate::win32::sync::set_file_signalled(ctx, handle, true);
    }
    let local = port_of(ctx, handle);
    // Bound by another process that has the socket too: the packet goes
    // to that process's port, the OVERLAPPED (this process's) written now
    // (`bind1246.c share-iocp-packet0`, #1574).
    let me = ctx.shared.borrow().pid;
    let elsewhere = if local.is_none() { crate::win32::dlls::port_elsewhere(ctx, handle).filter(|&(owner, ..)| owner != me) } else { None };
    if let Some((owner, port, key)) = elsewhere {
        if quiet {
            let _ = memory.write_ptr_at(overlapped, status);
            let _ = memory.write_ptr_at(overlapped + u64::from(memory.ptr_size()), u64::from(bytes));
        } else {
            finish_overlapped_as(ctx, memory, overlapped, status, bytes);
        }
        if event & 1 == 0 {
            crate::win32::kobj::with(|k| k.post_packet(owner, (port, bytes, key, overlapped)));
        }
        return;
    }
    let posts = event & 1 == 0 && !skipped && local.is_some();
    if may_defer && posts && event == 0 {
        let _ = memory.write_ptr_at(overlapped, STATUS_PENDING);
        ctx.shared.borrow_mut().ext.get_mut::<FilePorts>().deferred.insert(overlapped, (status, bytes));
    } else if quiet {
        let _ = memory.write_ptr_at(overlapped, status);
        let _ = memory.write_ptr_at(overlapped + u64::from(memory.ptr_size()), u64::from(bytes));
    } else {
        finish_overlapped_as(ctx, memory, overlapped, status, bytes);
    }
    post_file_packet(ctx, memory, handle, overlapped, bytes, done_in_call);
}

/// A request of a leaf's `handle` that names its IO_STATUS_BLOCK and the
/// value its packet carries apart (NtDeviceIoControlFile's ApcContext: a
/// poll of `\Device\Afd`, #2289) has ended with `status` and
/// `information`, in the call (`done_in_call`) or after it pended, as
/// `afdpoll2289.c` saw it: a packet of `information`, the handle's key and
/// `context` goes to the port the handle is bound to; none without a
/// context (`p-ctx-null`), nor for one done in the call with
/// FILE_SKIP_COMPLETION_PORT_ON_SUCCESS (`p-skip-ready`). The block is
/// written now, or (a packet posted, `may_defer`) when its packet leaves
/// the port (`p-ready`: untouched after the call, written with the packet
/// taken). A context that is not the block (mio's): the block is written
/// now, and the packet says no status, as one PostQueuedCompletionStatus
/// posted, since what is at the context is the program's own. Whether a
/// packet was posted.
#[allow(clippy::too_many_arguments)]
pub fn end_handle_request(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, iosb: u64, context: u64, status: u64, information: u32, done_in_call: bool, may_defer: bool) -> bool {
    let skipped = done_in_call && {
        let shared = ctx.shared.borrow();
        let ports = shared.ext.get::<FilePorts>();
        ports.opened.get(&handle).is_some_and(|file| ports.skip.contains(file))
    };
    let bound = port_of(ctx, handle).filter(|_| context != 0 && !skipped);
    let own = context == iosb;
    let deferred = (bound.is_some() && own && may_defer).then_some((status, information));
    if deferred.is_none() {
        let _ = memory.write_ptr_at(iosb, status);
        let _ = memory.write_ptr_at(iosb + u64::from(memory.ptr_size()), u64::from(information));
    }
    let Some((port, key)) = bound else {
        return false;
    };
    if own {
        ctx.shared.borrow_mut().ext.get_mut::<FilePorts>().queued.entry(context).or_default().push_back(deferred);
        crate::win32::ipc::post(ctx, memory, port, information, key, context);
        return true;
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        if crate::win32::sync::closed_in(&shared.sync, port) {
            return false;
        }
        if let Some(queue) = shared.nt.ports.get_mut(&port) {
            queue.push_back((information, key, context, std::time::Instant::now(), true));
        }
    }
    crate::win32::sync::signal(ctx, port);
    true
}

/// A packet for `overlapped` has left a port: an OVERLAPPED that waited
/// for it gets its status and bytes (#1238, #1517, #2611). The packet's
/// status (what GetQueuedCompletionStatusEx's entry says in Internal).
pub(crate) fn packet_taken(ctx: &ApiContext, memory: &mut dyn GuestMemory, overlapped: u64) -> Option<u64> {
    let (deferred, ours) = {
        let mut shared = ctx.shared.borrow_mut();
        let ports = shared.ext.get_mut::<FilePorts>();
        match ports.queued.get_mut(&overlapped) {
            Some(entries) => {
                let deferred = entries.pop_front().flatten();
                if entries.is_empty() {
                    ports.queued.remove(&overlapped);
                }
                (deferred, true)
            }
            None => (None, false),
        }
    };
    if let Some((status, bytes)) = deferred {
        let _ = memory.write_ptr_at(overlapped, status);
        let _ = memory.write_ptr_at(overlapped + u64::from(memory.ptr_size()), u64::from(bytes));
        return Some(status);
    }
    ours.then(|| memory.read_ptr_at(overlapped).unwrap_or(0))
}
