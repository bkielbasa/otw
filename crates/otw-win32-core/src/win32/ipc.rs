//! What 64-bit processes share with each other: named pipes (with
//! overlapped I/O and completion ports), sections backed by the paging
//! file, and handles passed between processes (`DuplicateHandle`, process
//! handles). The objects themselves are in [`kobj`]; this is the API.
//!
//! Overlapped reads of a pipe that has no data wait in the process that
//! made them: whenever its threads wait, [`poll`] finishes the reads whose
//! data has come (the writer, in another process, cannot reach this
//! process's memory).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{HashMap, HashSet};

use crate::win32::{
    kobj::{self, Object},
    security::object_acl,
    sync::{self, inherits},
    ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt,
};

const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_HANDLE: u32 = 6;
/// The right DuplicateHandle needs of its source process's handle.
const PROCESS_DUP_HANDLE: u32 = 0x40;
const ERROR_BROKEN_PIPE: u32 = 109;
const ERROR_NO_DATA: u32 = 232;
const ERROR_PIPE_BUSY: u32 = 231;
const ERROR_PIPE_CONNECTED: u32 = 535;
const ERROR_OPERATION_ABORTED: u32 = 995;
const ERROR_IO_INCOMPLETE: u32 = 996;
const ERROR_HANDLE_EOF: u32 = 38;
/// CreateFile's flag, and CreateNamedPipe's open mode's, for overlapped I/O.
const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
const ERROR_GEN_FAILURE: u32 = 31;
const ERROR_IO_PENDING: u32 = 997;
const ERROR_ALREADY_EXISTS: u32 = 183;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_BAD_PIPE: u32 = 230;
const ERROR_MORE_DATA: u32 = 234;
/// What a message read too short for its message ends with (#1518).
/// `(HANDLE)-1` whole: all ones in a 64-bit program's RAX, which compares
/// with 0xFFFFFFFFFFFFFFFF (#1914: 0xFFFFFFFF zero-extended looked like a
/// handle to Sublime Text); a 32-bit one gets the low half.
pub(crate) const INVALID_HANDLE_VALUE: u64 = u64::MAX;
const STATUS_BUFFER_OVERFLOW: u64 = 0x8000_0005;

const STATUS_SUCCESS: u64 = 0;
const STATUS_PENDING: u64 = 0x103;
const STATUS_PIPE_BROKEN: u64 = 0xC000_014B;
const STATUS_CANCELLED: u64 = 0xC000_0120;
const STATUS_END_OF_FILE: u64 = 0xC000_0011;
const STATUS_FILE_LOCK_CONFLICT: u64 = 0xC000_0054;

#[derive(Clone, Debug)]
enum Op {
    Read { buffer: u64, len: u32 },
    Connect,
    /// A write waiting for room in its reader's buffer (`quota`, #1542):
    /// write `id` into side `to` of `pipe`, `len` bytes.
    Write { pipe: u64, to: usize, id: u64, len: u32 },
}

#[derive(Clone, Debug)]
struct Pending {
    handle: u32,
    /// Whole: a 64-bit program's OVERLAPPED may be above 4 GiB (#1961).
    overlapped: u64,
    op: Op,
}

/// The key a read with an OVERLAPPED at `overlapped` waits under among a
/// pipe side's readers (`handed`, 32 bits): its address, its high half
/// folded in so that two OVERLAPPEDs above 4 GiB stay apart (#1961).
fn reader_key(overlapped: u64) -> u32 {
    overlapped as u32 ^ ((overlapped >> 32) as u32).rotate_left(16)
}

/// A process's side of these objects.
#[derive(Debug, Default)]
pub struct State {
    // (The completion port each pipe end reports to, and whether it skips
    // the packets of operations done in the call, are the open end's: in
    // `kobj`, #1258.)
    pending: Vec<Pending>,
    /// Section views, by address.
    views: HashSet<u32>,
    /// Views of reserved sections: their size and the pieces mapped for
    /// them (each piece's address).
    reserved_views: HashMap<u32, (u32, Vec<u32>)>,
    /// Named sections, by lower-case name (this process's handle).
    trace: Option<bool>,
    /// Blocking TransactNamedPipe calls that wrote their message and wait
    /// for the reply, by thread and handle (#1518).
    transacting: HashSet<(u32, u32)>,
    /// Blocking CallNamedPipe calls under way: the end each thread opened.
    calling: HashMap<u32, u32>,
    /// Blocking writes waiting for room in their reader's buffer, by
    /// thread and handle (`quota`, #1542).
    writing: HashMap<(u32, u32), u64>,
    /// Blocking ConnectNamedPipe calls that came off the CPU to wait, by
    /// thread and handle.
    connecting: HashSet<(u32, u32)>,
    /// Mailslot reads waiting for a message, by thread and handle: when
    /// their timeout is out (`mailslot`).
    mailslot_reads: HashMap<(u32, u32), u64>,
}

fn trace(ctx: &ApiContext) -> bool {
    let mut shared = ctx.shared.borrow_mut();
    *shared.ipc.trace.get_or_insert_with(|| std::env::var_os("OTW_TRACE_IPC").is_some())
}

fn pid(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().pid
}

fn set_error(ctx: &ApiContext, code: u32) {
    ctx.shared.borrow_mut().last_error = code;
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CreateNamedPipeW" | "CreateNamedPipeA" => 8,
        "ConnectNamedPipe" | "CancelIoEx" | "GetHandleInformation" | "SetFileCompletionNotificationModes" | "WaitNamedPipeW" | "WaitNamedPipeA" => 2,
        "TerminateProcess" | "UnmapViewOfFileEx" => 2,
        "CreatePipe" => 4,
        "DisconnectNamedPipe" | "FlushFileBuffers" | "CancelIo" | "CancelSynchronousIo" | "CloseHandle" | "UnmapViewOfFile" | "GetFileType" | "GetProcessId" => 1,
        "ReadFile" | "WriteFile" | "MapViewOfFile" => 5,
        "SetHandleInformation" | "OpenProcess" | "OpenFileMappingW" | "OpenFileMappingA" => 3,
        "GetOverlappedResult" | "CreateIoCompletionPort" | "SetNamedPipeHandleState" => 4,
        "GetOverlappedResultEx" => 5,
        "GetQueuedCompletionStatus" | "GetNamedPipeInfo" | "NtQueryObject" | "NtQuerySection" => 5,
        "GetQueuedCompletionStatusEx" | "PeekNamedPipe" | "CreateFileMappingW" | "CreateFileMappingA" | "MapViewOfFileEx" => 6,
        "CreateFileW" | "CreateFileA" | "DuplicateHandle" => 7,
        "TransactNamedPipe" | "CallNamedPipeW" | "CallNamedPipeA" | "GetNamedPipeHandleStateW" | "GetNamedPipeHandleStateA" => 7,
        _ => return pipe_info::arg_count(name).or_else(|| mailslot::arg_count(name)).or_else(|| impersonate::arg_count(name)),
    })
}

/// An instance of the pipe named `name` that is there (its server end
/// open): its id, which carries the pipe's security.
fn pipe_instance(name: &str) -> Option<u64> {
    let name = name.to_ascii_lowercase();
    kobj::with(|k| k.pipes.iter().filter(|(_, p)| p.name == name && !p.closed[0]).map(|(&id, _)| id).min())
}

/// Whether `ctx`'s process (its thread's token, if it impersonates one)
/// may have `desired` to pipe `pipe` (#442): what its DACL and label
/// give, as `object_acl::kernel_access` holds a token; an AppContainer's
/// a second time as its package and capabilities (#447).
fn may_use_pipe(ctx: &ApiContext, pipe: u64, desired: u32) -> bool {
    let token = crate::win32::security::handles::effective(ctx);
    object_acl::kernel_access(&token, &object_acl::Object::Kernel(pipe), desired, object_acl::FILE_MAPPING)
}

/// The AppContainer package of `ctx`'s process's token (its thread's, if
/// it impersonates one), if it is in one.
fn package(ctx: &ApiContext) -> Option<crate::win32::security::Sid> {
    crate::win32::security::handles::effective(ctx).limits.app_container.map(|ac| ac.package)
}

/// The key of the pipe `ctx`'s process names `name` (`kobj::pipe_key_in`:
/// an AppContainer's `LOCAL\` names are in its own directory, #447).
fn pipe_key(ctx: &ApiContext, name: &str) -> String {
    kobj::pipe_key_in(name, package(ctx).as_ref())
}

fn pipe_name(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Option<String> {
    pipe_name_in(memory, va, wide).map(|name| pipe_key(ctx, &name))
}

/// The name a call passes at `va`: UTF-16 for a W function, else in the
/// ANSI code page. (Read as UTF-8, an A call's name with a character
/// outside ASCII, "é" as 0xE9, named another object than the W call's,
/// #1506.)
/// At a whole address: a 64-bit program's name may be above 4 GiB (#1961).
pub(crate) fn name_in(memory: &mut dyn GuestMemory, va: impl Into<u64>, wide: bool) -> String {
    let va = va.into();
    if wide {
        String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, va))
    } else {
        crate::win32::unicode::ansi_to_string(&crate::win32::read_cstr_at(memory, va))
    }
}

/// Whether `object` is a section: of the paging file, reserved or a file's
/// (#1507).
fn is_section(object: Option<&Object>) -> bool {
    matches!(object, Some(Object::Section { .. } | Object::ReservedSection { .. } | Object::FileMapping { .. }))
}

fn pipe_name_in(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Option<String> {
    if va == 0 {
        return None;
    }
    let name = name_in(memory, va, wide);
    let lower = name.to_ascii_lowercase();
    (lower.starts_with("\\\\.\\pipe\\") || lower.starts_with("\\\\?\\pipe\\")).then_some(lower)
}

/// The OVERLAPPED fields: Internal, InternalHigh, hEvent.
/// At whole addresses (#1961).
fn overlapped_fields(memory: &dyn GuestMemory, overlapped: u64) -> (u64, u64, u64) {
    let size = u64::from(memory.ptr_size());
    (overlapped, overlapped + size, overlapped + 2 * size + 8)
}

/// What a pipe end has for a reader wanting `len` bytes: data (of a
/// message pipe's, one message, what is left of it beside, #1518), the end
/// of the pipe (`Err`), or nothing yet: with PIPE_NOWAIT, ERROR_NO_DATA
/// (`pipe1518.c msg-nowait-read-nothing`).
fn take(pipe: u64, side: usize, len: u32, peek: bool) -> Option<Result<message::Taken, u32>> {
    let mut wake = Vec::new();
    let taken = take_locked(pipe, side, len, peek, &mut wake);
    // (The writers whose write this read ended, #1542.)
    kobj::wake_writers(&wake);
    taken
}

fn take_locked(pipe: u64, side: usize, len: u32, peek: bool, wake: &mut Vec<u32>) -> Option<Result<message::Taken, u32>> {
    kobj::with(|k| {
        // (Gone with the last handle to either end, #1504: this one's
        // closed meanwhile by another thread.)
        let Some(p) = k.pipes.get_mut(&pipe) else {
            return Some(Err(ERROR_BROKEN_PIPE));
        };
        // (Save what writes handed its waiting readers, #1905.)
        if p.disconnected && p.handed[side] == 0 {
            return Some(Err(disconnect::ERROR_PIPE_NOT_CONNECTED));
        }
        if let Some(taken) = p.take_bytes(side, len as usize, peek) {
            impersonate::read(p, side); // (#2210)
            wake.append(&mut p.wake);
            if !peek {
                handed::taken(p, side, taken.bytes.len());
                if let Some(written) = p.written[side] {
                    kobj::note_pipe_wait(written);
                }
                p.written[side] = p.waiting(side).then(std::time::Instant::now);
            }
            return Some(Ok(taken));
        }
        if p.closed[1 - side] || p.closed[side] {
            return Some(Err(ERROR_BROKEN_PIPE));
        }
        if !peek && p.mode[side] & message::PIPE_NOWAIT != 0 {
            // (A server end no client came to: ERROR_PIPE_LISTENING,
            // `pipe1518.c cn-nowait-none-read`, #1543.)
            return Some(Err(if quota::listening(p, side) { quota::ERROR_PIPE_LISTENING } else { ERROR_NO_DATA }));
        }
        None
    })
}

/// Whether ReadFile of an overlapped message read too short for its
/// message says ERROR_IO_PENDING rather than ERROR_MORE_DATA: when its
/// end is bound to a completion port, as measured (`pipe1518.c
/// port-read4`, `lowbit-read4`, `skip-read4`; `ov-read4` unbound: 234).
fn more_pends(ctx: &ApiContext, handle: u32) -> bool {
    let me = pid(ctx);
    kobj::with(|k| k.binding(me, handle)).is_some()
}

fn pipe_end(ctx: &ApiContext, handle: u32) -> Option<(u64, usize)> {
    let pid = pid(ctx);
    kobj::with(|k| match k.get(pid, handle) {
        Some(Object::PipeEnd { pipe, side }) => Some((*pipe, *side)),
        _ => None,
    })
}

/// Whether `handle` is the read end of an anonymous pipe (CreatePipe),
/// which cannot be written or flushed: ERROR_ACCESS_DENIED on Windows
/// (`std1231.c`, #1231).
pub fn is_pipe_read_end(ctx: &ApiContext, handle: u32) -> bool {
    let Some((pipe, side)) = pipe_end(ctx, handle) else { return false };
    side == 0 && kobj::with(|k| k.pipes.get(&pipe).is_some_and(|p| p.name.is_empty()))
}

/// The size of an `OVERLAPPED_ENTRY` (three pointer-sized fields and a
/// DWORD, padded to the pointer): 32 bytes in a 64-bit process, 16 in a
/// 32-bit one (#248: at 20, the second entry's key landed where a 32-bit
/// program reads its `lpOverlapped`).
fn overlapped_entry_size(ptr_size: u32) -> u32 {
    (3 * ptr_size + 4).next_multiple_of(ptr_size)
}

/// CreateIoCompletionPort of a handle that is not `ipc`'s: a file's binds
/// its open file to the port (#1238, `kernel32::ports`); any other goes
/// on to `nt`, which binds a socket, a console or NUL and refuses the rest
/// (#1247).
fn bind_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> Option<ApiOutcome> {
    let (handle, existing, key) = (a[0] as u32, a[1] as u32, a[2]);
    if handle == u32::MAX || !ctx.shared.borrow().files.contains_key(&handle) {
        return None;
    }
    let fail = |error: u32| {
        set_error(ctx, error);
        Some(ApiOutcome::wide(0, 4))
    };
    // (A handle opened without FILE_FLAG_OVERLAPPED is refused before a
    // port is made for it.)
    if !crate::win32::kernel32::is_overlapped_file(ctx, handle) {
        return fail(87); // ERROR_INVALID_PARAMETER
    }
    let port = if existing != 0 {
        existing
    } else {
        crate::win32::nt::call(ctx, memory, "CreateIoCompletionPort", &[u64::from(u32::MAX), 0, 0, a[3]])?.value as u32
    };
    match crate::win32::kernel32::bind_file_port(ctx, handle, port, key) {
        Ok(()) => Some(ApiOutcome::wide(u64::from(port), 4)),
        Err(error) => fail(error),
    }
}

/// The Internal of the OVERLAPPED_ENTRY GetQueuedCompletionStatusEx gives
/// for the packet taken last, of `overlapped`: the operation's NTSTATUS
/// (a file's, eof1191.c, #1238; a pipe's: STATUS_BUFFER_OVERFLOW for a
/// message longer than the buffer, STATUS_CANCELLED, STATUS_PIPE_BROKEN,
/// STATUS_PIPE_DISCONNECTED, 0 for a connect, a read and a write done,
/// what the OVERLAPPED's Internal says then); 0 for a packet
/// PostQueuedCompletionStatus posted, its OVERLAPPED left as the program
/// had it (`pipe1518.c x-port-*`, Server 2025 and 2022, x64 and x86, #1544).
fn entry_status(ctx: &ApiContext, memory: &mut dyn GuestMemory, overlapped: u64) -> u64 {
    if ctx.shared.borrow().nt.taken_posted || overlapped == 0 {
        return 0;
    }
    crate::win32::kernel32::packet_taken(ctx, memory, overlapped).unwrap_or_else(|| memory.read_ptr_at(overlapped).unwrap_or(0))
}

/// Queue a completion packet on a port of this process and wake a waiter.
/// One for a port closed already is dropped, as on Windows (#1490); one
/// for BindIoCompletionCallback's port calls its callback (#1246).
pub(crate) fn post(ctx: &ApiContext, memory: &mut dyn GuestMemory, port: u32, bytes: u32, key: u64, overlapped: u64) {
    if crate::win32::workers::io_completion(ctx, memory, port, bytes, key, overlapped) {
        return;
    }
    let mut shared = ctx.shared.borrow_mut();
    if sync::closed_in(&shared.sync, port) {
        return;
    }
    if let Some(queue) = shared.nt.ports.get_mut(&port) {
        queue.push_back((bytes, key, overlapped, std::time::Instant::now(), false));
    }
    drop(shared);
    sync::signal(ctx, port);
}

/// The Win32 error GetQueuedCompletionStatus and GetOverlappedResult fail
/// with for a socket's receive that ended with `status`, as measured
/// (`bind1246.c iocp1517`, #1517): a reset connection (STATUS_CONNECTION_RESET)
/// ERROR_NETNAME_DELETED, the socket closed under it
/// (STATUS_CONNECTION_ABORTED) ERROR_CONNECTION_ABORTED; and for the
/// extension functions (`bind1246.c ex1531`, #1531) a ConnectEx refused
/// (STATUS_CONNECTION_REFUSED) ERROR_CONNECTION_REFUSED, an AcceptEx with
/// too little room for the addresses (STATUS_BUFFER_TOO_SMALL)
/// ERROR_INSUFFICIENT_BUFFER, a datagram longer than the buffers
/// (STATUS_BUFFER_OVERFLOW) ERROR_MORE_DATA, one an ICMP port unreachable
/// ended (STATUS_PORT_UNREACHABLE) ERROR_PORT_UNREACHABLE; and
/// (`bind1246.c ra1575`, #1549, #1575) a ConnectEx that timed out
/// (STATUS_IO_TIMEOUT) ERROR_SEM_TIMEOUT, one to an address with no route
/// (STATUS_NETWORK_UNREACHABLE) ERROR_NETWORK_UNREACHABLE, to 0.0.0.0, a
/// broadcast or multicast address (STATUS_INVALID_ADDRESS_COMPONENT)
/// ERROR_INVALID_NETNAME, from a port with a connection to the peer
/// (STATUS_ADDRESS_ALREADY_EXISTS) ERROR_DUP_NAME; a host unreachable
/// (STATUS_HOST_UNREACHABLE, not measured: no address made one)
/// ERROR_HOST_UNREACHABLE, as Microsoft's table of NTSTATUS codes has it.
pub(crate) fn socket_error(status: u64) -> Option<u32> {
    match status {
        0xC000_023C => Some(1231),
        0xC000_023D => Some(1232),
        0xC000_0207 => Some(1214),
        0xC000_020A => Some(52),
        0xC000_020D => Some(64),
        0xC000_0241 => Some(1236),
        0xC000_0236 => Some(1225),
        0xC000_0023 => Some(122),
        0x8000_0005 => Some(234),
        0xC000_023F => Some(1234),
        0xC000_00B5 => Some(121),
        _ => None,
    }
}

/// An overlapped operation starts: as on Windows, its event is unset
/// first. Qt's pipe reader reads at once what is there (the event set),
/// then starts a read that waits; left set, the event woke the reader's
/// thread-pool wait at once, GetOverlappedResult said ERROR_IO_INCOMPLETE,
/// and Qt took the pipe for broken: NotepadNext's single-instance server
/// hung up on the second copy after its first frame (#35).
fn start(ctx: &ApiContext, memory: &mut dyn GuestMemory, overlapped: u64) {
    if overlapped == 0 {
        return;
    }
    let (internal, _, event_at) = overlapped_fields(memory, overlapped);
    // Its status is STATUS_PENDING from the start: a call that fails at
    // once (a broken pipe, ERROR_PIPE_CONNECTED) leaves it so
    // (`eof1191.c share1258`, #1258).
    let _ = memory.write_ptr_at(internal, STATUS_PENDING);
    let event = memory.read_ptr_at(event_at).unwrap_or(0) as u32 & !1;
    if event != 0 {
        sync::reset_event(&mut ctx.shared.borrow_mut().sync, event);
    }
}

/// Finish an overlapped operation: its status and byte count, its event,
/// and a packet for the handle's completion port.
fn complete(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, overlapped: u64, status: u64, bytes: u32, at_once: bool) {
    if overlapped == 0 {
        return;
    }
    let (internal, high, event_at) = overlapped_fields(memory, overlapped);
    let _ = memory.write_ptr_at(internal, status);
    let _ = memory.write_ptr_at(high, bytes as u64);
    let event = memory.read_ptr_at(event_at).unwrap_or(0) as u32;
    if event & !1 != 0 {
        sync::signal(ctx, event & !1);
    }
    // An event handle with its low bit set asks for no packet.
    if event & 1 != 0 {
        return;
    }
    // The open end's port, whichever handle did it (a duplicate, one a
    // child inherited: `eof1191.c share1258`, #1258); with
    // FILE_SKIP_COMPLETION_PORT_ON_SUCCESS none for a read or a write done
    // in the call.
    let me = pid(ctx);
    let Some(((owner, port, key), skip)) = kobj::with(|k| k.binding(me, handle)) else {
        return;
    };
    if at_once && status == STATUS_SUCCESS && skip {
        return;
    }
    if owner == me {
        post(ctx, memory, port, bytes, key, overlapped);
    } else {
        kobj::with(|k| k.post_packet(owner, (port, bytes, key, overlapped)));
    }
}

/// Finish the overlapped operations whose data or peer has come. Returns
/// whether any finished.
pub fn poll(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    // (A folder's ReadDirectoryChangesW under way, #1831.)
    let watched = crate::win32::dirwatch::poll(ctx, memory);
    let packets = kobj::take_packets(pid(ctx));
    let posted = !packets.is_empty() || watched;
    for (port, bytes, key, overlapped) in packets {
        if trace(ctx) {
            eprintln!("[ipc {}] packet for port {port:#x}: {bytes} key {key:#x} overlapped {overlapped:#x}", pid(ctx));
        }
        post(ctx, memory, port, bytes, key, overlapped);
    }
    if ctx.shared.borrow().ipc.pending.is_empty() {
        return posted;
    }
    // The operations still to finish stay in the list they were in, kept
    // in order (#394: a list made for them, and the pending list made
    // again, at every look a waiting thread took).
    let mut pending = std::mem::take(&mut ctx.shared.borrow_mut().ipc.pending);
    let mut done = Vec::new();
    pending.retain(|op| {
        // (A write is the pipe's, its handle closed or not: `pipe1518.c
        // q-ovw-*`, #1542; done, all its bytes are counted.)
        if let Op::Write { pipe, to, id, len } = op.op {
            return match quota::written(pipe, to, id) {
                Some(status) => {
                    done.push((op.clone(), status, Vec::new(), if status == STATUS_SUCCESS { len } else { 0 }));
                    false
                }
                None => true,
            };
        }
        let finished = match pipe_end(ctx, op.handle) {
            None => Some((STATUS_CANCELLED, Vec::new())),
            Some((pipe, side)) => match op.op {
                Op::Connect => kobj::with(|k| k.pipes.get(&pipe).is_some_and(|p| p.connected)).then(|| (STATUS_SUCCESS, Vec::new())),
                // (A message longer than the buffer: STATUS_BUFFER_OVERFLOW
                // with what fitted, `bind1246.c pipe-read-more`, #1518.)
                Op::Read { len, .. } => match handed::take_for(pipe, side, len, (pid(ctx), reader_key(op.overlapped))) {
                    Some(Ok(taken)) => Some((if taken.left > 0 { STATUS_BUFFER_OVERFLOW } else { STATUS_SUCCESS }, taken.bytes)),
                    Some(Err(ERROR_NO_DATA | quota::ERROR_PIPE_LISTENING)) | None => None,
                    Some(Err(disconnect::ERROR_PIPE_NOT_CONNECTED)) => Some((disconnect::STATUS_PIPE_DISCONNECTED, Vec::new())),
                    Some(Err(_)) => Some((STATUS_PIPE_BROKEN, Vec::new())),
                },
                Op::Write { .. } => None, // (above)
            },
        };
        match finished {
            Some((status, bytes)) => {
                let n = bytes.len() as u32;
                done.push((op.clone(), status, bytes, n));
                false
            }
            None => true,
        }
    });
    {
        // (Operations begun meanwhile come first, as before.)
        let mut shared = ctx.shared.borrow_mut();
        if shared.ipc.pending.is_empty() {
            shared.ipc.pending = pending;
        } else {
            shared.ipc.pending.append(&mut pending);
        }
    }
    let finished = !done.is_empty();
    for (op, status, bytes, n) in done {
        if let Op::Read { buffer, .. } = op.op {
            let _ = memory.write_bytes_at(buffer, &bytes);
        }
        if trace(ctx) {
            eprintln!("[ipc {}] {:?} on {:#x} done: {status:#x}, {n} bytes", pid(ctx), op.op, op.handle);
        }
        complete(ctx, &mut *memory, op.handle, op.overlapped, status, n, false);
    }
    finished
}

/// Whether there are overlapped operations waiting.
pub fn has_pending(ctx: &ApiContext) -> bool {
    !ctx.shared.borrow().ipc.pending.is_empty() || turn::waiting(pid(ctx)) || wait_named::waiting(pid(ctx)) || woken::waiting(pid(ctx)) || crate::win32::dirwatch::has_pending(ctx)
}

/// Whether thread `thread`, off the CPU in a pipe call that waits for an
/// instance to listen or for its handle's turn, may go on (#1577, #1578),
/// or in a ReadDirectoryChangesW for a change (#1831), or in a blocking
/// connect, read or write for what ends it (#2231).
pub fn wait_over(ctx: &ApiContext, thread: u32) -> bool {
    woken::over(ctx, thread) || turn::over(pid(ctx), thread) || wait_named::over(pid(ctx), thread) || crate::win32::dirwatch::over(pid(ctx), thread)
}

/// Wait a moment for another process (the thread gives way to others);
/// false, at once, if the process is ending: the caller's loop must end
/// then (a wait returns at once without giving the lock up, #472).
#[must_use]
fn nap(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    if sync::ending(ctx, memory) {
        return false;
    }
    crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", crate::kernel::pe::ImportName::named("Sleep"), &[1], 0);
    !sync::ending(ctx, memory)
}

/// The process a process handle names.
fn process_of(ctx: &ApiContext, handle: u32) -> Option<u32> {
    if handle == u32::MAX {
        return Some(pid(ctx));
    }
    sync::process_id(ctx, handle)
}

/// CancelIo, CancelIoEx: the handle's operations (that one, if
/// `overlapped`) end with STATUS_CANCELLED. `closed`: the handle is being
/// closed: a read under way then ends with STATUS_PIPE_BROKEN, as measured
/// (`bind1246.c pipe2-closed-pending`, #1246), its packet posted.
fn cancel(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, overlapped: Option<u64>, closed: bool) -> bool {
    let cancelled: Vec<Pending> = {
        let mut shared = ctx.shared.borrow_mut();
        let (gone, keep) = std::mem::take(&mut shared.ipc.pending)
            .into_iter()
            // (A write waiting for room goes on when its handle is closed,
            // `pipe1518.c q-ovw-*`, #1542.)
            .partition(|p| p.handle == handle && overlapped.is_none_or(|o| o == p.overlapped) && !(closed && matches!(p.op, Op::Write { .. })));
        shared.ipc.pending = keep;
        gone
    };
    for op in &cancelled {
        // (What of a write is unread goes, `q-ovc-*`.)
        if let Op::Write { pipe, to, id, .. } = op.op {
            quota::cancel_write(pipe, to, id);
        }
        if let (Op::Read { .. }, Some((pipe, side))) = (&op.op, pipe_end(ctx, op.handle)) {
            handed::forget(pipe, side, (pid(ctx), reader_key(op.overlapped)));
        }
        let status = if closed && matches!(op.op, Op::Read { .. }) { STATUS_PIPE_BROKEN } else { STATUS_CANCELLED };
        complete(ctx, memory, op.handle, op.overlapped, status, 0, false);
    }
    !cancelled.is_empty()
}

/// How a read of a pipe end ended.
enum Read {
    /// TRUE: done.
    Done,
    /// FALSE with this error.
    Failed(u32),
    /// The thread came off the CPU to wait: the call is made again.
    Again,
}

/// ReadFile of pipe end `handle` (`end`) into `buffer` (address, size),
/// its count at `done` and its OVERLAPPED at `overlapped`; also
/// TransactNamedPipe's read. A message longer than the buffer (#1518):
/// what fits, ERROR_MORE_DATA, the count; overlapped STATUS_BUFFER_OVERFLOW
/// and, when the end is bound to a port, ERROR_IO_PENDING (`pipe1518.c
/// msg-read4`, `ov-read4`, `port-read4`).
/// `buffer` and `done` are whole addresses: a 64-bit program's may be
/// above 4 GiB (#1919), and so is `overlapped` (#1961).
fn read_end(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, (mut pipe, mut side): (u64, usize), (buffer, len): (u64, u32), done: u64, overlapped: u64) -> Read {
    // (Its count is 0 until it is done: ReadFile's caller sets it.)
    // (Noted as waiting while it waits, `handed`, #1905.)
    let reader = (pid(ctx), if overlapped == 0 { memory.current_thread() } else { reader_key(overlapped) });
    loop {
        woken::forget(ctx, memory); // (#2231)
        // (Cancelled while it waited, #1571.)
        if overlapped == 0 && cancel::cancelled(ctx, memory) {
            handed::forget(pipe, side, reader);
            return Read::Failed(ERROR_OPERATION_ABORTED);
        }
        let read = handed::take_for(pipe, side, len, reader);
        // (Disconnected since the caller looked up its end, which went to a
        // pipe of its own with the reply handed to this read: there, #2210.)
        if matches!(read, Some(Err(disconnect::ERROR_PIPE_NOT_CONNECTED))) {
            if let Some(now) = pipe_end(ctx, handle).filter(|&now| now != (pipe, side)) {
                (pipe, side) = now;
                continue;
            }
        }
        if overlapped == 0 && read.is_some() {
            cancel::unblock(ctx, memory);
        }
        match read {
            Some(Ok(taken)) => {
                let n = taken.bytes.len() as u32;
                let _ = memory.write_bytes_at(buffer, &taken.bytes);
                let more = taken.left > 0;
                // (An overlapped read too short for its message says 0, as
                // one that pends: `pipe1518.c ov-read4`.)
                if done != 0 && !(more && overlapped != 0) {
                    let _ = memory.write_u32_at(done, n);
                }
                let status = if more { STATUS_BUFFER_OVERFLOW } else { STATUS_SUCCESS };
                complete(ctx, memory, handle, overlapped, status, n, true);
                if !more {
                    return Read::Done;
                }
                return Read::Failed(if overlapped != 0 && more_pends(ctx, handle) { ERROR_IO_PENDING } else { ERROR_MORE_DATA });
            }
            Some(Err(code)) => return Read::Failed(code),
            None if overlapped != 0 => {
                let (internal, _, _) = overlapped_fields(memory, overlapped);
                let _ = memory.write_ptr_at(internal, STATUS_PENDING);
                ctx.shared.borrow_mut().ipc.pending.push(Pending { handle, overlapped, op: Op::Read { buffer, len } });
                return Read::Failed(ERROR_IO_PENDING);
            }
            None => {
                cancel::block(ctx, memory, handle);
                // (In NtReadFile's stub as on Windows, until `cancel::unblock`, #1602.)
                sync::asleep::reads(ctx, memory.current_thread());
                // (Until there is something to read, not every 5 ms, #2231.)
                let until = woken::Until::Readable { pipe, side };
                if woken::off_cpu(ctx, memory, until, woken::FALLBACK_MS) {
                    return Read::Again;
                }
                if !woken::wait_here(ctx, memory, until, u32::MAX) {
                    cancel::unblock(ctx, memory);
                    handed::forget(pipe, side, reader);
                    return Read::Failed(ERROR_OPERATION_ABORTED);
                }
                // (Its handle's end, which a disconnect moves, #1571.)
                (pipe, side) = pipe_end(ctx, handle).unwrap_or((pipe, side));
            }
        }
    }
}

/// TransactNamedPipe (handle, in buffer, its size, out buffer, its size,
/// &read, overlapped), as measured (`pipe1518.c transact*`, #1518): only
/// an end in message read mode of a message pipe (else ERROR_BAD_PIPE),
/// with nothing unread (else ERROR_PIPE_BUSY), both before it writes;
/// then one message written and one read as ReadFile reads (a reply
/// longer than the buffer: ERROR_MORE_DATA, its rest read after).
/// A blocking one that comes off the CPU to wait is made again: its
/// message is not written twice (`State::transacting`).
fn transact(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> Option<Read> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    // The buffers, the count and the OVERLAPPED whole (#1961).
    let whole = |i: usize| a.get(i).copied().unwrap_or(0);
    let (handle, input, input_len, output, output_len, done, overlapped) = (arg(0), whole(1), arg(2), whole(3), arg(4), whole(5), whole(6));
    // (No pipe: `not_pipe`'s error, its outputs untouched, #1851.)
    let Some((pipe, side)) = pipe_end(ctx, handle) else { return Some(Read::Failed(not_pipe::error_of(ctx, handle, not_pipe::Ask::Transact))) };
    let key = (memory.current_thread(), handle);
    let again = overlapped == 0 && ctx.shared.borrow().ipc.transacting.contains(&key);
    if !again {
        let state = kobj::with(|k| k.pipes.get(&pipe).map(|p| (p.message && p.mode[side] & message::PIPE_READMODE_MESSAGE != 0, p.waiting(side))));
        match state {
            None => return Some(Read::Failed(ERROR_BAD_PIPE)),
            Some((false, _)) => return Some(Read::Failed(ERROR_BAD_PIPE)),
            Some((true, true)) => return Some(Read::Failed(ERROR_PIPE_BUSY)),
            Some((true, false)) => {}
        }
        start(ctx, memory, overlapped);
        // (Its reply is its own as soon as it is written, `handed`.)
        let reader = (pid(ctx), if overlapped == 0 { memory.current_thread() } else { reader_key(overlapped) });
        handed::expect(pipe, side, reader, output_len);
        let bytes = memory.read_bytes_at(input, input_len as usize).unwrap_or_default();
        if let Err(code) = pipe_write(ctx, handle, &bytes)? {
            handed::forget(pipe, side, reader);
            return Some(Read::Failed(code));
        }
        if overlapped == 0 {
            ctx.shared.borrow_mut().ipc.transacting.insert(key);
        }
    }
    // (An overlapped one that pends leaves its count alone, `pipe1518.c
    // transact-ov`; done at once, it is the OVERLAPPED's.)
    let read = read_end(ctx, memory, handle, (pipe, side), (output, output_len), if overlapped == 0 { done } else { 0 }, overlapped);
    if overlapped != 0 && done != 0 && matches!(read, Read::Done) {
        let (_, high, _) = overlapped_fields(memory, overlapped);
        let bytes = memory.read_ptr_at(high).unwrap_or(0) as u32;
        let _ = memory.write_u32_at(done, bytes);
    }
    if !matches!(read, Read::Again) {
        ctx.shared.borrow_mut().ipc.transacting.remove(&key);
    }
    Some(read)
}

/// CallNamedPipe (name, in buffer, its size, out buffer, its size, &read,
/// timeout): the pipe opened (waiting up to the timeout for an instance),
/// put in message read mode (a byte pipe: ERROR_INVALID_PARAMETER,
/// `pipe1518.c call-bytetype`), one transaction, closed.
fn call_pipe(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, a: &[u64]) -> Read {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let thread = memory.current_thread();
    let open = ctx.shared.borrow().ipc.calling.get(&thread).copied();
    let handle = match open {
        Some(handle) => handle,
        None => {
            let create = if wide { "CreateFileW" } else { "CreateFileA" };
            // GENERIC_READ | GENERIC_WRITE, OPEN_EXISTING.
            let args = [arg(0), 0xC000_0000, 0, 0, 3, 0, 0];
            let timeout = arg(6) as u32;
            let since = std::time::Instant::now();
            let handle = loop {
                let seen = kobj::generation(); // (Before the look, #2231.)
                let Some(opened) = call(ctx, memory, create, &args) else {
                    return Read::Failed(ERROR_FILE_NOT_FOUND);
                };
                let handle = opened.wide.unwrap_or(opened.value as u64) as u32;
                if handle != u32::MAX {
                    break handle;
                }
                let error = ctx.shared.borrow().last_error;
                // NMPWAIT_USE_DEFAULT_WAIT (0): the pipe's default, 50 ms.
                let limit = if timeout == 0 { 50 } else { timeout };
                // (Busy: until an instance may listen, a change, #2231.)
                let left = if limit == u32::MAX { u32::MAX } else { limit.saturating_sub(since.elapsed().as_millis().min(u128::from(limit)) as u32) };
                if error != ERROR_PIPE_BUSY || left == 0 || !woken::wait_here(ctx, memory, woken::Until::Change { since: seen }, left) {
                    return Read::Failed(error);
                }
            };
            let mode = ctx.shared.borrow_mut().heap.alloc(4).unwrap_or(0);
            let _ = memory.write_u32(mode, message::PIPE_READMODE_MESSAGE);
            let set = call(ctx, memory, "SetNamedPipeHandleState", &[u64::from(handle), u64::from(mode), 0, 0]).is_some_and(|o| o.value != 0);
            ctx.shared.borrow_mut().heap.free(mode);
            if !set {
                let error = ctx.shared.borrow().last_error;
                let _ = call(ctx, memory, "CloseHandle", &[u64::from(handle)]);
                return Read::Failed(error);
            }
            ctx.shared.borrow_mut().ipc.calling.insert(thread, handle);
            handle
        }
    };
    let read = transact(ctx, memory, &[u64::from(handle), arg(1), arg(2), arg(3), arg(4), arg(5), 0]).unwrap_or(Read::Failed(ERROR_INVALID_HANDLE));
    if !matches!(read, Read::Again) {
        ctx.shared.borrow_mut().ipc.calling.remove(&thread);
        let _ = call(ctx, memory, "CloseHandle", &[u64::from(handle)]);
    }
    read
}

const SEC_RESERVE: u32 = 0x400_0000;

/// A copy-on-write view's memory (#1408): `length` bytes of the section
/// `section` from `offset`, copied as they are now. Windows shares the
/// section's pages until the view writes one, so a page this view has not
/// written still shows what another view writes there later; this copy
/// does not (a page of it is the view's own from the start).
fn private_copy(section: &crate::kernel::memory::SharedMemory, offset: usize, length: usize) -> Option<std::sync::Arc<crate::kernel::memory::SharedMemory>> {
    let own = crate::kernel::memory::SharedMemory::new(length)?;
    const PIECE: usize = 64 << 10;
    let end = offset.saturating_add(length).min(section.len());
    let mut at = offset.min(end);
    while at < end {
        let piece = section.read(at, PIECE.min(end - at));
        // (Pages never written stay the host's zero pages.)
        if piece.iter().any(|&b| b != 0) {
            own.write_at(at - offset, &piece);
        }
        at += piece.len().max(1);
    }
    Some(own)
}

/// Map `length` bytes of a reserved section from `offset` (a multiple of
/// 64 KiB) at `address`, or where there is room: each 64 KiB piece of the
/// section is the same memory in every view of it.
fn map_reserved_view(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    pieces: &kobj::Pieces,
    size: u64,
    offset: u64,
    length: u64,
    address: u32,
) -> Result<u32, u32> {
    use kobj::PIECE;
    let length = if length != 0 { length } else { size.saturating_sub(offset) };
    if offset % PIECE != 0 || length == 0 || offset + length > size || length > u32::MAX as u64 {
        return Err(87); // ERROR_INVALID_PARAMETER
    }
    let length = (length + 0xFFF) & !0xFFF;
    if address as u64 % PIECE != 0 {
        return Err(487);
    }
    if length > u64::from(u32::MAX) {
        return Err(8); // ERROR_NOT_ENOUGH_MEMORY
    }
    // Room for the whole view on 64 KiB, where VirtualAlloc reserves
    // (#1409, #1482), the pieces mapped there.
    let base = crate::win32::vmem::place(ctx, memory, address, length as u32)?;
    memory.unmap(base, length as u32);
    let mut mapped = Vec::new();
    let mut at = 0u64;
    while at < length {
        let piece = {
            let mut pieces = pieces.lock().unwrap_or_else(|e| e.into_inner());
            match pieces.get(&(offset + at)) {
                Some(piece) => Some(piece.clone()),
                None => crate::kernel::memory::SharedMemory::new(PIECE as usize).inspect(|piece| {
                    pieces.insert(offset + at, piece.clone());
                }),
            }
        };
        let part = (length - at).min(PIECE) as u32;
        let want = base + at as u32;
        let placed = piece.and_then(|piece| memory.map_section(piece, 0, part, want));
        match placed {
            Some(va) if va == want => mapped.push(va),
            other => {
                if let Some(va) = other {
                    memory.unmap_section(va);
                }
                for va in mapped {
                    memory.unmap_section(va);
                }
                return Err(if address != 0 { 487 } else { 8 });
            }
        }
        at += PIECE;
    }
    ctx.shared.borrow_mut().ipc.reserved_views.insert(base, (length as u32, mapped));
    Ok(base)
}

/// Whether the process has a view of a section of the paging file here
/// (FlushViewOfFile cannot tell an address inside one, whose size is the
/// memory's, from another, #1369).
pub fn has_views(ctx: &ApiContext) -> bool {
    let shared = ctx.shared.borrow();
    !shared.ipc.views.is_empty() || !shared.ipc.reserved_views.is_empty()
}

/// Whether `address` is in a view of a reserved section (where committing
/// and decommitting pages is the program's bookkeeping).
pub fn in_reserved_view(ctx: &ApiContext, address: u32) -> bool {
    ctx.shared.borrow().ipc.reserved_views.iter().any(|(&base, &(size, _))| address >= base && address - base < size)
}

/// The size and page protection (PAGE_READONLY…) of this process's file
/// mapping `handle`: a section in the paging file, shared between
/// processes, or a file's mapping (`xp`). None for a handle that is no
/// mapping (#1367).
pub fn mapping_of(ctx: &ApiContext, handle: u32) -> Option<(u64, u32)> {
    let me = pid(ctx);
    let section = kobj::with(|k| match k.get(me, handle) {
        Some(Object::Section { size, protect, .. } | Object::ReservedSection { size, protect, .. }) => Some((*size, *protect)),
        // A file's another process gave this one, not taken in yet (#1400).
        Some(Object::FileMapping { size, protect, .. }) => Some((u64::from(*size), *protect)),
        _ => None,
    });
    section.or_else(|| {
        let shared = ctx.shared.borrow();
        let &(_, size) = shared.file_mappings.get(&handle)?;
        Some((u64::from(size), shared.file_mapping_protect.get(&handle).copied().unwrap_or(4)))
    })
}

/// NtQuerySection's SECTION_BASIC_INFORMATION for a section of `size`
/// bytes at `buffer` (`length` bytes there, the length written to
/// `returned`): its base (none), attributes (SEC_COMMIT) and maximum size,
/// laid out for the process's pointer size: 24 bytes in a 64-bit process,
/// 16 in a 32-bit one, whose buffer has room for no more (the Chromium IPC
/// code in 32-bit Firefox asks with 16, and refused to map any shared
/// memory on the error, #207).
pub(crate) fn section_basic_information(memory: &mut dyn GuestMemory, buffer: u64, length: u32, returned: u64, size: u64) -> u64 {
    let ptr = memory.ptr_size() as usize;
    let needed = 2 * ptr + 8;
    if returned != 0 {
        let _ = memory.write_u32_at(returned, needed as u32);
    }
    if (length as usize) < needed {
        return 0xC000_0004; // STATUS_INFO_LENGTH_MISMATCH
    }
    let mut bytes = vec![0u8; needed];
    bytes[ptr..ptr + 4].copy_from_slice(&0x0800_0000u32.to_le_bytes()); // SEC_COMMIT
    bytes[2 * ptr..].copy_from_slice(&size.to_le_bytes());
    let _ = memory.write_bytes_at(buffer, &bytes);
    0
}

/// The kernel's name for the type of object a handle names.
fn object_type(ctx: &ApiContext, handle: u32) -> &'static str {
    let me = pid(ctx);
    let shared = kobj::with(|k| match k.get(me, handle) {
        Some(Object::Section { .. } | Object::ReservedSection { .. } | Object::FileMapping { .. }) => Some("Section"),
        Some(Object::Thread { .. }) => Some("Thread"),
        Some(Object::PipeEnd { .. } | Object::Mailslot { .. } | Object::MailslotFile { .. } | Object::Volume { .. }) => Some("File"),
        Some(Object::Process { .. }) => Some("Process"),
        // (A socket's is a file of \Device\Afd: `sock1529`.)
        Some(Object::File { .. } | Object::Leaf { .. }) => Some("File"),
        Some(Object::Job { .. }) => Some("Job"),
        Some(Object::Event { .. }) => Some("Event"),
        Some(Object::Mutex { .. }) => Some("Mutant"),
        Some(Object::Semaphore { .. }) => Some("Semaphore"),
        Some(Object::Timer { .. }) => Some("Timer"),
        Some(Object::Token { .. } | Object::ProcessToken { .. }) => Some("Token"),
        None => None,
    });
    if let Some(name) = shared {
        return name;
    }
    if handle == u32::MAX {
        return "Process";
    }
    if handle == u32::MAX - 1 {
        return "Thread";
    }
    let shared = ctx.shared.borrow();
    match shared.sync.objects.get(&handle) {
        Some(sync::Object::Event { .. }) => "Event",
        Some(sync::Object::Mutex { .. }) => "Mutant",
        Some(sync::Object::Semaphore { .. }) => "Semaphore",
        Some(sync::Object::Thread { .. } | sync::Object::RemoteThread { .. } | sync::Object::Process { thread: Some(_), .. }) => "Thread",
        Some(sync::Object::Process { .. }) => "Process",
        Some(sync::Object::Timer { .. }) => "Timer",
        None => "File",
    }
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    // A volume's or a disk's device and its handles (#1990).
    if let Some(outcome) = volume::call(ctx, memory, name, a) {
        return Some(outcome);
    }
    let outcome = call_in_turn(ctx, memory, name, a);
    // (A CancelIoEx's mark on a call that was queued goes with it; a
    // handle closed while it waited for its turn through it, once it is
    // over, #1604.)
    cancel::undoom(ctx, memory);
    for handle in turn::closes_due(ctx, memory) {
        let error = ctx.shared.borrow().last_error;
        let _ = call(ctx, memory, "CloseHandle", &[u64::from(handle)]);
        set_error(ctx, error);
    }
    outcome
}

fn call_in_turn(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let first = a.first().copied().unwrap_or(0) as u32;
    // (Closed by a CloseHandle that waits for its turn, or while a call
    // waits for its turn through it, #1604.)
    if turn::closing(ctx, memory, name, first) {
        set_error(ctx, ERROR_INVALID_HANDLE);
        return Some(ApiOutcome::wide(0, count));
    }
    if name == "CloseHandle" && turn::defer_close(ctx, memory, first) {
        return Some(ApiOutcome::wide(1, count));
    }
    // (A synchronous handle's call waits for another thread's, #1578.)
    if let Some(failed) = turn::gate(ctx, memory, name, first) {
        failed.into_iter().for_each(|code| set_error(ctx, code));
        return Some(ApiOutcome::wide(0, count));
    }
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    let fail = |code: u32, value: u64| {
        set_error(ctx, code);
        Some(ApiOutcome::wide(value, count))
    };
    let me = pid(ctx);
    let ours = |handle: u32| kobj::with(|k| k.owns(me, handle));
    // A pipe end as a file and its ends' processes (#1869, #1853); the
    // mailslots and their handles (#1853).
    if let Some(outcome) = pipe_info::call(ctx, memory, name, a).or_else(|| mailslot::call(ctx, memory, name, a)).or_else(|| impersonate::call(ctx, name, a)) {
        return Some(outcome);
    }
    match name {
        // ── Pipes ──
        "CreatePipe" => {
            // (&read, &write, attributes, size): an anonymous pipe, read
            // at its first end and written at its second.
            let (read, write) = kobj::with(|k| {
                let pipe = k.new_pipe("");
                if let Some(pipe) = k.pipes.get_mut(&pipe) {
                    pipe.connected = true;
                    // Its size, 4096 if none (`pipe1518.c anon-read-info`,
                    // `anon100-read-info`).
                    let size = if p(3) == 0 { 4096 } else { p(3) };
                    pipe.sizes = [size; 2];
                    pipe.max_instances = 1;
                    pipe.pids = [me; 2];
                }
                let ends = match (k.create(me, Object::PipeEnd { pipe, side: 0 }), k.create(me, Object::PipeEnd { pipe, side: 1 })) {
                    (Some(read), Some(write)) => (read, write),
                    // (No value left, #1479.)
                    (read, write) => {
                        for end in [read, write].into_iter().flatten() {
                            k.close(me, end);
                            k.give_back(me, end);
                        }
                        k.pipes.remove(&pipe);
                        return None;
                    }
                };
                // An anonymous pipe is synchronous (no CreateIoCompletionPort,
                // #1251).
                k.set_synchronous(me, ends.0);
                k.set_synchronous(me, ends.1);
                Some(ends)
            })
            .unzip();
            let (Some(read), Some(write)) = (read, write) else {
                return fail(crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES, 0);
            };
            // (The attributes and the outs whole: #1919.)
            if inherits(memory, arg(2)) {
                kobj::with(|k| {
                    k.set_inheritable(me, read, true);
                    k.set_inheritable(me, write, true);
                });
            }
            let _ = memory.write_ptr_at(arg(0), read as u64);
            let _ = memory.write_ptr_at(arg(1), write as u64);
            if trace(ctx) {
                eprintln!("[ipc {me}] CreatePipe = {read:#x} (read), {write:#x} (write)");
            }
            set_error(ctx, 0);
            ok(1)
        }
        "CreateNamedPipeW" | "CreateNamedPipeA" => {
            // (name, open mode, pipe mode, instances, out size, in size, timeout, attributes)
            let Some(pipe_name) = pipe_name_in(memory, arg(0), name.ends_with('W')).map(|n| pipe_key(ctx, &n)) else {
                return fail(123, INVALID_HANDLE_VALUE);
            };
            let shown = pipe_info::shown_name(&name_in(memory, arg(0), name.ends_with('W')));
            // Message read mode of a byte pipe (`pipe1518.c
            // byte-create-msgmode`).
            let pipe_mode = p(2);
            if pipe_mode & message::PIPE_READMODE_MESSAGE != 0 && pipe_mode & message::PIPE_TYPE_MESSAGE == 0 {
                return fail(ERROR_INVALID_PARAMETER, INVALID_HANDLE_VALUE);
            }
            let first = p(1) & 0x8_0000 != 0;
            // Another instance of a pipe that is there asks its security
            // for FILE_CREATE_PIPE_INSTANCE; a new name, the pipe file
            // system's (#442).
            let existing = pipe_instance(&pipe_name);
            let allowed = match existing {
                Some(_) if first => false,
                Some(other) => may_use_pipe(ctx, other, object_acl::FILE_CREATE_PIPE_INSTANCE),
                // An AppContainer makes new pipes only in its own
                // directory (#447: elsewhere ERROR_ACCESS_DENIED, a
                // capability or not).
                None => match package(ctx) {
                    Some(package) => pipe_name.starts_with(&kobj::pipe_directory(&package)),
                    None => object_acl::may_create_pipe(&crate::win32::security::handles::effective(ctx)),
                },
            };
            if !allowed {
                return fail(ERROR_ACCESS_DENIED, INVALID_HANDLE_VALUE);
            }
            let made = kobj::with(|k| {
                let pipe = k.new_pipe(&pipe_name);
                if let Some(made) = k.pipes.get_mut(&pipe) {
                    made.message = pipe_mode & message::PIPE_TYPE_MESSAGE != 0;
                    made.mode[0] = pipe_mode & (message::PIPE_READMODE_MESSAGE | message::PIPE_NOWAIT);
                    made.sizes = [p(4), p(5)];
                    made.max_instances = p(3);
                    made.timeout = p(6);
                    made.shown = shown.clone();
                    made.pids[0] = me;
                }
                let Some(end) = k.create(me, Object::PipeEnd { pipe, side: 0 }) else {
                    // (No value left, #1479.)
                    k.pipes.remove(&pipe);
                    return None;
                };
                // Without FILE_FLAG_OVERLAPPED in its open mode (#1251).
                if p(1) & FILE_FLAG_OVERLAPPED == 0 {
                    k.set_synchronous(me, end);
                }
                Some((end, pipe))
            });
            let Some((handle, pipe)) = made else {
                return fail(crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES, INVALID_HANDLE_VALUE);
            };
            // (The attributes whole: a 64-bit program's may be above 4 GiB, #2103.)
            if inherits(memory, arg(7)) {
                kobj::with(|k| k.set_inheritable(me, handle, true));
            }
            let object = object_acl::Object::Kernel(pipe);
            match existing {
                // Every instance has the pipe's security.
                Some(other) => {
                    let other = object_acl::Object::Kernel(other);
                    if let Some(dacl) = object_acl::dacl(&other) {
                        let _ = object_acl::set(object.clone(), dacl.as_deref(), false);
                    }
                    if let Some(label) = object_acl::label(&other) {
                        object_acl::set_label(object, label);
                    }
                }
                None => {
                    let token = crate::win32::security::handles::effective(ctx);
                    let _ = object_acl::set(object.clone(), Some(&object_acl::named_pipe_dacl(&token)), false);
                    if let Some(label) = object_acl::creator_label(&token) {
                        object_acl::set_label(object.clone(), label);
                    }
                    crate::win32::security::api::secure_new_object(ctx, memory, object, arg(7));
                }
            }
            if trace(ctx) {
                eprintln!("[ipc {me}] CreateNamedPipe {pipe_name} = {handle:#x}");
            }
            // (A WaitNamedPipe of the name looks again, #1577.)
            kobj::notify();
            set_error(ctx, 0);
            ok(handle as u64)
        }
        // (CreateFileA of a pipe's name went to the files and found none,
        // #1506.)
        "CreateFileW" | "CreateFileA" => {
            // (name, access, share, attributes, disposition, flags, template)
            let pipe_name = pipe_name(ctx, memory, arg(0), name == "CreateFileW")?;
            // What the pipe's security gives the caller (#442): else a
            // sandboxed process's broker may open it for it (through its
            // interception of NtCreateFile), or it is ERROR_ACCESS_DENIED.
            if let Some(pipe) = pipe_instance(&pipe_name) {
                if !may_use_pipe(ctx, pipe, p(1)) {
                    if let Some(handle) = crate::win32::ntfile::brokered_open(ctx, memory, &pipe_name, p(1), p(2), p(4), p(5)) {
                        set_error(ctx, 0);
                        return ok(handle as u64);
                    }
                    if trace(ctx) {
                        eprintln!("[ipc {me}] open pipe {pipe_name} (access {:#x}): access denied", p(1));
                    }
                    return fail(ERROR_ACCESS_DENIED, INVALID_HANDLE_VALUE);
                }
            }
            let client = impersonate::client(ctx, p(5)); // (#2210)
            let handle = kobj::with(|k| {
                let pipe = k.listening_pipe(&pipe_name)?;
                let opened = k.pipes.get_mut(&pipe)?;
                opened.client = client;
                opened.connected = true;
                opened.pids[1] = me;
                let Some(end) = k.create(me, Object::PipeEnd { pipe, side: 1 }) else {
                    // (No value left, #1479: the pipe waits on.)
                    if let Some(p) = k.pipes.get_mut(&pipe) {
                        p.connected = false;
                    }
                    return Some(None);
                };
                // The client's own flag, whatever the server's (#1251).
                if p(5) & FILE_FLAG_OVERLAPPED == 0 {
                    k.set_synchronous(me, end);
                }
                Some(Some(end))
            });
            if handle == Some(None) {
                return fail(crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES, INVALID_HANDLE_VALUE);
            }
            let Some(Some(handle)) = handle else {
                let exists = kobj::with(|k| k.pipe_exists(&pipe_name));
                return fail(if exists { ERROR_PIPE_BUSY } else { ERROR_FILE_NOT_FOUND }, INVALID_HANDLE_VALUE);
            };
            if inherits(memory, arg(3)) {
                kobj::with(|k| k.set_inheritable(me, handle, true));
            }
            kobj::notify();
            if trace(ctx) {
                eprintln!("[ipc {me}] open pipe {pipe_name} = {handle:#x}");
            }
            set_error(ctx, 0);
            ok(handle as u64)
        }
        "ConnectNamedPipe" => {
            // (No pipe: `not_pipe`'s error, #1851.)
            let Some((pipe, side)) = pipe_end(ctx, p(0)) else { return fail(not_pipe::error_of(ctx, p(0), not_pipe::Ask::Control), 0) };
            if side == 0 {
                disconnect::listen(pipe); // (#1571)
            }
            // (The OVERLAPPED whole, #1961.)
            start(ctx, memory, arg(1));
            // (A blocking one made again after it came off the CPU is done
            // once a client came, whether or not it has closed since.)
            let key = (memory.current_thread(), p(0));
            let again = arg(1) == 0 && ctx.shared.borrow_mut().ipc.connecting.remove(&key);
            if again && cancel::cancelled(ctx, memory) {
                return fail(ERROR_OPERATION_ABORTED, 0);
            }
            if again && kobj::with(|k| k.pipes.get(&pipe).is_some_and(|p| p.connected)) {
                cancel::unblock(ctx, memory);
                set_error(ctx, 0);
                return ok(1);
            }
            if let Some(code) = quota::connect_now(pipe, side) {
                return fail(code, 0);
            }
            if arg(1) != 0 {
                let (internal, _, _) = overlapped_fields(memory, arg(1));
                let _ = memory.write_ptr_at(internal, STATUS_PENDING);
                ctx.shared.borrow_mut().ipc.pending.push(Pending { handle: p(0), overlapped: arg(1), op: Op::Connect });
                return fail(ERROR_IO_PENDING, 0);
            }
            match cancel::connect_wait(ctx, memory, p(0), pipe) {
                Some(Ok(())) => ok(1),
                Some(Err(code)) => fail(code, 0),
                None => {
                    ctx.shared.borrow_mut().ipc.connecting.insert(key);
                    ok(0)
                }
            }
        }
        "DisconnectNamedPipe" => {
            // (Its client, open or closed, is let go; it listens again at
            // its next ConnectNamedPipe, #1543, #1571.)
            // (No pipe's handle, INVALID_HANDLE_VALUE: ERROR_INVALID_HANDLE,
            // `pipe1518.c d-client-end`; another kind's: `not_pipe`, #1851.)
            let Some(end) = pipe_end(ctx, p(0)) else { return fail(not_pipe::error_of(ctx, p(0), not_pipe::Ask::Control), 0) };
            match disconnect::disconnect(ctx, memory, end) {
                Ok(()) => ok(1),
                Err(code) => fail(code, 0),
            }
        }
        "SetNamedPipeHandleState" => {
            // (pipe, &mode, &max collection count, &collect timeout): the
            // read mode and the wait mode of this end (#1518): message read
            // mode only of a message pipe, no other bit (`pipe1518.c
            // byte-client-msgmode`, `anon-msgmode`, `msg-server-bad-mode`:
            // ERROR_INVALID_PARAMETER).
            // Nothing to set: TRUE, whatever the handle; a handle that is
            // no pipe: ERROR_INVALID_HANDLE, a file's
            // ERROR_INVALID_PARAMETER (SumatraPDF's installer sets the
            // read mode of the INVALID_HANDLE_VALUE a CreateFile of a pipe
            // no one serves gave it, and goes on, #1838); the collection
            // count and timeout are a remote client's: on a local pipe's
            // either end ERROR_INVALID_PARAMETER, a valid mode given with
            // them set all the same (`pipe1518.c` round n1838,
            // `n-msg-*-set1-collect`).
            // (The pointers whole: NULL is the whole value, #2103.)
            if arg(1) == 0 && arg(2) == 0 && arg(3) == 0 {
                return ok(1);
            }
            let Some((pipe, side)) = pipe_end(ctx, p(0)) else { return fail(not_pipe::error_of(ctx, p(0), not_pipe::Ask::Set), 0) };
            if arg(1) != 0 {
                let mode = memory.read_u32_at(arg(1)).unwrap_or(0);
                let set = kobj::with(|k| {
                    let p = k.pipes.get_mut(&pipe)?;
                    let valid = mode & !(message::PIPE_NOWAIT | message::PIPE_READMODE_MESSAGE) == 0
                        && (p.message || mode & message::PIPE_READMODE_MESSAGE == 0);
                    if valid {
                        p.mode[side] = mode;
                    }
                    Some(valid)
                });
                if set == Some(false) {
                    return fail(ERROR_INVALID_PARAMETER, 0);
                }
            }
            if arg(2) != 0 || arg(3) != 0 {
                return fail(ERROR_INVALID_PARAMETER, 0);
            }
            ok(1)
        }
        "GetNamedPipeHandleStateW" | "GetNamedPipeHandleStateA" => {
            // (pipe, &state, &instances, &max collection count, &collect
            // timeout, user name, its size): this end's modes, and the
            // instances its name has open now, as both ends see them
            // (`pipe1518.c inst3-*`). A handle that is no pipe: as
            // SetNamedPipeHandleState's, its outputs untouched (round
            // n1838).
            let Some((pipe, side)) = pipe_end(ctx, p(0)) else { return fail(not_pipe::error(ctx, p(0)), 0) };
            if let Some(code) = disconnect::query_error(pipe, side, false) {
                return fail(code, 0);
            }
            let (state, instances) = kobj::with(|k| {
                let p = k.pipes.get(&pipe)?;
                let instances = if p.name.is_empty() { 1 } else { k.pipes.values().filter(|o| o.name == p.name && !o.closed[0]).count() as u32 };
                Some((p.mode[side], instances.max(1)))
            })
            .unwrap_or((0, 1));
            for (i, value) in [(1, state), (2, instances)] {
                if arg(i) != 0 {
                    let _ = memory.write_u32_at(arg(i), value);
                }
            }
            // (The collection count and timeout are a remote client's:
            // asked of a local pipe, FALSE with ERROR_INVALID_PARAMETER,
            // the state and instances given all the same, round n1838.)
            if arg(3) != 0 || arg(4) != 0 {
                return fail(ERROR_INVALID_PARAMETER, 0);
            }
            ok(1)
        }
        // (name, timeout): whether a server listens on it now. Firefox's
        // background tasks ask with the ANSI name.
        "WaitNamedPipeW" | "WaitNamedPipeA" => {
            let Some(pipe_name) = pipe_name_in(memory, arg(0), name == "WaitNamedPipeW").map(|n| pipe_key(ctx, &n)) else {
                return fail(ERROR_FILE_NOT_FOUND, 0);
            };
            match wait_named::wait(ctx, memory, &pipe_name, p(1)) {
                Some(Ok(())) => ok(1),
                Some(Err(code)) => fail(code, 0),
                None => ok(0),
            }
        }
        "GetNamedPipeInfo" => {
            // (pipe, &flags, &out size, &in size, &max instances): the
            // server's end PIPE_SERVER_END (1), a message pipe's
            // PIPE_TYPE_MESSAGE (4); an anonymous pipe's read end is its
            // "server" end (`pipe1518.c *-info`). No pipe: as
            // SetNamedPipeHandleState's (round n1838).
            let Some((pipe, side)) = pipe_end(ctx, p(0)) else { return fail(not_pipe::error(ctx, p(0)), 0) };
            if let Some(code) = disconnect::query_error(pipe, side, false) {
                return fail(code, 0);
            }
            let (message, sizes, max) = kobj::with(|k| k.pipes.get(&pipe).map(|p| (p.message, p.sizes, p.max_instances))).unwrap_or((false, [4096; 2], 1));
            let flags = u32::from(side == 0) | if message { message::PIPE_TYPE_MESSAGE } else { 0 };
            for (i, value) in [(1, flags), (2, sizes[0]), (3, sizes[1]), (4, max)] {
                if arg(i) != 0 {
                    let _ = memory.write_u32_at(arg(i), value);
                }
            }
            ok(1)
        }
        "PeekNamedPipe" => {
            // (pipe, buffer, size, &read, &available, &left): a message
            // pipe's first message, what is left of it past what was
            // copied (#1518). No pipe: `not_pipe`'s error, the outputs
            // untouched (#1851).
            let Some((pipe, side)) = pipe_end(ctx, p(0)) else { return fail(not_pipe::error_of(ctx, p(0), not_pipe::Ask::Control), 0) };
            // (A PIPE_NOWAIT server end no client came to: ERROR_BAD_PIPE,
            // its outputs untouched, `pipe1518.c cn-nowait-none-peek`.)
            if kobj::with(|k| k.pipes.get(&pipe).is_some_and(|p| p.mode[side] & message::PIPE_NOWAIT != 0 && quota::listening(p, side))) {
                return fail(ERROR_BAD_PIPE, 0);
            }
            if let Some(code) = disconnect::query_error(pipe, side, true) {
                return fail(code, 0);
            }
            let (available, message) = kobj::with(|k| k.pipes.get(&pipe).map(|p| (p.inbound[side].len() as u32, p.message))).unwrap_or((0, false));
            let taken = match take(pipe, side, p(2), true) {
                Some(Ok(taken)) => taken,
                Some(Err(code)) => return fail(code, 0),
                None => message::Taken { bytes: Vec::new(), left: 0 },
            };
            let left = message::peek_left(message, &taken);
            let bytes = taken.bytes;
            if arg(1) != 0 {
                let _ = memory.write_bytes_at(arg(1), &bytes);
            }
            for (i, value) in [(3, bytes.len() as u32), (4, available), (5, left)] {
                if arg(i) != 0 {
                    let _ = memory.write_u32_at(arg(i), value);
                }
            }
            ok(1)
        }
        "GetFileType" => {
            let (_, _) = pipe_end(ctx, p(0))?;
            ok(3) // FILE_TYPE_PIPE
        }
        "ReadFile" => {
            // (handle, buffer, length, &read, overlapped)
            let (pipe, side) = pipe_end(ctx, p(0))?;
            // (The OVERLAPPED whole, #1961.)
            start(ctx, memory, arg(4));
            // The count is 0 until it is done: a read that pends says 0
            // (`eof1191.c share1258`, #1258); a cancelled TransactNamedPipe
            // leaves its own alone (`pipe1518.c c-transact`, #1571).
            // (The buffer and the count whole: #1919.)
            if a.get(3).is_some_and(|&at| at != 0) {
                let _ = memory.write_u32_at(a[3], 0);
            }
            match read_end(ctx, memory, p(0), (pipe, side), (arg(1), p(2)), arg(3), arg(4)) {
                Read::Done => {
                    set_error(ctx, 0);
                    ok(1)
                }
                Read::Failed(code) => fail(code, 0),
                Read::Again => ok(0),
            }
        }
        "TransactNamedPipe" | "CallNamedPipeW" | "CallNamedPipeA" => {
            let read = if name == "TransactNamedPipe" { transact(ctx, memory, a)? } else { call_pipe(ctx, memory, name == "CallNamedPipeW", a) };
            match read {
                Read::Done => {
                    set_error(ctx, 0);
                    ok(1)
                }
                Read::Failed(code) => fail(code, 0),
                Read::Again => ok(0),
            }
        }
        "WriteFile" => {
            // (handle, buffer, length, &written, overlapped)
            let end = pipe_end(ctx, p(0))?;
            if is_pipe_read_end(ctx, p(0)) {
                return fail(ERROR_ACCESS_DENIED, 0);
            }
            start(ctx, memory, arg(4));
            // 0 written if it fails (a broken pipe, #1258), or until it is
            // done (one larger than the room in its reader's buffer
            // waits, #1542).
            if a.get(3).is_some_and(|&at| at != 0) {
                let _ = memory.write_u32_at(a[3], 0);
            }
            match quota::write_end(ctx, memory, p(0), end, (arg(1), p(2)), arg(3), arg(4)) {
                Read::Done => {
                    set_error(ctx, 0);
                    ok(1)
                }
                Read::Failed(code) => fail(code, 0),
                Read::Again => ok(0),
            }
        }
        "GetOverlappedResult" | "GetOverlappedResultEx" => {
            // (handle, overlapped, &bytes, wait | timeout[, alertable]).
            // What the OVERLAPPED says, for any handle: OTW's file I/O
            // completes in the call, and a pipe closed while its I/O was
            // under way (LibreOffice's, as it ends its pipe thread: #482)
            // completes nothing more, as Windows cancels it.
            let pipe = pipe_end(ctx, p(0)).is_some();
            // (The OVERLAPPED and the count whole, #1961.)
            let (internal, high, event_at) = overlapped_fields(memory, arg(1));
            let wait = if name == "GetOverlappedResult" { p(3) != 0 } else { p(3) != 0 };
            loop {
                let since = kobj::generation(); // (Before the look, #2231.)
                // (A socket's receive under way ends in its leaf's poll,
                // #1517.)
                let leaf = !pipe && crate::win32::dlls::registry::io_pending(ctx, p(0), arg(1));
                // (A folder's ReadDirectoryChangesW under way, #1831.)
                let watching = !pipe && !leaf && crate::win32::dirwatch::is_pending(ctx, p(0), arg(1));
                if pipe || watching {
                    poll(ctx, memory);
                } else if leaf {
                    crate::win32::dlls::registry::poll(ctx, &mut *memory);
                }
                let status = memory.read_ptr_at(internal).unwrap_or(0);
                if status != STATUS_PENDING {
                    let bytes = memory.read_ptr_at(high).unwrap_or(0) as u32;
                    if arg(2) != 0 {
                        let _ = memory.write_u32_at(arg(2), bytes);
                    }
                    return match status {
                        STATUS_SUCCESS => ok(1),
                        STATUS_CANCELLED => fail(ERROR_OPERATION_ABORTED, 0),
                        STATUS_END_OF_FILE => fail(ERROR_HANDLE_EOF, 0),
                        // A read a lock refused (eof1191.c, #1206).
                        STATUS_FILE_LOCK_CONFLICT => fail(crate::win32::locks::ERROR_LOCK_VIOLATION, 0),
                        // (Also a read its handle's closing ended, #1246.)
                        STATUS_PIPE_BROKEN => fail(ERROR_BROKEN_PIPE, 0),
                        disconnect::STATUS_PIPE_DISCONNECTED => fail(disconnect::ERROR_PIPE_NOT_CONNECTED, 0),
                        // A socket's receive a reset or its closing ended
                        // (#1517).
                        status if socket_error(status).is_some() => fail(socket_error(status).unwrap_or(0), 0),
                        // A message longer than the buffer, its bytes
                        // counted (`pipe1518.c ov-read4-result`, #1518).
                        STATUS_BUFFER_OVERFLOW => fail(ERROR_MORE_DATA, 0),
                        // A folder's ReadDirectoryChangesW (#1831,
                        // `dir1831.c`): more changed than it holds (TRUE,
                        // 0 bytes), its handle closed; its folder deleted.
                        crate::win32::dirwatch::STATUS_NOTIFY_ENUM_DIR | crate::win32::dirwatch::STATUS_NOTIFY_CLEANUP => ok(1),
                        crate::win32::dirwatch::STATUS_DELETE_PENDING => fail(5, 0),
                        _ if pipe => fail(ERROR_BROKEN_PIPE, 0),
                        _ => fail(ERROR_GEN_FAILURE, 0),
                    };
                }
                if !wait {
                    return fail(ERROR_IO_INCOMPLETE, 0);
                }
                // Waiting is for its event: one the program set itself
                // over an operation still under way (CPython's
                // multiprocessing.Pipe, after an overlapped
                // ConnectNamedPipe's ERROR_PIPE_CONNECTED) ends the wait at
                // once: TRUE, ERROR_IO_PENDING, InternalHigh's count
                // (`pipe1913.c result-wait-event-set`, #1913).
                let event = memory.read_ptr_at(event_at).unwrap_or(0) as u32 & !1;
                if event != 0 && sync::event_is_set(&ctx.shared.borrow().sync, event) {
                    let bytes = memory.read_ptr_at(high).unwrap_or(0) as u32;
                    if arg(2) != 0 {
                        let _ = memory.write_u32_at(arg(2), bytes);
                    }
                    set_error(ctx, ERROR_IO_PENDING);
                    return ok(1);
                }
                if !pipe && !leaf && !watching {
                    return fail(ERROR_OPERATION_ABORTED, 0);
                }
                // Off the CPU while it waits, if it can (the call is made
                // again), as a blocking connect or read: napping here
                // (Sleep(1), which only marks the thread to come off)
                // kept the CPU from every other thread of the process.
                // LibreOffice's pipe thread waits so for a second copy to
                // connect, and its main thread never ran again (#482).
                // A pipe's until its operation is over or its event set,
                // not every 5 ms (#2231); a socket's and a folder's look
                // every 5 ms.
                let until = woken::completed(ctx, p(0), arg(1), event, since);
                let off = if pipe { woken::off_cpu(ctx, memory, until, woken::FALLBACK_MS) } else { sync::nap_off_cpu(ctx, memory, 5) };
                if off {
                    return ok(0);
                }
                // (In place, until a change: the look above polls.)
                let went = if pipe { woken::wait_here(ctx, memory, woken::Until::Change { since }, u32::MAX) } else { nap(ctx, memory) };
                if !went {
                    return fail(ERROR_OPERATION_ABORTED, 0);
                }
            }
        }
        // (thread): its blocking pipe write waiting for room ends with
        // ERROR_OPERATION_ABORTED, what of it is unread gone (`pipe1518.c
        // q-anon-cancel`, #1542); nothing to cancel, ERROR_NOT_FOUND.
        "CancelSynchronousIo" => {
            let Some(thread) = sync::thread_id_of(ctx, memory, p(0)) else {
                return fail(ERROR_INVALID_HANDLE, 0);
            };
            // (Or its blocking read or connect, #1571; its WaitNamedPipe,
            // console read or socket call, #1579.)
            let other = wait_named::cancel(ctx, thread) | crate::win32::console::cancel_reads(ctx, None, Some(thread)) | crate::win32::dlls::registry::cancel_thread(ctx, thread);
            if quota::cancel_blocking(ctx, None, Some(thread)) | cancel::cancel(ctx, None, Some(thread)) | other {
                ok(1)
            } else {
                fail(1168, 0) // ERROR_NOT_FOUND
            }
        }
        "CancelIo" | "CancelIoEx" => {
            // (A ReadFileEx's or WriteFileEx's runs on OTW's own, #1584.)
            // (Whole: a pipe's operation is under its whole OVERLAPPED,
            // #1961, a folder's, a ReadFileEx's and a socket's too, #1979.)
            let whole = (name == "CancelIoEx" && arg(1) != 0).then(|| crate::win32::io_routines::runs_on(ctx, arg(1)));
            let overlapped = whole;
            if pipe_end(ctx, p(0)).is_none() {
                // A console's blocking read (`pipe1518.c x-con-*`, #1579).
                if name == "CancelIoEx" && overlapped.is_none() && crate::win32::console::is_console(ctx, p(0)) {
                    return if crate::win32::console::cancel_reads(ctx, Some(p(0)), None) { ok(1) } else { fail(1168, 0) };
                }
                // A folder's ReadDirectoryChangesW (#1831).
                if crate::win32::dirwatch::cancel(ctx, memory, p(0), whole) {
                    return ok(1);
                }
                // A file's, a folder's or a console's, nothing under way
                // (#1851).
                if let Some(nothing) = not_pipe::no_io_under_way(ctx, p(0), name == "CancelIoEx") {
                    return match nothing {
                        Ok(()) => ok(1),
                        Err(code) => fail(code, 0),
                    };
                }
                // A socket's receives (#1517) and blocking calls (#1579);
                // CancelIoEx(socket, NULL) with nothing under way is
                // FALSE, the last error left as it was (`bind1246.c
                // cx-idle-cix`). No handle at all: ERROR_INVALID_HANDLE.
                return crate::win32::dlls::registry::cancel_io(ctx, memory, p(0), overlapped)
                    .map(|cancelled| match (cancelled, overlapped) {
                        (true, _) => ok(1),
                        (false, None) if name == "CancelIoEx" => Some(ApiOutcome::wide(0, count)),
                        (false, None) => ok(1),
                        (false, Some(_)) => fail(1168, 0), // ERROR_NOT_FOUND
                    })
                    .unwrap_or_else(|| fail(ERROR_INVALID_HANDLE, 0));
            }
            // (CancelIoEx with no OVERLAPPED also ends another thread's
            // blocking write on the handle, `pipe1518.c
            // q-anon-cancelioex`, #1542; and the calls queued behind it
            // that then wait, `k-read-read-cix`, #1604.)
            if name == "CancelIoEx" && arg(1) == 0 {
                cancel::doom_queued(ctx, p(0));
            }
            let blocking = name == "CancelIoEx" && arg(1) == 0 && (quota::cancel_blocking(ctx, Some(p(0)), None) | cancel::cancel(ctx, Some(p(0)), None));
            if cancel(ctx, memory, p(0), whole, false) | blocking {
                ok(1)
            } else {
                fail(1168, 0) // ERROR_NOT_FOUND
            }
        }
        // ── Completion ports ──
        "CreateIoCompletionPort" => {
            // (file, existing port, key, threads)
            // A pipe end (or a file another process passed): bound here;
            // any other object of `kobj`'s (a shared event, a process, a
            // job, a section) is no file and goes on to `nt`, which
            // refuses it (#1247).
            let bindable = kobj::with(|k| matches!(k.get(me, p(0)), Some(Object::PipeEnd { .. } | Object::File { .. })));
            if !ours(p(0)) || !bindable {
                return bind_file(ctx, memory, a);
            }
            // An end opened without overlapped I/O, or bound already
            // (through any of its handles, in any process): before the
            // port is looked at (`eof1191.c bind1247`, #1251).
            if kobj::with(|k| k.port_bound(me, p(0)) || k.is_synchronous(me, p(0))) {
                return fail(87, 0); // ERROR_INVALID_PARAMETER
            }
            if p(1) != 0 && !ctx.shared.borrow().nt.ports.contains_key(&p(1)) {
                return fail(6, 0); // ERROR_INVALID_HANDLE: no port
            }
            let port = if p(1) != 0 {
                p(1)
            } else {
                crate::win32::nt::call(ctx, memory, "CreateIoCompletionPort", &[u32::MAX as u64, 0, 0, arg(3)])?.value as u32
            };
            // The open end's binding: every handle to it posts there
            // (#1258).
            kobj::with(|k| k.bind_port(me, p(0), port, arg(2)));
            // The writer of the other end wakes this port's threads.
            if let Some((pipe, side)) = pipe_end(ctx, p(0)) {
                let me = pid(ctx);
                kobj::with(|k| {
                    if let Some(pipe) = k.pipes.get_mut(&pipe) {
                        pipe.ports[side] = Some((me, port));
                    }
                });
            }
            ok(port as u64)
        }
        "SetFileCompletionNotificationModes" => {
            if !ours(p(0)) {
                // A socket's (#1517): as a file's.
                if let Some(overlapped) = crate::win32::dlls::registry::overlapped_handle(ctx, p(0)) {
                    // (One without overlapped I/O takes none but 0, #1596.)
                    let set = if overlapped || p(1) == 0 { crate::win32::kernel32::set_handle_notification_modes(ctx, p(0), p(1)) } else { Err(87) };
                    return match set {
                        Ok(()) => ok(1),
                        Err(error) => fail(error, 0),
                    };
                }
                // A file's (#1238).
                if !ctx.shared.borrow().files.contains_key(&p(0)) {
                    return None;
                }
                return match crate::win32::kernel32::set_file_notification_modes(ctx, p(0), p(1)) {
                    Ok(()) => ok(1),
                    Err(error) => fail(error, 0),
                };
            }
            // A pipe end's mode is the open end's, set through any of its
            // handles, bound or not; modes without the bit leave it set;
            // an end opened without overlapped I/O is refused
            // (`eof1191.c share1258`, #1258).
            if kobj::with(|k| k.is_synchronous(me, p(0))) {
                return fail(87, 0); // ERROR_INVALID_PARAMETER
            }
            if p(1) & 1 != 0 {
                kobj::with(|k| k.skip_on_success(me, p(0)));
            }
            ok(1)
        }
        "GetQueuedCompletionStatus" => {
            // (port, &bytes, &key, &overlapped, timeout)
            poll(ctx, memory);
            let outcome = crate::win32::nt::call(ctx, memory, "GetQueuedCompletionStatus", a)?;
            // The OVERLAPPED the packet names, whole (#1961).
            let overlapped = memory.read_ptr_at(arg(3)).unwrap_or(0);
            // (A packet PostQueuedCompletionStatus posted says 0, whatever
            // its OVERLAPPED holds: `pipe1518.c x-port-post`, #1544.)
            let posted = ctx.shared.borrow().nt.taken_posted;
            if outcome.value != 0 && overlapped != 0 && !posted {
                // A file's read that waited for its packet (#1238).
                crate::win32::kernel32::packet_taken(ctx, memory, overlapped);
                // A finished operation that failed.
                let status = memory.read_ptr_at(overlapped).unwrap_or(0);
                if status == STATUS_CANCELLED {
                    return fail(ERROR_OPERATION_ABORTED, 0);
                }
                // A file's read at or past the end, or one a lock refused
                // (eof1191.c, #1238).
                if status == STATUS_END_OF_FILE {
                    return fail(ERROR_HANDLE_EOF, 0);
                }
                if status == STATUS_FILE_LOCK_CONFLICT {
                    return fail(crate::win32::locks::ERROR_LOCK_VIOLATION, 0);
                }
                if let Some(error) = socket_error(status) {
                    return fail(error, 0);
                }
                // A message longer than the buffer (`pipe1518.c
                // port-read4-packet`, #1518).
                if status == STATUS_BUFFER_OVERFLOW {
                    return fail(ERROR_MORE_DATA, 0);
                }
                if status != STATUS_SUCCESS && status != STATUS_PENDING && status & 0xC000_0000 == 0xC000_0000 {
                    return fail(ERROR_BROKEN_PIPE, 0);
                }
            }
            Some(ApiOutcome::wide(outcome.value as u64, count))
        }
        "GetQueuedCompletionStatusEx" => {
            // (port, entries, count, &removed, timeout, alertable):
            // OVERLAPPED_ENTRY is key, overlapped, internal, bytes.
            poll(ctx, memory);
            let size = memory.ptr_size();
            let stride = overlapped_entry_size(size);
            let scratch = ctx.shared.borrow_mut().heap.alloc(32).unwrap_or(0);
            let got = crate::win32::nt::call(ctx, memory, "GetQueuedCompletionStatus", &[arg(0), scratch as u64, (scratch + 8) as u64, (scratch + 16) as u64, arg(4)])?;
            let mut removed = 0u32;
            let mut first = got.value != 0 || memory.read_ptr(scratch + 16).unwrap_or(0) != 0;
            // (The entries and the count whole, #1961.)
            let (wide_size, wide_stride) = (u64::from(size), u64::from(stride));
            while first && removed < p(2) {
                let entry = arg(1) + u64::from(removed) * wide_stride;
                let bytes = memory.read_u32(scratch).unwrap_or(0);
                let key = memory.read_ptr(scratch + 8).unwrap_or(0);
                let overlapped = memory.read_ptr(scratch + 16).unwrap_or(0);
                let status = entry_status(ctx, memory, overlapped);
                let _ = memory.write_ptr_at(entry, key);
                let _ = memory.write_ptr_at(entry + wide_size, overlapped);
                let _ = memory.write_ptr_at(entry + 2 * wide_size, status);
                let _ = memory.write_u32_at(entry + 3 * wide_size, bytes);
                removed += 1;
                let more = ctx.shared.borrow().nt.ports.get(&p(0)).is_some_and(|q| !q.is_empty());
                if !more {
                    break;
                }
                let next = crate::win32::nt::call(ctx, memory, "GetQueuedCompletionStatus", &[arg(0), scratch as u64, (scratch + 8) as u64, (scratch + 16) as u64, 0])?;
                first = next.value != 0 || memory.read_ptr(scratch + 16).unwrap_or(0) != 0;
            }
            ctx.shared.borrow_mut().heap.free(scratch);
            if arg(3) != 0 {
                let _ = memory.write_u32_at(arg(3), removed);
            }
            if removed == 0 {
                // The port closed before or while it waited (#1490), else
                // WAIT_TIMEOUT.
                let error = ctx.shared.borrow().last_error;
                let closed = error == ERROR_INVALID_HANDLE || error == crate::win32::nt::ERROR_ABANDONED_WAIT_0;
                return fail(if closed { error } else { 258 }, 0);
            }
            ok(1)
        }
        // ── Sections ──
        "CreateFileMappingW" | "CreateFileMappingA" => {
            // (file, attributes, protect, size high, size low, name)
            // Sections in the paging file; a file's go to `xp`, but for a
            // name: the session's section of that name, here (#1507). An
            // executable's (SEC_IMAGE) stays `xp`'s.
            let of_file = p(0) != u32::MAX;
            if of_file && p(2) & crate::win32::xp::SEC_IMAGE != 0 {
                return None;
            }
            let size = (arg(3) << 32) | arg(4) & 0xFFFF_FFFF;
            // (An empty name is no name.)
            let section_name = (arg(5) != 0)
                .then(|| name_in(memory, arg(5), name == "CreateFileMappingW"))
                .filter(|text| !text.is_empty())
                .map(|text| kobj::object_name_for(ctx, &text));
            if of_file && section_name.is_none() {
                return None;
            }
            if let Some(existing) = section_name.as_deref().and_then(|n| kobj::with(|k| k.named(me, n))) {
                // (A name an event, mutex or job has: no section. One a
                // file's section has is given whether this call names a
                // file or not, as on Windows: `sec1504-windows.txt`'s
                // `file-second-handle`.)
                let section = kobj::with(|k| {
                    let section = is_section(k.get(me, existing));
                    if !section {
                        k.close(me, existing);
                    }
                    section
                });
                if !section {
                    return fail(ERROR_INVALID_HANDLE, 0);
                }
                // An AppContainer's process opens what grants it (#421).
                if !kobj::may_open(ctx, section_name.as_deref().unwrap_or(""), existing, 0xF_001F) {
                    kobj::with(|k| k.close(me, existing));
                    return fail(5, 0); // ERROR_ACCESS_DENIED
                }
                if let Some(granted) = sync::access::on_create_mapping(p(2)) {
                    sync::access::set_of(ctx, sync::access::Kind::Section, existing, granted);
                }
                // (A file's, as this process's own mapping from now on.)
                adopt_files(ctx, &[u64::from(existing)]);
                set_error(ctx, ERROR_ALREADY_EXISTS);
                return ok(existing as u64);
            }
            // A new section in `Global\` needs SeCreateGlobalPrivilege:
            // an unelevated process is refused (#438).
            if section_name.as_deref().is_some_and(|n| n.starts_with("Global\\")) && !kobj::may_create_global_section(ctx) {
                return fail(5, 0); // ERROR_ACCESS_DENIED
            }
            // And the namespace's directory must let it make one (#441).
            if section_name.as_deref().is_some_and(|n| !kobj::may_create_named(ctx, n)) {
                return fail(5, 0); // ERROR_ACCESS_DENIED
            }
            // SEC_RESERVE: memory only where views are made (the .NET
            // runtime reserves 2 TiB this way and maps its code twice).
            // (The page protection, for whom the section's protection
            // matters: CreateDIBSection, #1367.)
            let protect = p(2) & 0xFFFF;
            let handle = if of_file {
                match named_file_mapping(ctx, memory, a, section_name.as_deref().unwrap_or_default()) {
                    Ok(handle) => handle,
                    // (The file's error: not open, not readable, empty...)
                    Err(code) => return fail(code, 0),
                }
            } else {
                let object = if p(2) & SEC_RESERVE != 0 {
                    Object::ReservedSection { pieces: Default::default(), size, protect }
                } else {
                    let Some(shared_memory) = crate::kernel::memory::SharedMemory::new(size as usize) else {
                        return fail(8, 0);
                    };
                    Object::Section { memory: shared_memory, size, protect }
                };
                kobj::with(|k| {
                    let handle = k.create(me, object)?;
                    if let Some(n) = &section_name {
                        k.name(me, handle, n);
                    }
                    Some(handle)
                })
            };
            let Some(handle) = handle else {
                return fail(crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES, 0);
            };
            // (The attributes whole: a 64-bit program's may be above 4
            // GiB, #2019.)
            if inherits(memory, arg(1)) {
                kobj::with(|k| k.set_inheritable(me, handle, true));
            }
            // The handle's rights follow the protection (#1368: `access`).
            if let Some(granted) = sync::access::on_create_mapping(protect) {
                sync::access::set_of(ctx, sync::access::Kind::Section, handle, granted);
            }
            if let Some(key) = &section_name {
                kobj::secure_default(ctx, key, handle);
            }
            // Its descriptor's DACL, named or not: DuplicateHandle checks
            // an unnamed one's too (#2045: Chromium's read-only shared
            // memory has an empty DACL).
            if section_name.is_some() || arg(1) != 0 {
                let id = kobj::with(|k| k.object_id(me, handle)).unwrap_or(0);
                crate::win32::security::api::secure_new_object(ctx, memory, crate::win32::security::object_acl::Object::Kernel(id), arg(1));
            }
            if trace(ctx) {
                eprintln!("[ipc {me}] CreateFileMapping {size:#x} {section_name:?} = {handle:#x}");
            }
            set_error(ctx, 0);
            ok(handle as u64)
        }
        // (OpenFileMappingA went to `misc`, which knows no section: every
        // name was ERROR_FILE_NOT_FOUND, #1506.)
        "OpenFileMappingW" | "OpenFileMappingA" => {
            // (access, inherit, name)
            let section_name = name_in(memory, arg(2), name == "OpenFileMappingW");
            let section_name = kobj::object_key_to_open(ctx, &section_name);
            match kobj::with(|k| k.named(me, &section_name)) {
                // A name another kind of object has (an event's, a
                // mutex's): ERROR_INVALID_HANDLE, as OpenEvent of a
                // section's is (it gave the event's handle, #1506).
                Some(handle) if !kobj::with(|k| is_section(k.get(me, handle))) => {
                    kobj::with(|k| k.close(me, handle));
                    fail(ERROR_INVALID_HANDLE, 0)
                }
                // (The access as KERNELBASE asks for it: FILE_MAP_EXECUTE is
                // SECTION_MAP_EXECUTE, #1368.)
                Some(handle) if !kobj::may_open(ctx, &section_name, handle, sync::access::file_map_open(p(0))) => {
                    kobj::with(|k| k.close(me, handle));
                    fail(5, 0) // ERROR_ACCESS_DENIED
                }
                // The handle keeps the access asked for; asking for none
                // is ERROR_ACCESS_DENIED (#1368: `sync::access`).
                Some(handle) => match sync::access::on_open(sync::access::Kind::Section, sync::access::file_map_open(p(0))) {
                    Some(granted) => {
                        sync::access::set_of(ctx, sync::access::Kind::Section, handle, granted);
                        // (A file's, as this process's own mapping, #1507.)
                        adopt_files(ctx, &[u64::from(handle)]);
                        ok(handle as u64)
                    }
                    None => {
                        kobj::with(|k| k.close(me, handle));
                        fail(5, 0)
                    }
                },
                None => None,
            }
        }
        "MapViewOfFile" | "MapViewOfFileEx" => {
            // (section, access, offset high, offset low, bytes[, address])
            // A view the handle has not the rights for, or the section's
            // protection does not allow: ERROR_ACCESS_DENIED or
            // ERROR_INVALID_PARAMETER (#1368: `sync::access`).
            // (The protection is what VirtualQuery says of the view, #1378.)
            let mut protect = 0x04;
            if kobj::with(|k| matches!(k.get(me, p(0)), Some(Object::Section { .. } | Object::ReservedSection { .. }))) {
                protect = sync::access::requested_protect(ctx, p(1));
                if let Err(status) = sync::access::check_view(ctx, p(0), protect) {
                    return fail(sync::access::view_error(status), 0);
                }
                // The offset and the address on 64 KiB (`view1409.c`).
                let granularity = u64::from(crate::win32::vmem::ALLOCATION_GRANULARITY);
                let address = if name == "MapViewOfFileEx" { arg(5) } else { 0 };
                if arg(3) % granularity != 0 || address % granularity != 0 {
                    return fail(crate::win32::xp::ERROR_MAPPED_ALIGNMENT, 0);
                }
            }
            let reserved = kobj::with(|k| match k.get(me, p(0)) {
                Some(Object::ReservedSection { pieces, size, .. }) => Some((pieces.clone(), *size)),
                _ => None,
            });
            if let Some((pieces, size)) = reserved {
                let offset = (arg(2) << 32) | (arg(3) & 0xFFFF_FFFF);
                let address = if name == "MapViewOfFileEx" { p(5) } else { 0 };
                return match map_reserved_view(ctx, memory, &pieces, size, offset, arg(4), address) {
                    Ok(view) => {
                        let length = ctx.shared.borrow().ipc.reserved_views.get(&view).map_or(0, |&(length, _)| length);
                        let kind = crate::win32::vmem::views::Kind::Reserved { section: pieces, offset };
                        crate::win32::vmem::views::record(ctx, memory, view, length, protect, kind, None);
                        ok(view as u64)
                    }
                    Err(code) => fail(code, 0),
                };
            }
            let Some(section) = kobj::with(|k| match k.get(me, p(0)) {
                Some(Object::Section { memory, size, .. }) => Some((memory.clone(), *size)),
                _ => None,
            }) else {
                if trace(ctx) {
                    eprintln!("[ipc {me}] {name} {:#x}: not a section of mine", p(0));
                }
                return None;
            };
            let (shared_memory, size) = section;
            let offset = (arg(2) << 32) | (arg(3) & 0xFFFF_FFFF);
            let length = if arg(4) != 0 { arg(4) } else { size.saturating_sub(offset) };
            let wanted = if name == "MapViewOfFileEx" { p(5) } else { 0 };
            // An allocation of its own on 64 KiB, as every view is (#1409,
            // #1482): where VirtualAlloc reserves, at the address asked
            // for (something there: ERROR_INVALID_ADDRESS) or where there
            // is room; the section's pages mapped there.
            let Some(room) = u32::try_from(length).ok().and_then(|n| n.max(1).checked_next_multiple_of(0x1000)) else {
                return fail(8, 0); // ERROR_NOT_ENOUGH_MEMORY
            };
            let at = match crate::win32::vmem::place(ctx, memory, wanted, room) {
                Ok(at) => at,
                Err(code) => return fail(code, 0),
            };
            memory.unmap(at, room);
            // A copy-on-write view (FILE_MAP_COPY) is memory of its own,
            // the section's bytes as they are now (#1408): what it writes
            // reaches no other view.
            let (backing, from) = if matches!(protect & 0xFF, 0x08 | 0x80) {
                match private_copy(&shared_memory, offset as usize, length as usize) {
                    Some(own) => (own, 0),
                    None => return fail(8, 0),
                }
            } else {
                (shared_memory, offset as usize)
            };
            // (A back end maps at the address it is given when it is free.)
            let view = match memory.map_section(backing, from, length as u32, at) {
                Some(view) if view == at => view,
                other => {
                    if trace(ctx) {
                        eprintln!("[ipc {me}] {name} {:#x}: {length:#x} bytes not mapped at {at:#x} ({other:x?})", p(0));
                    }
                    if let Some(view) = other {
                        memory.unmap_section(view);
                    }
                    return fail(if other.is_some() && wanted != 0 { 487 } else { 8 }, 0);
                }
            };
            ctx.shared.borrow_mut().ipc.views.insert(view);
            crate::win32::vmem::views::record(ctx, memory, view, length as u32, protect, crate::win32::vmem::views::Kind::Committed, None);
            if trace(ctx) {
                eprintln!("[ipc {me}] MapViewOfFile {:#x} at {view:#x} ({length:#x} bytes)", p(0));
            }
            ok(view as u64)
        }
        "UnmapViewOfFile" | "UnmapViewOfFileEx" => {
            // Any address in the view unmaps it (`view1409.c`).
            let view = crate::win32::vmem::views::base_of(ctx, p(0)).unwrap_or(p(0));
            let removed = ctx.shared.borrow_mut().ipc.reserved_views.remove(&view);
            if let Some((_, pieces)) = removed {
                crate::win32::vmem::views::forget(ctx, memory, view);
                for piece in pieces {
                    memory.unmap_section(piece);
                }
                return ok(1);
            }
            if !ctx.shared.borrow_mut().ipc.views.remove(&view) {
                return None;
            }
            crate::win32::vmem::views::forget(ctx, memory, view);
            memory.unmap_section(view);
            ok(1)
        }
        // ── Handles ──
        "CloseHandle" => {
            if !ours(p(0)) {
                return None;
            }
            // An event, mutex, semaphore or timer shared with other
            // processes: closed now, or once this process's waits on it
            // end (#305).
            if sync::close(ctx, p(0)) {
                if trace(ctx) {
                    eprintln!("[ipc {me}] CloseHandle {:#x}", p(0));
                }
                return ok(1);
            }
            cancel(ctx, memory, p(0), None, true);
            // The port of this process's it is bound to, let go once it
            // was closed and nothing else holds it (#1490).
            let port = kobj::with(|k| k.binding(me, p(0))).and_then(|((owner, port, _), _)| (owner == me).then_some(port));
            if ctx.shared.borrow().file_mappings.contains_key(&p(0)) {
                // A file's mapping another process gave (#1400).
                crate::win32::xp::forget_mapping(ctx, memory, p(0));
            }
            close_object(ctx, p(0));
            if trace(ctx) {
                eprintln!("[ipc {me}] CloseHandle {:#x}", p(0));
            }
            // (Its value, to be handed out again: #1466.)
            crate::win32::handle_values::closed(ctx, p(0));
            if let Some(port) = port {
                crate::win32::kernel32::let_go_port(ctx, port);
            }
            ok(1)
        }
        "SetHandleInformation" => {
            // (handle, mask, flags): HANDLE_FLAG_INHERIT is 1. (An event,
            // mutex or semaphore made inheritable is shared from now on.)
            if p(1) & p(2) & 1 != 0 {
                sync::share(ctx, p(0));
            }
            if !ours(p(0)) {
                // A file, process or thread of this process's own (#298,
                // #299).
                if !crate::win32::spawn::is_own(ctx, p(0)) {
                    return None;
                }
                if p(1) & 1 != 0 {
                    crate::win32::spawn::set_own_inheritable(ctx, p(0), p(2) & 1 != 0);
                }
                return ok(1);
            }
            if p(1) & 1 != 0 {
                kobj::with(|k| k.set_inheritable(me, p(0), p(2) & 1 != 0));
            }
            ok(1)
        }
        "GetHandleInformation" => {
            // The pseudo handles: none of the flags (`handle1223.c`,
            // #1223).
            let inherit = if p(0) >= 0xFFFF_FFFE {
                false
            } else if ours(p(0)) {
                kobj::with(|k| k.inheritable(me).contains(&p(0)))
            } else if crate::win32::spawn::is_own(ctx, p(0)) {
                ctx.shared.borrow().own_inheritable.contains(&p(0))
            } else {
                return None;
            };
            let _ = memory.write_u32_at(arg(1), u32::from(inherit));
            ok(1)
        }
        "DuplicateHandle" => {
            // (source process, handle, target process, &new, access, inherit, options)
            // The new handle at its whole address: Chromium's is in its
            // heap above 4 GiB.
            let source = process_of(ctx, p(0));
            let target = process_of(ctx, p(2));
            let (Some(source), Some(target)) = (source, target) else {
                return None;
            };
            let close_source = p(6) & 1 != 0;
            // A handle to the source process opened without
            // PROCESS_DUP_HANDLE: ERROR_ACCESS_DENIED, whatever the handle
            // (`xproc1380.c` round pull1429, #1429).
            if p(0) != u32::MAX && sync::access::denies(ctx, p(0), PROCESS_DUP_HANDLE) {
                return fail(ERROR_ACCESS_DENIED, 0);
            }
            // So does a source process that ended, whatever the handle
            // (`xproc1380.c` round pull1450, #1450).
            if source != me && kobj::exit_code(source).is_some() {
                return fail(ERROR_ACCESS_DENIED, 0);
            }
            // Another process's event, mutex, semaphore or waitable timer
            // it never shared (its state its own, #102): it shares it,
            // asked, and the copy is made below as of one shared (#1450).
            if source != me
                && p(1) != 0
                && p(1) < kobj::FIRST_HANDLE
                && !kobj::with(|k| k.owns(source, p(1)))
                && !kobj::exported::has(source, p(1))
            {
                if let Err(error) = crate::win32::remote::share_out(ctx, memory, source, p(1), ERROR_ACCESS_DENIED) {
                    return fail(error, 0);
                }
            }
            if source == me && sync::was_closed(ctx, p(1)) {
                // A handle the program closed (#305).
                return fail(ERROR_INVALID_HANDLE, 0);
            }
            // (This process's handle to a shared event, mutex, semaphore or
            // timer is closed through `sync`, which knows it, and so is a
            // thread another process gave it once taken in, #1400.)
            let own_sync = |handle: u32| source == me && (kobj::with(|k| k.sync_kind(me, handle).is_some()) || ctx.shared.borrow().sync.has(handle));
            if kobj::with(|k| k.owns(source, p(1))) {
                // The copy's access: the source's (DUPLICATE_SAME_ACCESS) or
                // the one asked for, in whichever process it goes to, read
                // before the source may close (#1336, #1368, #1373, #1380).
                let rights = sync::access::kept_kind(source, p(1)).map(|kind| (kind, sync::access::source_access(ctx, source, p(1), kind)));
                // A section's rights beyond the source's: as its DACL
                // grants (#2045).
                if let Some((sync::access::Kind::Section, access)) = rights {
                    if !sync::access::may_duplicate_section(ctx, source, p(1), access, p(4), p(6)) {
                        return fail(ERROR_ACCESS_DENIED, 0);
                    }
                }
                // An open file's: no right the source had not (#1400).
                let file_rights = if kobj::with(|k| matches!(k.get(source, p(1)), Some(Object::File { .. }))) {
                    let kept = if source == me { sync::access::file_of(ctx, p(1)) } else { kobj::with(|k| k.file_access(source, p(1))) };
                    match kept.map(|granted| sync::access::on_duplicate_file(granted, p(4), p(6))) {
                        Some(Err(error)) => return fail(error, 0),
                        Some(Ok(access)) => Some(access),
                        None => None,
                    }
                } else {
                    None
                };
                let close_here = close_source && !own_sync(p(1));
                if close_source && source == me && ctx.shared.borrow().file_mappings.contains_key(&p(1)) {
                    // A file's mapping another process gave this one (#1400).
                    crate::win32::xp::forget_mapping(ctx, memory, p(1));
                }
                let (new, exhausted) = kobj::with(|k| {
                    let new = k.duplicate(source, p(1), target, None);
                    // (A handle there, but no value left in `target`, #1479.)
                    let exhausted = new.is_none() && k.owns(source, p(1));
                    if let Some(new) = new {
                        if p(5) != 0 {
                            k.set_inheritable(target, new, true);
                        }
                        if file_rights.is_some() {
                            k.set_file_access(target, new, file_rights);
                        }
                    }
                    if close_here && source != me && k.sync_kind(source, p(1)).is_some() {
                        // Another process's event, mutex, semaphore or
                        // timer: that process closes it when it next looks
                        // (a wait under way there holds it, #335).
                        k.revoke(source, p(1));
                    } else if close_here {
                        k.close(source, p(1));
                    }
                    (new, exhausted)
                });
                if exhausted {
                    set_error(ctx, crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES);
                }
                if let (Some(new), Some((kind, source_access))) = (new, rights) {
                    sync::access::grant_in(target, new, kind, source_access, p(4), p(6));
                }
                if close_source && !close_here {
                    sync::close(ctx, p(1));
                }
                // A leaf's object this process took in (a socket, #1551):
                // closed there too.
                if close_source && source == me && ctx.shared.borrow().stand_ins.contains_key(&p(1)) {
                    crate::win32::dlls::registry::handle_call(ctx, memory, "CloseHandle", &[u64::from(p(1))]);
                }
                if trace(ctx) {
                    eprintln!("[ipc {me}] DuplicateHandle {:#x} of {source} into {target} = {new:x?}", p(1));
                }
                if arg(3) != 0 {
                    let _ = memory.write_ptr_at(arg(3), new.unwrap_or(0) as u64);
                }
                return ok(u64::from(new.is_some()));
            }
            // A duplicate in this process is KERNEL32's, unless it is one
            // of an event, mutex or semaphore: that is shared (as one a
            // child inherits is, #296), and the copy is a handle of its
            // own to the same object, which closing leaves the source as
            // it was (#300).
            let sync_object = matches!(sync::object_kind(ctx, p(1)), Some(sync::ObjectKind::Event | sync::ObjectKind::Mutex | sync::ObjectKind::Semaphore | sync::ObjectKind::Timer));
            if source == me && target == me && !sync_object {
                return None;
            }
            // The source process (its pseudo handle there: GetCurrentProcess
            // duplicated out of another is that one, #1429), or another this
            // process has a handle of its own to, for another: a handle to
            // it there, with the access asked for (#1380).
            let own_process = match p(1) {
                u32::MAX => Some((source, sync::access::ALL_ACCESS)),
                handle if source == me && sync::access::kind_of(ctx, handle) == Some(sync::access::Kind::Process) => {
                    sync::process_id(ctx, handle).map(|pid| (pid, sync::access::of(ctx, handle)))
                }
                _ => None,
            };
            // A thread of this process's or one it has a handle to (#1400):
            // a handle to it there, as for a process. The pseudo handle is
            // the calling thread whichever the source process (duplicated
            // out of another, it is not one of that one's: `xproc1380.c`
            // round pull1429, #1429).
            let own_thread = match p(1) {
                0xFFFF_FFFE => Some((memory.current_thread(), me, sync::access::ALL_ACCESS)),
                handle if source == me && sync::access::kind_of(ctx, handle) == Some(sync::access::Kind::Thread) => {
                    sync::thread_and_process(ctx, handle).map(|(id, pid)| (id, pid, sync::access::of(ctx, handle)))
                }
                _ => None,
            };
            if let Some((id, pid, source_access)) = own_thread {
                let new = kobj::with(|k| {
                    let new = k.thread_handle(target, id, pid)?;
                    if p(5) != 0 {
                        k.set_inheritable(target, new, true);
                    }
                    Some(new)
                });
                let Some(new) = new else {
                    return fail(crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES, 0);
                };
                sync::access::grant_in(target, new, sync::access::Kind::Thread, source_access, p(4), p(6));
                if close_source && p(1) != 0xFFFF_FFFE {
                    sync::close(ctx, p(1));
                }
                if trace(ctx) {
                    eprintln!("[ipc {me}] DuplicateHandle thread {id} {:#x} into {target} = {new:#x}", p(1));
                }
                if arg(3) != 0 {
                    let _ = memory.write_ptr_at(arg(3), new as u64);
                }
                return ok(1);
            }
            if let Some((pid, source_access)) = own_process {
                let Some(new) = kobj::with(|k| k.process_handle(target, pid)) else {
                    return fail(crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES, 0);
                };
                sync::access::grant_in(target, new, sync::access::Kind::Process, source_access, p(4), p(6));
                if close_source && p(1) != u32::MAX {
                    sync::close(ctx, p(1));
                }
                if arg(3) != 0 {
                    let _ = memory.write_ptr_at(arg(3), new as u64);
                }
                return ok(1);
            }
            if source != me {
                // Another process's own process, thread, file or file's
                // mapping handle, as it published it (#1429).
                match pull(source, p(1), target, p(4), p(5) != 0, p(6)) {
                    Ok(new) => {
                        if trace(ctx) {
                            eprintln!("[ipc {me}] DuplicateHandle {:#x} out of {source} into {target} = {new:#x}", p(1));
                        }
                        if arg(3) != 0 {
                            let _ = memory.write_ptr_at(arg(3), u64::from(new));
                        }
                        return ok(1);
                    }
                    Err(Some(error)) => return fail(error, 0),
                    Err(None) => {}
                }
            }
            // A leaf's object of this process (a socket, #1551): a handle
            // there to the same object, which that process's leaf takes in
            // when it first uses it.
            if let Some((kind, object)) = (source == me && target != me).then(|| crate::win32::dlls::registry::share(ctx, p(1))).flatten() {
                let new = kobj::with(|k| {
                    let new = k.create(target, Object::Leaf { kind, object })?;
                    k.set_inheritable(target, new, p(5) != 0);
                    Some(new)
                });
                let Some(new) = new else {
                    return fail(crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES, 0);
                };
                if close_source {
                    crate::win32::dlls::registry::handle_call(ctx, memory, "CloseHandle", &[u64::from(p(1))]);
                }
                if trace(ctx) {
                    eprintln!("[ipc {me}] DuplicateHandle {kind} {:#x} into {target} = {new:#x}", p(1));
                }
                if arg(3) != 0 {
                    let _ = memory.write_ptr_at(arg(3), u64::from(new));
                }
                return ok(1);
            }
            if source == me && sync::share(ctx, p(1)) {
                // An event, mutex or semaphore of this process: its state
                // moves to the kernel objects, and both processes share it
                // from now on (a sandbox broker's "alive" mutex ends the
                // target's wait on it once the broker ends: abandoned).
                let kind = sync::object_kind(ctx, p(1));
                let (new, exhausted) = kobj::with(|k| {
                    let new = k.duplicate(me, p(1), target, None);
                    if let Some(new) = new.filter(|_| p(5) != 0) {
                        k.set_inheritable(target, new, true);
                    }
                    // (No value left in `target`, #1479.)
                    (new, new.is_none() && k.owns(me, p(1)))
                });
                if exhausted {
                    set_error(ctx, crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES);
                }
                if let Some(new) = new {
                    // The copy's access, here or in the other process: the
                    // source's, or what was asked for (#1373: one without
                    // SYNCHRONIZE cannot be waited on; #1380).
                    use sync::access::{self, Kind};
                    access::grant_in(target, new, Kind::Object, access::of(ctx, p(1)), p(4), p(6));
                }
                if close_source {
                    sync::close(ctx, p(1));
                }
                if trace(ctx) {
                    eprintln!("[ipc {me}] DuplicateHandle {kind:?} {:#x} into {target} = {new:x?}", p(1));
                }
                if arg(3) != 0 {
                    let _ = memory.write_ptr_at(arg(3), new.unwrap_or(0) as u64);
                }
                return ok(u64::from(new.is_some()));
            }
            if let Some(mapping) = crate::win32::xp::give_mapping(ctx, p(1)).filter(|_| source == me) {
                // A file's mapping of this process (#1400): a mapping of
                // the same file there, with the access asked for.
                use sync::access::{self, Kind};
                let source_access = access::of_kind(ctx, Kind::Section, p(1));
                let new = kobj::with(|k| {
                    let new = k.create(target, mapping)?;
                    if p(5) != 0 {
                        k.set_inheritable(target, new, true);
                    }
                    Some(new)
                });
                let Some(new) = new else {
                    return fail(crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES, 0);
                };
                access::grant_in(target, new, Kind::Section, source_access, p(4), p(6));
                if close_source {
                    crate::win32::xp::forget_mapping(ctx, memory, p(1));
                }
                if trace(ctx) {
                    eprintln!("[ipc {me}] DuplicateHandle mapping {:#x} into {target} = {new:#x}", p(1));
                }
                if arg(3) != 0 {
                    let _ = memory.write_ptr_at(arg(3), new as u64);
                }
                return ok(1);
            }
            if source == me {
                // A file of this process: the other gets the same open file,
                // with no right its handle had not (#1400).
                let file_rights = match sync::access::file_of(ctx, p(1)).map(|granted| sync::access::on_duplicate_file(granted, p(4), p(6))) {
                    Some(Err(error)) if ctx.shared.borrow().files.contains_key(&p(1)) => return fail(error, 0),
                    Some(Ok(access)) => Some(access),
                    _ => None,
                };
                let file = {
                    let shared = ctx.shared.borrow();
                    // The same host file, not a copy (#1500).
                    shared.files.get(&p(1)).map(|f| (f.shared(), shared.file_paths.get(&p(1)).cloned().unwrap_or_default()))
                };
                if let Some((file, path)) = file {
                    let new = kobj::with(|k| {
                        let new = k.create(target, Object::File { file, path })?;
                        k.set_file_access(target, new, file_rights);
                        Some(new)
                    });
                    let Some(new) = new else {
                        return fail(crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES, 0);
                    };
                    crate::win32::shares::with(|s| s.duplicate((me, p(1)), (target, new)));
                    if close_source {
                        kobj::exported::withdraw(me, p(1));
                        let closed = {
                            let mut shared = ctx.shared.borrow_mut();
                            shared.file_paths.remove(&p(1));
                            shared.file_access.remove(&p(1));
                            shared.files.remove(&p(1))
                        };
                        crate::win32::shares::release(me, Some(p(1)));
                        // (A lock stays with the process that took it:
                        // closed here, it goes, #1128; measured so,
                        // lock1182.c, #1182.)
                        crate::win32::locks::with(|locks| locks.release(me, Some(p(1))));
                        if let Some(file) = &closed {
                            crate::win32::kernel32::release_kept_times(ctx, p(1), file);
                        }
                        drop(closed);
                        crate::win32::handle_values::closed(ctx, p(1));
                    }
                    if trace(ctx) {
                        eprintln!("[ipc {me}] DuplicateHandle file {:#x} into {target} = {new:#x}", p(1));
                    }
                    if arg(3) != 0 {
                        let _ = memory.write_ptr_at(arg(3), new as u64);
                    }
                    return ok(1);
                }
            }
            if let Some(copy) = crate::win32::registry::duplicate_key(p(1)) {
                // An open registry key (a sandbox's broker gives its target
                // the keys it opened for it so): key handles name the one
                // registry's keys in every process, and the copy is a
                // handle of its own to the same key.
                if close_source {
                    crate::win32::registry::close_key(p(1));
                }
                if trace(ctx) {
                    eprintln!("[ipc {me}] DuplicateHandle key {:#x} of {source} into {target} = {copy:#x}", p(1));
                }
                if arg(3) != 0 {
                    let _ = memory.write_ptr_at(arg(3), u64::from(copy));
                }
                return ok(1);
            }
            eprintln!("[ipc {me}] DuplicateHandle {:#x} of {source} into {target}: not shareable", p(1));
            if source == me && close_source {
                return None;
            }
            fail(ERROR_INVALID_HANDLE, 0)
        }
        // ── Processes ──
        "OpenProcess" => {
            // (access, inherit, id): the id's low two bits are not looked
            // at, and 0 to 3 is no process (`pid1931.c`, #1931).
            let wanted = p(2) & !3;
            if wanted != crate::win32::tid::first_program() && wanted != me && !kobj::known_process(wanted) {
                return fail(87, 0);
            }
            // The handle keeps the access asked for; asking for none is
            // ERROR_ACCESS_DENIED (#1336: `sync::access`).
            let Some(granted) = sync::access::on_open(sync::access::Kind::Process, p(0)) else {
                return fail(5, 0);
            };
            if wanted == me && p(1) == 0 && granted == sync::access::ALL_ACCESS {
                // (Every right to this process: KERNEL32's pseudo handle.)
                return None;
            }
            // (One that is inheritable is a child's way to watch this
            // process, even when it is this process itself, #299.)
            // (Its success leaves the last error alone, `pid1931.c`.)
            let error = ctx.shared.borrow().last_error;
            let handle = sync::open_process(ctx, wanted);
            set_error(ctx, error);
            crate::win32::spawn::set_own_inheritable(ctx, handle, p(1) != 0);
            sync::access::set(ctx, handle, granted);
            ok(handle as u64)
        }
        // A handle that names no process (a started program's thread
        // handle among them): 0 with ERROR_INVALID_HANDLE, as on Windows
        // (#1327).
        // One without PROCESS_QUERY_LIMITED_INFORMATION: ERROR_ACCESS_DENIED
        // (#1336).
        "GetProcessId" => match process_of(ctx, p(0)) {
            Some(_) if sync::access::denies(ctx, p(0), sync::access::PROCESS_QUERY_LIMITED_INFORMATION) => fail(5, 0),
            Some(pid) => ok(u64::from(pid)),
            None => fail(6, 0),
        },
        "NtQuerySection" => {
            // (section, class, buffer, length, &returned):
            // SECTION_BASIC_INFORMATION is base, attributes, size.
            let size = kobj::with(|k| match k.get(me, p(0)) {
                Some(Object::Section { size, .. } | Object::ReservedSection { size, .. }) => Some(*size),
                _ => None,
            });
            if trace(ctx) {
                eprintln!("[ipc {me}] NtQuerySection {:#x} class {}: size {size:x?}", p(0), p(1));
            }
            let size = size?;
            if p(1) != 0 {
                return ok(0xC000_0003); // STATUS_INVALID_INFO_CLASS
            }
            ok(section_basic_information(memory, arg(2), p(3), arg(4), size))
        }
        "NtQueryObject" => {
            // (handle, class, buffer, length, &returned): the type name
            // (ObjectTypeInformation) only.
            if p(1) != 2 {
                return None;
            }
            let type_name = object_type(ctx, p(0));
            let units: Vec<u16> = type_name.encode_utf16().collect();
            let size = memory.ptr_size();
            let header = 2 * size + 22 * 4;
            let needed = header + 2 * (units.len() as u32 + 1);
            // (The buffer and the out whole: a 64-bit program's may be
            // above 4 GiB, #2007.)
            if arg(4) != 0 {
                let _ = memory.write_u32_at(arg(4), needed);
            }
            if p(3) < needed {
                return ok(0xC000_0004); // STATUS_INFO_LENGTH_MISMATCH
            }
            let buffer = arg(2);
            let _ = memory.write_bytes_at(buffer, &vec![0u8; header as usize]);
            let length = 2 * units.len() as u16;
            let _ = memory.write_bytes_at(buffer, &[length.to_le_bytes(), (length + 2).to_le_bytes()].concat());
            let _ = memory.write_ptr_at(buffer + u64::from(size), buffer + u64::from(header));
            crate::win32::unicode::write_wide_at(memory, buffer + u64::from(header), &units, true);
            ok(0)
        }
        "TerminateProcess" => {
            let target = process_of(ctx, p(0))?;
            if target == me {
                return None;
            }
            match end_other_process(ctx, target, p(1)) {
                Ok(()) => ok(1),
                Err(error) => fail(error, 0),
            }
        }
        _ => None,
    }
}

/// End process `target`, another than this one, with exit code `code`
/// (TerminateProcess; TerminateThread on its first thread, #582): the
/// Win32 error when it may not or there is no such process.
pub fn end_other_process(ctx: &ApiContext, target: u32, code: u32) -> Result<(), u32> {
    // A standard user ends only their own programs (an elevated one
    // only elevated).
    if let Some(info) = crate::win32::procs::find(target) {
        if !crate::win32::procs::may_end(&ctx.shared.borrow().token, &info.token) {
            return Err(5); // ERROR_ACCESS_DENIED
        }
    }
    crate::win32::sync::log_waits_of(target);
    let ended = kobj::with(|k| {
        if let Some(process) = k.processes.get_mut(&target) {
            process.terminated = true;
        }
        // Its handles close with it: the other ends of its pipes
        // see them broken.
        let ended = k.end(target, code);
        if ended {
            k.close_all(target);
        }
        ended
    });
    if !ended && !kobj::known_process(target) {
        return Err(ERROR_INVALID_HANDLE);
    }
    kobj::notify();
    Ok(())
}

/// Write to a pipe end of this process (the C library's standard output
/// when its parent gave it a pipe): None when `handle` is not one, the
/// error when the reader is gone. A message pipe's write is one message
/// (#1518); with PIPE_NOWAIT one that does not fit in the reader's buffer
/// writes nothing (`pipe1518.c nowait-*`, `quota-*`).
pub fn pipe_write(ctx: &ApiContext, handle: u32, bytes: &[u8]) -> Option<Result<usize, u32>> {
    let (pipe, side) = pipe_end(ctx, handle)?;
    let written = kobj::with(|k| {
        let p = k.pipes.get_mut(&pipe)?;
        if p.closed[1 - side] {
            return None;
        }
        if p.mode[side] & message::PIPE_NOWAIT != 0 && !p.fits(1 - side, bytes.len()) {
            return Some(0);
        }
        if !p.waiting(1 - side) {
            p.written[1 - side] = Some(std::time::Instant::now());
        }
        p.push(1 - side, bytes);
        Some(bytes.len())
    });
    let Some(written) = written else {
        return Some(Err(ERROR_NO_DATA));
    };
    kobj::notify_pipe(pipe, 1 - side);
    Some(Ok(written))
}

/// Whether a read of pipe end `handle` would wait: nothing in it, and a
/// writer still there. (False for a handle that is not a pipe end.)
pub fn pipe_read_waits(ctx: &ApiContext, handle: u32) -> bool {
    pipe_end(ctx, handle).is_some_and(|(pipe, side)| take(pipe, side, 1, true).is_none())
}

/// Read up to `len` bytes from a pipe end of this process, waiting for
/// some (the C library's standard input): None when `handle` is not one,
/// `ERROR_BROKEN_PIPE` once the writers are gone and it is empty. While
/// it waits it serves what other processes ask of this one (`memory`: its
/// own; a helper blocked reading its standard input is read and mapped
/// into by its parent, #1533).
pub fn pipe_read(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, len: u32) -> Option<Result<Vec<u8>, u32>> {
    let (pipe, side) = pipe_end(ctx, handle)?;
    loop {
        let generation = kobj::generation();
        if let Some(result) = take(pipe, side, len, false) {
            return Some(result.map(|taken| taken.bytes));
        }
        crate::win32::remote::wait_change(ctx, memory, generation, std::time::Duration::from_millis(50));
    }
}

/// CreateFileMapping (arguments `a`) of an open file with the name `key`
/// (as `kobj::object_name_for` gives it), which no object has (#1507): the
/// mapping as `xp` makes it, made the session's section of that name
/// (`Object::FileMapping`, as a mapping one process gives another is), and
/// this process's handle to it. Another CreateFileMapping of the name
/// gives it (ERROR_ALREADY_EXISTS), OpenFileMapping opens it in any
/// process, and the name goes with its last handle while views of it stay
/// (`sec1504-windows.txt`'s `file-` lines); the views share the file's
/// pages in whatever process (`mapped_file`, #1401). `xp` ignored the
/// name: no other call found the mapping, and a second CreateFileMapping
/// of the name made another. Ok(None): no handle value left; Err: the
/// error `xp` gave.
fn named_file_mapping(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64], key: &str) -> Result<Option<u32>, u32> {
    let me = pid(ctx);
    let arg = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    // (Unnamed: a mapping of the process's own for a moment.)
    // (OTW's own call: its own whole arguments, no name, #2066.)
    let own = [a.first().copied().unwrap_or(0), a.get(1).copied().unwrap_or(0), u64::from(arg(2)), u64::from(arg(3)), u64::from(arg(4)), 0];
    let made = crate::win32::x64::as_call(ctx, &own, || crate::win32::xp::dispatch(ctx, memory, "CreateFileMappingW", &[arg(0), arg(1), arg(2), arg(3), arg(4), 0]))
        .map_or(0, |outcome| outcome.value);
    if made == 0 {
        let error = ctx.shared.borrow().last_error;
        return Err(if error == 0 { ERROR_INVALID_HANDLE } else { error });
    }
    let given = crate::win32::xp::give_mapping(ctx, made);
    crate::win32::xp::forget_mapping(ctx, memory, made);
    let Some(Object::FileMapping { file, path, size, protect }) = given else {
        return Err(ERROR_INVALID_HANDLE);
    };
    let handle = kobj::with(|k| {
        let handle = k.create(me, Object::FileMapping { file: file.clone(), path: path.clone(), size, protect })?;
        k.name(me, handle, key);
        Some(handle)
    });
    if let Some(handle) = handle {
        crate::win32::xp::take_in_mapping(ctx, handle, &file, &path, size, protect);
    }
    Ok(handle)
}

/// Close this process's handle to a kernel object other processes may
/// share (a file another process opened for it, a section, a job): the
/// object goes when its last handle does, and the handle's share modes,
/// locks and file with it.
pub fn close_object(ctx: &ApiContext, handle: u32) {
    let me = pid(ctx);
    kobj::with(|k| k.close(me, handle));
    crate::win32::shares::release(me, Some(handle));
    crate::win32::locks::with(|locks| locks.release(me, Some(handle)));
    kobj::notify();
    let file = {
        let mut shared = ctx.shared.borrow_mut();
        shared.file_paths.remove(&handle);
        shared.file_access.remove(&handle);
        shared.own_inheritable.remove(&handle);
        shared.files.remove(&handle)
    };
    // Written back without the process's lock (`slow`).
    if let Some(file) = file {
        crate::win32::kernel32::release_kept_times(ctx, handle, &file);
        crate::win32::crt::drop_file(ctx, file);
    }
}

/// Whether `handle` is one of this process's handles to a kernel object
/// other processes may share.
pub fn is_shared_object(ctx: &ApiContext, handle: u32) -> bool {
    let me = pid(ctx);
    kobj::with(|k| k.owns(me, handle))
}

/// Take files other processes passed to this one into its file table,
/// for the handles among a call's arguments.
pub fn adopt_files(ctx: &ApiContext, args: &[u64]) {
    for &arg in args {
        let handle = arg as u32;
        if arg > u32::MAX as u64 || handle < kobj::FIRST_HANDLE || handle >= kobj::END_HANDLE {
            continue;
        }
        {
            let shared = ctx.shared.borrow();
            if shared.files.contains_key(&handle) || shared.file_mappings.contains_key(&handle) || shared.sync.has(handle) {
                continue;
            }
        }
        let me = pid(ctx);
        enum Given {
            File(std::sync::Arc<std::fs::File>, Vec<u8>),
            Thread(u32, u32),
            Mapping(std::sync::Arc<std::fs::File>, Vec<u8>, u32, u32),
            Leaf(&'static str, kobj::LeafObject),
        }
        // (A leaf's object taken in already is the leaf's: a socket's.)
        if ctx.shared.borrow().stand_ins.contains_key(&handle) {
            continue;
        }
        let given = kobj::with(|k| match k.get(me, handle) {
            // The object's own host file (#1500).
            Some(Object::File { file, path }) => Some(Given::File(file.clone(), path.clone())),
            Some(&Object::Thread { id, pid }) => Some(Given::Thread(id, pid)),
            Some(Object::FileMapping { file, path, size, protect }) => Some(Given::Mapping(file.clone(), path.clone(), *size, *protect)),
            Some(Object::Leaf { kind, object }) => Some(Given::Leaf(*kind, object.clone())),
            _ => None,
        });
        match given {
            Some(Given::File(file, path)) => {
                let mut shared = ctx.shared.borrow_mut();
                shared.files.insert(handle, file.into());
                shared.file_paths.insert(handle, path);
            }
            // A thread or a file's mapping another process gave this one
            // (#1400): a handle of this process's own to it from now on,
            // whose access stays in `kobj` with the handle.
            Some(Given::Thread(id, owner)) => sync::take_in_thread(ctx, handle, id, owner),
            Some(Given::Mapping(file, path, size, protect)) => crate::win32::xp::take_in_mapping(ctx, handle, &file, &path, size, protect),
            // A leaf's object (a socket, #1551): the leaf's from now on,
            // the handle here staying until the leaf closes it.
            Some(Given::Leaf(kind, object)) => {
                crate::win32::dlls::registry::take_in(ctx, handle, kind, &object);
            }
            None => {}
        }
    }
}

/// Publish this process's own `handle` (a process, a thread, an open file
/// or a file's mapping) for another process to duplicate out of it
/// (`kobj::exported`, #1429), or, once published, its access as it is
/// now. A handle of `kobj`'s and one of another kind are left alone.
pub fn export(ctx: &ApiContext, handle: u32) {
    use crate::win32::kobj::exported::{self, Exported};
    use sync::access::{self, Kind};
    let me = pid(ctx);
    if handle == 0 || handle >= kobj::FIRST_HANDLE {
        return;
    }
    enum Found {
        Process(u32),
        Thread(u32, u32),
        File,
        Mapping,
    }
    let found = {
        let shared = ctx.shared.borrow();
        match shared.sync.objects.get(&handle) {
            Some(&sync::Object::Process { pid, thread: None, .. }) => Some(Found::Process(pid)),
            Some(&sync::Object::Process { pid, thread: Some(id), .. }) => Some(Found::Thread(id, pid)),
            Some(&sync::Object::Thread { id, .. }) => Some(Found::Thread(id, me)),
            Some(&sync::Object::RemoteThread { id, pid }) => Some(Found::Thread(id, pid)),
            Some(_) => None,
            None if shared.file_mappings.get(&handle).is_some_and(|&(file, _)| file != 0) && !shared.image_mappings.contains(&handle) => Some(Found::Mapping),
            None if shared.files.contains_key(&handle) => Some(Found::File),
            None => None,
        }
    };
    let Some(found) = found else { return };
    let granted = match found {
        Found::Process(_) | Found::Thread(..) => Some(access::of(ctx, handle)),
        Found::Mapping => Some(access::of_kind(ctx, Kind::Section, handle)),
        Found::File => access::file_of(ctx, handle),
    };
    if exported::set_access(me, handle, granted) {
        return;
    }
    let object = match found {
        Found::Process(pid) => Exported::Process { pid },
        Found::Thread(id, pid) => Exported::Thread { id, pid },
        Found::Mapping => match crate::win32::xp::give_mapping(ctx, handle) {
            Some(Object::FileMapping { file, path, size, protect }) => Exported::FileMapping { file, path, size, protect },
            _ => return,
        },
        Found::File => {
            let shared = ctx.shared.borrow();
            // The table's own host file, not a copy of it (#1500).
            let Some(file) = shared.files.get(&handle).map(|f| f.shared()) else { return };
            Exported::File { file, path: shared.file_paths.get(&handle).cloned().unwrap_or_default() }
        }
    };
    exported::publish(me, handle, object, granted);
}

/// DuplicateHandle of process `source`'s own `handle` (another process's,
/// published: `export`) into process `target`, asking for `desired` with
/// `options` (#1429): a handle there to the same object, granted by the
/// rules of a push (#1380), the source's closed with DUPLICATE_CLOSE_SOURCE
/// (it closes it itself at its next call, `kobj::exported`). The copy's
/// number, or the error: None when `handle` is none `source` published.
/// Only `kobj::exported`'s lock and then `kobj`'s are taken, one at a time:
/// `source` is not asked, and may be waiting on the caller meanwhile.
fn pull(source: u32, handle: u32, target: u32, desired: u32, inherit: bool, options: u32) -> Result<u32, Option<u32>> {
    use crate::win32::kobj::exported::{self, Exported};
    use sync::access::{self, Kind};
    let close = options & 1 != 0;
    let (object, granted) = exported::duplicate_out(source, handle, false).ok_or(None)?;
    // A file's copy may have no right its source had not (#1400): refused
    // before anything is closed.
    let file_rights = match &object {
        Exported::File { .. } => match granted.map(|granted| access::on_duplicate_file(granted, desired, options)) {
            Some(Err(error)) => return Err(Some(error)),
            Some(Ok(rights)) => Some(rights),
            None => None,
        },
        _ => None,
    };
    if close {
        // (Taken away now; gone in between, the copy is made all the same.)
        let _ = exported::duplicate_out(source, handle, true);
    }
    let kind = match &object {
        Exported::Process { .. } => Some(Kind::Process),
        Exported::Thread { .. } => Some(Kind::Thread),
        Exported::FileMapping { .. } => Some(Kind::Section),
        Exported::File { .. } => None,
    };
    let is_file = kind.is_none();
    let new = kobj::with(|k| {
        let new = match object {
            Exported::Process { pid } => k.process_handle(target, pid),
            Exported::Thread { id, pid } => k.thread_handle(target, id, pid),
            Exported::File { file, path } => k.create(target, Object::File { file, path }),
            Exported::FileMapping { file, path, size, protect } => k.create(target, Object::FileMapping { file, path, size, protect }),
        }?;
        if inherit {
            k.set_inheritable(target, new, true);
        }
        if is_file {
            k.set_file_access(target, new, file_rights);
        }
        Some(new)
    })
    // (No value left in `target`, #1479.)
    .ok_or(Some(crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES))?;
    if let Some(kind) = kind {
        let every = if kind == Kind::Section { access::SECTION_ALL_ACCESS } else { access::ALL_ACCESS };
        access::grant_in(target, new, kind, granted.unwrap_or(every), desired, options);
    }
    if is_file {
        // Its share modes go with it; with DUPLICATE_CLOSE_SOURCE, the
        // source's go (and its locks) as its handle closes.
        crate::win32::shares::with(|s| s.duplicate((source, handle), (target, new)));
        if close {
            crate::win32::shares::release(source, Some(handle));
            crate::win32::locks::with(|locks| locks.release(source, Some(handle)));
        }
    }
    Ok(new)
}

/// Publish every handle of this process's `export` takes: a new process's
/// inherited ones (`spawn::Child::state`).
pub fn export_all(ctx: &ApiContext) {
    let handles: Vec<u32> = {
        let shared = ctx.shared.borrow();
        shared.sync.objects.keys().chain(shared.files.keys()).chain(shared.file_mappings.keys()).copied().collect()
    };
    for handle in handles {
        export(ctx, handle);
    }
}

mod cancel;
mod disconnect;
mod handed;
pub mod impersonate;
pub use disconnect::flush_error;
pub(crate) mod mailslot;
mod message;
mod not_pipe;
pub mod ntpipe;
mod pipe_info;
mod quota;
mod turn;
pub mod volume;
mod wait_named;
pub mod runtime_write;
mod woken;
pub use woken::off_cpu_for_read;
#[cfg(test)]
mod high_tests;
#[cfg(test)]
mod invalid_handle_tests;
#[cfg(test)]
mod mailslot_high_tests;
#[cfg(test)]
mod pipe_high_tests;
#[cfg(test)]
mod libuv2131_tests;
#[cfg(test)]
mod message_tests;
#[cfg(test)]
mod overlapped1913_tests;
#[cfg(test)]
#[path = "ipc/socket_error_tests.rs"]
mod socket_error_tests;
#[cfg(test)]
mod tests;
